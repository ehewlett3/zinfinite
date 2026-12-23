//! One folder per game: `game.db` and `images/`. A turn is written whole or not at all.

use crate::llm::CallLog;
use crate::ui::Style;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use zi_core::dice::Roll;
use zi_core::{Event, World};

/// A paragraph as it was shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub style: Style,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Turn {
    pub id: i64,
    pub parent: Option<i64>,
    pub seq: i64,
    pub input: String,
    pub shown: Vec<Shown>,
    pub rolls: Vec<Roll>,
    pub room: String,
    /// File name inside `images/`.
    pub picture: String,
    pub caption: String,
}

pub struct SaveInfo {
    pub id: String,
    pub title: String,
    pub room: String,
    pub turns: i64,
    pub modified: i64,
}

pub struct Store {
    /// A lock only because the connection can't be shared between threads; it is never contended.
    db: Mutex<Connection>,
    pub dir: PathBuf,
    pub head: i64,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS turns(id INTEGER PRIMARY KEY, parent INTEGER REFERENCES turns(id), seq INTEGER NOT NULL,
  input TEXT NOT NULL, shown TEXT NOT NULL, rolls TEXT NOT NULL, room TEXT NOT NULL,
  picture TEXT NOT NULL DEFAULT '', caption TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL DEFAULT (unixepoch()));
CREATE TABLE IF NOT EXISTS events(turn INTEGER NOT NULL REFERENCES turns(id), idx INTEGER NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(turn, idx));
CREATE TABLE IF NOT EXISTS notes(turn INTEGER PRIMARY KEY REFERENCES turns(id), summary TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS bookmarks(name TEXT PRIMARY KEY, turn INTEGER NOT NULL REFERENCES turns(id));
CREATE TABLE IF NOT EXISTS calls(id INTEGER PRIMARY KEY, role TEXT, tokens_in INTEGER, tokens_cached INTEGER,
  tokens_out INTEGER, ms INTEGER, first_ms INTEGER, ok INTEGER, at INTEGER DEFAULT (unixepoch()));
";

impl Store {
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn create(saves: &Path, title: &str, slug: &str, source: &str) -> Result<Store> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        let id = format!("{slug}-{:x}", now.as_millis());
        let dir = saves.join(&id);
        crate::machine::private_dir(&dir.join("images"))?;
        let s = Self::open_dir(dir)?;
        s.set("title", title)?;
        s.set("slug", slug)?;
        s.set("adventure", source)?;
        s.set("seed", &(now.as_nanos() as u64).to_string())?;
        s.set("version", "1")?;
        Ok(s)
    }
    /// The name of the save's folder, which [`Store::open`] takes.
    pub fn id(&self) -> String {
        self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn open(saves: &Path, id: &str) -> Result<Store> {
        anyhow::ensure!(!id.contains(['/', '\\']) && !id.starts_with('.'), "that is not a save");
        let dir = saves.join(id);
        anyhow::ensure!(dir.join("game.db").exists(), "there is no saved game called {id}");
        Self::open_dir(dir)
    }
    fn open_dir(dir: PathBuf) -> Result<Store> {
        let db = Connection::open(dir.join("game.db")).with_context(|| format!("opening {}", dir.display()))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        db.execute_batch(SCHEMA)?;
        let mut s = Store { db: Mutex::new(db), dir, head: 0 };
        s.head = s.get("head")?.and_then(|h| h.parse().ok()).unwrap_or(0);
        Ok(s)
    }
    pub fn list(saves: &Path) -> Vec<SaveInfo> {
        let Ok(dirs) = std::fs::read_dir(saves) else { return vec![] };
        let mut v: Vec<SaveInfo> = dirs
            .flatten()
            .filter_map(|d| {
                let id = d.file_name().into_string().ok()?;
                let s = Store::open(saves, &id).ok()?;
                let (room, turns, at): (String, i64, i64) = s
                    .db()
                    .query_row("SELECT room, seq, at FROM turns WHERE id=?", [s.head], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })
                    .ok()?;
                Some(SaveInfo { id, title: s.get("title").ok()??, room, turns, modified: at })
            })
            .collect();
        v.sort_by_key(|s| -s.modified);
        v
    }

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0)).optional()?)
    }
    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute("INSERT OR REPLACE INTO meta VALUES(?,?)", [key, value])?;
        Ok(())
    }
    pub fn seed(&self) -> u64 {
        self.get("seed").ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(1)
    }

    /// Writes a turn and everything that happened in it, and makes it the current one.
    pub fn commit(&mut self, t: &Turn, events: &[Event]) -> Result<i64> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let parent = (self.head > 0).then_some(self.head);
        tx.execute(
            "INSERT INTO turns(parent, seq, input, shown, rolls, room, picture, caption) VALUES(?,?,?,?,?,?,?,?)",
            params![
                parent,
                t.seq,
                t.input,
                serde_json::to_string(&t.shown)?,
                serde_json::to_string(&t.rolls)?,
                t.room,
                t.picture,
                t.caption
            ],
        )?;
        let id = tx.last_insert_rowid();
        write_events(&tx, id, 0, events)?;
        tx.execute("INSERT OR REPLACE INTO meta VALUES('head',?)", [id.to_string()])?;
        tx.commit()?;
        drop(db);
        self.head = id;
        Ok(id)
    }
    /// Adds what was prepared in the background to the current turn, so undo takes it back too.
    pub fn append(&mut self, events: &[Event]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let n: i64 =
            tx.query_row("SELECT COALESCE(MAX(idx)+1,0) FROM events WHERE turn=?", [self.head], |r| r.get(0))?;
        write_events(&tx, self.head, n, events)?;
        tx.commit()?;
        Ok(())
    }
    pub fn set_head(&mut self, id: i64) -> Result<()> {
        self.set("head", &id.to_string())?;
        self.head = id;
        Ok(())
    }
    pub fn set_shown(&self, turn: i64, shown: &[Shown]) -> Result<()> {
        self.db().execute("UPDATE turns SET shown=? WHERE id=?", params![serde_json::to_string(shown)?, turn])?;
        Ok(())
    }
    pub fn set_picture(&self, turn: i64, file: &str, caption: &str) -> Result<()> {
        self.db().execute("UPDATE turns SET picture=?, caption=? WHERE id=?", params![file, caption, turn])?;
        Ok(())
    }

    /// Every turn from the beginning to the current one.
    pub fn lineage(&self) -> Result<Vec<Turn>> {
        let db = self.db();
        let mut q = db.prepare(
            "WITH RECURSIVE up(id) AS (SELECT ?1 UNION ALL SELECT t.parent FROM turns t JOIN up ON t.id=up.id
             WHERE t.parent IS NOT NULL)
             SELECT t.id, t.parent, t.seq, t.input, t.shown, t.rolls, t.room, t.picture, t.caption
             FROM turns t JOIN up ON t.id=up.id ORDER BY t.id",
        )?;
        let rows = q.query_map([self.head], |r| {
            Ok(Turn {
                id: r.get(0)?,
                parent: r.get(1)?,
                seq: r.get(2)?,
                input: r.get(3)?,
                shown: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                rolls: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
                room: r.get(6)?,
                picture: r.get(7)?,
                caption: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn world(&self) -> Result<World> {
        let db = self.db();
        let mut q = db.prepare(
            "WITH RECURSIVE up(id) AS (SELECT ?1 UNION ALL SELECT t.parent FROM turns t JOIN up ON t.id=up.id
             WHERE t.parent IS NOT NULL)
             SELECT e.json FROM events e JOIN up ON e.turn=up.id ORDER BY e.turn, e.idx",
        )?;
        let mut w = World::default();
        let mut rows = q.query([self.head])?;
        while let Some(r) = rows.next()? {
            let s: String = r.get(0)?;
            w.apply(&serde_json::from_str(&s).context("this save has an event this version can't read")?);
        }
        Ok(w)
    }

    pub fn note(&self, summary: &str) -> Result<()> {
        self.db().execute("INSERT OR REPLACE INTO notes VALUES(?,?)", params![self.head, summary])?;
        Ok(())
    }
    /// The latest summary that belongs to this line of play, and the turn it was written at.
    pub fn summary(&self, line: &[Turn]) -> (String, i64) {
        for t in line.iter().rev() {
            let s = self.db().query_row("SELECT summary FROM notes WHERE turn=?", [t.id], |r| r.get::<_, String>(0));
            if let Ok(s) = s {
                return (s, t.seq);
            }
        }
        (String::new(), 0)
    }

    pub fn bookmark(&self, name: &str) -> Result<()> {
        self.db().execute("INSERT OR REPLACE INTO bookmarks VALUES(?,?)", params![name, self.head])?;
        Ok(())
    }
    pub fn bookmarks(&self) -> Result<Vec<(String, i64, i64)>> {
        let db = self.db();
        let mut q =
            db.prepare("SELECT b.name, b.turn, t.seq FROM bookmarks b JOIN turns t ON t.id=b.turn ORDER BY b.turn")?;
        let v = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    pub fn log_calls(&self, calls: &[CallLog]) -> Result<()> {
        for c in calls {
            self.db().execute(
                "INSERT INTO calls(role,tokens_in,tokens_cached,tokens_out,ms,first_ms,ok) VALUES(?,?,?,?,?,?,?)",
                params![c.role, c.tokens_in, c.tokens_cached, c.tokens_out, c.ms, c.first_ms, c.ok],
            )?;
        }
        Ok(())
    }
    /// role, calls, tokens in, cached, out, average ms, average ms to first words
    #[allow(clippy::type_complexity)]
    pub fn costs(&self) -> Result<Vec<(String, i64, i64, i64, i64, f64, f64)>> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT role, COUNT(*), SUM(tokens_in), SUM(tokens_cached), SUM(tokens_out), AVG(ms),
             AVG(NULLIF(first_ms,0)) FROM calls GROUP BY role ORDER BY role",
        )?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn images(&self) -> PathBuf {
        self.dir.join("images")
    }
}

fn write_events(tx: &rusqlite::Transaction, turn: i64, from: i64, events: &[Event]) -> Result<()> {
    let mut q = tx.prepare("INSERT INTO events VALUES(?,?,?)")?;
    for (i, e) in events.iter().enumerate() {
        q.execute(params![turn, from + i as i64, serde_json::to_string(e)?])?;
    }
    Ok(())
}
