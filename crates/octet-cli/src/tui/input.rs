//! The box you type in: a small multi-line editor with history.

use unicode_width::UnicodeWidthChar;

#[derive(Default)]
pub struct Input {
    text: String,
    /// Byte position of the cursor in `text`.
    cursor: usize,
    history: Vec<String>,
    /// Which history entry is shown, and what was being typed before.
    browsing: Option<(usize, String)>,
}

/// The text laid out for a box `width` columns wide.
pub struct Layout {
    pub lines: Vec<String>,
    pub cursor: (u16, u16),
}

impl Input {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn set(&mut self, text: &str) {
        self.text = text.to_string();
        self.cursor = self.text.len();
    }

    /// Take what was typed, remembering it for the Up key.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.browsing = None;
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        text
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.browsing = None;
    }

    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn insert_str(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    pub fn backspace(&mut self) {
        if let Some(previous) = self.previous() {
            self.text.replace_range(previous..self.cursor, "");
            self.cursor = previous;
        }
    }

    pub fn delete(&mut self) {
        if let Some(next) = self.next() {
            self.text.replace_range(self.cursor..next, "");
        }
    }

    /// Delete the word before the cursor.
    pub fn delete_word(&mut self) {
        let start = self.word_start();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Delete from the start of the line to the cursor.
    pub fn delete_to_line_start(&mut self) {
        let start = self.line_start();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn left(&mut self) {
        if let Some(previous) = self.previous() {
            self.cursor = previous;
        }
    }

    pub fn right(&mut self) {
        if let Some(next) = self.next() {
            self.cursor = next;
        }
    }

    pub fn word_left(&mut self) {
        self.cursor = self.word_start();
    }

    pub fn word_right(&mut self) {
        let rest = &self.text[self.cursor..];
        let skipped = rest.len() - rest.trim_start().len();
        let word = rest[skipped..].find(char::is_whitespace).unwrap_or(rest.len() - skipped);
        self.cursor += skipped + word;
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end();
    }

    /// Move up a line, or to the previous message when already on the first.
    pub fn up(&mut self) {
        let start = self.line_start();
        if start == 0 {
            self.older();
            return;
        }
        let column = self.text[start..self.cursor].chars().count();
        let previous_start = self.text[..start - 1].rfind('\n').map(|i| i + 1).unwrap_or(0);
        self.cursor = column_position(&self.text, previous_start, column);
    }

    /// Move down a line, or to the next message when already on the last.
    pub fn down(&mut self) {
        let end = self.line_end();
        if end == self.text.len() {
            self.newer();
            return;
        }
        let column = self.text[self.line_start()..self.cursor].chars().count();
        self.cursor = column_position(&self.text, end + 1, column);
    }

    fn older(&mut self) {
        let index = match &self.browsing {
            Some((index, _)) => index.checked_sub(1),
            None => self.history.len().checked_sub(1),
        };
        let Some(index) = index else { return };
        let typed = match self.browsing.take() {
            Some((_, typed)) => typed,
            None => self.text.clone(),
        };
        self.text = self.history[index].clone();
        self.cursor = self.text.len();
        self.browsing = Some((index, typed));
    }

    fn newer(&mut self) {
        let Some((index, typed)) = self.browsing.take() else { return };
        if index + 1 < self.history.len() {
            self.text = self.history[index + 1].clone();
            self.browsing = Some((index + 1, typed));
        } else {
            self.text = typed;
        }
        self.cursor = self.text.len();
    }

    /// The word the cursor is at the end of, with its start position.
    pub fn word_before_cursor(&self) -> (usize, &str) {
        let start = self.text[..self.cursor]
            .char_indices()
            .rev()
            .find(|&(_, c)| c.is_whitespace())
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        (start, &self.text[start..self.cursor])
    }

    /// Replace the text from `start` to the cursor.
    pub fn replace_before_cursor(&mut self, start: usize, with: &str) {
        self.text.replace_range(start..self.cursor, with);
        self.cursor = start + with.len();
    }

    fn previous(&self) -> Option<usize> {
        self.text[..self.cursor].char_indices().next_back().map(|(index, _)| index)
    }

    fn next(&self) -> Option<usize> {
        self.text[self.cursor..].chars().next().map(|c| self.cursor + c.len_utf8())
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map(|i| i + 1).unwrap_or(0)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..].find('\n').map(|i| self.cursor + i).unwrap_or(self.text.len())
    }

    fn word_start(&self) -> usize {
        let before = self.text[..self.cursor].trim_end();
        before
            .char_indices()
            .rev()
            .find(|&(_, c)| c.is_whitespace())
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0)
    }

    /// Lay the text out for a box `width` columns wide, breaking long lines
    /// wherever they reach the edge, and say where the cursor ends up.
    pub fn layout(&self, width: usize) -> Layout {
        let width = width.max(2);
        let mut lines = vec![String::new()];
        let mut used = 0usize;
        let mut cursor = (0u16, 0u16);
        for (index, c) in self.text.char_indices() {
            if index == self.cursor {
                cursor = (used as u16, (lines.len() - 1) as u16);
            }
            if c == '\n' {
                lines.push(String::new());
                used = 0;
                continue;
            }
            let w = c.width().unwrap_or(0);
            if used + w > width - 1 {
                lines.push(String::new());
                used = 0;
                if index == self.cursor {
                    cursor = (0, (lines.len() - 1) as u16);
                }
            }
            lines.last_mut().expect("there is always a line").push(c);
            used += w;
        }
        if self.cursor == self.text.len() {
            cursor = (used as u16, (lines.len() - 1) as u16);
        }
        Layout { lines, cursor }
    }
}

