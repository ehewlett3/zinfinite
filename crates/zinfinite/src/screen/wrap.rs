//! Turns blocks into wrapped rows, caching per block so long scrollbacks stay cheap.

use super::model::Screen;
use super::text::{clip, wrap};
use super::theme::Role;
use super::view::Anchor;
use std::collections::HashMap;
use zi_engine::ui::Style;

pub struct Row {
    pub text: String,
    pub role: Role,
    /// Somebody is already speaking where the row begins.
    pub speaking: bool,
}

struct Cached {
    bytes: usize,
    widths: (usize, usize),
    rows: Vec<Row>,
}

#[derive(Default)]
pub struct WrapCache {
    blocks: HashMap<u64, Cached>,
    gap: Vec<Row>,
}

/// The wrapped scrollback, with where each block's first row landed.
pub struct Layout<'a> {
    pub rows: Vec<&'a Row>,
    starts: Vec<(u64, usize)>,
}

impl Layout<'_> {
    /// The row an anchor refers to; past the end if it names a block not yet written.
    pub fn position(&self, a: Anchor) -> usize {
        match self.starts.binary_search_by_key(&a.block, |s| s.0) {
            Ok(i) => (self.starts[i].1 + a.line).min(self.rows.len()),
            // Trimmed from the front, or still to come.
            Err(i) => self.starts.get(i).map_or(self.rows.len(), |s| s.1),
        }
    }

    pub fn anchor(&self, row: usize) -> Option<Anchor> {
        if row >= self.rows.len() {
            return None;
        }
        let i = self.starts.partition_point(|s| s.1 <= row);
        let (block, start) = *self.starts.get(i.checked_sub(1)?).or_else(|| self.starts.first())?;
        Some(Anchor { block, line: row - start })
    }
}

/// `full` is the terminal's width; prose is held to `column`, preformatted sheets are not.
fn rows_for(style: Style, text: &str, full: usize, column: usize) -> Vec<Row> {
    let width = full.min(column);
    let role = match style {
        Style::Title => Role::Title,
        Style::Room => Role::Room,
        Style::Text => Role::Text,
        Style::Echo => Role::Echo,
        Style::Roll => Role::Roll,
        Style::Notice => Role::Notice,
        Style::Sheet => Role::Sheet,
    };
    let lines = match style {
        Style::Sheet => text.trim_end_matches('\n').split('\n').map(|l| clip(l, full).to_string()).collect(),
        Style::Echo => wrap(&format!("> {text}"), width),
        _ => wrap(text.trim_end_matches('\n'), width),
    };
    let mut speaking = false;
    let mut rows = Vec::with_capacity(lines.len());
    for text in lines {
        // A paragraph that forgets to close its quotation doesn't colour the next.
        speaking &= !text.is_empty();
        let before = speaking;
        if role == Role::Text {
            speaking = speech(&text, before).last().is_some_and(|(_, after)| after);
        }
        rows.push(Row { text, role, speaking: before });
    }
    rows
}

/// Splits a row into pieces, each with whether it is spoken; the marks belong to the speech.
/// A last, empty piece says how the row leaves off.
pub fn speech(text: &str, mut speaking: bool) -> impl Iterator<Item = (&str, bool)> {
    let mut out = vec![];
    let mut from = 0;
    for (i, c) in text.char_indices() {
        let opens = c == '\u{201c}' || c == '"' && !speaking;
        let closes = c == '\u{201d}' || c == '"' && speaking;
        if opens && !speaking {
            out.push((&text[from..i], false));
            (from, speaking) = (i, true);
        } else if closes && speaking {
            let end = i + c.len_utf8();
            out.push((&text[from..end], true));
            (from, speaking) = (end, false);
        }
    }
    out.push((&text[from..], speaking));
    out.push(("", speaking));
    out.into_iter()
}

impl WrapCache {
    pub fn layout(&mut self, screen: &Screen, full: usize, column: usize) -> Layout<'_> {
        if self.gap.is_empty() {
            self.gap.push(Row { text: String::new(), role: Role::Text, speaking: false });
        }
        if self.blocks.len() > screen.blocks.len() + 64 {
            let oldest = screen.blocks.front().map_or(screen.next_id, |b| b.id);
            self.blocks.retain(|id, _| *id >= oldest);
        }
        for b in &screen.blocks {
            let fresh = self.blocks.get(&b.id).is_some_and(|c| c.bytes == b.text.len() && c.widths == (full, column));
            if !fresh {
                let rows = rows_for(b.style, &b.text, full, column);
                self.blocks.insert(b.id, Cached { bytes: b.text.len(), widths: (full, column), rows });
            }
        }
        let mut rows: Vec<&Row> = Vec::new();
        let mut starts = Vec::with_capacity(screen.blocks.len());
        let mut previous = None;
        for b in &screen.blocks {
            // As Infocom did: a blank line between paragraphs, but a command's answer
            // and a room's description sit directly underneath.
            if previous.is_some_and(|p| !matches!(p, Style::Echo | Style::Room)) {
                rows.push(&self.gap[0]);
            }
            previous = Some(b.style);
            starts.push((b.id, rows.len()));
            rows.extend(&self.blocks[&b.id].rows);
        }
        Layout { rows, starts }
    }
}
