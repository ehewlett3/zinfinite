//! One client's look at the shared screen: its size, how far it has scrolled or read,
//! and the drawing itself. Terminals and browsers go through exactly this code.

use super::ascii::{Art, Drawing};
use super::input::{Input, Key};
use super::model::Screen;
use super::text::{clip, one_line};
use super::theme::{self, Depth, Role};
use super::wrap::{Layout, Row, WrapCache, speech};
use ratatui::buffer::Buffer;
use ratatui::layout::Position;
use ratatui::style::{Modifier, Style};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

/// Text is never set wider than this, however big the window.
pub const TEXT_WIDTH: u16 = 100;
const CTRL_C_WINDOW: Duration = Duration::from_secs(2);

/// A place in the scrollback that survives re-wrapping: a line within a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Anchor {
    pub block: u64,
    pub line: usize,
}

/// What a keystroke asks of the owner, beyond changing this view and the input line.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Submit(String),
    Leave,
}

/// A picture that takes the whole screen until a key is pressed.
struct Shown {
    art: Art,
    caption: String,
    /// False while it waits for the player to finish what they are doing.
    up: bool,
    drawn: Drawing,
    /// The screen size it was drawn for.
    size: (u16, u16),
}

pub struct View {
    width: u16,
    height: u16,
    depth: Depth,
    /// Everything before this has been read; `[MORE]` is measured from here.
    read_to: Anchor,
    /// Set while scrolled back: the first line shown.
    top: Option<Anchor>,
    /// A line for this client only, such as a warning about an old owner.
    pub notice: Option<String>,
    ctrl_c: Option<Instant>,
    picture: Option<Shown>,
    cache: WrapCache,
}

impl View {
    /// A new view counts what is already on screen as read.
    pub fn new(screen: &Screen, width: u16, height: u16, depth: Depth) -> Self {
        let mut v = Self {
            width,
            height,
            depth,
            read_to: Anchor::default(),
            top: None,
            notice: None,
            ctrl_c: None,
            picture: None,
            cache: WrapCache::default(),
        };
        v.catch_up(screen);
        v
    }

    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    pub fn resize(&mut self, screen: &Screen, width: u16, height: u16) {
        let was_paused = self.paused(screen);
        (self.width, self.height) = (width, height);
        if !was_paused {
            self.catch_up(screen); // shrinking must not re-hide text already read
        }
    }

    /// Fills this client's screen with a picture; or, if they are in the middle of something, says that it is ready.
    pub fn show(&mut self, screen: &Screen, art: Art, caption: String) {
        let up = screen.editor.is_empty() && screen.busy.is_none() && self.top.is_none() && !self.paused(screen);
        if !up {
            self.notice = Some("[The picture is ready. Press Enter on an empty line to see it.]".into());
        }
        self.picture = Some(Shown { art, caption, up, drawn: Drawing::default(), size: (0, 0) });
    }

    fn text_rows(&self) -> usize {
        self.height.saturating_sub(1) as usize
    }

