//! One browser over a WebSocket: an ordinary hub client whose terminal is xterm.js.
//! Binary frames are terminal output; text frames are small JSON messages both ways.

use crate::owner::hub::{Attach, HubHandle, HubMsg, ToClient};
use crate::screen::input::{ByteParser, Input};
use crate::screen::theme::Depth;
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const PING: Duration = Duration::from_secs(25);
/// A phone that vanished must stop counting as someone looking at pictures.
const SILENCE: Duration = Duration::from_secs(80);
const STALL: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum FromPage {
    Data {
        d: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Wheel {
        up: bool,
    },
    /// The buttons of the page's own small menu.
    Again,
    Menu,
    Reboot,
}

fn parse(text: &str) -> Option<FromPage> {
    serde_json::from_str(text).ok()
}

pub async fn serve(socket: WebSocket, hub: HubHandle) {
    let (mut write, mut read) = socket.split();
    // The page speaks first, with its size.
    let size = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(m)) = read.next().await {
            if let Message::Text(t) = m
                && let Some(FromPage::Resize { cols, rows }) = parse(&t)
            {
                return Some((cols, rows));
            }
        }
        None
    })
    .await;
    let Ok(Some((cols, rows))) = size else { return };
    let attach = Attach { cols, rows, depth: Depth::True, web: true, notice: None };
    let Some((id, out)) = hub.attach(attach).await else { return };

    // Writing has its own task so a slow link never stops keystrokes being read.
    let (ping_tx, ping_rx) = mpsc::channel(1);
    let writer = tokio::spawn(async move {
        let mut out = out;
        let mut pings = ping_rx;
        loop {
            let (message, last) = tokio::select! {
                m = out.recv() => match m {
                    Some(ToClient::Output(bytes)) => (Message::Binary(bytes.into()), false),
                    Some(ToClient::Theme(name)) => (text(json!({"t": "theme", "name": name})), false),
                    Some(ToClient::Picture(p)) => {
                        let (id, caption) = p.unzip();
                        (text(json!({"t": "picture", "id": id, "caption": caption})), false)
                    }
                    Some(ToClient::Map(json)) => {
                        let map = json.and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok());
                        (text(json!({"t": "map", "map": map})), false)
                    }
                    Some(ToClient::Bye(reason)) => (text(json!({"t": "bye", "reason": reason})), true),
                    None => break,
                },
                Some(()) = pings.recv() => (Message::Ping(Vec::new().into()), false),
            };
            let sent = tokio::time::timeout(STALL, write.send(message)).await;
            if !matches!(sent, Ok(Ok(()))) || last {
                break;
            }
        }
        let _ = write.close().await;
    });

    let mut parser = ByteParser::default();
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval(PING);
    loop {
        tokio::select! {
            m = read.next() => {
                let Some(Ok(m)) = m else { break };
                heard = Instant::now();
                let Message::Text(t) = m else { continue };
                match parse(&t) {
                    Some(FromPage::Data { d }) => {
                        for input in parser.parse(&d) {
                            hub.send(HubMsg::Input(id, input)).await;
                        }
                    }
                    Some(FromPage::Resize { cols, rows }) => hub.send(HubMsg::Resize(id, cols, rows)).await,
                    Some(FromPage::Wheel { up }) => hub.send(HubMsg::Input(id, Input::Scroll { up })).await,
                    Some(FromPage::Again) => hub.send(HubMsg::Say(id, "/restart")).await,
                    Some(FromPage::Menu) => hub.send(HubMsg::Say(id, "/menu")).await,
                    Some(FromPage::Reboot) => hub.send(HubMsg::Reboot).await,
                    None => {}
                }
            }
            _ = ping.tick() => {
                if writer.is_finished() || heard.elapsed() > SILENCE {
                    break;
                }
                let _ = ping_tx.try_send(());
            }
        }
    }
    hub.send(HubMsg::Detach(id)).await;
    // The hub dropping our queue ends the writer once it has flushed any goodbye.
    let _ = tokio::time::timeout(Duration::from_secs(5), writer).await;
}

fn text(v: serde_json::Value) -> Message {
    Message::Text(v.to_string().into())
}
