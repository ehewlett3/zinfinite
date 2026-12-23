//! Whole games against a scripted model: no network, no cost, same result every time.

use std::sync::{Arc, Mutex};
use std::time::Duration;
use zi_engine::config::Config;
use zi_engine::llm::{Call, Llm};
use zi_engine::session::spawn_with;
use zi_engine::store::Store;
use zi_engine::ui::*;

const OUTLINE: &str = r#"{"premise":"A test.","goal":"Ring the bell.","first_aim":"Find the bell.","tone":"plain",
 "defeat":"You wake up elsewhere.","rules":["Magic is real."],"endings":["It rings."],"start_hour":9,
 "milestones":[
  {"title":"Find the bell","when":"the player has seen the bell","routes":[{"how":"look","needs":["Bell Tower"],"violent":false}],"hints":["Look up.","Climb."]},
  {"title":"Win","when":"the bell has rung","routes":[{"how":"ring it","needs":["Bell Tower"],"violent":false}],"hints":["Ring it."]}],
 "places":[{"name":"Square","desc":"a square"},{"name":"Bell Tower","desc":"a tower"},{"name":"Crypt","desc":"a crypt"}],
 "items":[{"name":"Rusty key","desc":"a key","place":"Square"},{"name":"Old letter","desc":"a letter","place":"player"}],
 "people":[{"name":"Marta","desc":"a baker","place":"Square"}],
 "change":{"place":"Bell Tower","cause":"","how":"Standing there.","form":{"species":"badger","can":["walk"]},"tell":"Fur runs up your arms."}}"#;
const HERO: &str = r#"{"name":"Ash","gender":"woman","pronouns":"she/her","class":"witch","desc":"tall",
 "body":{"species":"human","sex":"female","size":"medium","can":["grasp","speak","walk","climb","swim"]},
 "stats":{"strength":"10","iq":16,"vitality":12},
 "spells":[{"name":"Fox Shape","kind":"transform","cost":2,"helpful":true,"minutes":60,
   "form":{"species":"fox","size":"small","can":["walk","squeeze"],"stats":{"strength":3,"agility":17},"weapon":"teeth","weapon_die":4}}],
 "carries":[{"name":"letter","desc":"creased","weight":0},{"name":"long sword","size":"medium","weight":4,"damage":8}]}"#;

fn room(user: &str) -> String {
    let first = user.contains("HAS JUST READ THIS");
    if first {
        r#"{"name":"Wrong Name","desc":"A paved square with a fountain in the middle of it.","folk":"Porters pass.",
          "exits":[{"label":"north","hint":"a tower","place":"Bell Tower"},{"label":"e","hint":"an alley"}],
          "items":[{"name":"fountain","fixed":true,"scenery":true,"desc":"dry"}, "nonsense", {"name":"tin box","container":true}],
          "people":[{"name":"Marta","plot":"Marta","stance":"friendly","desc":"a baker"}]}"#
            .into()
    } else {
        r#"{"name":"Somewhere","desc":"A narrow place between high walls, going on.",
          "exits":[{"label":"north","hint":"on"},{"label":"west","hint":"on"}]}"#
            .into()
    }
}

struct Play {
    h: SessionHandle,
    text: String,
    refills: Vec<String>,
    status: String,
    pictures: Vec<std::path::PathBuf>,
}
impl Play {
    async fn line(&mut self, l: &str) -> String {
        self.text.clear();
        self.h.tx.send(Cmd::Line(l.into())).await.unwrap();
        loop {
            let e = tokio::time::timeout(Duration::from_secs(20), self.h.rx.recv()).await.expect("no answer").unwrap();
            match e {
                UiEvent::Block { style, text } => self.text += &format!("{style:?}: {text}\n"),
                UiEvent::StreamDelta { text } => self.text += &text,
                UiEvent::StreamEnd => self.text.push('\n'),
                UiEvent::Refill { text } => self.refills.push(text),
                UiEvent::Status { left, right } => self.status = format!("{left} | {right}"),
                UiEvent::Picture { path: Some(f), .. } => self.pictures.push(f),
                UiEvent::Ready => return self.text.clone(),
                _ => {}
            }
        }
    }
}

