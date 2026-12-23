//! What the screen looks like, checked through ratatui's TestBackend.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};
use zi_engine::ui::{Style, UiEvent};
use zinfinite::screen::input::{Input, Key};
use zinfinite::screen::model::Screen;
use zinfinite::screen::theme::Depth;
use zinfinite::screen::view::{Action, View};

const HOUSE: &str = "You are standing in an open field west of a white house, with a boarded \
front door. There is a small mailbox here.";

fn say(screen: &mut Screen, style: Style, text: &str) {
    screen.apply(UiEvent::Block { style, text: text.into() });
}

fn opening() -> Screen {
    let mut s = Screen::new("white");
    s.apply(UiEvent::Status { left: "West of House".into(), right: "HP 12/14  Score 5  Moves 9".into() });
    say(&mut s, Style::Room, "West of House");
    say(&mut s, Style::Text, HOUSE);
    s
}

fn draw(view: &mut View, screen: &Screen) -> (Vec<String>, Terminal<TestBackend>) {
    let (w, h) = view.size();
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    let mut cursor = None;
    t.draw(|f| {
        cursor = view.render(screen, f.buffer_mut());
        if let Some(p) = cursor {
            f.set_cursor_position(p);
        }
    })
    .unwrap();
    let buf = t.backend().buffer();
    let mut rows: Vec<String> =
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect();
    if let Some(p) = cursor {
        // Mark the cursor so snapshots show where it sits.
        let row = &mut rows[p.y as usize];
        while row.chars().count() <= p.x as usize {
            row.push(' ');
        }
        *row = row.chars().enumerate().map(|(i, c)| if i == p.x as usize { '_' } else { c }).collect();
    }
    (rows, t)
}

fn view(screen: &Screen, w: u16, h: u16) -> View {
    View::new(screen, w, h, Depth::True)
}

fn filled(rows: &[String]) -> Vec<&str> {
    let end = rows.iter().rposition(|r| !r.is_empty()).map_or(0, |i| i + 1);
    rows[..end].iter().map(String::as_str).collect()
}

fn type_str(v: &mut View, s: &mut Screen, text: &str) {
    for c in text.chars() {
        v.input(s, Input::key(Key::Char(c)));
    }
}

#[test]
fn snapshot_80x24() {
    let mut s = opening();
    let mut v = view(&s, 80, 24);
    type_str(&mut v, &mut s, "open mailbox");
    let (rows, t) = draw(&mut v, &s);
    assert_eq!(
        filled(&rows),
        [
            " West of House                                       HP 12/14  Score 5  Moves 9",
            "West of House",
            "You are standing in an open field west of a white house, with a boarded front",
            "door. There is a small mailbox here.",
            "",
            "> open mailbox_",
        ]
    );
    let buf = t.backend().buffer();
    assert!((0..80).all(|x| buf[(x, 0)].modifier.contains(Modifier::REVERSED)));
    assert!(buf[(0, 1)].modifier.contains(Modifier::BOLD));
    assert!(!buf[(0, 2)].modifier.contains(Modifier::BOLD));
}

#[test]
fn snapshot_120x40_keeps_prose_to_100_columns() {
    let mut s = opening();
    say(&mut s, Style::Echo, "wait");
    say(&mut s, Style::Text, &"word ".repeat(40));
    say(&mut s, Style::Sheet, &format!("STR 12   {}END", " ".repeat(100)));
    let mut v = view(&s, 120, 40);
    let (rows, _) = draw(&mut v, &s);
    assert_eq!(rows[0], format!(" West of House{}HP 12/14  Score 5  Moves 9", " ".repeat(79)));
    let rows = filled(&rows);
    assert!(rows[2].starts_with("You are standing") && rows[2].len() <= 100);
    assert_eq!(rows[4..6], ["", "> wait"]);
    assert_eq!(rows[6], "word ".repeat(20).trim_end(), "no blank between a command and its answer");
    assert!(rows[9].ends_with("END"), "preformatted text is not re-wrapped: {:?}", rows[9]);
    assert_eq!(rows.last(), Some(&"> _"));
}

