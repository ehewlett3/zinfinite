//! Setting up on the title screen, against a small service on this machine.

use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zi_engine::config::Config;
use zi_engine::ui::*;

type Seen = Arc<Mutex<Vec<String>>>;

/// `key`: what it wants as a bearer, if anything. It has these models and draws if asked.
async fn service(key: &'static str, models: &'static [&'static str]) -> (String, Seen) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let seen = Seen::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let mut got = vec![];
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = c.read(&mut buf).await {
                got.extend_from_slice(&buf[..n]);
                if got.starts_with(b"GET") && got.ends_with(b"\r\n\r\n") || got.ends_with(b"}") {
                    break;
                }
            }
            let got = String::from_utf8_lossy(&got).to_string();
            let path = got.split(' ').nth(1).unwrap_or("").to_string();
            let list: Vec<String> = models.iter().map(|m| format!("{{\"id\":\"{m}\"}}")).collect();
            let (code, body) = match path.as_str() {
                _ if !key.is_empty() && !got.contains(&format!("Bearer {key}\r")) => (401, "{}".into()),
                "/v1/models" if !models.is_empty() => (200, format!("{{\"data\":[{}]}}", list.join(","))),
                "/v1/chat/completions" if got.contains("broken") => (500, "{}".into()),
                "/v1/chat/completions" => {
                    (200, r#"{"choices":[{"message":{"content":"{\"ready\":true}"}}]}"#.to_string())
                }
                "/v1/images/generations" => (200, r#"{"data":[{"b64_json":"/9j/4A=="}]}"#.into()),
                _ => (404, "{}".into()),
            };
            log.lock().unwrap().push(got);
            let head = format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\nconnection: close");
            let _ = c.write_all(format!("{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
        }
    });
    (at, seen)
}

struct Play {
    h: SessionHandle,
    private: bool,
    network: usize,
}
impl Play {
    fn new(cfg: Config) -> Play {
        Play { h: zi_engine::session::spawn(cfg), private: false, network: 0 }
    }
    async fn line(&mut self, l: &str) -> String {
        self.h.tx.send(Cmd::Line(l.into())).await.unwrap();
        let mut t = String::new();
        while let Some(e) = self.h.rx.recv().await {
            match e {
                UiEvent::Block { text, .. } => t += &format!("{text}\n"),
                UiEvent::Private { on } => self.private = on,
                UiEvent::Network => self.network += 1,
                UiEvent::Ready => break,
                _ => {}
            }
        }
        t
    }
}
fn config(dir: &std::path::Path) -> Config {
    Config { data_dir: dir.into(), config_file: dir.join("c.toml"), ..Config::default() }
}
fn saved(dir: &std::path::Path) -> Config {
    Config::load_from(&dir.join("c.toml")).unwrap()
}

#[tokio::test]
async fn a_first_run_takes_addresses_and_saves_what_works() {
    if std::env::var_os("DEEPSEEK_API_KEY").is_some() || std::env::var_os("ZINFINITE_KEY_FILE").is_some() {
        return; // then it is no first run
    }
    let dir = tempfile::tempdir().unwrap();
    let (text, _) = service("", &["one", "two", "broken", "nomic-embed-text"]).await;
    let (pictures, drawn) = service("", &[]).await;
    let mut p = Play::new(config(dir.path()));
    assert!(p.line("fish").await.contains("THE TEXT AI"));
    assert!(p.private);
    assert!(p.line("http://127.0.0.1:1").await.contains("could not be reached"));
    assert!(!dir.path().join("c.toml").exists());

    let t = p.line(&text).await;
    assert!(t.contains("3. two") && !t.contains("nomic") && !p.private, "{t}");
    assert!(p.line("broken").await.contains("error 500"));
    assert!(!dir.path().join("c.toml").exists());
    // A password set in the meantime survives.
    let mut other = config(dir.path());
    other.web.password_hash = "hash".into();
    other.save().unwrap();
    let t = p.line("3").await;
    assert!(t.contains("It works") && t.contains("PICTURES"), "{t}");
    let c = saved(dir.path());
    assert_eq!((c.text.base_url, c.text.model.as_str()), (format!("{text}/v1"), "two"));
    assert_eq!(c.web.password_hash, "hash");

    let t = p.line(&pictures).await;
    assert!(t.split("NEW ADVENTURES").nth(1).is_some_and(|t| t.contains("test picture")), "{t}");
    assert!(!p.private);
    let c = saved(dir.path());
    assert_eq!((c.pictures.provider.as_str(), c.pictures.url.as_str()), ("url", format!("{pictures}/v1").as_str()));
    assert!(c.pictures.chosen && !c.pictures.paid());
    assert!(drawn.lock().unwrap().iter().any(|r| r.contains("/v1/images/generations")));

    // From now on it begins at the title screen; /config asks about everything, and Enter changes nothing.
    let mut p = Play::new(saved(dir.path()));
    assert!(p.line("/config").await.contains("two at http"));
    assert!(p.line("").await.contains("PICTURES"));
    assert!(p.line("").await.contains("BROWSER INTERFACE"));
    assert_eq!(p.network, 0);
    assert!(p.line("2").await.contains("the local network"));
    assert_eq!((p.network, saved(dir.path()).web.network.as_str()), (1, "lan"));
    p.line("/config network").await;
    p.line("1").await;
    assert_eq!((p.network, saved(dir.path()).web.network.as_str()), (2, ""));
}

#[tokio::test]
async fn keys_are_checked_hidden_and_go_only_where_they_belong() {
    let dir = tempfile::tempdir().unwrap();
    let (text, seen) = service("a-local-secret-key", &["only"]).await;
    let mut p = Play::new(config(dir.path()));
    p.line("/config text").await;
    // Nobody knows whose this is, so nobody is asked.
    let t = p.line("a-local-secret-key").await;
    assert!(t.contains("Whose key") && !t.contains("a-local-secret-key"), "{t}");
    assert!(seen.lock().unwrap().is_empty());
    assert!(p.line("").await.contains("THE TEXT AI"));

    assert!(p.line(&text).await.contains("wants a key"));
    let t = p.line("the-wrong-key-entirely").await;
    assert!(t.contains("refused") && !t.contains("the-wrong-key"), "{t}");
    assert!(!dir.path().join("c.toml").exists());
    let t = p.line("a-local-secret-key").await;
    assert!(t.contains("It works") && !t.contains("a-local-secret-key"), "{t}");
    assert_eq!(saved(dir.path()).text.api_key, "a-local-secret-key");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("c.toml")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
