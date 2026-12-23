//! One running session: the title screen, then a game, then perhaps the title screen again.

use crate::adventure::{self, Adventure};
use crate::config::Config;
use crate::export;
use crate::game::{Game, Out, score_line, who};
use crate::llm::Llm;
use crate::pictures::Painter;
use crate::scene;
use crate::setup::{About, Setup};
use crate::store::{SaveInfo, Store};
use crate::ui::*;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

const HELP: &str = "\
Type what you want to do, in plain English: OPEN THE CHEST, ASK THE MILLER ABOUT THE BELL.
To move, type a direction (N, SOUTHEAST, UP, IN) or say where you want to go.
L looks around, I shows what you carry, X THING examines, Z waits, G does the last thing again.
The usual SAVE, RESTORE, SCORE, UNDO and QUIT work with or without the slash.

/inventory  /stats    /spells     what you have, are, and can cast
/look       /exits    /who        where you are, and who you have met
/map                              the places you have seen, and how they join
/journal    /hint     /score      what you know; a nudge; how you are doing
/undo       /restart              take back a turn; begin again
/save NAME  /restore NAME         mark this moment; go back to one
/replay     /export               watch the story again; save it as a web page
/sequel                           once you have won: begin the next book
/sequel WHAT IT IS ABOUT          ...about something in particular
/sequel ADVENTURE                 ...shaped by one of the adventures or your own file
/rolls      /verbose  /brief      show or hide dice; long or short room texts
/illustrate                       draw the story as it stands at this moment
/illustrate again                 show the last picture once more
/images auto|ask|off              draw each new place; only when asked; never
/theme color                      a colour for each kind of text
/theme white|green|amber|blue     one colour, like an old screen
/config                           on the title screen: change the AI, pictures or network
/config text|pictures|network     ...just one of them
/menu       /quit                 other adventures; leave (the game is always saved)";

/// Everything `command` knows, so that anything else can be taken as ordinary words.
const COMMANDS: [&str; 32] = [
    "inventory",
    "inv",
    "i",
    "stats",
    "sheet",
    "spells",
    "magic",
    "look",
    "l",
    "exits",
    "map",
    "who",
    "journal",
    "score",
    "hint",
    "wait",
    "z",
    "rolls",
    "verbose",
    "brief",
    "undo",
    "save",
    "restore",
    "restart",
    "replay",
    "sequel",
    "export",
    "illustrate",
    "images",
    "menu",
    "config",
    "help",
];

enum Mode {
    Menu,
    Setup(Setup),
    Naming(Box<Adventure>),
    Playing(Box<Game>),
    /// Showing old turns one by one. The number is the next to show.
    Replay(Box<Game>, usize),
}

struct Session {
    cfg: Config,
    out: Out,
    llm: Arc<Llm>,
    painter: Arc<Painter>,
    mode: Mode,
    adventures: Vec<Adventure>,
    saves: Vec<SaveInfo>,
    viewers: usize,
    /// List every saved game the next time the title screen is shown, not only the latest.
    all_saves: bool,
}
/// How many saved games the title screen lists.
const LISTED: usize = 9;

pub fn spawn(cfg: Config) -> SessionHandle {
    let llm = Llm::new(&cfg);
    let (tx, rx) = mpsc::channel(64);
    let (out, ui) = mpsc::channel(4096);
    match llm {
        Ok(llm) => {
            tokio::spawn(run(cfg, llm, rx, out));
        }
        Err(e) => {
            let _ = out.try_send(UiEvent::Block { style: Style::Notice, text: format!("{e:#}") });
        }
    }
    SessionHandle { tx, rx: ui }
}
/// The same with a given model, for tests.
pub fn spawn_with(cfg: Config, llm: Llm) -> SessionHandle {
    let (tx, rx) = mpsc::channel(64);
    let (out, ui) = mpsc::channel(4096);
    tokio::spawn(run(cfg, llm, rx, out));
    SessionHandle { tx, rx: ui }
}

