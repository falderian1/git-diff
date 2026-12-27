//! The directly editable merged result.
//!
//! A small character-oriented multiline buffer: enough to fix a line, delete a
//! marker remnant, or type a completely manual resolution without suspending
//! the TUI into `$EDITOR`. The buffer keeps the source line ending so saving a
//! CRLF file does not silently convert it.

/// Cursor and text of the result pane while it has the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultEditor {
    pub lines: Vec<String>,
    /// 0-based line under the cursor.
    pub line: usize,
    /// 0-based character column inside the current line.
    pub col: usize,
    /// Source line ending, preserved when the buffer renders.
    pub eol: String,
}

impl ResultEditor {
    /// Split the current result into editable lines. The trailing empty line
    /// produced by `split` for a newline-terminated file renders back as that
    /// final newline, so round-tripping an untouched buffer is exact for LF and
    /// CRLF files.
    pub fn from_text(text: &str) -> Self {
        let eol = if text.contains("\r\n") && !text.replace("\r\n", "").contains('\n') {
            "\r\n"
        } else {
            "\n"
        };
        let lines = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
            .collect();
        Self {
            lines,
            line: 0,
            col: 0,
            eol: eol.to_owned(),
        }
    }

    pub fn render(&self) -> String {
        self.lines.join(&self.eol)
    }

    fn char_count(&self) -> usize {
        self.lines
            .get(self.line)
            .map_or(0, |line| line.chars().count())
    }

    fn byte_at(&self, line: &str, col: usize) -> usize {
        line.char_indices()
            .nth(col)
            .map_or(line.len(), |(byte, _)| byte)
    }

    pub fn insert_char(&mut self, ch: char) {
        let byte = self.byte_at(&self.lines[self.line], self.col);
        if ch == '\n' {
            let tail = self.lines[self.line].split_off(byte);
            self.lines.insert(self.line + 1, tail);
            self.line += 1;
            self.col = 0;
        } else {
            self.lines[self.line].insert(byte, ch);
            self.col += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            let byte = self.byte_at(&self.lines[self.line], self.col);
            let end = self.byte_at(&self.lines[self.line], self.col + 1);
            self.lines[self.line].replace_range(byte..end, "");
        } else if self.line > 0 {
            let current = self.lines.remove(self.line);
            self.line -= 1;
            self.col = self.lines[self.line].chars().count();
            self.lines[self.line].push_str(&current);
        }
    }

    pub fn delete_forward(&mut self) {
        if self.col < self.char_count() {
            let byte = self.byte_at(&self.lines[self.line], self.col);
            let end = self.byte_at(&self.lines[self.line], self.col + 1);
            self.lines[self.line].replace_range(byte..end, "");
        } else if self.line + 1 < self.lines.len() {
            let next = self.lines.remove(self.line + 1);
            self.lines[self.line].push_str(&next);
        }
    }

    pub fn move_left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.line > 0 {
            self.line -= 1;
            self.col = self.char_count();
        }
    }

    pub fn move_right(&mut self) {
        if self.col < self.char_count() {
            self.col += 1;
        } else if self.line + 1 < self.lines.len() {
            self.line += 1;
            self.col = 0;
        }
    }

    pub fn move_vertical(&mut self, delta: isize) {
        let max = self.lines.len().saturating_sub(1) as isize;
        self.line = (self.line as isize + delta).clamp(0, max) as usize;
        self.col = self.col.min(self.char_count());
    }

    pub fn home(&mut self) {
        self.col = 0;
    }

    pub fn end(&mut self) {
        self.col = self.char_count();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_inserts_at_the_cursor() {
        let mut editor = ResultEditor::from_text("abc\n");
        editor.move_right();
        editor.insert_char('X');
        assert_eq!(editor.render(), "aXbc\n");
    }

    #[test]
    fn enter_splits_a_line_and_backspace_joins_it_back() {
        let mut editor = ResultEditor::from_text("hello world");
        editor.move_right();
        editor.move_right();
        editor.move_right();
        editor.move_right();
        editor.move_right();
        editor.insert_char('\n');
        assert_eq!(editor.render(), "hello\n world");
        editor.backspace();
        assert_eq!(editor.render(), "hello world");
    }

    #[test]
    fn delete_joins_the_next_line_and_unicode_is_char_safe() {
        let mut editor = ResultEditor::from_text("é\nnext");
        editor.move_right();
        editor.delete_forward();
        assert_eq!(editor.render(), "énext");
        editor.end();
        editor.backspace();
        editor.insert_char('✓');
        assert_eq!(editor.render(), "énex✓");
    }

    #[test]
    fn navigation_clamps_and_keeps_the_column() {
        let mut editor = ResultEditor::from_text("long line\nx\nthird");
        editor.move_right();
        editor.move_right();
        editor.move_right();
        editor.move_vertical(1);
        assert_eq!((editor.line, editor.col), (1, 1));
        editor.move_vertical(1);
        assert_eq!((editor.line, editor.col), (2, 1));
        editor.end();
        assert_eq!(editor.col, 5);
        editor.home();
        assert_eq!(editor.col, 0);
    }

    #[test]
    fn crlf_files_keep_their_line_ending() {
        let mut editor = ResultEditor::from_text("a\r\nb\r\n");
        editor.end();
        editor.insert_char('!');
        assert_eq!(editor.render(), "a!\r\nb\r\n");
    }

    #[test]
    fn an_empty_result_is_editable() {
        let mut editor = ResultEditor::from_text("");
        assert_eq!(editor.render(), "");
        editor.insert_char('x');
        assert_eq!(editor.render(), "x");
    }
}
