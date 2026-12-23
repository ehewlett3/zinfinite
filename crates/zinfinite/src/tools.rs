//! Subcommands that need no screen: scripted play, checking adventures, costs, picture tests.

use anyhow::{Context, Result, bail};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Instant;
use zi_engine::adventure::Adventure;
use zi_engine::config::Config;
use zi_engine::pictures::{Artist, Job};
use zi_engine::realm;
use zi_engine::store::Store;
use zi_engine::ui::*;

/// Plays lines from standard input and prints everything, for scripts and bug reports.
pub async fn play(mut cfg: Config, pictures: bool) -> Result<()> {
    cfg.pictures.chosen = true; // a script has no answer to that question
    let mut s = zi_engine::session::spawn(cfg);
    if pictures {
        s.tx.send(Cmd::PictureViewers(1)).await?;
    }
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let t = Instant::now();
        s.tx.send(Cmd::Line(line)).await?;
        let mut first = None;
        while let Some(e) = s.rx.recv().await {
            match e {
                UiEvent::Block { style: Style::Echo, text } => println!("\n> {text}"),
                UiEvent::Block { style: Style::Room, text } => println!("\n## {text}"),
                UiEvent::Block { text, .. } => println!("{text}"),
                UiEvent::StreamDelta { text } => {
                    first.get_or_insert_with(|| t.elapsed());
                    print!("{text}");
                }
                UiEvent::StreamEnd => println!(),
                UiEvent::Status { left, right } => println!("  ~ {left} | {right}"),
                UiEvent::Picture { path: Some(p), caption, .. } => {
                    println!("  ~ picture of {caption}: {}", p.display())
                }
                UiEvent::Refill { text } => println!("  ~ put back: {text}"),
                UiEvent::Quit => return Ok(()),
                UiEvent::Ready => break,
                _ => {}
            }
            std::io::stdout().flush()?;
        }
        let first = first.map(|f| format!(", first words {:.1}s", f.as_secs_f32())).unwrap_or_default();
        println!("  ~ {:.1}s{first}", t.elapsed().as_secs_f32());
    }
    Ok(())
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Move {
    #[serde(rename = "type")]
    typed: String,
    trouble: String,
}

