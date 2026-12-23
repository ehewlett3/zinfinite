//! Running as the owner: hold the lock, serve the socket, and shut down cleanly.

use super::hub::{self, Attach, HubHandle, HubMsg, HubOptions, ToClient};
use super::proto::{ClientMsg, Control, OwnerMsg, PROTOCOL_VERSION, recv_client, send_owner};
use super::runtime;
#[cfg(unix)]
pub use alone::run;
use anyhow::{Context, Result};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::task::JoinHandle;
use zi_engine::config::Config;

const HELLO_WAIT: Duration = Duration::from_secs(10);

/// Starts the engine and the hub, and the web interface if it is wanted or the config opens it to the network.
/// With `web`, that it can't be started is an error.
pub async fn start(cfg: Config, idle_exit: Option<Duration>, web: bool) -> Result<(HubHandle, JoinHandle<()>)> {
    let options = HubOptions { theme: cfg.play.theme.clone(), config_file: cfg.config_file.clone(), idle_exit };
    let shared = !cfg.web.network.is_empty() && !cfg.web.password_hash.is_empty();
    let (hub, done) = hub::start(zi_engine::session::spawn(cfg), options);
    if web || shared {
        let (ok, message) = hub.control(Control::WebStart).await;
        // Over a game being played in this very terminal, it would only be in the way.
        if web || idle_exit.is_some() {
            eprintln!("{message}");
        }
        if !ok && web {
            hub.send(HubMsg::Shutdown(message.clone())).await;
            let _ = done.await;
            anyhow::bail!("{message}");
        }
    }
    Ok((hub, done))
}

/// The owner on its own, with no terminal: reached through a socket that only this user can open.
#[cfg(unix)]
mod alone {
    use super::*;
    use crate::owner::runtime::{OwnerLock, Paths};
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::UnixListener;
    use tokio::signal::unix::{SignalKind, signal};

    const IDLE_EXIT: Duration = Duration::from_secs(600);

    /// Runs as the owner until idle or told to stop. With `web`, starts the web interface
    /// first and reports whether it could.
    pub async fn run(cfg: Config, paths: Paths, lock: OwnerLock, web: bool) -> Result<()> {
        // Only the lock holder may replace a socket left behind by a dead owner.
        let _ = std::fs::remove_file(&paths.socket);
        let listener =
            UnixListener::bind(&paths.socket).with_context(|| format!("binding {}", paths.socket.display()))?;
        std::fs::set_permissions(&paths.socket, std::fs::Permissions::from_mode(0o600))?;

        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut hangup = signal(SignalKind::hangup())?;

        let idle = std::env::var("ZINFINITE_IDLE_SECS").ok().and_then(|s| s.parse().ok());
        let config_file = cfg.config_file.clone();
        let idle = idle.map_or(IDLE_EXIT, Duration::from_secs);
        let (hub, mut done) = start(cfg, Some(idle), web).await?;

        loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        let (hub, config_file) = (hub.clone(), config_file.clone());
                        tokio::spawn(async move {
                            if let Err(e) = runtime::check_peer(&stream) {
                                eprintln!("zinfinite: client: {e}");
                            } else if let Err(e) = connection(stream, hub, config_file).await {
                                eprintln!("zinfinite: client: {e:#}");
                            }
                        });
                    }
                    Err(e) => {
                        eprintln!("zinfinite: accept: {e}");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                },
                _ = terminate.recv() => hub.send(HubMsg::Shutdown("The game was stopped.".into())).await,
                _ = interrupt.recv() => hub.send(HubMsg::Shutdown("The game was stopped.".into())).await,
                _ = hangup.recv() => hub.send(HubMsg::Shutdown("The terminal closed.".into())).await,
                _ = &mut done => break,
            }
        }
        let _ = std::fs::remove_file(&paths.socket);
        drop(lock);
        Ok(())
    }
}

/// Serves one end of an in-memory pipe, for `--direct`.
pub async fn bridge(stream: impl AsyncRead + AsyncWrite + Send + 'static, hub: HubHandle, config_file: PathBuf) {
    if let Err(e) = connection(stream, hub, config_file).await {
        eprintln!("zinfinite: client: {e:#}");
    }
}

/// One terminal client, or one control request.
async fn connection(
    stream: impl AsyncRead + AsyncWrite + Send + 'static,
    hub: HubHandle,
    config_file: PathBuf,
) -> Result<()> {
    let (mut read, mut write) = tokio::io::split(stream);
    let first = tokio::time::timeout(HELLO_WAIT, recv_client(&mut read)).await.context("no greeting")??;
    let refuse = |version: u32| OwnerMsg::Refused {
        reason: format!(
            "the running game speaks protocol {PROTOCOL_VERSION}, this program {version}; \
             stop it with `zinfinite stop` and try again"
        ),
    };
    let attach = match first {
        None => return Ok(()),
        Some(ClientMsg::Control { version, action }) => {
            let reply = if version == PROTOCOL_VERSION || action == Control::Stop {
                let (ok, message) = hub.control(action).await;
                OwnerMsg::Reply { ok, message }
            } else {
                refuse(version)
            };
            send_owner(&mut write, &reply).await?;
            return Ok(());
        }
        Some(ClientMsg::Hello { version, build, cols, rows, depth, config_file: theirs }) => {
            if version != PROTOCOL_VERSION {
                send_owner(&mut write, &refuse(version)).await?;
                return Ok(());
            }
            let notice = if build != runtime::build_id() {
                Some("[The running game is an older build. `zinfinite stop`, then start again, to update it.]")
            } else if theirs != config_file.display().to_string() {
                Some("[The running game was started with a different config file.]")
            } else {
                None
            };
            let notice = notice.map(String::from);
            Attach { cols, rows, depth, web: false, notice }
        }
        Some(_) => anyhow::bail!("expected a greeting"),
    };
    let Some((id, mut out)) = hub.attach(attach).await else {
        send_owner(&mut write, &OwnerMsg::Refused { reason: "too many clients".into() }).await?;
        return Ok(());
    };
    let welcome =
        OwnerMsg::Welcome { version: PROTOCOL_VERSION, build: runtime::build_id().into(), pid: std::process::id() };
    send_owner(&mut write, &welcome).await?;

    let writer = tokio::spawn(async move {
        while let Some(m) = out.recv().await {
            let m = match m {
                ToClient::Output(bytes) => OwnerMsg::Output(bytes),
                ToClient::Bye(reason) => OwnerMsg::Bye { reason },
                ToClient::Theme(_) | ToClient::Picture(_) | ToClient::Map(_) => continue,
            };
            let bye = matches!(m, OwnerMsg::Bye { .. });
            if send_owner(&mut write, &m).await.is_err() || bye {
                return;
            }
        }
        let _ = send_owner(&mut write, &OwnerMsg::Bye { reason: "The game has closed.".into() }).await;
    });
    // Reading stays in this task; a dropped SSH connection simply ends the stream.
    while let Ok(Some(m)) = recv_client(&mut read).await {
        match m {
            ClientMsg::Input(input) => hub.send(HubMsg::Input(id, input)).await,
            ClientMsg::Resize { cols, rows } => hub.send(HubMsg::Resize(id, cols, rows)).await,
            _ => break,
        }
    }
    hub.send(HubMsg::Detach(id)).await;
    writer.abort();
    Ok(())
}
