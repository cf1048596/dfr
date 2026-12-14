// the "GitHub PR" destination on the Finish page
use super::App;
use crate::diff::Side;
use crate::github::{Event, Inline};
use crate::review::{Anchor, Kind, format_comment};

pub struct GithubReview {
    pub body: String,
    pub inline: Vec<Inline>,
    pub inline_comments: Vec<usize>, // which comments went inline, the rest are in the body
    pub replies: Vec<Reply>,         // answers in others' threads, sent after the review
}

pub struct Reply {
    pub index: usize, // the comment it is
    pub to: u64,
    pub author: String,
    pub body: String,
}

impl GithubReview {
    // only replies and nothing to say about the PR itself: no review to post, just them
    pub fn is_empty(&self, event: Event) -> bool {
        event == Event::Comment && self.inline.is_empty() && self.body.trim().is_empty()
    }
}

impl App {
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
        let mut replies = Vec::new();
        let text = |comment: &crate::review::Comment| match comment.kind {
            Kind::Note => comment.text.clone(),
            kind => format!("**{}:** {}", capitalize(kind.name()), comment.text),
        };

        for (index, comment) in self.comments.iter().enumerate() {
            if let Anchor::Reply { to, author } = &comment.anchor {
                replies.push(Reply {
                    index,
                    to: *to,
                    author: author.clone(),
                    body: text(comment),
                });
                continue;
            }
            let placed = match &comment.anchor {
                // written on the changes since your last review, an old-side line is in
                // the commit you reviewed, not the PR's base, so GitHub can't place it
                Anchor::Lines { end, .. } if comment.since.is_some() && end.side == Side::Old => {
                    None
                }
                Anchor::Lines { start, end } => pr.hunk_of(&comment.path, *end).map(|hunk| {
                    // a range has to sit inside one hunk of the PR, otherwise just its last line
                    let start = (start != end
                        && !(comment.since.is_some() && start.side == Side::Old)
                        && pr.hunk_of(&comment.path, *start) == Some(hunk))
                    .then_some(*start);
                    Inline {
                        path: comment.path.clone(),
                        start,
                        end: *end,
                        body: text(comment),
                    }
                }),
                Anchor::File | Anchor::Reply { .. } => None,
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
            replies,
        })
    }

    // what the preview shows when the review goes to GitHub
    pub fn github_preview(&self) -> String {
        let Some(pr) = &self.pr else {
            return format!("No PR yet.\n\n{}", self.pr_note);
        };
        let review = self.github_review().expect("pr is set");
        let mut out = format!(
            "# PR #{}: {}\n\nPosted as: {}\n{} line comments, {} in the review text, {}\n",
            pr.number,
            pr.title,
            if review.is_empty(self.event) {
                "just the replies, no review"
            } else {
                self.event.name()
            },
            review.inline.len(),
            self.comments.len() - review.inline.len() - review.replies.len(),
            crate::review::plural(review.replies.len(), "reply"),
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
        if !review.replies.is_empty() {
            out.push_str("\n## Replies, each in its thread\n");
        }
        for reply in &review.replies {
            out.push_str(&format!(
                "\n### to {} · {}\n\n{}\n",
                reply.author, self.comments[reply.index].location, reply.body
            ));
        }
        out
    }

    // what the review can be posted as: only a comment on your own PR
    pub fn events(&self) -> &'static [Event] {
        self.pr.as_ref().map_or(&Event::ALL, |pr| pr.events())
    }

    // back to a comment if the PR doesn't take what was picked
    pub(super) fn fit_event(&mut self) {
        if !self.events().contains(&self.event) {
            self.event = Event::Comment;
        }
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
