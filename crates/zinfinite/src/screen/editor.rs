//! The one input line every client shares: text, cursor and history.

use super::input::Key;
use super::text::one_line;

/// Longest line a player can type.
pub const MAX_INPUT: usize = 1000;
const MAX_HISTORY: usize = 200;

#[derive(Default)]
pub struct Editor {
    text: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    /// Which history entry is showing, and the draft to return to below the newest.
    browsing: Option<usize>,
    draft: String,
}

impl Editor {
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }
    pub fn before_cursor(&self) -> String {
        self.text[..self.cursor].iter().collect()
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn set(&mut self, s: &str) {
        self.text = one_line(s).chars().take(MAX_INPUT).collect();
        self.cursor = self.text.len();
        self.browsing = None;
    }

    /// Inserts typed or pasted text at the cursor. Newlines become spaces.
    pub fn insert(&mut self, s: &str) {
        let s = one_line(&s.replace("\r\n", "\n"));
        for c in s.chars() {
            if self.text.len() >= MAX_INPUT {
                break;
            }
            self.text.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    /// Takes the line for sending and remembers it.
    pub fn submit(&mut self) -> String {
        let line = self.text();
        self.remember(&line);
        self.take()
    }

    /// Takes the line for sending and forgets it.
    pub fn take(&mut self) -> String {
        let line = self.text();
        self.text.clear();
        self.cursor = 0;
        self.browsing = None;
        line
    }

    pub fn remember(&mut self, line: &str) {
        if !line.trim().is_empty() && self.history.last().is_none_or(|l| l != line) {
            self.history.push(line.to_string());
            if self.history.len() > MAX_HISTORY {
                self.history.remove(0);
            }
        }
    }

    fn word_left(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && !self.text[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && self.text[i - 1].is_alphanumeric() {
            i -= 1;
        }
        i
    }
    fn word_right(&self) -> usize {
        let mut i = self.cursor;
        while i < self.text.len() && !self.text[i].is_alphanumeric() {
            i += 1;
        }
        while i < self.text.len() && self.text[i].is_alphanumeric() {
            i += 1;
        }
        i
    }
    fn delete(&mut self, from: usize, to: usize) {
        self.text.drain(from..to);
        self.cursor = from;
    }

    fn recall(&mut self, older: bool) {
        let next = match (self.browsing, older) {
            (None, true) if !self.history.is_empty() => {
                self.draft = self.text();
                Some(self.history.len() - 1)
            }
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) if i + 1 < self.history.len() => Some(i + 1),
            (Some(_), false) => None,
            (None, _) => return,
        };
        let shown = next.map_or_else(|| self.draft.clone(), |i| self.history[i].clone());
        self.set(&shown);
        self.browsing = next;
    }

    /// Applies one editing key. Enter, leaving and scrolling are handled by the caller.
    pub fn key(&mut self, key: Key, ctrl: bool, alt: bool) {
        let end = self.text.len();
        match key {
            Key::Char(c) if ctrl => match c.to_ascii_lowercase() {
                'a' => self.cursor = 0,
                'e' => self.cursor = end,
                'b' => self.cursor = self.cursor.saturating_sub(1),
                'f' => self.cursor = (self.cursor + 1).min(end),
                'u' => self.delete(0, self.cursor),
                'k' => self.delete(self.cursor, end),
                'w' => {
                    // Unix word rubout: back to the previous space.
                    let mut i = self.cursor;
                    while i > 0 && self.text[i - 1] == ' ' {
                        i -= 1;
                    }
                    while i > 0 && self.text[i - 1] != ' ' {
                        i -= 1;
                    }
                    self.delete(i, self.cursor);
                }
                'h' => self.key(Key::Backspace, false, false),
                'd' if self.cursor < end => self.delete(self.cursor, self.cursor + 1),
                'p' => self.recall(true),
                'n' => self.recall(false),
                _ => {}
            },
            Key::Char(c) if alt => match c {
                'b' => self.cursor = self.word_left(),
                'f' => self.cursor = self.word_right(),
                'd' => self.delete(self.cursor, self.word_right()),
                _ => {}
            },
            Key::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            Key::Backspace if alt || ctrl => self.delete(self.word_left(), self.cursor),
            Key::Backspace if self.cursor > 0 => self.delete(self.cursor - 1, self.cursor),
            Key::Delete if self.cursor < end => self.delete(self.cursor, self.cursor + 1),
            Key::Left if ctrl || alt => self.cursor = self.word_left(),
            Key::Right if ctrl || alt => self.cursor = self.word_right(),
            Key::Left => self.cursor = self.cursor.saturating_sub(1),
            Key::Right => self.cursor = (self.cursor + 1).min(end),
            Key::Home => self.cursor = 0,
            Key::End => self.cursor = end,
            Key::Up => self.recall(true),
            Key::Down => self.recall(false),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctrl(e: &mut Editor, c: char) {
        e.key(Key::Char(c), true, false);
    }

    #[test]
    fn editing_and_history() {
        let mut e = Editor::default();
        e.insert("open the\nred door");
        assert_eq!(e.text(), "open the red door");
        ctrl(&mut e, 'w');
        assert_eq!(e.text(), "open the red ");
        e.key(Key::Left, true, false);
        ctrl(&mut e, 'k');
        assert_eq!(e.text(), "open the ");
        ctrl(&mut e, 'a');
        e.key(Key::Right, false, true);
        ctrl(&mut e, 'u');
        assert_eq!(e.text(), " the ");
        e.submit();
        e.insert("dra");
        e.key(Key::Up, false, false);
        assert_eq!(e.text(), " the ");
        e.key(Key::Down, false, false);
        assert_eq!(e.text(), "dra");
    }
}
