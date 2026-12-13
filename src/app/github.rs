// the "GitHub PR" destination on the Finish page
use super::App;
use crate::github::{Event, Gh, Inline};
use crate::review::{Anchor, Kind, format_comment};

pub struct GithubReview {
    pub body: String,
    pub inline: Vec<Inline>,
    pub inline_comments: Vec<usize>, // which comments went inline, the rest are in the body
}

impl App {
    // local changes: the PR number typed on the Finish page
    pub(super) fn lookup_pr(&mut self, number: u64) {
        match Gh::new(&self.repo.root).open(number) {
            Ok((pr, _)) => {
                self.pr_note.clear();
                self.pr = Some(pr);
            }
            Err(err) => {
                self.pr = None;
                self.pr_note = format!("#{number}: {err:#}");
            }
        }
    }

    pub fn set_dest(&mut self, dest: super::Dest) {
        self.dest = dest;
        if dest == super::Dest::GitHub && self.pr.is_none() {
            self.pr_note = "enter the number of the PR to post to".into();
        }
    }

    pub fn reviewing_pr(&self) -> bool {
        matches!(self.target, Some(super::Target::Pr(_)))
    }

    // split comments into line comments GitHub will take, and the rest for the review text
    pub fn github_review(&self) -> Option<GithubReview> {
        let pr = self.pr.as_ref()?;
        let mut inline = Vec::new();
        let mut inline_comments = Vec::new();
        let mut leftover = Vec::new();

        for (index, comment) in self.comments.iter().enumerate() {
            let placed = match &comment.anchor {
                Anchor::Lines { start, end } => pr.hunk_of(&comment.path, *end).map(|hunk| {
                    // a range has to sit inside one hunk of the PR, otherwise just its last line
                    let start = (start != end && pr.hunk_of(&comment.path, *start) == Some(hunk))
                        .then_some(*start);
                    Inline {
                        path: comment.path.clone(),
                        start,
                        end: *end,
                        body: match comment.kind {
                            Kind::Note => comment.text.clone(),
                            kind => format!("**{}:** {}", capitalize(kind.name()), comment.text),
                        },
                    }
                }),
                Anchor::File => None,
            };
            match placed {
                Some(line) => {
                    inline.push(line);
                    inline_comments.push(index);
                }
                None => leftover.push(comment),
            }
        }

        let mut body = self.summary.trim().to_string();
        for comment in leftover {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            let title = format!("{} `{}`", capitalize(comment.kind.name()), comment.location);
            body.push_str(format_comment(comment, &title).trim_end());
        }

        Some(GithubReview {
            body,
            inline,
            inline_comments,
        })
    }

    pub(super) fn post_review(&mut self) {
        let (Some(pr), Some(review)) = (&self.pr, self.github_review()) else {
            self.status = "no PR picked yet".into();
            return;
        };
        match Gh::new(&self.repo.root).post(pr, self.event, &review.body, &review.inline) {
            Ok(url) => {
                let message = format!(
                    "✓ review posted to #{} ({} line comments): {url}",
                    pr.number,
                    review.inline.len()
                );
                self.review_done(message);
            }
            Err(err) => self.status = format!("couldn't post: {err:#}"),
        }
    }

    // what the preview shows when the review goes to GitHub
    pub fn github_preview(&self) -> String {
        let Some(pr) = &self.pr else {
            return format!("No PR yet.\n\n{}", self.pr_note);
        };
        let review = self.github_review().expect("pr is set");
        let mut out = format!(
            "# PR #{}: {}\n\nPosted as: {}\n{} line comments, {} in the review text\n",
            pr.number,
            pr.title,
            self.event.name(),
            review.inline.len(),
            self.comments.len() - review.inline.len(),
        );
        out.push_str("\n## Review text\n\n");
        if review.body.is_empty() {
            out.push_str("(none)\n");
        } else {
            out.push_str(&review.body);
            out.push('\n');
        }
        if !review.inline.is_empty() {
            out.push_str("\n## Line comments\n");
        }
        for (line, &index) in review.inline.iter().zip(&review.inline_comments) {
            out.push_str(&format!(
                "\n### {}\n\n{}\n",
                self.comments[index].location, line.body
            ));
        }
        out
    }

    pub fn review_needs_body(&self) -> bool {
        self.event == Event::RequestChanges
            && self
                .github_review()
                .is_some_and(|review| review.body.trim().is_empty())
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