/// A model plays, seeing only what a player would, and says when something looks broken.
pub async fn playtest(cfg: Config, adventure: &str, turns: u32, carry_on: bool, player: &str) -> Result<()> {
    use zi_engine::llm::{Call, Llm};
    let all = zi_engine::adventure::all(&[cfg.data_dir.join("adventures")]);
    let n = all.iter().position(|a| a.slug == adventure).with_context(|| {
        let names: Vec<&str> = all.iter().map(|a| a.slug.as_str()).collect();
        format!("no adventure called {adventure}; there are {}", names.join(", "))
    })?;
    println!("Games are kept in {}\n", cfg.data_dir.display());
    let llm = Llm::new(&cfg)?;
    let mut s = zi_engine::session::spawn(cfg.clone());
    let system = format!(
        "You are testing a text adventure by playing it. You are {player}. You see only the screen. Type what such a \
         player would: short commands (n, take lamp, ask Bess about the boat, sign the paper), one at a time. If you are \
         stuck, look, try /exits or /hint. Answer with one JSON object: {{\"type\": \"the command\", \"trouble\": \"empty, \
         or one sentence if the last answer contradicted something, ignored you, repeated itself or left you with no way \
         forward\"}}"
    );
    let (mut screen, mut log, mut troubles) = (String::new(), vec![String::new()], vec![]);
    let mut lines = vec![(n + 1).to_string()];
    if carry_on {
        // The newest save comes first after the adventures.
        lines = vec![(all.len() + 1).to_string()];
    } else if all[n].asks_name() {
        lines.push(String::new());
    }
    let (mut changed, mut done) = (None, vec![]);
    let mut stopped = None;
    for i in 0..turns as usize + lines.len() {
        let line = match lines.get(i) {
            Some(l) => l.clone(),
            None => {
                let recent = log[log.len().saturating_sub(8)..].join("\n");
                let user = format!("THE SCREEN SO FAR\n{recent}\n\nWhat do you type? Answer in JSON.");
                let call = Call { role: "player", system: system.clone(), user, max_tokens: 300, temperature: 0.8 };
                let m: Move = match llm.json(call).await {
                    Ok(m) => m,
                    Err(e) => {
                        stopped = Some(format!("the player could not go on: {e:#}"));
                        break;
                    }
                };
                if !m.trouble.trim().is_empty() {
                    println!("  !! {}", m.trouble);
                    troubles.push(format!("before {:?}: {}", m.typed, m.trouble));
                }
                // These would leave the game being tested.
                let first = m.typed.trim_start().to_lowercase();
                let away = ["/menu", "/quit", "/q", "/exit", "/config", "/restart", "/restore", "/undo", "/replay"];
                if first.is_empty() || away.iter().any(|a| first.split_whitespace().next() == Some(a)) {
                    "look".into()
                } else {
                    m.typed
                }
            }
        };
        screen.clear();
        s.tx.send(Cmd::Line(line.clone())).await?;
        while let Some(e) = s.rx.recv().await {
            match e {
                UiEvent::Clear => screen.clear(),
                UiEvent::Block { style: Style::Echo, text } => screen += &format!("> {text}\n"),
                UiEvent::Block { style: Style::Room, text } => screen += &format!("## {text}\n"),
                UiEvent::Block { text, .. } => screen += &format!("{text}\n"),
                UiEvent::StreamDelta { text } => screen += &text,
                UiEvent::StreamEnd => screen.push('\n'),
                UiEvent::Ready => break,
                _ => {}
            }
        }
        println!("{screen}");
        std::io::stdout().flush()?;
        log.push(screen.clone());
        let Some(save) = Store::list(&cfg.saves_dir()).into_iter().next() else {
            if i + 1 >= lines.len() {
                bail!("the game did not begin");
            }
            continue;
        };
        let w = Store::open(&cfg.saves_dir(), &save.id)?.world()?;
        if w.pc().form.is_some() && changed.is_none() {
            changed = Some(w.turn);
        }
        for m in w.outline.milestones.iter().filter(|m| m.done) {
            if !done.iter().any(|(_, t)| *t == m.title) {
                done.push((w.turn, m.title.clone()));
            }
        }
        if w.ended.is_some() {
            stopped = Some("the story ended".into());
            break;
        }
    }
    let save = Store::list(&cfg.saves_dir()).into_iter().next().context("no game was saved")?;
    let store = Store::open(&cfg.saves_dir(), &save.id)?;
    let w = store.world()?;
    println!("\n================ REPORT: {} ================", save.id);
    println!("Turns: {}. Score: {}. Now at {}.", w.turn, w.score, w.here().map_or("", |r| &r.name));
    if let Some(why) = stopped {
        println!("Stopped early: {why}.");
    }
    if let Some(c) = &w.outline.change {
        match changed {
            Some(t) => println!("Change of body: turn {t}, into {} ({} at {}).", c.form.species, c.cause, c.place),
            None => println!("Change of body: NOT YET (due by turn {}).", c.by),
        }
    }
    for (t, m) in &done {
        println!("Milestone by turn {t}: {m}");
    }
    let left: Vec<&str> = w.unplaced().iter().map(|p| p.name.as_str()).collect();
    println!(
        "Rooms: {}, {} visited. Open roads: {}. Key places not built: {}.",
        w.rooms.len(),
        w.rooms.values().filter(|r| r.visited).count(),
        w.open_roads(),
        if left.is_empty() { "none".into() } else { left.join(", ") }
    );
    if !left.is_empty() && w.open_roads() == 0 {
        println!("PROBLEM: no way leads on to them.");
    }
    // A world written in advance has its reasons.
    for r in w.rooms.values().filter(|_| w.realm().is_none()) {
        for (i, x) in r.exits.iter().enumerate() {
            if let zi_core::ExitTo::Room { id } = &x.to
                && r.exits[..i].iter().any(|o| o.to == x.to)
            {
                println!("PROBLEM: {} has two ways to {}.", r.name, w.rooms.get(id).map_or("", |r| &r.name));
            }
        }
    }
    println!("\n{}", zi_core::map::draw(&zi_core::map::survey(&w)));
    if let Ok(l) = std::fs::read_to_string(cfg.data_dir.join("engine.log")) {
        println!("\nThe engine refused:\n{}", l.trim_end());
    }
    if !troubles.is_empty() {
        println!("\nThe player complained:");
        troubles.iter().for_each(|t| println!("- {t}"));
    }
    let (calls, out) = store.costs()?.iter().fold((0, 0), |a, c| (a.0 + c.1, a.1 + c.4));
    println!("\n{calls} calls to the game's AI, {out} tokens written, all by the stand-in. No API key was used.");
    Ok(())
}

