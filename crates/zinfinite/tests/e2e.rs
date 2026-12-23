//! The real binary in real ptys: an owner is started, shared, and stopped. Only front-end
//! behaviour is asserted, so this holds whatever the engine says.
#![cfg(unix)]

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Pty {
    screen: Arc<Mutex<vt100::Parser>>,
    keys: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    // Keeps the pty open.
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

fn command(dir: &Path, args: &[&str]) -> std::process::Command {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_zinfinite"));
    c.args(args)
        .env("ZINFINITE_RUNTIME_DIR", dir.join("run"))
        .env("ZINFINITE_DATA", dir.join("data"))
        .env("ZINFINITE_CONFIG", dir.join("config.toml"))
        .env_remove("DEEPSEEK_API_KEY");
    c
}

fn spawn(dir: &Path, args: &[&str]) -> Pty {
    let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
    let mut c = CommandBuilder::new(env!("CARGO_BIN_EXE_zinfinite"));
    c.args(args);
    c.env("ZINFINITE_RUNTIME_DIR", dir.join("run"));
    c.env("ZINFINITE_DATA", dir.join("data"));
    c.env("ZINFINITE_CONFIG", dir.join("config.toml"));
    c.env("TERM", "xterm-256color");
    c.env_remove("DEEPSEEK_API_KEY");
    let child = pair.slave.spawn_command(c).unwrap();
    let screen = Arc::new(Mutex::new(vt100::Parser::new(24, 80, 0)));
    let mut reader = pair.master.try_clone_reader().unwrap();
    let out = screen.clone();
    std::thread::spawn(move || {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            out.lock().unwrap().process(&buf[..n]);
        }
    });
    Pty { screen, keys: pair.master.take_writer().unwrap(), child, _master: pair.master }
}

fn until(what: impl Fn() -> String, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {}", what());
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Pty {
    fn text(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }
    fn send(&mut self, s: &str) {
        self.keys.write_all(s.as_bytes()).unwrap();
        self.keys.flush().unwrap();
    }
    fn see(&self, s: &str) {
        until(|| format!("{s:?} in {:?}", self.text()), || self.text().contains(s));
    }
    fn exited(&mut self) {
        until(|| "the client to exit".into(), || self.child.try_wait().unwrap().is_some());
    }
}

struct Sandbox(std::path::PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Stops the owner this test started, however the test ended.
        let _ = command(&self.0, &["stop"]).output();
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sandbox() -> Sandbox {
    let dir = std::env::temp_dir().join(format!("zi-e2e-{}", zinfinite::random_hex(6)));
    std::fs::create_dir_all(&dir).unwrap();
    Sandbox(dir)
}

#[test]
fn two_terminals_share_one_owner() {
    let sb = sandbox();
    // Already set up, so it opens on the title screen.
    let set_up = "[text]\nbase_url = \"http://127.0.0.1:1/v1\"\n[pictures]\nchosen = true\n";
    std::fs::write(sb.0.join("config.toml"), set_up).unwrap();
    let mut one = spawn(&sb.0, &[]);
    one.see(">");
    let socket = sb.0.join("run/owner.sock");
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&socket), mode(&sb.0.join("run"))), (0o600, 0o700));
    }
    let mut two = spawn(&sb.0, &[]);
    two.see(">");
    one.send("open ");
    two.see("> open"); // separate connections: let one arrive before the other types
    two.send("mailbox");
    one.see("> open mailbox");
    two.see("> open mailbox");

    // Leaving one leaves the other, and the game, running.
    two.send("\x15\x04");
    two.exited();
    one.send("still here");
    one.see("> still here");
    one.send("\x03\x03");
    one.exited();
    let mut again = spawn(&sb.0, &[]);
    again.see("> still here"); // the same owner kept the input line

    let out = command(&sb.0, &["stop"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    again.exited();
    until(|| "the socket to go".into(), || !socket.exists());
}

#[test]
fn direct_mode_and_commands_without_an_owner() {
    let sb = sandbox();
    let mut p = spawn(&sb.0, &["--direct"]);
    p.see(">");
    assert!(!sb.0.join("run/owner.sock").exists());
    p.send("\x04");
    p.exited();

    let out = command(&sb.0, &["web", "status"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("No game is running"), "{out:?}");
    let out = command(&sb.0, &["web", "start"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("set a web password"), "{out:?}");
    std::fs::write(sb.0.join("config.toml"), "[text]\napi_key = \"sk-very-secret\"\n").unwrap();
    let out = command(&sb.0, &["config"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("(hidden)") && !text.contains("very-secret"), "{text}");
}

/// One request, and the reply.
fn http(addr: &str, request: &str) -> Option<String> {
    let mut s = std::net::TcpStream::connect(addr).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(request.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

#[tokio::test(flavor = "multi_thread")]
async fn restarting_keeps_the_process_and_the_sign_in() {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
    let sb = sandbox();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let addr = format!("127.0.0.1:{port}");
    let hash = zinfinite::web::auth::hash_password("correct horse").unwrap();
    std::fs::write(sb.0.join("config.toml"), format!("[web]\nbind = \"{addr}\"\npassword_hash = \"{hash}\"\n"))
        .unwrap();
    let mut p = spawn(&sb.0, &["web"]);
    p.see("listening on");
    let pid = p.child.process_id();
    let body = "password=correct+horse";
    let login = format!(
        "POST /login HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let reply = http(&addr, &login).unwrap();
    let cookie =
        reply.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap().split(';').next().unwrap().to_string();
    let ping = format!("GET /ping HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n");
    let run = || {
        http(&addr, &ping).filter(|r| r.starts_with("HTTP/1.1 200")).and_then(|r| r.lines().last().map(String::from))
    };
    let before = run().unwrap();

    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request.headers_mut().insert("Origin", format!("http://{addr}").parse().unwrap());
    request.headers_mut().insert("Cookie", cookie.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    for m in [r#"{"t":"resize","cols":80,"rows":24}"#, r#"{"t":"reboot"}"#] {
        ws.send(Message::Text(m.into())).await.unwrap();
    }
    until(|| "a new run that knows the browser".into(), || run().is_some_and(|now| now != before));
    assert!(p.child.try_wait().unwrap().is_none(), "the same process, {pid:?}, in the same terminal");
    assert!(!sb.0.join("run/signed-in").exists());
    p.send("\x03");
    p.exited();
}