#[test]
fn snapshot_44x18_wraps_and_scrolls() {
    let mut s = opening();
    say(&mut s, Style::Echo, "take the leaflet");
    say(&mut s, Style::Text, "Taken.");
    let mut v = view(&s, 44, 18);
    let (rows, _) = draw(&mut v, &s);
    assert_eq!(
        filled(&rows),
        [
            " West of House   HP 12/14  Score 5  Moves 9",
            "West of House",
            "You are standing in an open field west of a",
            "white house, with a boarded front door.",
            "There is a small mailbox here.",
            "",
            "> take the leaflet",
            "Taken.",
            "",
            "> _",
        ]
    );
    for i in 0..12 {
        say(&mut s, Style::Text, &format!("line {i}"));
    }
    let mut v = view(&s, 44, 18); // joins late: everything already read, so no [MORE]
    let (rows, _) = draw(&mut v, &s);
    assert_eq!((rows[17].as_str(), rows[15].as_str()), ("> _", "line 11"));
}

#[test]
fn smallest_screen_and_wide_characters() {
    let mut s = opening();
    s.apply(UiEvent::Status { left: "龍の間".repeat(10), right: "HP 1/1".into() });
    say(&mut s, Style::Text, &"龍".repeat(45));
    let mut v = view(&s, 40, 12);
    let (rows, t) = draw(&mut v, &s);
    assert!(rows[0].contains('…') && rows[0].ends_with("HP 1/1"), "{:?}", rows[0]);
    assert_eq!(t.backend().buffer()[(38, rows.len() as u16 - 5)].symbol(), "龍");
    for (w, h) in [(1, 1), (2, 3), (3, 2)] {
        draw(&mut view(&s, w, h), &s); // absurd sizes must not panic
    }
}

#[test]
fn more_pauses_a_long_answer_and_keeps_typing() {
    let mut s = opening();
    let mut v = view(&s, 44, 12);
    v.before_echo(&s);
    say(&mut s, Style::Echo, "read leaflet");
    let sheet: Vec<String> = (0..20).map(|i| format!("row {i}")).collect();
    say(&mut s, Style::Sheet, &sheet.join("\n"));
    let (rows, _) = draw(&mut v, &s);
    assert_eq!((rows[1].as_str(), rows[11].as_str()), ("> read leaflet", "[MORE]"));
    assert!(!rows.iter().any(|r| r.contains('_')), "no cursor while paused");

    // A letter turns the page and is kept.
    assert_eq!(v.input(&mut s, Input::key(Key::Char('n'))), Action::None);
    assert_eq!(s.editor.text(), "n");
    let (rows, _) = draw(&mut v, &s);
    assert_eq!(rows[11], "[MORE]");
    // Enter only turns the page: nothing is sent.
    assert_eq!(v.input(&mut s, Input::key(Key::Enter)), Action::None);
    let (rows, _) = draw(&mut v, &s);
    assert_eq!(rows[11], "> n_", "{rows:?}");
    assert_eq!(v.input(&mut s, Input::key(Key::Enter)), Action::Submit("n".into()));
}

#[test]
fn scrolling_back_and_returning() {
    let mut s = opening();
    for i in 0..30 {
        say(&mut s, Style::Sheet, &format!("row {i}"));
    }
    let mut v = view(&s, 44, 12);
    v.input(&mut s, Input::key(Key::PageUp));
    let (rows, _) = draw(&mut v, &s);
    assert!(!rows.iter().any(|r| r.starts_with('>')), "{rows:?}");
    say(&mut s, Style::Text, "new arrival");
    assert_eq!(draw(&mut v, &s).0, rows, "new text does not move a scrolled-back view");
    for _ in 0..3 {
        v.input(&mut s, Input::Scroll { up: false });
    }
    v.input(&mut s, Input::key(Key::PageDown));
    assert!(draw(&mut v, &s).0.iter().any(|r| r == "> _"));
    v.input(&mut s, Input::key(Key::PageUp));
    type_str(&mut v, &mut s, "x");
    assert!(draw(&mut v, &s).0.iter().any(|r| r == "> x_"), "typing returns to the bottom");
}