type Said = Arc<Mutex<Vec<(String, String)>>>;
/// `referee` gives the verdict for what the player typed.
fn start(
    dir: &std::path::Path,
    referee: impl Fn(&str) -> anyhow::Result<String> + Send + Sync + 'static,
) -> (Play, Config, Said) {
    start_on(dir, 1, referee)
}
/// `port` is where the picture server answers. Nothing listens on port 1.
fn start_on(
    dir: &std::path::Path,
    port: u16,
    referee: impl Fn(&str) -> anyhow::Result<String> + Send + Sync + 'static,
) -> (Play, Config, Said) {
    let mut cfg = Config { data_dir: dir.into(), config_file: dir.join("c.toml"), ..Config::default() };
    cfg.pictures.local_port = port;
    cfg.adventure_dirs = vec![dir.join("mine")];
    std::fs::create_dir_all(dir.join("mine")).unwrap();
    // Sorts first, so it is number 1 on the title screen.
    let adv = "== TITLE ==\nAAA Test\n== GUIDELINES ==\nTest.\n== OPENING ==\nYou stand in the square.\n";
    std::fs::write(dir.join("mine/aaa.txt"), adv).unwrap();
    let said: Said = Arc::default();
    let log = said.clone();
    let llm = Llm::scripted(move |c: &Call| {
        log.lock().unwrap().push((c.role.into(), c.user.clone()));
        Ok(match c.role {
            "outline" => OUTLINE.into(),
            "hero" => HERO.into(),
            "room" => room(&c.user),
            "narrator" => "It is told.".into(),
            // Leaves out the change, as a real one did; so the program must tell it.
            "changing" => "It is told.".into(),
            "sequel" => OUTLINE.replace("Square", "Harbour").replace("Bell Tower", "Lighthouse").replace(
                "\"premise\"",
                "\"title\":\"The Tide\",\"days_later\":40,\"opening\":\"A month has gone by.\",\"premise\"",
            ),
            "ending" => "The bell rings and rings.".into(),
            "defeat" => r#"{"tell":"robbed","ops":[{"op":"kill","target":"pc"}]}"#.into(),
            "judge" => r#"{"done":[]}"#.into(),
            "referee" => {
                let typed = c.user.split("THE PLAYER TYPES: ").nth(1).unwrap_or("").lines().next().unwrap_or("");
                return referee(typed);
            }
            _ => "{}".into(),
        })
    });
    (
        Play {
            h: spawn_with(cfg.clone(), llm),
            text: String::new(),
            refills: vec![],
            status: String::new(),
            pictures: vec![],
        },
        cfg,
        said,
    )
}
fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[tokio::test]
async fn a_game_from_title_to_ending() {
    let dir = tmp();
    let (mut p, cfg, said) = start(dir.path(), |t| {
        Ok(match t {
            "ring the bell" => {
                r#"{"reading":"ring it","possible":true,"outcomes":{"always":{"tell":"It rings.",
                "ops":[{"op":"milestone","target":"m1"},{"op":"milestone","target":"m2"}]}},"minutes":1}"#
            }
            "hail a porter" => {
                r#"{"reading":"hail","outcomes":{"always":{"tell":"One stops.","ops":[
                {"op":"create_person","person":{"name":"Dunstan","class":"porter","desc":"broad"}}]}},
                "people":[{"who":"Dunstan","does":"stops","says":"What?"}],"minutes":"2"}"#
            }
            "climb into the fountain" => {
                r#"{"reading":"in","outcomes":{"always":{"tell":"In.","ops":[
                {"op":"move","to":"fountain"},{"op":"create_person","person":{"name":"Nobody"}}]}}}"#
            }
            _ => r#"{"reading":"?","possible":false,"why_not":"No."}"#,
        }
        .into())
    });
    let t = p.line("1").await;
    assert!(t.contains("You stand in the square.") && t.contains("Room: Square"), "{t}");
    assert!(t.contains("Porters pass.") && t.contains("rusty key") && t.contains("Marta is here"), "{t}");
    let t = p.line("/inventory").await;
    assert!(t.matches("letter").count() == 1 && t.contains("long sword"), "{t}");

    // Somebody out of the crowd becomes somebody.
    let t = p.line("hail a porter").await;
    assert!(t.contains("It is told."), "{t}");
    assert!(p.line("/who").await.contains("Dunstan, porter"));
    let narrated = said.lock().unwrap().iter().rev().find(|s| s.0 == "narrator").unwrap().1.clone();
    assert!(narrated.contains("What?"), "{narrated}");

    assert!(p.line("/take rusty key").await.contains("Taken."));
    // Somewhere the text shows can be entered though nobody listed it as an exit.
    p.line("climb into the fountain").await;
    assert!(p.status.contains("Fountain"), "it goes by the name the player used: {}", p.status);
    assert!(!p.line("/who").await.contains("Nobody"));
    p.line("/undo").await;
    // The tower stands where the square's description says it does.
    let t = p.line("n").await;
    assert!(t.contains("Room: Bell Tower"), "{t}");
    assert!(p.line("s").await.contains("Room: Square"));
    p.line("n").await;
    p.line("n").await;
    assert!(p.line("go to the square").await.contains("Room: Square"), "a known place can be walked back to");
    assert!(p.line("/exits").await.contains("east: an alley"));
    p.line("n").await;
    let t = p.line("ring the bell").await;
    assert!(t.contains("The bell rings and rings.") && t.contains("**** You have won ****"), "{t}");
    assert!(t.contains("90 of a possible 100"), "{t}");

    // Playing on, taking back, marking and returning.
    assert!(p.line("s").await.contains("Square"));
    p.line("/save here").await;
    p.line("drop rusty key").await;
    assert!(!p.line("/inventory").await.contains("rusty key"));
    p.line("/undo").await;
    assert!(p.line("/inventory").await.contains("rusty key"));
    p.line("/restart").await;
    assert!(p.status.contains("Square") && p.status.contains("Moves 0"), "{}", p.status);
    p.line("/restore here").await;
    assert!(p.status.contains("Score 90"), "{}", p.status);
    let t = p.line("/replay").await;
    assert!(t.contains("You stand in the square."));
    assert!(p.line("").await.contains("hail a porter"));
    p.line("q").await;
    assert!(p.line("/export").await.contains("story.html"));

    // The next book: same hero, same belongings, new story; and undo goes back to the end of the first.
    let t = p.line("/sequel something about the sea").await;
    assert!(
        t.contains("BOOK TWO: THE TIDE") && t.contains("A month has gone by.") && t.contains("Room: Harbour"),
        "{t}"
    );
    assert!(p.status.contains("Score 0"), "{}", p.status);
    assert!(p.line("/inventory").await.contains("long sword"));
    assert!(p.line("/who").await.contains("Dunstan"));
    assert!(p.line("n").await.contains("Room: "));
    p.line("/undo").await;
    p.line("/undo").await;
    assert!(p.status.contains("Score 90"), "{}", p.status);
    let t = p.line("/replay").await;
    assert!(!t.is_empty());
    p.line("q").await;
    p.line("/export").await;

    // What was saved is what was played.
    let id = &Store::list(&cfg.saves_dir())[0].id;
    let html = std::fs::read_to_string(cfg.saves_dir().join(id).join("story.html")).unwrap();
    assert!(html.contains("You have won") && html.contains("hail a porter"));
    p.line("/menu").await;
    // After the adventures that come with the program and this test's own.
    let saved = zi_engine::adventure::all(&[]).len() + 2;
    let t = p.line(&saved.to_string()).await;
    assert!(t.contains("Square"), "{t}");
}