async fn run(cfg: Config, llm: Llm, mut cmds: mpsc::Receiver<Cmd>, out: mpsc::Sender<UiEvent>) {
    let painter = Arc::new(Painter::start(&cfg));
    let mut s = Session {
        cfg,
        out: Out(out),
        llm: Arc::new(llm),
        painter,
        mode: Mode::Menu,
        adventures: vec![],
        saves: vec![],
        viewers: 0,
        all_saves: false,
    };
    let theme = std::fs::read_to_string(s.theme_file()).unwrap_or_else(|_| s.cfg.play.theme.clone());
    s.out.send(UiEvent::Theme { name: theme.trim().into() }).await;
    s.menu().await;
    if s.no_text_ai() {
        s.setup(&[About::Text, About::Pictures]).await;
    } else if let Ok(id) = std::fs::read_to_string(s.resume_file()) {
        let _ = std::fs::remove_file(s.resume_file());
        s.open(id.trim()).await;
    } else if !s.cfg.pictures.chosen && !s.llm.is_scripted() {
        s.setup(&[About::Pictures]).await;
    }
    loop {
        // Background results are taken only between commands, so a turn never sees the world shift.
        let c = if let Mode::Playing(g) = &mut s.mode {
            tokio::select! {
                biased;
                c = cmds.recv() => c,
                Some(b) = g.inbox.recv() => {
                    g.receive(b).await;
                    continue;
                }
            }
        } else {
            cmds.recv().await
        };
        match c {
            None | Some(Cmd::Shutdown) => break,
            Some(Cmd::Reboot) => {
                if let Mode::Playing(g) | Mode::Replay(g, _) = &s.mode {
                    let _ = std::fs::write(s.resume_file(), g.store.id());
                }
                break;
            }
            Some(Cmd::PictureViewers(n)) => {
                s.viewers = n;
                if let Mode::Playing(g) = &mut s.mode {
                    g.viewers = n;
                    g.paint().await;
                }
            }
            Some(Cmd::Line(l)) => {
                s.line(l.trim()).await;
                s.out.send(UiEvent::Ready).await;
            }
        }
    }
}

pub(crate) fn dirs(cfg: &Config) -> Vec<PathBuf> {
    let mut v = vec![cfg.data_dir.join("adventures")];
    v.extend(cfg.adventure_dirs.clone());
    v
}