/// Byte position of column `column` in the line starting at `line_start`.
fn column_position(text: &str, line_start: usize, column: usize) -> usize {
    let line_end = text[line_start..].find('\n').map(|i| line_start + i).unwrap_or(text.len());
    text[line_start..line_end]
        .char_indices()
        .nth(column)
        .map(|(index, _)| line_start + index)
        .unwrap_or(line_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Input {
        let mut input = Input::default();
        input.insert_str(text);
        input
    }

    #[test]
    fn edits_in_the_middle_of_text() {
        let mut input = typed("hello wörld");
        input.word_left();
        input.backspace();
        input.insert('-');
        assert_eq!(input.text(), "hello-wörld");
        input.end();
        input.backspace();
        input.left();
        input.delete();
        assert_eq!(input.text(), "hello-wör");
        input.delete_word();
        assert_eq!(input.text(), "");
    }

    #[test]
    fn moves_between_lines() {
        let mut input = typed("first line\nxy\nthird line");
        input.up();
        assert_eq!(input.layout(40).cursor, (2, 1));
        input.up();
        assert_eq!(input.layout(40).cursor, (2, 0));
        input.end();
        input.down();
        input.down();
        assert_eq!(input.layout(40).cursor, (2, 2));
    }

    #[test]
    fn up_recalls_earlier_messages_and_down_returns() {
        let mut input = typed("one");
        input.take();
        input.insert_str("two");
        input.take();
        input.insert_str("draft");
        input.up();
        assert_eq!(input.text(), "two");
        input.up();
        assert_eq!(input.text(), "one");
        input.up();
        assert_eq!(input.text(), "one");
        input.down();
        input.down();
        assert_eq!(input.text(), "draft");
    }

    #[test]
    fn long_lines_break_at_the_edge() {
        let input = typed("abcdefghij");
        let layout = input.layout(5);
        assert_eq!(layout.lines, ["abcd", "efgh", "ij"]);
        assert_eq!(layout.cursor, (2, 2));
    }

    #[test]
    fn completes_the_word_at_the_cursor() {
        let mut input = typed("look at @src/ma");
        let (start, word) = input.word_before_cursor();
        assert_eq!(word, "@src/ma");
        input.replace_before_cursor(start, "@src/main.rs ");
        assert_eq!(input.text(), "look at @src/main.rs ");
    }

    #[test]
    fn word_boundaries_handle_multibyte_whitespace() {
        // Japanese ideographic space (3 UTF-8 bytes) and NBSP (2 UTF-8 bytes).
        let mut ideographic = typed("こんにちは\u{3000}世界");
        let (start, word) = ideographic.word_before_cursor();
        assert_eq!(word, "世界");
        assert_eq!(start, "こんにちは\u{3000}".len());
        assert_eq!(ideographic.word_start(), start);
        ideographic.delete_word();
        assert_eq!(ideographic.text(), "こんにちは\u{3000}");

        let mut nbsp = typed("hello\u{00A0}world");
        let (start, word) = nbsp.word_before_cursor();
        assert_eq!(word, "world");
        assert_eq!(start, "hello\u{00A0}".len());
        assert_eq!(nbsp.word_start(), start);
        nbsp.delete_word();
        assert_eq!(nbsp.text(), "hello\u{00A0}");
    }
}