#[tokio::test]
async fn magic_changes_the_player_and_spells_do_not_land_twice() {
    let dir = tmp();
    let (mut p, _, said) = start(dir.path(), |t| {
        Ok(match t {
            // The model also tries to apply the spell itself.
            "become a fox" => r#"{"reading":"cast","cast":{"spell":"fox shape","target":"pc"},"outcomes":{"always":{"ops":[
                {"op":"change_form","target":"Marta","form":{"species":"goose"}}]}}}"#,
            _ => r#"{"reading":"undo","outcomes":{"always":{"tell":"back","ops":[{"op":"restore_form","target":"pc"}]}}}"#,
        }
        .into())
    });
    p.line("1").await;
    let mut fox = false;
    for _ in 0..4 {
        p.line("become a fox").await;
        fox = p.line("/stats").await.contains("fox -7");
        if fox {
            break;
        }
    }
    assert!(fox, "{}", p.text);
    assert!(p.text.contains("teeth (1-4)"), "{}", p.text);
    let t = p.line("look").await;
    assert!(t.contains("long sword here") && !t.contains("goose"), "{t}");
    let t = p.line("take long sword").await;
    assert!(t.contains("It is told.") && !p.line("inventory").await.contains("long sword"), "{t}");
    let told = said.lock().unwrap().iter().rev().find(|s| s.0 == "referee").unwrap().1.clone();
    assert!(told.contains("DIDN'T SIMPLY DO IT: Without hands"), "the storyteller is told why: {told}");
    p.line("change back").await;
    assert!(p.line("/stats").await.contains("Strength    10\n"), "{}", p.text);
}