impl Session {
    fn no_text_ai(&self) -> bool {
        !self.llm.is_scripted() && self.cfg.text_missing()
    }
    async fn setup(&mut self, topics: &[About]) {
        self.mode = Mode::Setup(Setup::start(&self.out, &self.cfg, topics).await);
    }
    async fn config(&mut self, topic: &str) {
        match topic.to_lowercase().as_str() {
            "text" => self.setup(&[About::Text]).await,
            "pictures" | "images" => self.setup(&[About::Pictures]).await,
            "network" | "web" => self.setup(&[About::Network]).await,
            _ => self.setup(&[About::Text, About::Pictures, About::Network]).await,
        }
    }
    fn theme_file(&self) -> PathBuf {
        self.cfg.data_dir.join("theme")
    }
    fn resume_file(&self) -> PathBuf {
        self.cfg.data_dir.join("resume")
    }
    /// Settles whatever the adventure leaves to chance, remembering it so that the next game differs.
    fn settle(&self, a: Adventure) -> Adventure {
        let file = self.cfg.data_dir.join("chance").join(format!("{}.txt", a.slug));
        let mut recent: Vec<String> =
            std::fs::read_to_string(&file).unwrap_or_default().lines().map(String::from).collect();
        let seed = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos() as u64).unwrap_or(1);
        let settled = a.settled(seed, &mut recent);
        if !recent.is_empty() {
            let _ = std::fs::create_dir_all(self.cfg.data_dir.join("chance"));
            let _ = std::fs::write(&file, recent.join("\n"));
        }
        settled
    }
    async fn open(&mut self, id: &str) {
        match Game::load(self.cfg.clone(), self.llm.clone(), self.out.clone(), self.painter.clone(), id) {
            Ok(mut g) => {
                g.viewers = self.viewers;
                g.redraw(4).await;
                self.mode = Mode::Playing(Box::new(g));
            }
            Err(e) => self.out.notice(format!("[{e:#}]")).await,
        }
    }
    async fn menu(&mut self) {
        Setup::leave(&self.out).await;
        self.mode = Mode::Menu;
        self.painter.want(vec![]);
        self.adventures = adventure::all(&dirs(&self.cfg));
        self.saves = Store::list(&self.cfg.saves_dir());
        let more = self.saves.len().saturating_sub(LISTED);
        if !std::mem::take(&mut self.all_saves) {
            self.saves.truncate(LISTED);
        }
        self.out.send(UiEvent::Clear).await;
        self.out.send(UiEvent::Picture { path: None, caption: String::new(), asked: false }).await;
        self.out.send(UiEvent::Status { left: "Zinfinite".into(), right: String::new() }).await;
        self.out.send(UiEvent::Map { json: None }).await;
        self.out.block(Style::Title, "ZINFINITE").await;
        self.out.block(Style::Text, "Interactive fiction without a last page.").await;
        let mut t = String::from("NEW ADVENTURES\n");
        for (i, a) in self.adventures.iter().enumerate() {
            t += &format!("{:>3}. {}\n", i + 1, a.title());
            if !a.get("TAGLINE").is_empty() {
                let mut width = 80;
                for word in a.get("TAGLINE").split_whitespace() {
                    if width + word.chars().count() + 1 > 72 {
                        t += if width == 80 { "    " } else { "\n    " };
                        width = 4;
                    }
                    t += &format!(" {word}");
                    width += word.chars().count() + 1;
                }
                t.push('\n');
            }
        }
        if !self.saves.is_empty() {
            t += "\nCARRY ON\n";
            for (i, s) in self.saves.iter().enumerate() {
                t += &format!("{:>3}. {}: {}, turn {}\n", self.adventures.len() + i + 1, s.title, s.room, s.turns);
            }
        }
        if more > 0 && self.saves.len() == LISTED {
            t += &format!("     MORE lists {more} older game{}\n", if more == 1 { "" } else { "s" });
        }
        self.out.block(Style::Sheet, t.trim_end()).await;
        self.out
            .block(
                Style::Text,
                "Type a number to begin. /help explains how to play; /config changes the AI; /quit leaves.",
            )
            .await;
        if self.no_text_ai() {
            self.out.notice("There is no text AI yet, so nothing new can begin. /config sets one up.").await;
        }
    }

    async fn line(&mut self, l: &str) {
        // "theme color" typed into a story ended up being said to a clerk.
        let bare = l.to_lowercase();
        let theme = bare.strip_prefix("theme ").map(str::trim);
        let slashed = theme
            .filter(|t| ["color", "colour", "white", "green", "amber", "blue"].contains(t))
            .map(|_| format!("/{bare}"));
        // An old hand types SAVE and SCORE without a slash.
        const BARE: [&str; 17] = [
            "help", "stats", "score", "save", "restore", "restart", "undo", "hint", "map", "exits", "journal", "who",
            "spells", "verbose", "brief", "quit", "q",
        ];
        let playing = matches!(self.mode, Mode::Playing(_));
        let slashed = slashed.or_else(|| (playing && BARE.contains(&bare.as_str())).then(|| format!("/{bare}")));
        // And G for the last thing once more.
        let before = match &self.mode {
            Mode::Playing(g) if ["g", "again"].contains(&bare.as_str()) => g.line.last().map(|t| t.input.clone()),
            _ => None,
        };
        let slashed = slashed.or(before.filter(|b| !b.is_empty()));
        if matches!(self.mode, Mode::Menu) && bare == "more" {
            self.all_saves = true;
            return self.menu().await;
        }
        let l = slashed.as_deref().unwrap_or(l);
        let slash = l.strip_prefix('/').map(|c| {
            let (a, b) = c.split_once(' ').unwrap_or((c, ""));
            (a.to_lowercase(), b.trim().to_string())
        });
        if let Mode::Setup(setup) = &mut self.mode
            && slash.is_none()
        {
            let done = setup.answer(&self.out, &mut self.cfg, l).await;
            if std::mem::take(&mut setup.changed) {
                match Llm::new(&self.cfg) {
                    Ok(llm) => self.llm = Arc::new(llm),
                    Err(e) => self.out.notice(format!("[{e:#}]")).await,
                }
                self.painter = Arc::new(Painter::start(&self.cfg));
            }
            if done {
                let last_word = std::mem::take(&mut setup.last_word);
                self.menu().await;
                if !last_word.is_empty() {
                    self.out.notice(last_word).await;
                }
            }
            return;
        }
        // Commands that work anywhere.
        if slash.as_ref().is_some_and(|s| ["help", "h", "?", "theme"].contains(&s.0.as_str())) {
            self.out.block(Style::Echo, l).await;
        }
        match slash.as_ref().map(|s| (s.0.as_str(), s.1.as_str())) {
            Some(("quit" | "q" | "exit", _)) => return self.out.send(UiEvent::Quit).await,
            Some(("help" | "h" | "?", _)) => return self.out.block(Style::Sheet, HELP).await,
            Some(("menu", _)) => return self.menu().await,
            Some(("theme", name)) => {
                let name = if name.eq_ignore_ascii_case("colour") { "color" } else { name };
                if ["color", "white", "green", "amber", "blue"].contains(&name) {
                    let _ = std::fs::create_dir_all(&self.cfg.data_dir);
                    let _ = std::fs::write(self.theme_file(), name);
                    self.out.send(UiEvent::Theme { name: name.into() }).await;
                } else {
                    self.out.notice("Themes: color, white, green, amber, blue.").await;
                }
                return;
            }
            _ => {}
        }
        match std::mem::replace(&mut self.mode, Mode::Menu) {
            Mode::Setup(setup) => {
                self.mode = Mode::Setup(setup);
                if let Some((_, topic)) = slash.filter(|s| s.0 == "config") {
                    return self.config(&topic).await;
                }
                self.out.notice("Finish here first, or type /menu to leave things as they are.").await;
            }
            Mode::Menu if slash.as_ref().is_some_and(|s| s.0 == "config") => {
                self.config(&slash.unwrap_or_default().1).await
            }
            Mode::Menu => {
                self.out.block(Style::Echo, l).await;
                self.choose(l).await;
            }
            Mode::Naming(a) => {
                if slash.is_some() {
                    self.mode = Mode::Naming(a);
                    return self.out.notice("Say who you are, or press Enter to leave it to the story.").await;
                }
                self.out.block(Style::Echo, l).await;
                self.begin(*a, l).await;
            }
            Mode::Replay(g, at) => {
                if l.eq_ignore_ascii_case("q") || slash.is_some() {
                    self.resume(g).await;
                } else {
                    self.replay(g, at).await;
                }
            }
            Mode::Playing(mut g) => {
                if l.is_empty() {
                    self.out.block(Style::Text, "I beg your pardon?").await;
                } else if let Some((c, arg)) = slash {
                    if let Some(next) = self.command(&mut g, &c, &arg).await {
                        self.mode = Mode::Playing(g);
                        match next {
                            Next::Replay => {
                                if let Mode::Playing(g) = std::mem::replace(&mut self.mode, Mode::Menu) {
                                    self.out.send(UiEvent::Clear).await;
                                    self.replay(g, 0).await;
                                }
                            }
                            Next::Say(s) => Box::pin(self.line(&s)).await,
                        }
                        return;
                    }
                } else if let Err(e) = g.play(l).await {
                    self.out.busy(None).await;
                    self.out.notice(format!("[{e:#}. Nothing has happened; try again.]")).await;
                    self.out.send(UiEvent::Refill { text: l.into() }).await;
                }
                self.mode = Mode::Playing(g);
            }
        }
    }

    async fn choose(&mut self, l: &str) {
        let n: usize = l.trim_end_matches('.').parse().unwrap_or(0);
        if n == 0 || n > self.adventures.len() + self.saves.len() {
            return self.out.notice("Type one of the numbers above.").await;
        }
        if n > self.adventures.len() {
            let id = self.saves[n - 1 - self.adventures.len()].id.clone();
            return self.open(&id).await;
        }
        let a = self.adventures[n - 1].clone();
        // One that was written in advance can be played without a storyteller.
        if self.no_text_ai() && a.setting("world").is_none() {
            return self.setup(&[About::Text, About::Pictures]).await;
        }
        if a.asks_name() {
            self.out.send(UiEvent::Clear).await;
            self.out.block(Style::Title, a.title().to_uppercase()).await;
            self.out
                .block(
                    Style::Text,
                    "Who are you? Give a name, and anything else that matters to you: gender, species, trade, \
                     what you are good and bad at. Or press Enter and the story will decide.",
                )
                .await;
            self.mode = Mode::Naming(Box::new(a));
        } else {
            self.begin(a, "").await;
        }
    }
    async fn begin(&mut self, a: Adventure, wish: &str) {
        let a = self.settle(a);
        let r = Game::begin(self.cfg.clone(), self.llm.clone(), self.out.clone(), self.painter.clone(), a, wish).await;
        self.out.busy(None).await;
        match r {
            Ok(mut g) => {
                g.viewers = self.viewers;
                g.status().await;
                g.between_turns().await;
                self.mode = Mode::Playing(Box::new(g));
            }
            Err(e) => {
                self.out.notice(format!("[{e:#}. Type the number again to have another go.]")).await;
                self.mode = Mode::Menu;
            }
        }
    }
    async fn resume(&mut self, mut g: Box<Game>) {
        g.redraw(4).await;
        self.mode = Mode::Playing(g);
    }
    async fn replay(&mut self, g: Box<Game>, at: usize) {
        let Some(t) = g.line.get(at) else {
            return self.resume(g).await;
        };
        if at == 0 {
            self.out.notice("[Replaying. Enter shows the next turn; Q goes back to the game.]").await;
        }
        for s in &t.shown {
            self.out.block(s.style, s.text.clone()).await;
        }
        if !t.picture.is_empty() {
            let path = Some(g.store.images().join(&t.picture));
            self.out.send(UiEvent::Picture { path, caption: t.caption.clone(), asked: false }).await;
        }
        if at + 1 == g.line.len() {
            self.out.notice("[That is all so far. Enter goes back to the game.]").await;
        }
        self.mode = Mode::Replay(g, at + 1);
    }

    async fn command(&mut self, g: &mut Game, c: &str, arg: &str) -> Option<Next> {
        let sheet = |s: String| (Style::Sheet, s);
        let note = |s: String| (Style::Notice, s);
        let fail = |e: anyhow::Error| (Style::Notice, format!("[{e:#}]"));
        let words = ["read", "enter", "leave", "sleep", "listen", "jump", "sing"].contains(&c);
        if COMMANDS.contains(&c) || (arg.is_empty() && !words) {
            self.out.block(Style::Echo, format!("/{c} {arg}").trim()).await;
        }
        let (style, text) = match c {
            "inventory" | "inv" | "i" => sheet(scene::inventory(&g.w)),
            "stats" | "sheet" => sheet(scene::sheet(&g.w)),
            "spells" | "magic" => sheet(scene::spells(&g.w)),
            "look" | "l" => {
                for s in scene::room_text(&g.w, true) {
                    self.out.block(s.style, s.text).await;
                }
                return None;
            }
            "exits" => sheet(scene::exits(&g.w)),
            "map" => sheet(zi_core::map::draw(&zi_core::map::survey(&g.w))),
            "who" => sheet(who(&g.w)),
            "journal" => {
                let (_, time) = g.w.day_and_time();
                let j = g.w.journal.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n");
                (Style::Text, format!("Day {}, {time}.\n{j}", g.w.day_and_time().0))
            }
            "score" => note(score_line(&g.w)),
            "hint" => match g.hint() {
                Ok(h) => note(h),
                Err(e) => fail(e),
            },
            "wait" | "z" => return Some(Next::Say("wait".into())),
            "rolls" => {
                g.show_rolls = !g.show_rolls;
                note(format!("Dice are now {}.", if g.show_rolls { "shown" } else { "hidden" }))
            }
            "verbose" => {
                g.verbose = true;
                note("Rooms will be described in full every time.".into())
            }
            "brief" => {
                g.verbose = false;
                note("Rooms you know will be named without describing them.".into())
            }
            "undo" => match g.undo() {
                Ok(true) => {
                    g.redraw(3).await;
                    note("[Taken back.]".into())
                }
                Ok(false) => note("There is nothing to take back.".into()),
                Err(e) => fail(e),
            },
            "save" => {
                let name = if arg.is_empty() { format!("turn {}", g.w.turn) } else { arg.chars().take(40).collect() };
                match g.store.bookmark(&name) {
                    Ok(()) => note(format!("Saved as \"{name}\". (Every turn is kept anyway; this marks the place.)")),
                    Err(e) => fail(e),
                }
            }
            "restore" => {
                let marks = g.store.bookmarks().unwrap_or_default();
                match marks.iter().find(|m| m.0.eq_ignore_ascii_case(arg)) {
                    Some(m) => match g.go_to(m.1) {
                        Ok(()) => {
                            g.redraw(3).await;
                            note(format!("[Back at \"{}\".]", m.0))
                        }
                        Err(e) => fail(e),
                    },
                    None if marks.is_empty() => {
                        note("Nothing has been saved here yet. /save NAME marks a place.".into())
                    }
                    None => {
                        let v: Vec<String> = marks.iter().map(|m| format!("  {} (turn {})", m.0, m.2)).collect();
                        sheet(format!("/restore one of these:\n{}", v.join("\n")))
                    }
                }
            }
            "restart" => {
                let _ = g.store.bookmark("before restarting");
                let first = g.line.first().map(|t| t.id).unwrap_or(0);
                match g.go_to(first) {
                    Ok(()) => {
                        g.redraw(1).await;
                        note("[From the beginning. /restore before restarting goes back.]".into())
                    }
                    Err(e) => fail(e),
                }
            }
            "sequel" => {
                let want = arg.trim_end_matches(".txt").to_lowercase();
                let file = adventure::all(&dirs(&self.cfg))
                    .into_iter()
                    .find(|a| !want.is_empty() && (a.slug.to_lowercase() == want || a.title().to_lowercase() == want));
                let wish = if file.is_some() { "" } else { arg };
                let r = g.sequel(file.map(|f| self.settle(f)), wish).await;
                self.out.busy(None).await;
                match r {
                    Ok(()) => return None,
                    Err(e) => fail(e),
                }
            }
            "replay" => return Some(Next::Replay),
            "config" => note("/config works on the title screen. /menu goes there; this game is saved.".into()),
            "export" => match export::html(&g.store) {
                Ok(f) => note(format!("The story so far is in {}", f.display())),
                Err(e) => fail(e),
            },
            "illustrate" => {
                if arg == "again" {
                    if g.picture_again().await {
                        return None;
                    }
                    note("There has been no picture yet. /illustrate draws one.".into())
                } else if g.cfg.pictures.mode == "off" {
                    note("Pictures are off. /images ask or /images auto turns them on.".into())
                } else {
                    note(g.illustrate().await.into())
                }
            }
            "images" => {
                if ["auto", "ask", "off"].contains(&arg) {
                    g.cfg.pictures.mode = arg.into();
                    self.cfg.pictures.mode = arg.into();
                    if arg == "auto" {
                        g.retry_pictures();
                        g.paint().await;
                    } else {
                        self.painter.want(vec![]);
                    }
                }
                let paid = if g.cfg.pictures.paid() && g.cfg.pictures.mode == "auto" {
                    " The online service costs money, so it still draws only on /illustrate."
                } else if g.cfg.pictures.by_codex() {
                    " /illustrate draws on your ChatGPT plan."
                } else {
                    ""
                };
                note(format!("Pictures: {}. (/images auto, ask or off){paid}", g.cfg.pictures.mode))
            }
            // "/take lamp" from somebody used to slashes is still something to do.
            _ if !arg.is_empty() || words => {
                return Some(Next::Say(format!("{c} {arg}").trim().into()));
            }
            _ => note(format!("There is no command /{c}. /help lists them.")),
        };
        self.out.block(style, text).await;
        None
    }
}
enum Next {
    Replay,
    Say(String),
}
