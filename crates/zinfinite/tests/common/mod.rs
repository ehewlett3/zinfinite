//! A hub with a scripted engine behind it, and terminal and browser clients for it.

#![allow(dead_code)]

use futures_util::{SinkExt, StreamExt};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::io::{DuplexStream, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use zi_engine::config::Config;
use zi_engine::ui::{Cmd, SessionHandle, UiEvent};
use zinfinite::owner::hub::{self, HubHandle, HubOptions};
use zinfinite::owner::proto::{self, ClientMsg, Control, OwnerMsg, PROTOCOL_VERSION};
use zinfinite::owner::{runtime, serve};
use zinfinite::screen::input::{Input, Key};
use zinfinite::screen::theme::Depth;

pub const PASSWORD: &str = "open sesame";
const QUIET: Duration = Duration::from_millis(250);

pub struct Game {
    pub hub: HubHandle,
    pub done: tokio::task::JoinHandle<()>,
    pub events: mpsc::Sender<UiEvent>,
    pub cmds: mpsc::Receiver<Cmd>,
    pub dir: PathBuf,
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn game(idle_exit: Option<Duration>) -> Game {
    let dir = std::env::temp_dir().join(format!("zi-test-{}", zinfinite::random_hex(6)));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config { config_file: dir.join("config.toml"), ..Config::default() };
    cfg.web.bind = "127.0.0.1:0".into();
    cfg.web.password_hash = zinfinite::web::auth::hash_password(PASSWORD).unwrap();
    cfg.save().unwrap();
    let (tx, cmds) = mpsc::channel(64);
    let (events, rx) = mpsc::channel(64);
    let options = HubOptions { theme: "white".into(), config_file: cfg.config_file, idle_exit };
    let (hub, done) = hub::start(SessionHandle { tx, rx }, options);
    Game { hub, done, events, cmds, dir }
}

impl Game {
    pub async fn event(&self, e: UiEvent) {
        self.events.send(e).await.unwrap();
    }

    pub async fn cmd(&mut self) -> Cmd {
        timeout(Duration::from_secs(5), self.cmds.recv()).await.expect("a command").unwrap()
    }

    pub async fn terminal(&self, cols: u16, rows: u16) -> Term {
        let (mine, theirs) = tokio::io::duplex(4096);
        let config_file = self.dir.join("config.toml");
        tokio::spawn(serve::bridge(theirs, self.hub.clone(), config_file.clone()));
        let (mut read, mut write) = tokio::io::split(mine);
        let hello = ClientMsg::Hello {
            version: PROTOCOL_VERSION,
            build: runtime::build_id().into(),
            cols,
            rows,
            depth: Depth::True,
            config_file: config_file.display().to_string(),
        };
        proto::send_client(&mut write, &hello).await.unwrap();
        let welcome = proto::recv_owner(&mut read).await.unwrap();
        assert!(matches!(welcome, Some(OwnerMsg::Welcome { .. })), "{welcome:?}");
        // Reading has its own task (it is not cancel safe). The tiny channel means a
        // terminal nobody is settling really does stop reading.
        let (tx, output) = mpsc::channel(1);
        tokio::spawn(async move {
            while let Ok(Some(m)) = proto::recv_owner(&mut read).await {
                if tx.send(m).await.is_err() {
                    break;
                }
            }
        });
        Term { output, write, screen: vt100::Parser::new(rows, cols, 0), bye: None }
    }

    /// Starts the web server and returns its address.
    pub async fn web(&self) -> String {
        let (ok, message) = self.hub.control(Control::WebStart).await;
        assert!(ok, "{message}");
        message.rsplit("http://").next().unwrap().to_string()
    }
}

pub struct Term {
    output: mpsc::Receiver<OwnerMsg>,
    write: WriteHalf<DuplexStream>,
    pub screen: vt100::Parser,
    pub bye: Option<String>,
}

impl Term {
    /// Applies output until none has come for a while.
    pub async fn settle(&mut self) {
        while let Ok(Some(m)) = timeout(QUIET, self.output.recv()).await {
            match m {
                OwnerMsg::Output(bytes) => self.screen.process(&bytes),
                OwnerMsg::Bye { reason } => self.bye = Some(reason),
                _ => {}
            }
        }
    }

    pub async fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            self.press(Input::key(Key::Char(c))).await;
        }
    }

    pub async fn press(&mut self, input: Input) {
        proto::send_client(&mut self.write, &ClientMsg::Input(input)).await.unwrap();
    }

    pub fn text(&self) -> String {
        // Painted background cells are real spaces; snapshots do not care about them.
        let all = self.screen.screen().contents();
        all.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end().to_string()
    }
}

