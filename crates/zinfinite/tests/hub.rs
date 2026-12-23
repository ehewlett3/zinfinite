//! Several clients on one game.

mod common;

use common::*;
use std::time::Duration;
use zi_engine::ui::{Cmd, Style, UiEvent};
use zinfinite::screen::input::{Input, Key};

async fn opening(game: &Game) {
    game.event(UiEvent::Status { left: "West of House".into(), right: "Moves 1".into() }).await;
    game.event(UiEvent::Block { style: Style::Room, text: "West of House".into() }).await;
    game.event(UiEvent::Block { style: Style::Text, text: "There is a small mailbox here. ".repeat(5) }).await;
}

#[tokio::test]
async fn clients_of_different_sizes_stay_in_sync() {
    let mut game = game(None);
    opening(&game).await;
    let mut wide = game.terminal(100, 30).await;
    let mut narrow = game.terminal(44, 18).await;
    wide.type_str("open ").await;
    wide.settle().await; // separate connections: let one arrive before the other types
    narrow.type_str("mailbox").await;
    wide.settle().await;
    narrow.settle().await;
    assert!(wide.text().contains("> open mailbox") && narrow.text().contains("> open mailbox"));

    narrow.press(Input::key(Key::Enter)).await;
    assert_eq!(game.cmd().await, Cmd::Line("open mailbox".into()));
    game.event(UiEvent::Block { style: Style::Echo, text: "open mailbox".into() }).await;
    game.event(UiEvent::StreamStart { style: Style::Text }).await;
    for word in ["Opening ", "the mailbox ", "reveals a leaflet."] {
        game.event(UiEvent::StreamDelta { text: word.into() }).await;
    }
    game.event(UiEvent::StreamEnd).await;
    wide.settle().await;
    narrow.settle().await;
    for t in [&wide, &narrow] {
        assert!(t.text().contains("> open mailbox\nOpening the mailbox reveals a leaflet."), "{}", t.text());
        assert!(t.text().ends_with('>'), "{}", t.text());
    }
}

#[tokio::test]
async fn quit_and_leave_close_only_that_client_and_enter_queues_while_busy() {
    let mut game = game(None);
    let mut a = game.terminal(60, 20).await;
    let mut b = game.terminal(60, 20).await;
    game.event(UiEvent::Busy { what: Some("Thinking".into()) }).await;
    a.settle().await;
    a.type_str("north").await;
    a.press(Input::key(Key::Enter)).await;
    a.settle().await;
    b.type_str("south").await;
    b.press(Input::key(Key::Enter)).await;
    b.settle().await;
    assert!(game.cmds.try_recv().is_err(), "nothing is sent while busy");
    assert!(b.text().contains("(next: north)") && b.text().contains("> south"), "{}", b.text());
    game.event(UiEvent::Busy { what: None }).await;
    assert_eq!(game.cmd().await, Cmd::Line("north".into()));

    b.press(Input::ctrl('u')).await;
    b.type_str("/quit").await;
    b.press(Input::key(Key::Enter)).await;
    assert_eq!(game.cmd().await, Cmd::Line("/quit".into()));
    a.type_str("x").await;
    game.event(UiEvent::Quit).await;
    a.settle().await;
    b.settle().await;
    assert!(b.bye.is_some() && a.bye.is_none());

    a.press(Input::ctrl('c')).await;
    a.press(Input::ctrl('c')).await;
    a.settle().await;
    assert!(a.bye.is_some());
}

#[tokio::test]
async fn a_slow_client_catches_up_with_a_full_repaint() {
    let game = game(None);
    let mut slow = game.terminal(80, 24).await;
    let mut fast = game.terminal(80, 24).await;
    // Far more frames than the queue holds, and far more bytes than the socket buffers.
    for i in 0..150 {
        game.event(UiEvent::Block { style: Style::Text, text: format!("{i} ").repeat(600) }).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        if i % 10 == 0 {
            fast.settle().await;
        }
    }
    game.event(UiEvent::Block { style: Style::Text, text: "The end.".into() }).await;
    fast.settle().await;
    slow.settle().await;
    assert_eq!(cells(&slow.screen), cells(&fast.screen));
}

#[tokio::test]
async fn idle_owner_shuts_the_engine_down_and_waits() {
    let mut game = game(Some(Duration::from_millis(200)));
    assert_eq!(game.cmd().await, Cmd::Shutdown);
    assert!(!game.done.is_finished(), "waits for the engine to close its end");
    drop(std::mem::replace(&mut game.events, tokio::sync::mpsc::channel(1).0));
    tokio::time::timeout(Duration::from_secs(5), &mut game.done).await.unwrap().unwrap();
}

#[tokio::test]
async fn an_illustration_fills_only_the_terminal_that_asked() {
    let mut game = game(None);
    let mut one = game.terminal(60, 16).await;
    let mut two = game.terminal(60, 16).await;
    game.event(UiEvent::Block { style: Style::Text, text: "You are in a field.".into() }).await;
    let path = game.dir.join("told.jpg"); // a PNG by content, as a picture service may send
    let picture = image::RgbImage::from_fn(64, 48, |x, _| image::Rgb(if x < 32 { [0, 0, 0] } else { [250, 200, 90] }));
    picture.save_with_format(&path, image::ImageFormat::Png).unwrap();
    let show = |asked| UiEvent::Picture { path: Some(path.clone()), caption: "Field".into(), asked };

    one.type_str("/illustrate").await;
    one.press(Input::key(Key::Enter)).await;
    assert_eq!(game.cmd().await, Cmd::Line("/illustrate".into()));
    game.event(show(false)).await;
    one.settle().await;
    assert!(one.text().contains("in a field"), "only one that was asked for takes the screen");
    game.event(show(true)).await;
    one.settle().await;
    two.settle().await;
    assert!(one.text().contains("Field  [Press any key]") && !one.text().contains("in a field"), "{}", one.text());
    assert!(two.text().contains("in a field"));

    // Any key goes back, and typing carries on where it was.
    one.type_str("lo").await;
    one.settle().await;
    assert!(one.text().contains("in a field") && one.text().contains("> lo"), "{}", one.text());

    // It never interrupts somebody typing.
    game.event(show(true)).await;
    one.settle().await;
    assert!(one.text().contains("> lo") && one.text().contains("The picture is ready"), "{}", one.text());
    for _ in 0..2 {
        one.press(Input::key(Key::Backspace)).await;
    }
    one.press(Input::key(Key::Enter)).await;
    one.settle().await;
    assert!(one.text().contains("[Press any key]"), "{}", one.text());
    one.press(Input::key(Key::Enter)).await;
    one.settle().await;
    assert!(one.text().contains("in a field") && !one.text().contains("picture is ready"), "{}", one.text());
}

#[tokio::test]
async fn a_key_is_masked_and_not_remembered() {
    let mut game = game(None);
    let mut t = game.terminal(60, 12).await;
    game.event(UiEvent::Private { on: true }).await;
    t.settle().await;
    t.type_str("sk-abcdefghijklmnop").await;
    t.settle().await;
    assert!(t.text().contains("> sk-a***************"), "{}", t.text());
    t.press(Input::key(Key::Enter)).await;
    assert!(matches!(next_line(&mut game).await, l if l == "sk-abcdefghijklmnop"));
    game.event(UiEvent::Private { on: false }).await;
    t.settle().await;
    t.press(Input::key(Key::Up)).await;
    t.settle().await;
    assert!(!t.text().contains("sk-a"), "{}", t.text());
}

async fn next_line(game: &mut Game) -> String {
    loop {
        if let Cmd::Line(l) = game.cmd().await {
            return l;
        }
    }
}