    fn layout(&mut self, screen: &Screen) -> Layout<'_> {
        self.cache.layout(screen, self.width as usize, TEXT_WIDTH as usize)
    }

    fn catch_up(&mut self, screen: &Screen) {
        self.read_to = Anchor { block: screen.next_id, line: 0 };
    }

    /// Called just before a new command's echo is added: its output is measured from
    /// there, unless this client is still reading an earlier answer.
    pub fn before_echo(&mut self, screen: &Screen) {
        if !self.paused(screen) {
            self.read_to = Anchor { block: screen.next_id, line: 0 };
        }
    }

    /// The scrollback was emptied.
    pub fn cleared(&mut self, screen: &Screen) {
        self.read_to = Anchor { block: screen.next_id, line: 0 };
        self.top = None;
    }

    /// True when unread output is taller than the screen.
    pub fn paused(&mut self, screen: &Screen) -> bool {
        if self.top.is_some() || self.text_rows() < 2 {
            return false;
        }
        let (read_to, rows) = (self.read_to, self.text_rows());
        let layout = self.layout(screen);
        // Two more rows are needed for the blank line and the prompt.
        let unread = layout.rows.len() - layout.position(read_to);
        unread > 0 && unread + 2 > rows
    }

    fn more(&mut self, screen: &Screen) {
        let page = self.text_rows().saturating_sub(1).max(1);
        let read_to = self.read_to;
        let layout = self.layout(screen);
        let next = layout.position(read_to) + page;
        self.read_to = layout.anchor(next).unwrap_or(Anchor { block: screen.next_id, line: 0 });
    }

    fn scroll(&mut self, screen: &Screen, up: bool, lines: usize) {
        if self.paused(screen) {
            self.catch_up(screen);
        }
        let (rows, top) = (self.text_rows(), self.top);
        let prompt = self.prompt(screen).0.len() + 1;
        let layout = self.layout(screen);
        let bottom = (layout.rows.len() + prompt).saturating_sub(rows);
        let now = top.map_or(bottom, |a| layout.position(a));
        let next = if up { now.saturating_sub(lines) } else { now + lines };
        if next >= bottom {
            self.top = None;
            self.catch_up(screen);
        } else {
            self.top = layout.anchor(next);
        }
    }

    pub fn input(&mut self, screen: &mut Screen, input: Input) -> Action {
        let page = self.text_rows().saturating_sub(1).max(1);
        let ctrl_c = self.ctrl_c.take();
        if self.picture.as_ref().is_some_and(|p| p.up) {
            // Any key goes back to the game, and what is typed is not lost.
            match input {
                Input::Scroll { .. } => return Action::None,
                Input::Paste(s) => screen.editor.insert(&s),
                Input::Key { key: Key::Char(c), ctrl: false, alt: false } if c != ' ' => {
                    screen.editor.key(Key::Char(c), false, false)
                }
                _ => {}
            }
            self.picture = None;
            return Action::None;
        }
        match input {
            Input::Scroll { up } => self.scroll(screen, up, 3),
            Input::Key { key: Key::PageUp, .. } => self.scroll(screen, true, page),
            Input::Key { key: Key::PageDown, .. } if !self.paused(screen) => self.scroll(screen, false, page),
            Input::Key { key: Key::Char('c'), ctrl: true, .. } => {
                if ctrl_c.is_some_and(|t| t.elapsed() < CTRL_C_WINDOW) {
                    return Action::Leave;
                }
                self.ctrl_c = Some(Instant::now());
            }
            Input::Key { key: Key::Char('d'), ctrl: true, .. } if screen.editor.is_empty() => return Action::Leave,
            input if self.paused(screen) => {
                // Any key continues. Typed text is kept; Enter only turns the page.
                self.more(screen);
                match input {
                    Input::Paste(s) => screen.editor.insert(&s),
                    Input::Key { key: Key::Char(c), ctrl: false, alt: false }
                        if c != ' ' || !screen.editor.is_empty() =>
                    {
                        screen.editor.key(Key::Char(c), false, false)
                    }
                    _ => {}
                }
            }
            input => {
                if self.top.take().is_some() {
                    self.catch_up(screen);
                }
                match input {
                    Input::Paste(s) => screen.editor.insert(&s),
                    Input::Key { key: Key::Enter, .. } => return self.enter(screen),
                    Input::Key { key, ctrl, alt } => screen.editor.key(key, ctrl, alt),
                    Input::Scroll { .. } => {}
                }
            }
        }
        Action::None
    }

    fn enter(&mut self, screen: &mut Screen) -> Action {
        self.notice = None;
        self.catch_up(screen);
        if screen.editor.is_empty()
            && let Some(p) = &mut self.picture
        {
            p.up = true;
            return Action::None;
        }
        // While busy one line may wait; a second stays on the input line.
        if screen.busy.is_some() && screen.queued.is_some() {
            return Action::None;
        }
        Action::Submit(if screen.private { screen.editor.take() } else { screen.editor.submit() })
    }

    /// The prompt's rows and where the cursor falls within them.
    fn prompt(&self, screen: &Screen) -> (Vec<(String, String)>, Position) {
        let width = self.width.clamp(2, TEXT_WIDTH) as usize;
        let typed = format!("> {}", screen.shown(&screen.editor.text()));
        let before = 2 + screen.editor.before_cursor().chars().count();
        // Character wrapping, so the cursor's place is exact.
        let mut rows = vec![(String::new(), String::new())];
        let (mut x, mut cursor) = (0, None);
        for (i, c) in typed.chars().enumerate() {
            let w = c.to_string().width();
            if x + w > width {
                rows.push(Default::default());
                x = 0;
            }
            if i == before {
                cursor = Some(Position::new(x as u16, rows.len() as u16 - 1));
            }
            rows.last_mut().expect("never empty").0.push(c);
            x += w;
        }
        let cursor = cursor.unwrap_or_else(|| {
            if x >= width {
                rows.push(Default::default());
                x = 0;
            }
            Position::new(x as u16, rows.len() as u16 - 1)
        });
        if let Some(what) = &screen.busy {
            let dots = ".".repeat(1 + screen.ticks % 3);
            let mut quiet = format!("  {}{dots}", what.trim_end_matches(['.', '…']));
            if let Some((_, next)) = &screen.queued {
                quiet = format!("{quiet:<w$}  (next: {})", screen.shown(next), w = what.width() + 5);
            }
            let used = rows.last().map_or(0, |r| r.0.width());
            if used + 6 > width {
                rows.push(Default::default());
                quiet = quiet.trim_start().to_string();
            }
            let room = width - rows.last().map_or(0, |r| r.0.width());
            rows.last_mut().expect("never empty").1 = clip(&quiet, room).to_string();
        }
        (rows, cursor)
    }

    /// Draws the whole screen and returns where the cursor goes, if it shows.
    pub fn render(&mut self, screen: &Screen, buf: &mut Buffer) -> Option<Position> {
        let area = buf.area;
        let base = theme::style(&screen.theme, self.depth);
        for cell in &mut buf.content {
            cell.reset();
            cell.set_style(base);
        }
        if area.width == 0 || area.height == 0 {
            return None;
        }
        if let Some(p) = self.picture.as_mut().filter(|p| p.up) {
            p.render(screen, self.depth, buf, base);
            return None;
        }
        status(screen, buf, theme::role(&screen.theme, self.depth, Role::Status));
        let rows = self.text_rows().min(area.height.saturating_sub(1) as usize);
        let paused = self.paused(screen);
        let (read_to, top) = (self.read_to, self.top);
        let notice = self.notice.clone();
        let (prompt, mut cursor) = self.prompt(screen);
        let depth = self.depth;
        let role = |r| theme::role(&screen.theme, depth, r);
        let layout = self.layout(screen);

        // Everything that would be on an endlessly tall screen.
        let mut all: Vec<Line> = layout.rows.iter().map(|r| Line::from_row(r)).collect();
        if paused {
            let start = layout.position(read_to);
            all.truncate(start + rows - 1);
            all.push(Line { text: "[MORE]", ..Line::default() });
        } else {
            if let Some(n) = &notice {
                all.push(Line::default());
                all.push(Line { quiet: n, ..Line::default() });
            }
            if !all.is_empty() {
                all.push(Line::default());
            }
            cursor.y += all.len() as u16;
            all.extend(prompt.iter().map(|(t, q)| Line { text: t, quiet: q, role: Role::Echo, speaking: false }));
        }
        let first = match top {
            Some(a) => layout.position(a),
            None => all.len().saturating_sub(rows),
        };
        for (y, line) in all.iter().skip(first).take(rows).enumerate() {
            let y = area.y + 1 + y as u16;
            let mut x = area.x;
            for (piece, spoken) in speech(line.text, line.speaking) {
                let style = role(if spoken && line.role == Role::Text { Role::Speech } else { line.role });
                x = buf.set_stringn(x, y, piece, area.right().saturating_sub(x) as usize, style).0;
            }
            let room = area.right().saturating_sub(x) as usize;
            buf.set_stringn(x, y, line.quiet, room, base.add_modifier(Modifier::DIM));
        }
        let visible = !paused && (cursor.y as usize) >= first && (cursor.y as usize) < first + rows;
        visible.then(|| Position::new(area.x + cursor.x.min(area.width - 1), area.y + 1 + cursor.y - first as u16))
    }
}

