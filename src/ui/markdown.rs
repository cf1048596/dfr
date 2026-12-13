// comment text as it reads on GitHub, as far as a terminal goes: ``` blocks as code
// with a light highlight, `inline code`, headings, and ```suggestion blocks as the
// change they suggest. the highlighter is a single pass per line, keyword lists
// rather than grammars: close enough to read by, and costs nothing
use super::{text, theme};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use unicode_width::UnicodeWidthChar;

const CODE_BG: Color = Color::Rgb(28, 31, 40);
const CODE_FG: Color = Color::Rgb(205, 210, 220);
const INLINE_CODE: Color = Color::Rgb(230, 190, 140);
const KEYWORD: Color = Color::Rgb(200, 140, 230);
const STRING: Color = Color::Rgb(160, 205, 130);
const NUMBER: Color = Color::Rgb(230, 170, 110);
const COMMENT: Color = Color::Rgb(110, 118, 135);
const TYPE: Color = Color::Rgb(120, 195, 220);

// across the usual languages: a word that's a keyword somewhere is rarely a name elsewhere
const KEYWORDS: &[&str] = &[
    "abstract",
    "and",
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "chan",
    "class",
    "const",
    "continue",
    "crate",
    "def",
    "default",
    "defer",
    "del",
    "do",
    "dyn",
    "elif",
    "else",
    "enum",
    "except",
    "export",
    "extends",
    "false",
    "finally",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "go",
    "if",
    "impl",
    "implements",
    "import",
    "in",
    "interface",
    "is",
    "lambda",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "new",
    "nil",
    "None",
    "not",
    "null",
    "or",
    "package",
    "pass",
    "private",
    "protected",
    "pub",
    "public",
    "raise",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "switch",
    "this",
    "throw",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "unsafe",
    "use",
    "var",
    "void",
    "where",
    "while",
    "with",
    "yield",
    "True",
    "False",
];

// one row of output: spans, no wider than the width asked for
pub type Row = Vec<Span<'static>>;

pub fn rows(body: &str, width: usize, prose: Style) -> Vec<Row> {
    let width = width.max(8);
    let mut out = Vec::new();
    let mut fence: Option<Fence> = None;

    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(info) = trimmed.strip_prefix("```") {
            match fence.take() {
                Some(_) => {}
                None => {
                    let lang = info.trim().to_lowercase();
                    if lang == "suggestion" {
                        out.push(vec![Span::styled(
                            "suggested change:",
                            Style::new().fg(theme::ADDED).add_modifier(Modifier::BOLD),
                        )]);
                    }
                    fence = Some(Fence::new(&lang));
                }
            }
            continue;
        }
        match &mut fence {
            Some(fence) => out.extend(fence.line(line, width)),
            None => out.extend(prose_rows(line, width, prose)),
        }
    }
    out
}

// how many rows `rows` gives, for layout
pub fn height(body: &str, width: usize) -> usize {
    rows(body, width, Style::new()).len()
}

