//! The worlds written in advance, played from beginning to end by their own rules alone. No model is asked anything.
//!
//! In a walkthrough, `# ...` is a note, `! ...` must be in what the last command printed, and
//! `repeat COMMAND | COMMAND until TEXT` types the commands in turn until the text appears.
//! `wander PLACE = COMMAND | PLACE = COMMAND until TEXT` types whatever goes with the place the status line names.
//! `solve the puzzle` pushes the walls of the Royal Puzzle about until the way out by the ladder is clear.
//! ZINFINITE_TRANSCRIPT=1 prints the whole game.

use std::time::Duration;
use zi_engine::config::Config;
use zi_engine::llm::{Call, Llm};
use zi_engine::session::{spawn, spawn_with};
use zi_engine::ui::*;

struct Play {
    h: SessionHandle,
    status: String,
    show: bool,
}
impl Play {
    fn new(dir: &std::path::Path, seed: u64) -> Play {
        let mut cfg =
            Config { data_dir: dir.into(), config_file: dir.join("c.toml"), seed: Some(seed), ..Config::default() };
        // A service with no key: there is nobody to ask, whatever this computer has set up.
        cfg.text.base_url = "https://api.openai.com/v1".into();
        assert!(cfg.text_missing());
        let show = std::env::var_os("ZINFINITE_TRANSCRIPT").is_some();
        Play { h: spawn(cfg), status: String::new(), show }
    }
    /// With somebody to ask, who gives one verdict for everything.
    fn with(dir: &std::path::Path, verdict: &'static str) -> Play {
        let cfg = Config { data_dir: dir.into(), config_file: dir.join("c.toml"), seed: Some(1), ..Config::default() };
        let llm =
            Llm::scripted(move |c: &Call| Ok(if c.role == "referee" { verdict.into() } else { "It is told.".into() }));
        Play { h: spawn_with(cfg, llm), status: String::new(), show: false }
    }
    async fn line(&mut self, l: &str) -> String {
        let mut s = String::new();
        self.h.tx.send(Cmd::Line(l.into())).await.unwrap();
        loop {
            let e = tokio::time::timeout(Duration::from_secs(20), self.h.rx.recv()).await.expect("no answer").unwrap();
            match e {
                UiEvent::Block { style: Style::Echo, .. } => {}
                UiEvent::Block { text, .. } => s += &format!("{text}\n"),
                UiEvent::Status { left, right } => self.status = format!("{left} | {right}"),
                UiEvent::Ready => break,
                _ => {}
            }
        }
        if self.show {
            println!("\n> {l}\n{s}   ({})", self.status);
        }
        s
    }
    async fn begin(&mut self, title: &str) -> String {
        let menu = self.line("/menu").await;
        let at = menu.lines().find(|l| l.contains(title)).unwrap_or_else(|| panic!("{title} is not on\n{menu}"));
        let n: String = at.trim().chars().take_while(char::is_ascii_digit).collect();
        self.line(&n).await;
        self.line("Pat").await
    }
    async fn walk(&mut self, script: &str) -> String {
        let mut last = String::new();
        for (n, l) in script.lines().enumerate().map(|(n, l)| (n + 1, l.trim())) {
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if let Some(want) = l.strip_prefix("! ") {
                assert!(last.contains(want), "line {n}: no {want:?} in\n{last}\n{}", self.status);
                continue;
            }
            if let Some((all, until)) = l.strip_prefix("repeat ").and_then(|l| l.split_once(" until ")) {
                let all: Vec<&str> = all.split(" | ").collect();
                let mut found = false;
                for i in 0..160 {
                    last = self.line(all[i % all.len()]).await;
                    if last.contains("**** ") {
                        self.line("/undo").await;
                        continue;
                    }
                    if last.contains(until) {
                        found = true;
                        break;
                    }
                }
                assert!(found, "line {n}: never saw {until:?}; at last\n{last}\n{}", self.status);
                continue;
            }
            if let Some((all, until)) = l.strip_prefix("wander ").and_then(|l| l.split_once(" until ")) {
                let all: Vec<(&str, &str)> = all.split(" | ").filter_map(|x| x.split_once(" = ")).collect();
                for _ in 0..200 {
                    if self.status.contains(until) {
                        break;
                    }
                    let at = all.iter().find(|(place, _)| self.status.contains(place));
                    last = self.line(at.map_or("wait", |x| x.1)).await;
                }
                assert!(
                    self.status.contains(until),
                    "line {n}: never got to {until:?}; at last\n{last}\n{}",
                    self.status
                );
                continue;
            }
            if l == "solve the puzzle" {
                for m in zi_core::puzzle::solve(false).unwrap() {
                    last = self.line(&m).await;
                    if last.contains(" book") {
                        self.line("take book").await;
                    }
                }
                continue;
            }
            last = self.line(l).await;
            let bad = [
                "beyond the old parser",
                "You have died",
                "You can't go that way",
                "Which do you mean",
                "carrying too much",
                "aren't carrying",
            ];
            for b in bad.iter().filter(|b| !script.contains(&format!("! {b}"))) {
                assert!(!last.contains(b), "line {n}: {l}\n{last}\n{}", self.status);
            }
        }
        last
    }
}

#[tokio::test]
async fn zork_one_can_be_won() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Play::new(dir.path(), 1);
    let t = p.begin("ZORK I:").await;
    assert!(t.contains("west of a white house") && t.contains("mailbox"), "{t}");
    let t = p.walk(include_str!("walkthroughs/zork1.txt")).await;
    assert!(t.contains("You have won") && p.status.contains("Score 350"), "{t}\n{}", p.status);
    let t = p.line("/sequel").await;
    assert!(t.contains("Inside the Barrow"), "{t}");
}

