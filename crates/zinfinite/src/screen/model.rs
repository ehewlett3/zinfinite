//! What is on the screen, independent of any one terminal's size.

use super::editor::Editor;
use super::text::{one_line, sanitize};
use std::collections::VecDeque;
use std::path::PathBuf;
use zi_engine::ui::{Style, UiEvent};

/// Paragraphs of scrollback kept.
const MAX_BLOCKS: usize = 1000;
/// A runaway stream stops growing here.
const MAX_BLOCK_BYTES: usize = 64 * 1024;

pub struct Block {
    /// Never reused, so scroll positions can name a block.
    pub id: u64,
    pub style: Style,
    pub text: String,
}

#[derive(Clone)]
pub struct Picture {
    /// Opaque: the only name the browser ever learns for the file.
    pub id: String,
    pub path: PathBuf,
    pub caption: String,
}

#[derive(Default)]
pub struct Screen {
    pub blocks: VecDeque<Block>,
    pub next_id: u64,
    /// The id of the block still receiving a stream.
    open: Option<u64>,
    pub status_left: String,
    pub status_right: String,
    pub editor: Editor,
    pub busy: Option<String>,
    /// What is typed may be a key: it is masked, and not remembered.
    pub private: bool,
    /// A line entered while busy, waiting its turn, and who typed it.
    pub queued: Option<(u64, String)>,
    pub theme: String,
    pub picture: Option<Picture>,
    /// JSON for browsers; terminals have `/map`.
    pub map: Option<String>,
    /// Animates the dots after the busy text.
    pub ticks: usize,
}

impl Screen {
    pub fn new(theme: &str) -> Self {
        Self { theme: theme.to_string(), ..Default::default() }
    }

    fn push(&mut self, style: Style, text: String) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.blocks.push_back(Block { id, style, text });
        while self.blocks.len() > MAX_BLOCKS {
            self.blocks.pop_front();
        }
        id
    }

    /// The line as it may be shown.
    pub fn shown(&self, line: &str) -> String {
        if self.private { zi_engine::setup::masked(line) } else { line.into() }
    }

    /// Applies an engine event. `Quit` is about one client, so the owner handles it.
    pub fn apply(&mut self, event: UiEvent) {
        match event {
            UiEvent::Ready | UiEvent::Network => {}
            UiEvent::Clear => {
                self.blocks.clear();
                self.open = None;
            }
            UiEvent::Block { style, text } => {
                self.open = None;
                self.push(style, sanitize(&text));
            }
            UiEvent::StreamStart { style } => self.open = Some(self.push(style, String::new())),
            UiEvent::StreamDelta { text } => {
                let open = self.open;
                if let Some(b) = self.blocks.iter_mut().rev().find(|b| Some(b.id) == open)
                    && b.text.len() < MAX_BLOCK_BYTES
                {
                    b.text.push_str(&sanitize(&text));
                }
            }
            UiEvent::StreamEnd => self.open = None,
            UiEvent::Status { left, right } => {
                self.status_left = one_line(&left);
                self.status_right = one_line(&right);
            }
            UiEvent::Busy { what } => self.busy = what.map(|w| one_line(&w)),
            UiEvent::Picture { path, caption, .. } => {
                self.picture =
                    path.map(|path| Picture { id: crate::random_hex(16), path, caption: one_line(&caption) });
            }
            UiEvent::Map { json } => self.map = json,
            UiEvent::Theme { name } => self.theme = one_line(&name),
            UiEvent::Private { on } => self.private = on,
            UiEvent::Refill { text } => {
                // Whatever was waiting behind the failed turn is not sent blind.
                if let Some((_, line)) = self.queued.take() {
                    self.editor.remember(&line);
                }
                if self.editor.is_empty() {
                    self.editor.set(&text);
                } else {
                    self.editor.remember(&one_line(&text));
                }
            }
            UiEvent::Quit => {}
        }
    }
}