#[test]
fn busy_text_queue_and_leaving() {
    let mut s = opening();
    let mut v = view(&s, 80, 24);
    s.apply(UiEvent::Busy { what: Some("Thinking...".into()) });
    type_str(&mut v, &mut s, "north");
    assert!(draw(&mut v, &s).0.iter().any(|r| r == "> north_ Thinking."));
    // The owner queues the first; a second stays on the line.
    let Action::Submit(line) = v.input(&mut s, Input::key(Key::Enter)) else { panic!() };
    s.queued = Some((1, line));
    type_str(&mut v, &mut s, "south");
    assert_eq!(v.input(&mut s, Input::key(Key::Enter)), Action::None);
    assert_eq!(s.editor.text(), "south");
    assert!(draw(&mut v, &s).0.iter().any(|r| r.contains("(next: north)")));
    // A failed turn hands the line back without losing what was typed since.
    s.apply(UiEvent::Refill { text: "look".into() });
    assert_eq!((s.editor.text().as_str(), s.queued.is_none()), ("south", true));

    assert_eq!(v.input(&mut s, Input::ctrl('c')), Action::None);
    assert_eq!(v.input(&mut s, Input::ctrl('c')), Action::Leave);
    assert_eq!(v.input(&mut s, Input::ctrl('d')), Action::None, "not on a line with text");
    v.input(&mut s, Input::ctrl('u'));
    assert_eq!(v.input(&mut s, Input::ctrl('d')), Action::Leave);
}

#[test]
fn model_text_cannot_inject_escapes() {
    let mut s = opening();
    say(&mut s, Style::Text, "\x1b]0;pwned\x07\x1b[2Jhello\r");
    s.apply(UiEvent::Status { left: "a\x1b[31m\nb".into(), right: "\x07".into() });
    let mut v = view(&s, 80, 24);
    let bytes = zinfinite::screen::paint::Painter::default().paint(&mut v, &s, true).unwrap();
    let out = String::from_utf8(bytes).unwrap();
    assert!(!out.contains("\x1b]0") && !out.contains('\x07') && out.contains("hello"));
    assert!(draw(&mut v, &s).0[0].starts_with(" a[31m b"));
}

#[test]
fn the_color_theme_tells_kinds_of_text_apart() {
    let mut s = opening();
    say(&mut s, Style::Echo, "ask the miller");
    say(
        &mut s,
        Style::Text,
        "He looks up. \"The bell rang twice before anybody thought to look,\" he says, and goes on.",
    );
    say(&mut s, Style::Roll, "[Presence: needed 19, rolled 24. Success.]");
    s.apply(UiEvent::Theme { name: "color".into() });
    let look = |s: &Screen, depth| {
        let mut v = View::new(s, 44, 24, depth);
        let (rows, t) = draw(&mut v, s);
        let buf = t.backend().buffer().clone();
        let fg = |what: &str| {
            let y = rows.iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("{what} in {rows:?}"));
            buf[(rows[y].find(what).unwrap() as u16, y as u16)].fg
        };
        let kinds =
            ["West of House ", "You are", "> ask", "He looks", "\"The", "thought", "and goes", "[Presence"].map(fg);
        (kinds, buf[(0, 0)].modifier.contains(Modifier::REVERSED), buf[(0, 0)].bg)
    };
    for depth in [Depth::True, Depth::Ansi256, Depth::Ansi16] {
        let ([status, text, echo, plain, speech, more, after, roll], reversed, bar) = look(&s, depth);
        assert!(!reversed && bar != Color::Reset && status != text);
        assert_eq!((plain, after, more), (text, text, speech), "speech is coloured across rows, and only speech");
        let mut all = vec![text, echo, speech, roll];
        all.dedup();
        assert_eq!(all.len(), 4, "{all:?}");
    }
    s.apply(UiEvent::Theme { name: "green".into() });
    let (kinds, reversed, _) = look(&s, Depth::True);
    assert!(reversed && kinds.iter().all(|k| *k == kinds[0]), "a single-colour theme stays that way");
}