pub async fn http(addr: &str, request: String) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await.unwrap().unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

pub async fn get(addr: &str, path: &str, cookie: &str) -> String {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n");
    http(addr, request).await
}

pub async fn post_login(addr: &str, origin: Option<&str>, password: &str) -> String {
    let body = format!("password={}", password.replace(' ', "+"));
    let origin = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
    let request = format!(
        "POST /login HTTP/1.1\r\nHost: {addr}\r\n{origin}Content-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    http(addr, request).await
}

pub async fn sign_in(addr: &str) -> String {
    let reply = post_login(addr, Some(&format!("http://{addr}")), PASSWORD).await;
    assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
    let line = reply.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).expect("a cookie");
    assert!(line.contains("HttpOnly") && line.contains("SameSite=Strict"), "{line}");
    line.split_once(':').unwrap().1.split(';').next().unwrap().trim().to_string()
}

pub type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

pub async fn ws(addr: &str, origin: &str, cookie: &str) -> Result<Ws, u16> {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request.headers_mut().insert("Origin", origin.parse().unwrap());
    request.headers_mut().insert("Cookie", cookie.parse().unwrap());
    match tokio_tungstenite::connect_async(request).await {
        Ok((socket, _)) => Ok(socket),
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Err(r.status().as_u16()),
        Err(e) => panic!("{e}"),
    }
}

pub struct Browser {
    pub ws: Ws,
    pub screen: vt100::Parser,
    /// JSON messages received, newest last.
    pub messages: Vec<serde_json::Value>,
}

impl Browser {
    pub async fn open(addr: &str, cookie: &str, cols: u16, rows: u16) -> Browser {
        let mut ws = ws(addr, &format!("http://{addr}"), cookie).await.expect("upgrade");
        let resize = format!(r#"{{"t":"resize","cols":{cols},"rows":{rows}}}"#);
        ws.send(Message::Text(resize.into())).await.unwrap();
        Browser { ws, screen: vt100::Parser::new(rows, cols, 0), messages: vec![] }
    }

    pub async fn settle(&mut self) {
        while let Ok(Some(Ok(m))) = timeout(QUIET, self.ws.next()).await {
            match m {
                Message::Binary(b) => self.screen.process(&b),
                Message::Text(t) => self.messages.push(serde_json::from_str(&t).unwrap()),
                _ => {}
            }
        }
    }

    pub async fn data(&mut self, d: &str) {
        let m = serde_json::json!({"t": "data", "d": d}).to_string();
        self.ws.send(Message::Text(m.into())).await.unwrap();
    }
}

/// Every cell's content and attributes, plus the cursor.
pub fn cells(p: &vt100::Parser) -> Vec<String> {
    let s = p.screen();
    let (rows, cols) = s.size();
    let mut out: Vec<String> = (0..rows)
        .flat_map(|y| (0..cols).map(move |x| (y, x)))
        .map(|(y, x)| {
            let c = s.cell(y, x).unwrap();
            format!("{} {:?} {:?} {}{}{}", c.contents(), c.fgcolor(), c.bgcolor(), c.bold(), c.inverse(), c.dim())
        })
        .collect();
    out.push(format!("cursor {:?} hidden {}", s.cursor_position(), s.hide_cursor()));
    out
}
