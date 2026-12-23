//! Finding the owner, and starting one when there is none.

use super::runtime::{self, Paths};
use anyhow::{Context, Result, bail};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::net::UnixStream;
use zi_engine::config::Config;

const START_WAIT: Duration = Duration::from_secs(10);

/// The running owner, if there is one.
pub async fn connect(paths: &Paths) -> Option<UnixStream> {
    let stream = UnixStream::connect(&paths.socket).await.ok()?;
    runtime::check_peer(&stream).ok()?;
    Some(stream)
}

/// Starts a detached owner that outlives this terminal and any SSH session.
fn launch(cfg: &Config) -> Result<std::process::Child> {
    std::fs::create_dir_all(&cfg.data_dir).with_context(|| format!("creating {}", cfg.data_dir.display()))?;
    let log = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(cfg.data_dir.join("owner.log"))?;
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("owner").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    // SAFETY: setsid is async-signal-safe and runs in the child before exec.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command.spawn().context("starting the background game process")
}

/// Connects, starting an owner first if necessary. The owner's own `flock` decides which
/// of several racing starters survives; all clients then find that one.
pub async fn connect_or_start(cfg: &Config, paths: &Paths) -> Result<UnixStream> {
    if let Some(s) = connect(paths).await {
        return Ok(s);
    }
    let deadline = Instant::now() + START_WAIT;
    let mut child = launch(cfg)?;
    loop {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(s) = connect(paths).await {
            // Collect the child if it lost the election and has already gone.
            let _ = child.try_wait();
            return Ok(s);
        }
        if let Some(status) = child.try_wait()? {
            // Lost to an owner that was still shutting down: try again.
            if status.success() && Instant::now() < deadline {
                child = launch(cfg)?;
                continue;
            }
            bail!("the game process stopped ({status}); see {}", cfg.data_dir.join("owner.log").display());
        }
        if Instant::now() > deadline {
            bail!("the game process did not answer; see {}", cfg.data_dir.join("owner.log").display());
        }
    }
}
