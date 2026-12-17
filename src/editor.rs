// a small multi-line text box for writing comments

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthChar;

#[derive(Default, Clone)]
pub struct TextInput {
    pub text: String,
    cursor: usize, // byte offset into text, always on a char boundary
}

pub enum InputResult {
    Submit,
    Cancel,
    Handled,
    Ignored,
}

impl TextInput {
    pub fn new(text: &str) -> Self {
        TextInput {
            text: text.to_string(),
            cursor: text.len(),
        }
    }

    pub fn on_key(&mut self, key: KeyEvent, multiline: bool) -> InputResult {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);

        match key.code {
            KeyCode::Esc => return InputResult::Cancel,
            // ctrl-j (or shift-enter, where the terminal reports it) adds a line,
            // plain enter saves
            KeyCode::Enter if multiline && shift => self.insert("\n"),
            KeyCode::Char('j') if ctrl && multiline => self.insert("\n"),
            KeyCode::Enter => return InputResult::Submit,
            KeyCode::Char('s') if ctrl => return InputResult::Submit,

            KeyCode::Left => self.cursor = self.prev_boundary(self.cursor),
            KeyCode::Right => self.cursor = self.next_boundary(self.cursor),
            KeyCode::Up => self.move_line(-1),
            KeyCode::Down => self.move_line(1),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(),
            KeyCode::Char('b') if alt => self.cursor = self.word_start(),
            KeyCode::Char('f') if alt => self.cursor = self.word_end(),

            KeyCode::Backspace if ctrl || alt => self.delete_to(self.word_start()),
            KeyCode::Char('w') if ctrl => self.delete_to(self.word_start()),
            KeyCode::Char('u') if ctrl => self.delete_to(self.line_start()),
            KeyCode::Backspace => self.delete_to(self.prev_boundary(self.cursor)),
            KeyCode::Delete => {
                let end = self.next_boundary(self.cursor);
                self.text.replace_range(self.cursor..end, "");
            }

            KeyCode::Char(c) if !ctrl => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Tab if !multiline => {}
            _ => return InputResult::Ignored,
        }
        InputResult::Handled
    }

    pub fn insert(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    // wrap the text to `width` columns, and say where the cursor ends up (column, row)
    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(1);
        let mut rows = vec![String::new()];
        let mut col = 0;
        let mut cursor = None;

        for (index, c) in self.text.char_indices() {
            if c == '\n' {
                if index == self.cursor {
                    cursor = Some((col, rows.len() - 1));
                }
                rows.push(String::new());
                col = 0;
                continue;
            }
            let w = c.width().unwrap_or(0);
            if col + w > width {
                rows.push(String::new());
                col = 0;
            }
            if index == self.cursor {
                cursor = Some((col, rows.len() - 1));
            }
            rows.last_mut().expect("never empty").push(c);
            col += w;
        }

        let cursor = cursor.unwrap_or_else(|| {
            if col >= width {
                rows.push(String::new());
                (0, rows.len() - 1)
            } else {
                (col, rows.len() - 1)
            }
        });
        (rows, cursor)
    }

    fn delete_to(&mut self, start: usize) {
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    fn prev_boundary(&self, at: usize) -> usize {
        self.text[..at].char_indices().last().map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8())
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }

    fn word_start(&self) -> usize {
        let before = self.text[..self.cursor].trim_end();
        before
            .rfind(|c: char| c.is_whitespace())
            .map_or(0, |i| i + 1)
    }

    fn word_end(&self) -> usize {
        let after = &self.text[self.cursor..];
        let skipped = after.len() - after.trim_start().len();
        let rest = &after[skipped..];
        self.cursor + skipped + rest.find(char::is_whitespace).unwrap_or(rest.len())
    }

    // up/down a logical line, keeping the column where possible
    fn move_line(&mut self, delta: isize) {
        let start = self.line_start();
        let column = self.text[start..self.cursor].chars().count();

        let target_start = if delta < 0 {
            if start == 0 {
                self.cursor = 0;
                return;
            }
            self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1)
        } else {
            let end = self.line_end();
            if end == self.text.len() {
                self.cursor = end;
                return;
            }
            end + 1
        };

        let line = &self.text[target_start..];
        let line = &line[..line.find('\n').unwrap_or(line.len())];
        let offset: usize = line.chars().take(column).map(char::len_utf8).sum();
        self.cursor = target_start + offset;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn edits_and_moves() {
        let mut input = TextInput::new("hello");
        input.on_key(key(KeyCode::Left), true);
        input.on_key(key(KeyCode::Char('X')), true);
        assert_eq!(input.text, "hellXo");
        input.on_key(
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL),
            true,
        );
        input.on_key(key(KeyCode::Char('é')), true);
        assert_eq!(input.text, "hellX\néo");
        // up keeps the column: one char in, so backspace eats the 'h'
        input.on_key(key(KeyCode::Up), true);
        input.on_key(key(KeyCode::Backspace), true);
        assert_eq!(input.text, "ellX\néo");
        input.on_key(key(KeyCode::Right), true);
        input.on_key(key(KeyCode::Backspace), true);
        assert_eq!(input.text, "llX\néo");
        assert!(matches!(
            input.on_key(key(KeyCode::Enter), true),
            InputResult::Submit
        ));
    }

    #[test]
    fn wraps_with_cursor() {
        let input = TextInput::new("abcdef");
        let (rows, cursor) = input.layout(3);
        assert_eq!(rows, vec!["abc", "def", ""]);
        assert_eq!(cursor, (0, 2));
    }
}
