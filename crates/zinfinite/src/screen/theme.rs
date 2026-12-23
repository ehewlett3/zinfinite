//! The screen's colours, at whatever depth a terminal can manage.

use super::ascii::{self, Cell};
use ratatui::style::{Color, Modifier, Style};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Depth {
    Ansi16,
    Ansi256,
    #[default]
    True,
}

impl Depth {
    /// Guesses from `$COLORTERM` and `$TERM`.
    pub fn detect() -> Depth {
        let var = |n| std::env::var(n).unwrap_or_default();
        let colorterm = var("COLORTERM");
        if colorterm.contains("truecolor") || colorterm.contains("24bit") {
            Depth::True
        } else if cfg!(windows) && var("TERM").is_empty() {
            // Every Windows 10 or 11 console has them all, and none of them says so.
            Depth::True
        } else if var("TERM").contains("256color") {
            Depth::Ansi256
        } else {
            Depth::Ansi16
        }
    }
}

/// The ink and paper for one cell of a picture shown in characters. A single-colour theme shows it in shades of its own
/// colour. `None` where there are too few colours to do either: the characters must speak for themselves.
pub fn shades(name: &str, depth: Depth, cell: &Cell) -> Option<(Color, Color)> {
    let mono = |[r, g, b]: [f32; 3]| {
        let c = [r, g, b].map(|v| v * cell.light);
        (ascii::over(c), ascii::under(c))
    };
    let (ink, paper) = match name {
        "green" => mono([0.2, 1.0, 0.4]),
        "amber" => mono([1.0, 0.69, 0.0]),
        "blue" => {
            // From the screen's blue up to white.
            let mix = |k: f32| [0.0, 0.0, 170.0].map(|c: f32| (c + (255.0 - c) * k) as u8);
            (mix(0.35 + 0.65 * cell.light), mix(0.55 * cell.light))
        }
        _ => (cell.ink, cell.paper),
    };
    Some((colour(depth, ink)?, colour(depth, paper)?))
}

fn colour(depth: Depth, [r, g, b]: [u8; 3]) -> Option<Color> {
    match depth {
        Depth::True => Some(Color::Rgb(r, g, b)),
        Depth::Ansi256 => {
            // The nearest of the 6x6x6 cube, whose steps are 0, 95, 135, 175, 215 and 255, or of the 24 greys;
            // but a grey must be much nearer, or dark places lose all their colour.
            const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let step = |v: u8| if v < 48 { 0 } else { (v.max(75) - 35) / 40 };
            let (x, y, z) = (step(r), step(g), step(b));
            let level = ((r as u16 + g as u16 + b as u16) / 3).saturating_sub(3) / 10;
            let level = level.min(23) as u8;
            let miss =
                |c: [u8; 3]| -> i32 { c.iter().zip([r, g, b]).map(|(p, q)| (*p as i32 - q as i32).pow(2)).sum() };
            let cube = miss([x, y, z].map(|i| STEPS[i as usize]));
            let grey = miss([8 + 10 * level; 3]);
            Some(Color::Indexed(if grey * 2 < cube { 232 + level } else { 16 + 36 * x + 6 * y + z }))
        }
        Depth::Ansi16 => None,
    }
}

/// Foreground on background for a theme name; unknown names are white.
pub fn style(name: &str, depth: Depth) -> Style {
    let black = ((0, 0, 0), 16, Color::Black);
    let (fg, bg) = match name {
        "green" => (((51, 255, 102), 83, Color::LightGreen), black),
        "amber" => (((255, 176, 0), 214, Color::Yellow), black),
        "blue" => (((255, 255, 255), 231, Color::White), ((0, 0, 170), 19, Color::Blue)),
        _ => (((204, 204, 204), 252, Color::Gray), black),
    };
    let pick = |((r, g, b), i, ansi): ((u8, u8, u8), u8, Color)| match depth {
        Depth::True => Color::Rgb(r, g, b),
        Depth::Ansi256 => Color::Indexed(i),
        Depth::Ansi16 => ansi,
    };
    Style::new().fg(pick(fg)).bg(pick(bg))
}

/// What a piece of text is, for the theme that gives each its own colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Title,
    Room,
    Text,
    /// Words between quotation marks in ordinary text.
    Speech,
    Echo,
    Roll,
    Notice,
    Sheet,
    Status,
}

/// How to draw one kind of text. Single-colour themes tell kinds apart only by bold and reverse, as they always have.
pub fn role(name: &str, depth: Depth, role: Role) -> Style {
    let base = style(name, depth);
    let base = match role {
        Role::Title | Role::Room => base.add_modifier(Modifier::BOLD),
        Role::Status if name != "color" => base.add_modifier(Modifier::REVERSED),
        _ => base,
    };
    if name != "color" {
        return base;
    }
    let ((r, g, b), index, ansi) = match role {
        Role::Title => ((255, 135, 175), 211, Color::LightMagenta),
        Role::Room => ((255, 215, 95), 221, Color::LightYellow),
        Role::Speech => ((135, 215, 215), 116, Color::LightCyan),
        Role::Echo => ((135, 215, 95), 113, Color::LightGreen),
        Role::Roll => ((215, 135, 255), 177, Color::Magenta),
        Role::Notice => ((255, 175, 95), 215, Color::Yellow),
        Role::Sheet => ((175, 215, 255), 153, Color::Cyan),
        Role::Status => ((255, 255, 255), 231, Color::White),
        Role::Text => return base,
    };
    let pick = |(r, g, b), index, ansi| match depth {
        Depth::True => Color::Rgb(r, g, b),
        Depth::Ansi256 => Color::Indexed(index),
        Depth::Ansi16 => ansi,
    };
    let base = base.fg(pick((r, g, b), index, ansi));
    if role == Role::Status { base.bg(pick((0, 95, 135), 24, Color::Blue)) } else { base }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_color_theme_shows_pictures_in_their_own_colours() {
        let cell = Cell { c: '#', ink: [200, 40, 40], paper: [20, 60, 120], light: 0.5 };
        let own = Some((Color::Rgb(200, 40, 40), Color::Rgb(20, 60, 120)));
        assert_eq!(shades("color", Depth::True, &cell), own);
        assert_ne!(shades("green", Depth::True, &cell), own);
        assert!(shades("color", Depth::Ansi256, &cell).is_some_and(|(ink, paper)| ink != paper));
        assert_eq!(shades("color", Depth::Ansi16, &cell), None);
    }
}
