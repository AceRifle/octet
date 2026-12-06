//! Text helpers: cleaning, measuring, wrapping and clipping for the screen.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Remove what must never reach the terminal as-is: escape sequences and
/// control characters that a tool's output may contain.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek() {
                // Control sequence: ends with a letter-like byte.
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // Operating-system command: ends with BEL or ESC \.
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            },
            '\t' => out.push_str("    "),
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// How many screen columns the text takes.
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Cut the text to fit `max` columns, ending in `…` when something was cut.
pub fn fit(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        out.push(c);
        used += w;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// Break text into lines of at most `max` columns, at spaces where possible.
/// Line breaks in the text are kept, and so is each line's indentation.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut out = Vec::new();
    for line in text.split('\n') {
        wrap_line(line, max, &mut out);
    }
    out
}

fn wrap_line(line: &str, max: usize, out: &mut Vec<String>) {
    if width(line) <= max {
        out.push(line.to_string());
        return;
    }
    let indent_len = line.len() - line.trim_start_matches(' ').len();
    let indent = if indent_len * 2 < max { &line[..indent_len] } else { "" };
    let room = max - indent.len();
    let mut current = String::new();
    let mut used = 0usize;
    let mut flush = |current: &mut String| {
        out.push(format!("{indent}{}", current.trim_end()));
        current.clear();
    };
    for token in line[indent.len()..].split_inclusive(' ') {
        let word = width(token.trim_end_matches(' '));
        if used > 0 && used + word > room {
            flush(&mut current);
            used = 0;
        }
        if word > room {
            // Longer than a whole line (a path, a URL): cut it where it ends.
            for c in token.chars() {
                let w = c.width().unwrap_or(0);
                if used > 0 && used + w > room {
                    flush(&mut current);
                    used = 0;
                }
                current.push(c);
                used += w;
            }
        } else {
            current.push_str(token);
            used += width(token);
        }
    }
    if !current.trim_end().is_empty() {
        flush(&mut current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_keeps_indentation() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("  - a list item that is long", 14), ["  - a list", "  item that is", "  long"]);
        assert_eq!(wrap("short\n\nlines", 20), ["short", "", "lines"]);
    }

    #[test]
    fn cuts_words_that_do_not_fit() {
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("see C:\\very\\long\\path now", 8), ["see", "C:\\very\\", "long\\pat", "h now"]);
        for line in wrap("日本語のテキストを折り返す", 7) {
            assert!(width(&line) <= 7, "{line}");
        }
    }

    #[test]
    fn cleans_escape_sequences_and_control_characters() {
        assert_eq!(clean("\x1b[31mred\x1b[0m\ttab\r\nnext\x07"), "red    tab\nnext");
        assert_eq!(clean("\x1b]0;title\x07shown"), "shown");
    }

    #[test]
    fn clips_to_width() {
        assert_eq!(fit("hello world", 8), "hello w…");
        assert_eq!(fit("hello", 8), "hello");
        assert!(width(&fit("日本語のテキスト", 7)) <= 7);
    }
}
