// wrapping and truncating by terminal columns rather than bytes

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const TAB: &str = "    ";

pub fn width(s: &str) -> usize {
    s.width()
}

// tabs to spaces and control characters out, so widths add up
pub fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' => out.push_str(TAB),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

// split into pieces at most `width` columns wide, breaking anywhere (for code)
pub fn hard_wrap(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = vec![String::new()];
    let mut col = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if col + w > width && col > 0 {
            rows.push(String::new());
            col = 0;
        }
        rows.last_mut().expect("never empty").push(c);
        col += w;
    }
    rows
}

// how many rows hard_wrap would give, without building them
pub fn hard_wrap_count(s: &str, width: usize) -> usize {
    let width = width.max(1);
    let mut rows = 1;
    let mut col = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if col + w > width && col > 0 {
            rows += 1;
            col = 0;
        }
        col += w;
    }
    rows
}

// wrap prose on spaces, keeping its own line breaks
pub fn word_wrap(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = Vec::new();
    for paragraph in s.split('\n') {
        let mut row = String::new();
        let mut col = 0;
        for word in paragraph.split(' ') {
            let word = clean(word);
            let w = word.width();
            if col > 0 && col + 1 + w > width {
                rows.push(std::mem::take(&mut row));
                col = 0;
            }
            if col > 0 {
                row.push(' ');
                col += 1;
            }
            if w > width {
                // a word longer than the line: break it up
                for piece in hard_wrap(&word, width) {
                    if col > 0 {
                        rows.push(std::mem::take(&mut row));
                    }
                    col = piece.width();
                    row = piece;
                }
            } else {
                row.push_str(&word);
                col += w;
            }
        }
        rows.push(row);
    }
    rows
}

// "a very long name" -> "a very l…"
pub fn truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut col = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if col + w + 1 > max {
            break;
        }
        out.push(c);
        col += w;
    }
    out.push('…');
    out
}

// "src/some/deep/path.rs" -> "…/deep/path.rs", keeping the end that matters
pub fn truncate_left(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut col = 0;
    for c in s.chars().rev() {
        let w = c.width().unwrap_or(0);
        if col + w + 1 > max {
            break;
        }
        kept.push(c);
        col += w;
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

// right-pad to `width` columns
pub fn pad(s: &str, width: usize) -> String {
    let w = s.width();
    if w >= width {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(width - w))
    }
}

// "3m ago", "2h ago", "5d ago", "4mo ago"
pub fn age(seconds: i64) -> String {
    let seconds = seconds.max(0);
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86_400 => format!("{}h ago", seconds / 3600),
        86_400..2_592_000 => format!("{}d ago", seconds / 86_400),
        2_592_000..31_536_000 => format!("{}mo ago", seconds / 2_592_000),
        _ => format!("{}y ago", seconds / 31_536_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps() {
        assert_eq!(hard_wrap("abcdefg", 3), vec!["abc", "def", "g"]);
        assert_eq!(hard_wrap_count("abcdefg", 3), 3);
        assert_eq!(hard_wrap_count("", 3), 1);
        assert_eq!(
            word_wrap("the quick brown fox\njumps", 10),
            vec!["the quick", "brown fox", "jumps"]
        );
        assert_eq!(
            word_wrap("abcdefghij kl", 4),
            vec!["abcd", "efgh", "ij", "kl"]
        );
    }

    #[test]
    fn truncates() {
        assert_eq!(truncate("hello world", 6), "hello…");
        assert_eq!(truncate_left("src/deep/file.rs", 9), "…/file.rs");
    }
}