#[tokio::test]
async fn a_failed_turn_changes_nothing_and_returns_what_was_typed() {
    let dir = tmp();
    let (mut p, _, _) = start(dir.path(), |t| match t {
        "sing" => anyhow::bail!("the text AI is asleep"),
        _ => Ok("this is not json".into()),
    });
    p.line("1").await;
    assert!(p.line("/sequel").await.contains("win it first"));
    let before = p.line("/stats").await;
    let t = p.line("sing").await;
    assert!(t.contains("asleep") && t.contains("Nothing has happened"), "{t}");
    p.line("dance").await;
    assert_eq!(p.refills, ["sing", "dance"]);
    assert_eq!(p.line("/stats").await, before);
}

#[tokio::test]
async fn losing_a_fight_is_not_the_end() {
    let dir = tmp();
    let (mut p, _, _) = start(dir.path(), |_| {
        Ok(r#"{"reading":"provoke","outcomes":{"always":{"tell":"He is angry.","ops":[
            {"op":"damage","target":"pc","n":50},{"op":"damage","target":"pc","n":50},{"op":"damage","target":"pc","n":50},
            {"op":"damage","target":"pc","n":50},{"op":"damage","target":"pc","n":50}]}}}"#
            .into())
    });
    p.line("1").await;
    let t = p.line("provoke the giant").await;
    assert!(!t.contains("You have died"), "{t}");
    assert!(!p.status.contains("HP 0/"), "{}", p.status);
    assert!(p.line("/stats").await.contains("battered"));
}