impl Shown {
    fn render(&mut self, screen: &Screen, depth: Depth, buf: &mut Buffer, base: Style) {
        let area = buf.area;
        // The last row is for the caption.
        let space = (area.width, area.height - 1);
        if self.size != space {
            self.drawn = self.art.draw(space.0 as usize, space.1 as usize);
            self.size = space;
        }
        let d = &self.drawn;
        let (left, top) = ((space.0 - d.cols as u16) / 2, (space.1 - d.rows as u16) / 2);
        for (i, shape) in d.cells.iter().enumerate() {
            let cell = &mut buf[(area.x + left + (i % d.cols) as u16, area.y + top + (i / d.cols) as u16)];
            cell.set_char(shape.c);
            if let Some((ink, paper)) = theme::shades(&screen.theme, depth, shape) {
                cell.set_fg(ink).set_bg(paper);
            }
        }
        let line = format!("{}  [Press any key]", self.caption);
        let line = clip(line.trim_start(), area.width as usize);
        let x = area.x + (area.width - line.width() as u16) / 2;
        buf.set_stringn(x, area.bottom() - 1, line, area.width as usize, base);
    }
}

struct Line<'a> {
    text: &'a str,
    role: Role,
    speaking: bool,
    /// Drawn dimmed after `text`.
    quiet: &'a str,
}

impl Default for Line<'_> {
    fn default() -> Self {
        Line { text: "", role: Role::Text, speaking: false, quiet: "" }
    }
}

impl<'a> Line<'a> {
    fn from_row(r: &'a Row) -> Self {
        Line { text: &r.text, role: r.role, speaking: r.speaking, quiet: "" }
    }
}

/// The line at the top: room on the left, score and moves on the right.
fn status(screen: &Screen, buf: &mut Buffer, style: Style) {
    let area = buf.area;
    let width = area.width as usize;
    buf.set_stringn(area.x, area.y, " ".repeat(width), width, style);
    // The numbers win when space is short; the room name is cut with an ellipsis.
    let right = one_line(&screen.status_right);
    let right = clip(&right, width.saturating_sub(2));
    let right_w = right.width();
    let right_x = width.saturating_sub(right_w + 1);
    buf.set_stringn(area.x + right_x as u16, area.y, right, right_w, style);
    let room = if right_w == 0 { width.saturating_sub(2) } else { right_x.saturating_sub(3) };
    let left = &screen.status_left;
    let shown = if left.width() <= room {
        left.clone()
    } else if room == 0 {
        String::new()
    } else {
        format!("{}…", clip(left, room - 1))
    };
    buf.set_stringn(area.x + 1, area.y, shown, room, style);
}
