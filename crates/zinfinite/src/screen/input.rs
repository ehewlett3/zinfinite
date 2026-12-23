//! Keystrokes in one form, whether they come from a real terminal (crossterm events) or
//! from xterm.js (the bytes a terminal would have sent).

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use serde::{Deserialize, Serialize};

/// Longest paste kept; the input line is shorter still.
const MAX_PASTE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Input {
    Key { key: Key, ctrl: bool, alt: bool },
    Paste(String),
    Scroll { up: bool },
}

impl Input {
    pub fn key(key: Key) -> Self {
        Input::Key { key, ctrl: false, alt: false }
    }
    pub fn ctrl(c: char) -> Self {
        Input::Key { key: Key::Char(c), ctrl: true, alt: false }
    }

    pub fn from_event(event: Event) -> Option<Input> {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                let key = match k.code {
                    KeyCode::Char(c) => Key::Char(c),
                    KeyCode::Enter => Key::Enter,
                    KeyCode::Backspace => Key::Backspace,
                    KeyCode::Delete => Key::Delete,
                    KeyCode::Left => Key::Left,
                    KeyCode::Right => Key::Right,
                    KeyCode::Up => Key::Up,
                    KeyCode::Down => Key::Down,
                    KeyCode::Home => Key::Home,
                    KeyCode::End => Key::End,
                    KeyCode::PageUp => Key::PageUp,
                    KeyCode::PageDown => Key::PageDown,
                    _ => Key::Other,
                };
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                let alt = k.modifiers.contains(KeyModifiers::ALT);
                Some(Input::Key { key, ctrl, alt })
            }
            Event::Paste(s) => Some(Input::Paste(s.chars().take(MAX_PASTE).collect())),
            Event::Mouse(m) => match m.kind {
                MouseEventKind::ScrollUp => Some(Input::Scroll { up: true }),
                MouseEventKind::ScrollDown => Some(Input::Scroll { up: false }),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Parses terminal input bytes. Keeps state only for a paste split across messages:
/// xterm.js always delivers one escape sequence in one piece.
#[derive(Default)]
pub struct ByteParser {
    paste: Option<String>,
}

impl ByteParser {
    pub fn parse(&mut self, mut s: &str) -> Vec<Input> {
        let mut out = Vec::new();
        while !s.is_empty() {
            if let Some(buf) = &mut self.paste {
                let (body, rest) = match s.split_once("\x1b[201~") {
                    Some((b, r)) => (b, Some(r)),
                    None => (s, None),
                };
                buf.extend(body.chars().take(MAX_PASTE.saturating_sub(buf.len())));
                let Some(rest) = rest else { break };
                out.push(Input::Paste(self.paste.take().unwrap_or_default()));
                s = rest;
                continue;
            }
            if let Some(rest) = s.strip_prefix("\x1b[200~") {
                self.paste = Some(String::new());
                s = rest;
                continue;
            }
            let mut chars = s.chars();
            let c = chars.next().unwrap_or('\0');
            s = chars.as_str();
            match c {
                '\x1b' => s = escape(s, &mut out),
                '\r' | '\n' => out.push(Input::key(Key::Enter)),
                '\x7f' | '\x08' => out.push(Input::key(Key::Backspace)),
                '\x01'..='\x1a' => out.push(Input::ctrl((b'a' + c as u8 - 1) as char)),
                c if c.is_control() => {}
                c => out.push(Input::key(Key::Char(c))),
            }
        }
        out
    }
}

/// Reads what follows an ESC and returns the unread remainder.
fn escape<'a>(s: &'a str, out: &mut Vec<Input>) -> &'a str {
    if let Some(body) = s.strip_prefix('[').or_else(|| s.strip_prefix('O')) {
        // CSI / SS3: parameters, then one final byte in '@'..='~'.
        let Some(end) = body.find(|c: char| ('@'..='~').contains(&c)) else { return "" };
        let params: Vec<u8> = body[..end].split(';').map(|p| p.parse().unwrap_or(0)).collect();
        let modifier = params.get(1).map_or(0, |m| m.saturating_sub(1));
        let key = match &body[end..end + 1] {
            "A" => Key::Up,
            "B" => Key::Down,
            "C" => Key::Right,
            "D" => Key::Left,
            "H" => Key::Home,
            "F" => Key::End,
            "~" => match params.first() {
                Some(1 | 7) => Key::Home,
                Some(4 | 8) => Key::End,
                Some(3) => Key::Delete,
                Some(5) => Key::PageUp,
                Some(6) => Key::PageDown,
                _ => Key::Other,
            },
            _ => Key::Other,
        };
        out.push(Input::Key { key, ctrl: modifier & 4 != 0, alt: modifier & 2 != 0 });
        return &body[end + 1..];
    }
    // Alt+key arrives as ESC followed by the key.
    let mut chars = s.chars();
    match chars.next() {
        Some('\x7f') => out.push(Input::Key { key: Key::Backspace, ctrl: false, alt: true }),
        Some(c) if !c.is_control() => out.push(Input::Key { key: Key::Char(c), ctrl: false, alt: true }),
        _ => return s,
    }
    chars.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_xterm_sends() {
        let mut p = ByteParser::default();
        assert_eq!(p.parse("a\r"), [Input::key(Key::Char('a')), Input::key(Key::Enter)]);
        assert_eq!(
            p.parse("\x1b[A\x1bOH\x1b[3~\x1b[5~"),
            [Key::Up, Key::Home, Key::Delete, Key::PageUp].map(Input::key)
        );
        assert_eq!(p.parse("\x1b[1;5D"), [Input::Key { key: Key::Left, ctrl: true, alt: false }]);
        assert_eq!(p.parse("\x1bb"), [Input::Key { key: Key::Char('b'), ctrl: false, alt: true }]);
        assert_eq!(p.parse("\x15"), [Input::ctrl('u')]);
    }

    #[test]
    fn paste_may_arrive_in_pieces() {
        let mut p = ByteParser::default();
        assert!(p.parse("\x1b[200~open the\r").is_empty());
        assert_eq!(p.parse("door\x1b[201~"), [Input::Paste("open the\rdoor".into())]);
    }
}