fn prose_rows(line: &str, width: usize, prose: Style) -> Vec<Row> {
    let heading = line.trim_start().starts_with('#');
    let line = if heading {
        line.trim_start().trim_start_matches('#').trim_start()
    } else {
        line
    };
    let style = if heading {
        prose.add_modifier(Modifier::BOLD)
    } else {
        prose
    };
    // backticks toggle code inside a wrapped row; a span cut by wrapping restarts
    // as prose on the next row, which is rare enough to live with
    text::word_wrap(line, width)
        .into_iter()
        .map(|row| {
            let mut spans = Vec::new();
            for (i, piece) in row.split('`').enumerate() {
                if piece.is_empty() {
                    continue;
                }
                let style = if i % 2 == 1 {
                    Style::new().fg(INLINE_CODE).bg(CODE_BG)
                } else {
                    style
                };
                spans.push(Span::styled(piece.to_string(), style));
            }
            spans
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Suggestion, // the new lines for what's commented on
    Diff,
    Hash,  // # comments: python, shell, yaml, toml, ruby
    Slash, // // and /* */ comments: the C family, rust, go, js
    Dash,  // -- comments: sql, lua, haskell
    Plain, // unknown: strings and numbers only
}

struct Fence {
    lang: Lang,
    in_block_comment: bool,
}

impl Fence {
    fn new(lang: &str) -> Self {
        let lang = match lang {
            "suggestion" => Lang::Suggestion,
            "diff" | "patch" => Lang::Diff,
            "py" | "python" | "sh" | "bash" | "zsh" | "shell" | "console" | "yaml" | "yml"
            | "toml" | "rb" | "ruby" | "perl" | "r" | "make" | "makefile" | "dockerfile"
            | "nix" => Lang::Hash,
            "sql" | "lua" | "hs" | "haskell" => Lang::Dash,
            "" | "text" | "txt" | "plain" | "json" | "markdown" | "md" => Lang::Plain,
            _ => Lang::Slash,
        };
        Fence {
            lang,
            in_block_comment: false,
        }
    }

    fn line(&mut self, line: &str, width: usize) -> Vec<Row> {
        let line = text::clean(line);
        let spans = match self.lang {
            Lang::Suggestion => vec![
                Span::styled("+ ", Style::new().fg(theme::ADDED)),
                Span::styled(line, Style::new().fg(theme::ADDED)),
            ],
            Lang::Diff => {
                let color = match line.chars().next() {
                    Some('+') => theme::ADDED,
                    Some('-') => theme::REMOVED,
                    Some('@') => Color::Rgb(110, 130, 175),
                    _ => CODE_FG,
                };
                vec![Span::styled(line, Style::new().fg(color))]
            }
            _ => self.highlight(&line),
        };
        wrap_code(spans, width)
    }

    fn highlight(&mut self, line: &str) -> Vec<Span<'static>> {
        let chars: Vec<char> = line.chars().collect();
        let mut spans: Vec<Span<'static>> = Vec::new();
        let push = |spans: &mut Vec<Span<'static>>, s: String, color: Color| {
            if !s.is_empty() {
                spans.push(Span::styled(s, Style::new().fg(color)));
            }
        };
        let rest = |i: usize| chars[i..].iter().collect::<String>();
        let starts = |i: usize, s: &str| {
            s.chars()
                .enumerate()
                .all(|(k, c)| chars.get(i + k) == Some(&c))
        };
        let mut i = 0;
        let mut plain = String::new();

        while i < chars.len() {
            // /* … */, which can run on over lines
            if self.in_block_comment || (self.lang == Lang::Slash && starts(i, "/*")) {
                push(&mut spans, std::mem::take(&mut plain), CODE_FG);
                let from = if self.in_block_comment { i } else { i + 2 };
                let end = (from..chars.len()).find(|&k| starts(k, "*/"));
                self.in_block_comment = end.is_none();
                let end = end.map_or(chars.len(), |k| k + 2);
                push(&mut spans, chars[i..end].iter().collect(), COMMENT);
                i = end;
                continue;
            }
            let c = chars[i];
            let line_comment = match self.lang {
                Lang::Slash => starts(i, "//"),
                Lang::Hash => c == '#',
                Lang::Dash => starts(i, "--"),
                _ => false,
            };
            if line_comment {
                push(&mut spans, std::mem::take(&mut plain), CODE_FG);
                push(&mut spans, rest(i), COMMENT);
                break;
            }
            // quotes; a lone ' in rust is a lifetime, so it needs its partner close by
            let quote = c == '"'
                || c == '`'
                || (c == '\''
                    && (self.lang != Lang::Slash
                        || chars[i + 1..].iter().take(3).any(|&q| q == '\'')));
            if quote {
                push(&mut spans, std::mem::take(&mut plain), CODE_FG);
                let mut end = i + 1;
                while end < chars.len() && chars[end] != c {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                let end = (end + 1).min(chars.len());
                push(&mut spans, chars[i..end].iter().collect(), STRING);
                i = end;
                continue;
            }
            if c.is_alphanumeric() || c == '_' {
                let mut end = i;
                while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let word: String = chars[i..end].iter().collect();
                let color = if c.is_ascii_digit() {
                    Some(NUMBER)
                } else if KEYWORDS.contains(&word.as_str()) {
                    Some(KEYWORD)
                } else if c.is_uppercase() && word.len() > 1 {
                    Some(TYPE)
                } else {
                    None
                };
                match color {
                    Some(color) => {
                        push(&mut spans, std::mem::take(&mut plain), CODE_FG);
                        push(&mut spans, word, color);
                    }
                    None => plain.push_str(&word),
                }
                i = end;
                continue;
            }
            plain.push(c);
            i += 1;
        }
        push(&mut spans, plain, CODE_FG);
        spans
    }
}

// code keeps its spaces and breaks anywhere; every row is filled out with the
// code background so a block reads as one
fn wrap_code(spans: Vec<Span<'static>>, width: usize) -> Vec<Row> {
    let bg = |style: Style| style.bg(CODE_BG);
    let mut rows: Vec<Row> = vec![Vec::new()];
    let mut col = 0;
    for span in spans {
        let style = bg(span.style);
        let mut piece = String::new();
        for c in span.content.chars() {
            let w = c.width().unwrap_or(0);
            if col + w > width && col > 0 {
                rows.last_mut()
                    .expect("never empty")
                    .push(Span::styled(std::mem::take(&mut piece), style));
                rows.push(Vec::new());
                col = 0;
            }
            piece.push(c);
            col += w;
        }
        if !piece.is_empty() {
            rows.last_mut()
                .expect("never empty")
                .push(Span::styled(piece, style));
        }
    }
    let last = rows.len() - 1;
    for (i, row) in rows.iter_mut().enumerate() {
        let used: usize = row.iter().map(|s| text::width(&s.content)).sum();
        let fill = if i == last {
            width.saturating_sub(used)
        } else {
            0
        };
        row.push(Span::styled(" ".repeat(fill), bg(Style::new())));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| row.iter().map(|s| s.content.as_ref()).collect::<String>())
            .map(|s| s.trim_end().to_string())
            .collect()
    }

    #[test]
    fn renders_fences_and_inline_code() {
        let body = "look at `x`:\n```rust\nlet a = \"s\"; // hi\n```\ndone";
        let rows = rows(body, 40, Style::new());
        assert_eq!(plain(&rows), ["look at x:", "let a = \"s\"; // hi", "done"]);
        // inline code is styled apart
        assert_eq!(rows[0][1].content, "x");
        assert_eq!(rows[0][1].style.fg, Some(INLINE_CODE));
        // the code line: keyword, string and comment coloured
        let colored = |s: &str| {
            rows[1]
                .iter()
                .find(|span| span.content == s)
                .unwrap()
                .style
                .fg
        };
        assert_eq!(colored("let"), Some(KEYWORD));
        assert_eq!(colored("\"s\""), Some(STRING));
        assert_eq!(colored("// hi"), Some(COMMENT));
    }

    #[test]
    fn shows_suggestions_as_added_lines() {
        let rows = rows("```suggestion\nfoo();\n```", 40, Style::new());
        assert_eq!(plain(&rows), ["suggested change:", "+ foo();"]);
    }

    #[test]
    fn wraps_long_code() {
        let rows = rows("```\nabcdefghij\n```", 8, Style::new());
        assert_eq!(plain(&rows), ["abcdefgh", "ij"]);
    }

    #[test]
    fn block_comments_span_lines() {
        let rows = rows("```c\n/* a\nb */ int x;\n```", 40, Style::new());
        assert_eq!(rows[1][0].content, "b */");
        assert_eq!(rows[1][0].style.fg, Some(COMMENT));
    }
}