#[tokio::test]
async fn zork_two_can_be_won() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Play::new(dir.path(), 1);
    let t = p.begin("ZORK II:").await;
    assert!(t.contains("Inside the Barrow"), "{t}");
    let t = p.walk(include_str!("walkthroughs/zork2.txt")).await;
    assert!(t.contains("conquered the Wizard") && p.status.contains("Score 400"), "{t}\n{}", p.status);
    let t = p.line("/sequel").await;
    assert!(t.contains("Endless Stair"), "{t}");
}

#[tokio::test]
async fn zork_three_can_be_won() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Play::new(dir.path(), 1);
    let t = p.begin("ZORK III:").await;
    assert!(t.contains("Endless Stair"), "{t}");
    let t = p.walk(include_str!("walkthroughs/zork3.txt")).await;
    assert!(t.contains("completed your quest") && p.status.contains("Score 7"), "{t}\n{}", p.status);
}

#[tokio::test]
async fn a_leaf_can_be_picked_in_any_forest() {
    let dir = tempfile::tempdir().unwrap();
    // It tries to make a lamp of it as well, and to bring in the sword from the house.
    let mut p = Play::with(
        dir.path(),
        r#"{"reading":"picks a leaf","possible":true,"outcomes":{"always":{"tell":"You pick one.","ops":[
        {"op":"create_item","to":"pc","item":{"name":"oak leaf","aliases":["leaf"],"desc":"Lobed and green.","light":true,"damage":9}},
        {"op":"create_item","to":"pc","item":{"name":"elvish sword","desc":"Sharp."}}]}},"minutes":1}"#,
    );
    p.begin("ZORK I:").await;
    p.line("n. n. e").await;
    let t = p.line("take leaf").await;
    assert!(!t.contains("can't see"), "{t}");
    let t = p.line("inventory").await;
    assert!(t.contains("oak leaf") && !t.contains("sword"), "{t}");
    assert!(p.line("examine leaf").await.contains("Lobed"));
    assert!(p.line("drop leaf").await.contains("Dropped"));
    assert!(p.line("look").await.contains("oak leaf"));
}

#[tokio::test]
async fn a_good_idea_gets_past_the_troll() {
    let to_the_troll = "n. e. open window. in. w. take lamp. move rug. open trap door. light lamp. d. n";
    let at = |verdict| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Play::with(dir.path(), verdict);
        p.begin("ZORK I:").await;
        p.line(to_the_troll).await;
        assert!(p.status.contains("Troll Room"), "{}", p.status);
        let t = p.line("toss the troll my lunch voucher and tiptoe round behind his back").await;
        (p, t, dir)
    };
    // Past him, this once: he is still there, and still on guard.
    let (mut p, t, _dir) =
        at(r#"{"reading":"sneaks by","possible":true,"outcomes":{"always":{"tell":"He is busy reading.","ops":[
        {"op":"slip_past","to":"east"}]}},"minutes":1}"#)
        .await;
    assert!(t.contains("East-West Passage"), "{t}");
    p.line("w").await;
    let t = p.line("e").await;
    assert!(t.contains("fends you off"), "{t}");
    // Out of the way for good.
    let (mut p, ..) =
        at(r#"{"reading":"lulls the troll","possible":true,"outcomes":{"always":{"tell":"He nods off.","ops":[
        {"op":"overcome","target":"troll"}]}},"minutes":1}"#)
        .await;
    p.line("e").await;
    assert!(p.status.contains("East-West Passage"), "{}", p.status);
    // There is no such way, and winning isn't a way either.
    let (p, ..) = at(r#"{"reading":"wishes","possible":true,"outcomes":{"always":{"tell":"Hm.","ops":[
        {"op":"slip_past","to":"up"},{"op":"bring_about","target":"won"}]}},"minutes":1}"#)
    .await;
    assert!(p.status.contains("Troll Room"), "{}", p.status);
}

#[tokio::test]
async fn an_empty_answer_is_asked_for_once_more() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config { data_dir: dir.path().into(), config_file: dir.path().join("c.toml"), ..Config::default() };
    let llm = Llm::scripted(|c: &Call| {
        let again = c.user.contains("asked this once already");
        Ok(if c.role == "referee" && again {
            r#"{"possible":true,"outcomes":{"always":{"tell":"The boards hold.","ops":[]}},"minutes":1}"#.into()
        } else if c.role == "referee" {
            r#"{"rule":"x9999","possible":true,"outcomes":{},"minutes":1}"#.into()
        } else {
            "The boards hold.".into()
        })
    });
    let mut p = Play { h: spawn_with(cfg, llm), status: String::new(), show: false };
    p.begin("ZORK I:").await;
    let t = p.line("lever the boards off with a mighty heave").await;
    // What is told comes as prose, which `line` leaves out; what matters is that the turn was taken.
    assert!(!t.contains("no answer") && p.status.contains("Moves 1"), "{t}{}", p.status);
}

#[tokio::test]
async fn what_goes_over_the_edge_is_at_the_bottom() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Play::with(
        dir.path(),
        r#"{"reading":"shoves it off","possible":true,"outcomes":{"always":{"tell":"Over it goes.","ops":[
        {"op":"put","target":"chest","to":"down"}]}},"minutes":1}"#,
    );
    p.begin("ZORK III:").await;
    p.line("take lamp. light lamp. s. w. w. climb down rope").await;
    assert!(p.status.contains("Cliff Ledge"), "{}", p.status);
    p.line("shove the chest over the edge with my foot").await;
    assert!(!p.line("look").await.contains("chest"));
    assert!(p.line("down").await.contains("chest"));
}
