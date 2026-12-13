// review comments and the markdown they're exported as

use crate::diff::LineRef;

// how many lines of code to quote under each comment in the export
const MAX_QUOTED_LINES: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Note,
    Suggestion,
    Issue,
    Question,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Note, Kind::Suggestion, Kind::Issue, Kind::Question];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Note => "note",
            Kind::Suggestion => "suggestion",
            Kind::Issue => "issue",
            Kind::Question => "question",
        }
    }

    pub fn cycle(self, delta: isize) -> Kind {
        let index = Kind::ALL.iter().position(|&k| k == self).unwrap_or(0) as isize;
        let len = Kind::ALL.len() as isize;
        Kind::ALL[(index + delta).rem_euclid(len) as usize]
    }
}

#[derive(Clone, Debug)]
pub enum Anchor {
    File,
    Lines { start: LineRef, end: LineRef },
    // an answer in someone's thread on the PR: `to` is its first comment's id
    Reply { to: u64, author: String },
}

#[derive(Clone, Debug)]
pub struct Comment {
    pub path: String,
    pub anchor: Anchor,
    pub kind: Kind,
    pub text: String,
    pub location: String,          // "src/x.rs:40-45", fixed when it's written
    pub code: Vec<(char, String)>, // the diff lines it was written on, sign and text
    // written on a PR's changes since an earlier review: the commit its old side is,
    // rather than the PR's base. None for the whole diff
    pub since: Option<String>,
}

pub struct ExportInfo<'a> {
    pub scope: &'a str,
    pub summary: &'a str,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

pub fn export(info: &ExportInfo, comments: &[(&Comment, bool)]) -> String {
    let mut out = format!("# Code review: {}\n\n", info.scope);
    out.push_str(&format!(
        "{} changed, +{} -{}\n\n",
        plural(info.files, "file"),
        info.added,
        info.removed
    ));

    if !comments.is_empty() {
        out.push_str(
            "Please address the review comments below. \
             Each names the file and lines it refers to and quotes the code.\n\n",
        );
    }

    let summary = info.summary.trim();
    if !summary.is_empty() {
        out.push_str("## Summary\n\n");
        out.push_str(summary);
        out.push_str("\n\n");
    }

    if !comments.is_empty() {
        out.push_str("## Comments\n\n");
    }
    for (number, (comment, outdated)) in comments.iter().enumerate() {
        let outdated = if *outdated {
            " (no longer in the diff)"
        } else {
            ""
        };
        let title = format!(
            "{}. {} `{}`{}",
            number + 1,
            capitalize(comment.kind.name()),
            comment.location,
            outdated
        );
        out.push_str(&format_comment(comment, &title));
    }

    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

// "### title", the code it's on as a diff block, then the text
pub fn format_comment(comment: &Comment, title: &str) -> String {
    let mut out = format!("### {title}\n\n");
    if !comment.code.is_empty() {
        out.push_str("```diff\n");
        for (sign, text) in comment.code.iter().take(MAX_QUOTED_LINES) {
            out.push(*sign);
            out.push_str(text);
            out.push('\n');
        }
        if comment.code.len() > MAX_QUOTED_LINES {
            let more = comment.code.len() - MAX_QUOTED_LINES;
            out.push_str(&format!("  … {more} more lines\n"));
        }
        out.push_str("```\n\n");
    }
    out.push_str(comment.text.trim());
    out.push_str("\n\n");
    out
}

pub fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Side;

    #[test]
    fn exports_markdown() {
        let comment = Comment {
            path: "src/x.rs".into(),
            anchor: Anchor::Lines {
                start: LineRef {
                    side: Side::New,
                    no: 4,
                },
                end: LineRef {
                    side: Side::New,
                    no: 4,
                },
            },
            kind: Kind::Issue,
            text: "this can panic\n".into(),
            location: "src/x.rs:4".into(),
            code: vec![('+', "    foo.unwrap();".into())],
            since: None,
        };
        let info = ExportInfo {
            scope: "uncommitted changes",
            summary: "looks fine otherwise",
            files: 1,
            added: 1,
            removed: 0,
        };
        let text = export(&info, &[(&comment, false)]);
        assert!(text.starts_with("# Code review: uncommitted changes\n"));
        assert!(text.contains("## Summary\n\nlooks fine otherwise\n"));
        assert!(text.contains(
            "### 1. Issue `src/x.rs:4`\n\n```diff\n+    foo.unwrap();\n```\n\nthis can panic\n"
        ));
    }
}
