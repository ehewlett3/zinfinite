//! Luna through a pretend Codex: chosen in `/config`, left again, and refused when it would be charged to a key.
#![cfg(unix)]

use base64::Engine;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

const CODEX: &str = r#"#!/usr/bin/env python3
import json, os, sys
def say(**v): print(json.dumps(v), flush=True)
assert "OPENAI_API_KEY" not in os.environ
for l in sys.stdin:
    m = json.loads(l); i, k = m.get("id"), m.get("method")
    if k == "initialize": say(id=i, result={})
    elif k == "account/read": say(id=i, result={"account": {"type": "ACCOUNT"}})
    elif k == "account/rateLimits/read":
        say(id=i, result={"rateLimits": {"primary": {"usedPercent": USED}, "secondary": None}})
    elif k == "thread/start":
        assert m["params"]["ephemeral"] and m["params"]["sandbox"] == "read-only"
        say(id=i, result={"thread": {"id": "t"}})
    elif k == "turn/start":
        say(id=i, result={})
        if "no lettering" in m["params"]["input"][0]["text"]:
            assert "image_generation" not in sys.argv
            say(method="item/completed", params={"threadId": "t", "item": {"type": "imageGeneration", "result": "PICTURE"}})
            continue
        assert "image_generation" in sys.argv
        # A question for a human, which must be turned down and not waited for.
        say(id=99, method="item/tool/requestUserInput", params={"threadId": "t"})
        assert "error" in json.loads(sys.stdin.readline())
        for d in ['{"rea', 'dy": true}']: say(method="item/agentMessage/delta", params={"threadId": "t", "delta": d})
        say(method="turn/completed", params={"threadId": "t", "turn": {"status": "completed"}})
"#;

/// Another text AI, which only ever says that it is ready.
fn service() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut buf = [0; 8192];
            let _ = s.read(&mut buf);
            let body = r#"{"choices": [{"message": {"content": "{\"ready\": true}"}}]}"#;
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    at
}

fn play(dir: &Path, account: &str, lines: &str) -> (String, String) {
    run(dir, account, 5, &["play"], lines)
}
fn run(dir: &Path, account: &str, used: u32, args: &[&str], lines: &str) -> (String, String) {
    std::fs::create_dir_all(dir).unwrap();
    let codex = dir.join("codex");
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbImage::new(1600, 1200).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let fake = CODEX.replace("ACCOUNT", account).replace("USED", &used.to_string()).replace("PICTURE", &png);
    std::fs::write(&codex, fake).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = dir.join("config.toml");
    if !config.exists() {
        std::fs::write(
        &config,
        format!("[text]\nbase_url = \"{}\"\nmodel = \"mine\"\napi_key = \"sk-mine\"\n[pictures]\nchosen = true\nmode = \"off\"\n", service()),
    )
    .unwrap();
    }
    let mut p = Command::new(env!("CARGO_BIN_EXE_zinfinite"))
        .args(args)
        .env("ZINFINITE_DATA", dir.join("data"))
        .env("ZINFINITE_CONFIG", &config)
        .env("OPENAI_API_KEY", "not to be used")
        .env("PATH", format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(lines.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    (String::from_utf8_lossy(&out.stdout).into(), std::fs::read_to_string(config).unwrap())
}

#[test]
fn luna_is_chosen_and_the_old_service_kept() {
    let dir = std::env::temp_dir().join(format!("zi-luna-{}", std::process::id()));
    let (said, saved) = play(&dir.join("a"), "chatgpt", "/config text\nluna\n/config text\n\n");
    assert!(
        said.contains("told by gpt-6-luna on your ChatGPT plan") && said.contains("BACK returns to mine"),
        "{said}"
    );
    assert!(saved.contains("codex-cli") && saved.contains("sk-mine") && saved.contains("[text.before]"), "{saved}");
    let (said, saved) = play(&dir.join("c"), "chatgpt", "/config text\nluna\n/config text\nback\n");
    assert!(said.contains("told by mine"), "{said}");
    assert!(!saved.contains("codex-cli") && saved.contains("sk-mine") && !saved.contains("before"), "{saved}");
    let (said, saved) = play(&dir.join("b"), "apiKey", "/config text\nluna\n");
    assert!(said.contains("signed in with an API key"), "{said}");
    assert!(!saved.contains("codex-cli"), "{saved}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn codex_draws_what_is_asked_for_and_never_beyond_the_plan() {
    let dir = std::env::temp_dir().join(format!("zi-draw-{}", std::process::id()));
    let (said, saved) = run(&dir, "chatgpt", 5, &["play"], "/config pictures\ncodex\n");
    assert!(said.contains("drawn by Codex on your ChatGPT plan; of places, none"), "{said}");
    assert!(saved.contains("illustrate = \"codex\"") && saved.contains("mode = \"ask\""), "{saved}");
    run(&dir, "chatgpt", 5, &["images", "--count", "1"], "");
    let made = || std::fs::read_dir(dir.join("data/picture-tests")).unwrap().flatten().map(|f| f.path()).next();
    let file = made().expect("a picture");
    assert_eq!(image::image_dimensions(&file).unwrap(), (1024, 768));
    std::fs::remove_file(file).unwrap();
    run(&dir, "chatgpt", 100, &["images", "--count", "1"], "");
    assert!(made().is_none(), "nothing is drawn once the allowance is gone");
    let (_, saved) = run(&dir, "chatgpt", 5, &["play"], "/config pictures\noff\n");
    assert!(saved.contains("illustrate = \"\""), "{saved}");
    let _ = std::fs::remove_dir_all(dir);
}
