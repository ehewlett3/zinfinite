//! Starting the owner afresh from the browser: finish writing, then become the program as it is on disk now.
//! The process keeps its number and its terminal, browsers stay signed in, and the engine reopens its game.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static ASKED: AtomicBool = AtomicBool::new(false);
static KEPT: Mutex<Option<SignedIn>> = Mutex::new(None);
static BOOT: OnceLock<String> = OnceLock::new();
static EXE: OnceLock<PathBuf> = OnceLock::new();

/// Browser sessions and their ages in seconds. They hold only for the password they were made with.
#[derive(Default, Serialize, Deserialize)]
pub struct SignedIn {
    pub password_hash: String,
    pub sessions: Vec<(String, u64)>,
}

/// Which run of the program this is, so that a page can tell when the new one is up.
pub fn boot_id() -> &'static str {
    BOOT.get_or_init(|| crate::random_hex(8))
}
/// Where this program came from. Asked early: once it has been rebuilt, the system calls the old one deleted.
pub fn exe() -> &'static PathBuf {
    EXE.get_or_init(|| {
        let p = std::env::current_exe().unwrap_or_default();
        PathBuf::from(p.to_string_lossy().trim_end_matches(" (deleted)"))
    })
}

/// Keeps browsers signed in from one web server to the next.
pub fn keep(signed_in: Option<SignedIn>) {
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = signed_in;
}
pub fn ask(signed_in: Option<SignedIn>) {
    keep(signed_in);
    ASKED.store(true, Ordering::SeqCst);
}
/// Sessions carried over, once, if the password is still the same.
pub fn take_signed_in(password_hash: &str) -> Vec<(String, u64)> {
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner()).take();
    kept.filter(|k| k.password_hash == password_hash).map(|k| k.sessions).unwrap_or_default()
}

#[cfg(unix)]
pub use anew::{become_new, pick_up};
/// Windows has no way for a program to turn into another, so its browsers aren't offered this.
#[cfg(not(unix))]
pub fn become_new() {}

#[cfg(unix)]
mod anew {
    use super::*;
    use crate::owner::runtime::Paths;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;

    fn file() -> std::io::Result<PathBuf> {
        Ok(Paths::find()?.dir.join("signed-in"))
    }
    /// At the start of a run that follows another: picks up what the last one left.
    pub fn pick_up() {
        let Ok(f) = file() else { return };
        let kept = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let _ = std::fs::remove_file(&f);
        *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = kept;
    }
    fn put_down() -> std::io::Result<()> {
        let Some(kept) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).take() else { return Ok(()) };
        let f = file()?;
        let _ = std::fs::remove_file(&f);
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(f)?;
        out.write_all(&serde_json::to_vec(&kept)?)
    }

    /// Called last of all, when everything has been written and let go. Returns only if there is nothing to do,
    /// or if it can't be done.
    pub fn become_new() {
        if !ASKED.load(Ordering::SeqCst) {
            return;
        }
        if let Err(e) = put_down() {
            eprintln!("zinfinite: browsers will have to sign in again: {e}");
        }
        // The picture server was killed with the runtime. Collect it, or it stays a zombie for as long as we live, and
        // the new run could find its port and graphics memory still taken.
        for _ in 0..60 {
            // SAFETY: only reaps children of this process, all of which are finished with.
            if unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } < 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        // The file may be missing for a moment while it is being rebuilt.
        let mut last = None;
        for _ in 0..40 {
            last = Some(std::process::Command::new(exe()).args(["owner", "--again"]).exec());
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        eprintln!("zinfinite: starting again: {}", last.map(|e| e.to_string()).unwrap_or_default());
    }
}
