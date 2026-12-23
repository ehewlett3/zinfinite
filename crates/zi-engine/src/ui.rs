//! The contract between the engine and whatever displays it.
//!
//! The front end sends [`Cmd`]s and receives [`UiEvent`]s. It never sees game state, and the
//! engine never knows how wide a screen is. Every connected terminal or browser is drawn from
//! the same stream of events, which is what keeps them mirrors of each other.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::sync::mpsc;

/// How a block of text should look. Colour is the theme's business; these are roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// The adventure's name on the title screen, `**** You have died ****` and the like.
    Title,
    /// A room name, printed bold on its own line above its description.
    Room,
    /// Ordinary story text.
    Text,
    /// What the player typed. The text does not include the `>`; the front end draws it.
    Echo,
    /// `[Agility: needed 19, rolled 24. Success.]`
    Roll,
    /// The program talking, not the story: errors, help, save notices.
    Notice,
    /// Preformatted: keep line breaks and spacing, never re-wrap (the /stats sheet).
    Sheet,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum UiEvent {
    /// Forget the scrollback and start with an empty screen.
    Clear,
    /// One finished paragraph (it may contain `\n\n` between paragraphs).
    Block {
        style: Style,
        text: String,
    },
    /// Text that arrives a few words at a time. Exactly one stream is open at once.
    StreamStart {
        style: Style,
    },
    StreamDelta {
        text: String,
    },
    StreamEnd,
    /// The reverse-video line. `left` is the room, `right` is "HP 12/14  Score 5  Moves 9".
    Status {
        left: String,
        right: String,
    },
    /// `Some("...")` while the engine is working; input is still editable but Enter waits.
    Busy {
        what: Option<String>,
    },
    /// The picture for the pane beside the terminal. `None` clears it. `path` is a file on disk.
    /// `asked`: it answers `/illustrate`, so a terminal, which has no such pane, shows it too.
    Picture {
        path: Option<PathBuf>,
        caption: String,
        asked: bool,
    },
    /// The places seen so far, as JSON of `zi_core::map::Map`, for browsers to draw. `None` on the title screen.
    Map {
        json: Option<String>,
    },
    /// "white", "green", "amber" or "blue".
    Theme {
        name: String,
    },
    /// While on, what is typed may be a key: hide it, and keep it out of the history.
    Private {
        on: bool,
    },
    /// Who may reach the browser interface has changed in the config: start it again accordingly.
    Network,
    /// Put this text on the input line (after a failed turn, so nothing typed is lost).
    Refill {
        text: String,
    },
    /// A [`Cmd::Line`] has been dealt with completely and the next one may be sent.
    Ready,
    /// The player asked to leave (`/quit`). Close this client; the game stays saved.
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    /// The player pressed Enter on this line. It may be empty.
    Line(String),
    /// How many browsers can currently see pictures. None are drawn while this is zero.
    PictureViewers(usize),
    /// The program is ending. Finish what is being written and stop.
    Shutdown,
    /// The same, but the next run is to open the game that is open now.
    Reboot,
}

/// A running game session (title screen, then a game). Dropping `tx` ends it.
pub struct SessionHandle {
    pub tx: mpsc::Sender<Cmd>,
    pub rx: mpsc::Receiver<UiEvent>,
}
