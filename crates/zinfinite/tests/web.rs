//! The browser path: identical screens, and everything it must refuse.

mod common;

use common::*;
use zi_engine::ui::{Cmd, Style, UiEvent};

#[tokio::test]
async fn a_browser_and_a_terminal_of_one_size_show_the_same_screen() {
    let mut game = game(None);
    game.event(UiEvent::Theme { name: "amber".into() }).await;
    game.event(UiEvent::Status { left: "龍の間".into(), right: "Moves 3".into() }).await;
    let addr = game.web().await;
    let cookie = sign_in(&addr).await;
    let mut term = game.terminal(72, 20).await;
    let mut browser = Browser::open(&addr, &cookie, 72, 20).await;
    assert_eq!(game.cmd().await, Cmd::PictureViewers(1));
    game.event(UiEvent::Block { style: Style::Room, text: "Dragon Hall".into() }).await;
    game.event(UiEvent::Block { style: Style::Text, text: "A 龍 sleeps here. ".repeat(9) }).await;
    game.event(UiEvent::Busy { what: None }).await;
    browser.data("wake dragon\x1b[D\x1b[D").await;
    term.settle().await;
    browser.settle().await;
    assert!(term.text().contains("> wake dragon"), "{}", term.text());
    assert_eq!(cells(&term.screen), cells(&browser.screen));
    assert!(browser.messages.iter().any(|m| m["t"] == "theme" && m["name"] == "amber"));

    browser.data("\r").await;
    assert_eq!(game.cmd().await, Cmd::Line("wake dragon".into()));
    drop(browser);
    assert_eq!(game.cmd().await, Cmd::PictureViewers(0));
}

#[tokio::test]
async fn refusals() {
    let game = game(None);
    let addr = game.web().await;
    let origin = format!("http://{addr}");

    let page = get(&addr, "/", "").await;
    assert!(page.contains("type=\"password\"") && !page.contains("id=\"term\""));
    for header in ["content-security-policy: default-src 'none'", "x-content-type-options: nosniff"] {
        assert!(page.to_ascii_lowercase().contains(header), "{page}");
    }
    assert!(get(&addr, "/ping", "zinfinite_session=forged").await.starts_with("HTTP/1.1 401"));
    assert!(get(&addr, "/picture/abc", "").await.starts_with("HTTP/1.1 401"));
    assert_eq!(ws(&addr, &origin, "").await.err(), Some(401));

    assert!(post_login(&addr, None, PASSWORD).await.starts_with("HTTP/1.1 403"));
    assert!(post_login(&addr, Some("http://evil.example"), PASSWORD).await.starts_with("HTTP/1.1 403"));
    let cookie = sign_in(&addr).await;
    assert!(get(&addr, "/", &cookie).await.contains("id=\"term\""));
    assert_eq!(ws(&addr, "http://evil.example", &cookie).await.err(), Some(403));

    for _ in 0..5 {
        assert!(post_login(&addr, Some(&origin), "not it at all").await.starts_with("HTTP/1.1 401"));
    }
    let locked = post_login(&addr, Some(&origin), PASSWORD).await;
    assert!(locked.starts_with("HTTP/1.1 429"), "{locked}");
}

#[tokio::test]
async fn only_the_current_picture_is_served_by_its_opaque_id() {
    let game = game(None);
    let addr = game.web().await;
    let cookie = sign_in(&addr).await;
    let mut browser = Browser::open(&addr, &cookie, 80, 24).await;
    let png = game.dir.join("scene.png");
    std::fs::write(&png, b"\x89PNG\r\n\x1a\nfake").unwrap();

    let show =
        |path: std::path::PathBuf| UiEvent::Picture { path: Some(path), caption: "A field".into(), asked: false };
    game.event(show(png.clone())).await;
    browser.settle().await;
    let first = browser.messages.iter().rfind(|m| m["t"] == "picture").unwrap().clone();
    let id = first["id"].as_str().unwrap().to_string();
    assert_eq!(first["caption"], "A field");
    assert!(!id.contains("scene") && id.len() == 32);
    let reply = get(&addr, &format!("/picture/{id}"), &cookie).await;
    assert!(reply.starts_with("HTTP/1.1 200") && reply.contains("image/png"), "{reply}");

    for path in ["/picture/nonsense", "/picture/..%2F..%2Fetc%2Fpasswd", "/picture/%2Fetc%2Fpasswd"] {
        assert!(get(&addr, path, &cookie).await.starts_with("HTTP/1.1 404"), "{path}");
    }
    // Even if the engine names a file that is not a picture, it is not served.
    game.event(show(game.dir.join("config.toml"))).await;
    browser.settle().await;
    let latest = browser.messages.iter().rfind(|m| m["t"] == "picture").unwrap()["id"].clone();
    let reply = get(&addr, &format!("/picture/{}", latest.as_str().unwrap()), &cookie).await;
    assert!(reply.starts_with("HTTP/1.1 404"), "{reply}");
    assert!(get(&addr, &format!("/picture/{id}"), &cookie).await.starts_with("HTTP/1.1 404"), "stale id");

    game.event(UiEvent::Picture { path: None, caption: String::new(), asked: false }).await;
    browser.settle().await;
    assert!(browser.messages.iter().rfind(|m| m["t"] == "picture").unwrap()["id"].is_null());
}

#[tokio::test]
async fn restarting_from_the_page() {
    let mut game = game(None);
    let addr = game.web().await;
    let cookie = sign_in(&addr).await;
    let mut browser = Browser::open(&addr, &cookie, 80, 24).await;
    assert_eq!(game.cmd().await, Cmd::PictureViewers(1));
    for (press, line) in [("again", "/restart"), ("menu", "/menu")] {
        let m = format!(r#"{{"t":"{press}"}}"#);
        futures_util::SinkExt::send(&mut browser.ws, tokio_tungstenite::tungstenite::Message::Text(m.into()))
            .await
            .unwrap();
        assert_eq!(game.cmd().await, Cmd::Line(line.into()));
    }
    // Only where a program can turn into its own new version is that offered.
    let page = get(&addr, "/", &cookie).await;
    assert_eq!(page.contains("value=\"reboot\" hidden"), !cfg!(unix));
    if !cfg!(unix) {
        return;
    }
    let m = r#"{"t":"reboot"}"#;
    futures_util::SinkExt::send(&mut browser.ws, tokio_tungstenite::tungstenite::Message::Text(m.into()))
        .await
        .unwrap();
    assert_eq!(game.cmd().await, Cmd::Reboot);
    browser.settle().await;
    assert!(!browser.messages.iter().any(|m| m["t"] == "bye"), "the page comes back by itself");
}