/// Answers every request with the same tiny "JPEG" and counts them.
async fn picture_server() -> (u16, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut got = vec![];
                let mut buf = [0u8; 4096];
                while let Ok(n) = c.read(&mut buf).await {
                    if n == 0 {
                        return;
                    }
                    got.extend_from_slice(&buf[..n]);
                    if got.ends_with(b"}") {
                        break;
                    }
                }
                log.lock().unwrap().push(String::from_utf8_lossy(&got).into());
                let body = r#"{"data":[{"b64_json":"/9j/4A=="}]}"#;
                let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close";
                let r = format!("{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len());
                let _ = c.write_all(r.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

#[tokio::test]
async fn pictures_are_drawn_ahead_reused_and_only_for_browsers() {
    let dir = tmp();
    let (port, seen) = picture_server().await;
    let (mut p, _, _) =
        start_on(dir.path(), port, |_| Ok(r#"{"reading":"?","possible":false,"why_not":"No."}"#.into()));
    let rest = || tokio::time::sleep(Duration::from_millis(500));
    p.line("1").await;
    rest().await;
    p.line("/look").await;
    assert_eq!(seen.lock().unwrap().len(), 0, "nobody is watching, so nothing is drawn");

    p.h.tx.send(Cmd::PictureViewers(1)).await.unwrap();
    rest().await;
    p.line("/look").await;
    assert_eq!(p.pictures.len(), 1, "this room is shown");
    let drawn = seen.lock().unwrap().len();
    assert!(drawn >= 2, "and the rooms next door are ready: {drawn}");

    // Staying put draws nothing more, whatever is said and done.
    p.line("sing a song").await;
    rest().await;
    p.line("/look").await;
    assert_eq!((p.pictures.len(), seen.lock().unwrap().len()), (1, drawn));

    // Walking next door shows a picture at once, not after a wait.
    p.line("n").await;
    assert_eq!(p.pictures.len(), 2);
    assert_ne!(p.pictures[0], p.pictures[1]);
    rest().await;
    p.line("s").await;
    rest().await;
    p.line("/look").await;
    let shown = p.pictures.len();
    let drawn = seen.lock().unwrap().len();

    // Asking draws this moment, and asking again draws it afresh.
    for n in 1..=2 {
        p.line("/illustrate").await;
        rest().await;
        p.line("/look").await;
        assert_eq!((p.pictures.len(), seen.lock().unwrap().len()), (shown + n, drawn + n));
        assert!(p.pictures.last().unwrap().to_string_lossy().contains("told"));
    }

    // A place that looks different is drawn again on coming back.
    p.line("n").await;
    rest().await;
    p.line("s").await;
    rest().await;
    assert!(p.line("take rusty key").await.contains("Taken."));
    rest().await;
    let drawn = seen.lock().unwrap().len();
    p.line("n").await;
    rest().await;
    p.line("s").await;
    rest().await;
    p.line("/look").await;
    assert_eq!(seen.lock().unwrap().len(), drawn + 1, "the key is no longer there to be seen");
}

#[tokio::test]
async fn a_paid_picture_service_draws_only_when_asked() {
    let dir = tmp();
    let (mut p, mut cfg, said) = start(dir.path(), |_| Ok(r#"{"possible":false,"why_not":"No."}"#.into()));
    p.line("q").await;
    // The same game, with an online provider and no key: any attempt to draw complains.
    cfg.pictures.provider = "gemini".into();
    drop(said);
    let llm = Llm::scripted(|c| {
        Ok(match c.role {
            "outline" => OUTLINE.into(),
            "hero" => HERO.into(),
            "room" => room(&c.user),
            _ => "{}".into(),
        })
    });
    p.h = spawn_with(cfg, llm);
    p.h.tx.send(Cmd::PictureViewers(1)).await.unwrap();
    for l in ["1", "n", "s", "n"] {
        let t = p.line(l).await;
        assert!(!t.contains("No pictures"), "{t}");
    }
    p.line("/illustrate").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = p.line("/look").await;
    assert!(t.contains("No pictures") && t.contains("gemini_key"), "{t}");
}

#[tokio::test]
async fn whoever_says_they_go_goes() {
    let dir = tmp();
    let (mut p, _, _) = start(dir.path(), |typed| {
        Ok(match typed {
            // The answer forgets the op, as real ones do.
            "tell Marta I am off north" => {
                r#"{"reading":"leave","goes":"north","outcomes":{"always":{"tell":"She waves.","ops":[]}}}"#
            }
            "tell Marta I may go north" => r#"{"reading":"talk","goes":"","outcomes":{"always":{"tell":"She nods."}}}"#,
            _ => r#"{"possible":false,"goes":"north","why_not":"No."}"#,
        }
        .into())
    });
    p.line("1").await;
    p.line("tell Marta I may go north").await;
    assert!(p.status.contains("Square"), "{}", p.status);
    p.line("fly over the wall").await;
    assert!(p.status.contains("Square"), "{}", p.status);
    p.line("tell Marta I am off north").await;
    assert!(p.status.contains("Bell Tower"), "{}", p.status);
    assert!(p.line("/map").await.contains("Bell Tower"));
}

#[tokio::test]
async fn a_terminal_gets_a_picture_only_by_asking() {
    let dir = tmp();
    let (port, seen) = picture_server().await;
    let (mut p, _, _) =
        start_on(dir.path(), port, |_| Ok(r#"{"reading":"?","possible":false,"why_not":"No."}"#.into()));
    let rest = || tokio::time::sleep(Duration::from_millis(500));
    p.line("1").await;
    assert!(p.line("/illustrate again").await.contains("no picture yet"));
    p.line("/illustrate").await;
    rest().await;
    p.line("/look").await;
    assert_eq!((p.pictures.len(), seen.lock().unwrap().len()), (1, 1));
    p.line("/illustrate again").await;
    assert_eq!((p.pictures.len(), seen.lock().unwrap().len()), (2, 1));
    assert_eq!(p.pictures[0], p.pictures[1]);

    // It was asked for here, so it belongs to this turn and place however far the story has gone since.
    p.line("/illustrate").await;
    p.line("n").await;
    rest().await;
    p.line("/look").await;
    assert_eq!((p.pictures.len(), seen.lock().unwrap().len()), (3, 2), "and nothing was drawn for the new place");
}

/// The change a story hangs on comes by itself, though the referee does nothing about it and tries to call it done.
async fn changed_by(lines: &[&str], turns: usize) -> (String, usize) {
    let dir = tmp();
    let (mut p, cfg, said) = start(dir.path(), |_| {
        Ok(r#"{"reading":"talks","possible":true,"outcomes":{"always":{"tell":"nothing","ops":[{"op":"milestone","target":"m1"},{"op":"milestone","target":"m2"}]}}}"#.into())
    });
    let adv = "== TITLE ==\nAAA Test\n== GUIDELINES ==\nTest.\n== OPENING ==\nYou stand in the square.\n== SETTINGS ==\nchange by = 6\n";
    std::fs::write(dir.path().join("mine/aaa.txt"), adv).unwrap();
    p.line("/menu").await;
    p.line("1").await;
    let world = || {
        let id = Store::list(&cfg.saves_dir())[0].id.clone();
        Store::open(&cfg.saves_dir(), &id).unwrap().world().unwrap()
    };
    assert_eq!(world().outline.change.as_ref().expect("asked for, and kept").place, "Bell Tower");
    for i in 0..turns {
        p.line(lines.get(i).unwrap_or(&"hum a tune")).await;
        let w = world();
        assert_eq!(w.outline.milestones[0].done, w.pc().form.is_some(), "done when changed and not before");
        if let Some(f) = &w.pc().form {
            assert_eq!(f.species, "badger");
            assert!(p.text.contains("Fur runs up your arms"), "{}", p.text);
            assert_eq!(said.lock().unwrap().iter().filter(|s| s.0 == "changing").count(), 2);
            return (p.text.clone(), i + 1);
        }
    }
    panic!("never changed");
}
#[tokio::test]
async fn the_change_comes_wherever_the_hero_is() {
    assert_eq!(changed_by(&[], 10).await.1, 6);
}
#[tokio::test]
async fn the_change_comes_soon_to_whoever_goes_there() {
    assert!(changed_by(&["n"], 10).await.1 <= 3);
}
