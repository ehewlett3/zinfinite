//! Turns a client's buffer into the ANSI bytes that bring its terminal up to date.
//! ratatui's `Terminal` wants to interrogate a real tty, which the owner does not have,
//! so the diffing is done here and only its crossterm cell writer is borrowed.

use super::model::Screen;
use super::view::View;
use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Rect};
use std::io::Write;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct Painter {
    shown: Buffer,
    cursor: Option<Position>,
}

impl Painter {
    /// Bytes to send, or `None` if the terminal is already correct. `full` rewrites
    /// every cell, for a client that has just joined or has missed frames.
    pub fn paint(&mut self, view: &mut View, screen: &Screen, full: bool) -> Option<Vec<u8>> {
        let (w, h) = view.size();
        let area = Rect::new(0, 0, w, h);
        let mut next = Buffer::empty(area);
        let cursor = view.render(screen, &mut next);
        let resized = self.shown.area != area;
        let full = full || resized;
        let cells: Vec<(u16, u16, &Cell)> = if full { every_cell(&next) } else { self.shown.diff(&next) };
        if cells.is_empty() && cursor == self.cursor {
            return None;
        }
        // Synchronized update, so a repaint is never seen half done.
        let mut out = b"\x1b[?2026h\x1b[?25l".to_vec();
        if resized {
            out.extend_from_slice(b"\x1b[0m\x1b[2J");
        }
        // Writing into a Vec cannot fail.
        let _ = CrosstermBackend::new(&mut out).draw(cells.into_iter());
        if let Some(p) = cursor {
            let _ = write!(out, "\x1b[{};{}H\x1b[?25h", p.y + 1, p.x + 1);
        }
        out.extend_from_slice(b"\x1b[?2026l");
        self.shown = next;
        self.cursor = cursor;
        Some(out)
    }
}

/// Every cell except the ones hidden under a double-width character.
fn every_cell(buf: &Buffer) -> Vec<(u16, u16, &Cell)> {
    let mut skip = 0usize;
    let mut out = Vec::with_capacity(buf.content.len());
    for (i, cell) in buf.content.iter().enumerate() {
        let (x, y) = buf.pos_of(i);
        if x == 0 {
            skip = 0;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        skip = cell.symbol().width().saturating_sub(1);
        out.push((x, y, cell));
    }
    out
}
