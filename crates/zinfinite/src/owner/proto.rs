//! What a terminal client and the owner say to each other over the private socket:
//! `u32` length, one kind byte, payload. Messages are JSON; screen output is raw bytes.

use crate::screen::input::Input;
use crate::screen::theme::Depth;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Bumped whenever the protocol changes incompatibly.
pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_PACKET: usize = 8 * 1024 * 1024;
pub const MAX_COLS: u16 = 500;
pub const MAX_ROWS: u16 = 300;

const KIND_JSON: u8 = 0;
const KIND_OUTPUT: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    WebStart,
    WebStop,
    WebStatus,
    /// Finish writing and exit.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        version: u32,
        build: String,
        cols: u16,
        rows: u16,
        depth: Depth,
        config_file: String,
    },
    /// A one-shot request from `zinfinite web start` and friends. No `Hello` first.
    Control {
        version: u32,
        action: Control,
    },
    Input(Input),
    Resize {
        cols: u16,
        rows: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OwnerMsg {
    Welcome {
        version: u32,
        build: String,
        pid: u32,
    },
    Refused {
        reason: String,
    },
    /// Restore the terminal and exit.
    Bye {
        reason: String,
    },
    Reply {
        ok: bool,
        message: String,
    },
    /// Terminal bytes; travels as its own packet kind, not as JSON.
    #[serde(skip)]
    Output(Vec<u8>),
}

async fn write_packet(w: &mut (impl AsyncWrite + Unpin), kind: u8, body: &[u8]) -> io::Result<()> {
    let mut head = [0; 5];
    head[..4].copy_from_slice(&(body.len() as u32).to_be_bytes());
    head[4] = kind;
    w.write_all(&head).await?;
    w.write_all(body).await?;
    w.flush().await
}

/// `Ok(None)` on a clean end of stream. Not cancel safe: give each reader its own task.
async fn read_packet(r: &mut (impl AsyncRead + Unpin), max: usize) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0; 5];
    match r.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if len > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "packet too large"));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    Ok(Some((head[4], body)))
}

fn json<T: DeserializeOwned>(body: &[u8]) -> io::Result<T> {
    serde_json::from_slice(body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub async fn send_client(w: &mut (impl AsyncWrite + Unpin), m: &ClientMsg) -> io::Result<()> {
    write_packet(w, KIND_JSON, &serde_json::to_vec(m)?).await
}

pub async fn recv_client(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<ClientMsg>> {
    // Clients only ever send small messages (a paste is capped well below this).
    match read_packet(r, 64 * 1024).await? {
        Some((KIND_JSON, body)) => json(&body).map(Some),
        Some(_) => Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected packet")),
        None => Ok(None),
    }
}

pub async fn send_owner(w: &mut (impl AsyncWrite + Unpin), m: &OwnerMsg) -> io::Result<()> {
    match m {
        OwnerMsg::Output(bytes) => write_packet(w, KIND_OUTPUT, bytes).await,
        m => write_packet(w, KIND_JSON, &serde_json::to_vec(m)?).await,
    }
}

pub async fn recv_owner(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<OwnerMsg>> {
    match read_packet(r, MAX_PACKET).await? {
        Some((KIND_OUTPUT, body)) => Ok(Some(OwnerMsg::Output(body))),
        Some((_, body)) => json(&body).map(Some),
        None => Ok(None),
    }
}
