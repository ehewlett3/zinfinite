//! The thin terminal client: raw mode, send keys, write whatever comes back. All the
//! drawing happens in the owner, so this has nothing to get out of step.

use crate::owner::proto::{ClientMsg, OwnerMsg, PROTOCOL_VERSION, recv_owner, send_client};
use crate::owner::runtime;
use crate::screen::input::Input;
use crate::screen::theme::Depth;
use anyhow::{Result, bail};
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use std::io::{IsTerminal, Write};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use zi_engine::config::Config;

/// Puts the terminal back however the client ends, panics included.
struct RawTerminal;

impl RawTerminal {
    fn enter() -> Result<RawTerminal> {
        terminal::enable_raw_mode()?;
        let guard = RawTerminal;
        crossterm::execute!(std::io::stdout(), EnterAlternateScreen, EnableBracketedPaste, EnableMouseCapture)?;
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        Ok(guard)
    }
}

fn restore() {
    let _ = crossterm::execute!(
        std::io::stdout(),
        DisableMouseCapture,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
    let _ = terminal::disable_raw_mode();
}

impl Drop for RawTerminal {
    fn drop(&mut self) {
        restore();
    }
}

/// Reads the keyboard on its own thread; crossterm's reader blocks.
fn keyboard() -> mpsc::Receiver<ClientMsg> {
    let (tx, rx) = mpsc::channel(64);
    std::thread::spawn(move || {
        while !tx.is_closed() {
            match event::poll(Duration::from_millis(100)) {
                Ok(false) => continue,
                Ok(true) => {}
                Err(_) => break,
            }
            let message = match event::read() {
                Ok(Event::Resize(cols, rows)) => ClientMsg::Resize { cols, rows },
                Ok(e) => match Input::from_event(e) {
                    Some(input) => ClientMsg::Input(input),
                    None => continue,
                },
                Err(_) => break,
            };
            if tx.blocking_send(message).is_err() {
                break;
            }
        }
    });
    rx
}

/// Resolves when the system wants this program gone: a `kill`, or the terminal window closing.
#[cfg(unix)]
async fn ended() -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let (mut terminate, mut hangup) = (signal(SignalKind::terminate())?, signal(SignalKind::hangup())?);
    tokio::select! { _ = terminate.recv() => {}, _ = hangup.recv() => {} }
    Ok(())
}
#[cfg(windows)]
async fn ended() -> std::io::Result<()> {
    let mut close = tokio::signal::windows::ctrl_close()?;
    close.recv().await;
    Ok(())
}

/// Runs this terminal against an owner reached through `read` and `write`.
pub async fn run<R, W>(cfg: &Config, mut read: R, mut write: W) -> Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("zinfinite needs a terminal (over SSH, use `ssh -t`)");
    }
    let (cols, rows) = terminal::size()?;
    let hello = ClientMsg::Hello {
        version: PROTOCOL_VERSION,
        build: runtime::build_id().into(),
        cols,
        rows,
        depth: Depth::detect(),
        config_file: cfg.config_file.display().to_string(),
    };
    send_client(&mut write, &hello).await?;
    match recv_owner(&mut read).await? {
        Some(OwnerMsg::Welcome { .. }) => {}
        Some(OwnerMsg::Refused { reason }) => bail!("{reason}"),
        _ => bail!("the game process closed the connection"),
    }

    let (tx, mut from_owner) = mpsc::channel(4);
    tokio::spawn(async move {
        while let Ok(Some(m)) = recv_owner(&mut read).await {
            if tx.send(m).await.is_err() {
                break;
            }
        }
    });
    let ended = ended();
    tokio::pin!(ended);
    let terminal_guard = RawTerminal::enter()?;
    let mut keys = keyboard();
    let goodbye = loop {
        tokio::select! {
            m = from_owner.recv() => match m {
                Some(OwnerMsg::Output(bytes)) => {
                    let mut out = std::io::stdout().lock();
                    if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                        break String::new();
                    }
                }
                Some(OwnerMsg::Bye { reason }) => break reason,
                Some(_) => {}
                None => break "Lost the game process; see owner.log.".into(),
            },
            key = keys.recv() => match key {
                Some(m) => if send_client(&mut write, &m).await.is_err() {
                    break "Lost the game process; see owner.log.".into();
                },
                None => break String::new(),
            },
            _ = &mut ended => break String::new(),
        }
    };
    drop(terminal_guard);
    if !goodbye.is_empty() {
        println!("{goodbye}");
    }
    Ok(())
}