pub fn check(files: &[PathBuf]) -> Result<()> {
    let mut bad = false;
    for f in files {
        match Adventure::load(f) {
            Ok(a) => {
                // The world it is set in, from beside it or from the program.
                let faults = match a.setting("world") {
                    Some(name) => {
                        let beside = f.parent().map(PathBuf::from).unwrap_or_default();
                        match realm::load(name, &[beside]) {
                            Ok(w) => realm::faults(&w, name),
                            Err(e) => vec![format!("{e:#}")],
                        }
                    }
                    None => vec![],
                };
                if faults.is_empty() {
                    println!("{}: {} is ready to play.", f.display(), a.title());
                } else {
                    bad = true;
                    println!("{}: {} has a world that needs mending.", f.display(), a.title());
                    faults.iter().for_each(|x| println!("  {x}"));
                }
                for w in a.warnings() {
                    println!("  note: {w}");
                }
            }
            Err(e) => {
                bad = true;
                println!("{}: {e:#}", f.display());
            }
        }
    }
    if bad {
        bail!("some adventures need mending")
    }
    Ok(())
}

/// The installers copy the program alone, so it carries the notices itself.
pub fn licences() -> Result<()> {
    println!("ZINFINITE\n\n{}", include_str!("../../../LICENSE"));
    println!(
        "ZORK I, II AND III, adapted from the original source. The licence covers the source and its text and grants no \
         rights to trademarks. These are unofficial adaptations.\n\n{}",
        include_str!("../../../adventures/worlds/LICENSE-ZORK.txt")
    );
    println!(
        "The archives on the releases page also hold THIRD-PARTY.txt, with the licences of everything else compiled in."
    );
    Ok(())
}

pub fn costs(cfg: &Config) -> Result<()> {
    let [input, cached, output] = cfg.text.price;
    let ours = zi_engine::setup::service(&cfg.text.base_url).is_some_and(|s| s.name == "DeepSeek");
    if cfg.text.base_url == zi_engine::codex::BASE {
        println!("Luna runs on your ChatGPT plan and is not charged by the word. These are DeepSeek's prices.\n");
    } else if !ours && cfg.text.price == Config::default().text.price {
        println!("In DeepSeek's prices, not {}'s: set price under [text] in the config.\n", cfg.text.base_url);
    }
    let saves = Store::list(&cfg.saves_dir());
    if saves.is_empty() {
        println!("No saved games.");
    }
    for info in saves {
        let s = Store::open(&cfg.saves_dir(), &info.id)?;
        println!("{} ({} turns)", info.title, info.turns);
        println!(
            "  {:<10}{:>6}{:>10}{:>10}{:>9}{:>8}{:>8}{:>9}",
            "", "calls", "in", "cached", "out", "secs", "first", "$"
        );
        let mut sum = 0.0;
        for (role, n, i, c, o, ms, first) in s.costs()? {
            let d = ((i - c) as f64 * input + c as f64 * cached + o as f64 * output) / 1e6;
            sum += d;
            println!("  {role:<10}{n:>6}{i:>10}{c:>10}{o:>9}{:>8.1}{:>8.1}{d:>9.4}", ms / 1000.0, first / 1000.0);
        }
        println!("  ${sum:.4} in all, ${:.4} a turn\n", sum / info.turns.max(1) as f64);
    }
    Ok(())
}

/// Draws one picture several times and says how long it took.
pub async fn images(cfg: Config, prompt: &str, count: u32) -> Result<()> {
    let dir = cfg.data_dir.join("picture-tests");
    std::fs::create_dir_all(&dir)?;
    let mut artist = Artist::new(&cfg);
    let (done, _keep) = tokio::sync::mpsc::unbounded_channel();
    for i in 0..count {
        let t = Instant::now();
        let file = dir.join(format!("{}x{}-{i}.jpg", cfg.pictures.width, cfg.pictures.height));
        let job = Job {
            key: String::new(),
            prompt: format!("{prompt}{}", " ".repeat(i as usize)),
            teller: None,
            file,
            asked: true,
            done: done.clone(),
        };
        artist.draw(&job).await.context("drawing")?;
        println!("{:.1}s  {}", t.elapsed().as_secs_f32(), job.file.display());
    }
    artist.rest().await;
    Ok(())
}
