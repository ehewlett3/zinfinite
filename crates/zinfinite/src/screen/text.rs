//! Making untrusted text safe to draw, and wrapping it by display width.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Removes everything that could steer a terminal. Story text comes from a model, so it
/// may contain escape sequences; only newlines survive, and tabs become spaces.
pub fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push('\n'),
            '\t' => out.push_str("    "),
            // Bidirectional overrides can make text read as something it is not.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Sanitized and on one line, for status lines, captions and typed input.
pub fn one_line(s: &str) -> String {
    sanitize(&s.replace(['\r', '\n'], " "))
}

/// The longest prefix of `s` that fits in `width` columns.
pub fn clip(s: &str, width: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.width().unwrap_or(0);
        if used > width {
            return &s[..i];
        }
    }
    s
}

/// Word wraps `text` to `width` columns. Explicit newlines and blank lines are kept;
/// words longer than a line are split.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(2); // a double-width character must always fit
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        // Leading spaces are deliberate indentation; spaces at a wrap point are not.
        for word in para.split_inclusive(' ') {
            let bare = word.trim_end_matches(' ');
            let need = bare.width();
            if used + need > width && !line.trim().is_empty() {
                out.push(std::mem::take(&mut line).trim_end().to_string());
                used = 0;
            }
            for c in word.chars() {
                let w = c.width().unwrap_or(0);
                if used + w > width {
                    if c == ' ' {
                        continue;
                    }
                    out.push(std::mem::take(&mut line).trim_end().to_string());
                    used = 0;
                }
                line.push(c);
                used += w;
            }
        }
        out.push(line.trim_end().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_are_removed() {
        assert_eq!(sanitize("a\x1b[31mb\x07\r\u{9b}c\u{202e}\n\td"), "a[31mbc\n    d");
    }

    #[test]
    fn wraps_words_and_splits_long_ones() {
        assert_eq!(wrap("the quick brown fox", 10), ["the quick", "brown fox"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 10), ["a", "", "b"]);
        assert_eq!(wrap("  indented", 20), ["  indented"]);
    }

    #[test]
    fn wraps_by_display_width() {
        assert_eq!(wrap("漢字漢字漢字", 5), ["漢字", "漢字", "漢字"]);
        assert_eq!(clip("漢字漢字", 5), "漢字");
    }
}
