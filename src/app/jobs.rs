// GitHub work on threads of its own, so the screen keeps going while it runs: each
// job sends back what it got, and the main loop hands that to on_done. what's
// running is in `busy`, for the tab bar
use super::{App, Page, SinceReview, Target, commits_after};
use crate::github::{Discussion, Event, Gh, Pr, PrSummary};
use crate::review::{Comment, plural};
use anyhow::Result;
use ratatui::crossterm::event::Event as InputEvent;

// what the main loop waits on: a key or the like, or a job that's finished
pub enum Msg {
    Input(InputEvent),
    Done(u64, Box<Done>),
}

pub enum Done {
    Prs(Result<Vec<PrSummary>>),
    Opened(u64, Result<Opened>),
    LookedUp(u64, Result<Pr>),
    Posted(u64, Posted),
    Chatted(u64, String, Result<(String, Result<Discussion>)>),
    ReRequested(u64, Vec<String>, Result<()>),
}

pub struct Opened {
    pr: Pr,
    diff: String,
    // the commit of your last review, and the diff from there if head builds on it
    since: Option<(String, Result<Option<String>>)>,
    discussion: Result<Discussion>,
}

pub struct Posted {
    review: Option<Result<String>>, // the review's url, if there was a review to post
    inline: usize,
    sent: usize,                  // replies that went
    failed: Vec<(usize, String)>, // replies that didn't: their comment index, and why
    viewed: Result<usize>,        // files ticked or unticked on GitHub
}

// a review that's posting, or that didn't post and waits for its PR to be opened again
pub struct Unposted {
    pub comments: Vec<Comment>,
    pub summary: String,
    pub event: Event,
}

impl App {
    fn spawn(&mut self, label: String, job: impl FnOnce(Gh) -> Done + Send + 'static) {
        self.job_id += 1;
        let id = self.job_id;
        self.busy.push((id, label));
        let tx = self.tx.clone();
        let gh = Gh::new(&self.repo.root);
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Done(id, Box::new(job(gh))));
        });
    }

    pub fn on_done(&mut self, id: u64, done: Done) {
        self.busy.retain(|(job, _)| *job != id);
        match done {
            Done::Prs(result) => self.prs_loaded(result),
            Done::Opened(number, result) => self.pr_opened(number, result),
            Done::LookedUp(number, result) => self.pr_looked_up(number, result),
            Done::Posted(number, posted) => self.review_posted(number, posted),
            Done::Chatted(number, body, result) => self.chat_sent(number, body, result),
            Done::ReRequested(number, who, result) => self.re_requested(number, who, result),
        }
    }

    // what's running, for the tab bar
    pub fn busy_labels(&self) -> Vec<&str> {
        self.busy.iter().map(|(_, label)| label.as_str()).collect()
    }

    pub(super) fn load_prs(&mut self) {
        if self.loading_prs {
            self.prs_stale = true;
            return;
        }
        self.loading_prs = true;
        if self.prs.is_empty() {
            self.prs_note = "loading open pull requests…".into();
        }
        let repo = self.repo.clone();
        self.spawn("loading PRs".into(), move |gh| {
            let mut prs = gh.list();
            if let Ok(prs) = &mut prs {
                let changes = repo.change_ids(prs.iter().map(|pr| pr.head.as_str()));
                for pr in prs {
                    pr.change = changes.get(&pr.head).cloned().unwrap_or_default();
                }
            }
            Done::Prs(prs)
        });
    }

    fn prs_loaded(&mut self, result: Result<Vec<PrSummary>>) {
        self.loading_prs = false;
        self.prs_loaded = true;
        let selected = self.selected_pr().map(|pr| pr.number);
        match result {
            Ok(prs) => {
                self.prs_note = if prs.is_empty() {
                    "no open pull requests".into()
                } else {
                    String::new()
                };
                self.prs = prs;
            }
            Err(err) => {
                self.prs.clear();
                self.prs_note = format!("{err:#}");
            }
        }
        self.refilter(selected);
        if std::mem::take(&mut self.prs_stale) {
            self.load_prs();
        }
    }

    // fetch a PR from GitHub to review. if you've reviewed it before and it's only had
    // commits added since, what's new is fetched too, to start with
    pub(super) fn open_pr(&mut self, number: u64) {
        let reviewed_at = self
            .prs
            .iter()
            .find(|summary| summary.number == number)
            .and_then(|summary| summary.last_review.as_ref())
            .filter(|review| review.by_me && !review.commit.is_empty())
            .map(|review| review.commit.clone());
        self.opening = Some(number);
        self.status = format!("loading #{number}…");
        let repo = self.repo.clone();
        self.spawn(format!("opening #{number}"), move |gh| {
            // the discussion alongside the rest, as neither needs the other
            let opened = std::thread::scope(|scope| {
                let discussion = scope.spawn(|| gh.discussion(number));
                let (mut pr, diff) = gh.open(number)?;
                repo.fill_change_ids(&mut pr.commits);
                let since = reviewed_at.filter(|base| *base != pr.head_oid).map(|base| {
                    let diff = gh.since(&base, &pr.head_oid);
                    (base, diff)
                });
                let discussion = discussion
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("fetching it crashed")));
                Ok(Opened {
                    pr,
                    diff,
                    since,
                    discussion,
                })
            });
            Done::Opened(number, opened)
        });
    }

    fn pr_opened(&mut self, number: u64, result: Result<Opened>) {
        // another PR was picked since: this one's not wanted
        if self.opening != Some(number) {
            return;
        }
        self.opening = None;
        let opened = match result {
            Ok(opened) => opened,
            Err(err) => {
                self.status = format!("couldn't load #{number}: {err:#}");
                return;
            }
        };
        let same = matches!(self.target, Some(Target::Pr(n)) if n == number);
        let pr = opened.pr;

        self.since_note.clear();
        self.since_tag = "";
        self.since_review = opened.since.and_then(|(base, diff)| {
            let short = &base[..base.len().min(7)];
            match diff {
                Ok(Some(diff)) => Some(SinceReview {
                    commits: commits_after(&pr.commits, &base),
                    base,
                    diff,
                }),
                Ok(None) => {
                    self.since_tag = "force-pushed since your review";
                    self.since_note =
                        format!("force-pushed since your review on {short}: showing everything");
                    None
                }
                Err(err) => {
                    self.since_tag = "couldn't get what's new since your review";
                    self.since_note = format!(
                        "couldn't get the changes since your review on {short}, \
                         showing everything: {err:#}"
                    );
                    None
                }
            }
        });
        if !same {
            self.show_all = false;
            self.discussion_scroll = 0;
            self.discussion_cursor = 0;
            self.chat_draft.clear();
        }
        self.pr_diff = opened.diff;
        self.set_discussion(opened.discussion);

        // what you've ticked "Viewed" on GitHub starts out viewed and folded here.
        // a reload keeps what you've ticked since
        self.github_viewed = self.discussion.viewed.clone();
        if !same {
            self.viewed = self.github_viewed.clone();
            self.collapsed = self.github_viewed.clone();
        }

        self.target_label = format!("#{} {}", pr.number, pr.title);
        self.target = Some(Target::Pr(number));
        self.pr = Some(pr);
        self.fit_event();
        self.show_pr_diff(same);
        if !self.since_note.is_empty() {
            self.status = self.since_note.clone();
        } else {
            self.status.clear();
        }
        self.pr_note.clear();
        self.dest = super::Dest::GitHub; // it's a PR, so that's where the review goes

        // a review of it that didn't post comes back
        if let Some(draft) = self.unposted.remove(&number) {
            self.comments.extend(draft.comments);
            if self.summary.trim().is_empty() {
                self.summary = draft.summary;
            }
            if draft.event != Event::Comment {
                self.event = draft.event;
            }
            self.fit_event();
            self.refresh_comments();
            self.status =
                "brought back your review that didn't post: Tab to Finish to try again".into();
        }
        if self.page == Page::Select {
            self.page = Page::Review;
        }
    }

    // not worth failing the PR over: say so and carry on without it
    pub(super) fn set_discussion(&mut self, result: Result<Discussion>) {
        match result {
            Ok(discussion) => {
                self.discussion = discussion;
                self.discussion_note.clear();
            }
            Err(err) => {
                self.discussion = Default::default();
                self.discussion_note = format!("couldn't load the discussion: {err:#}");
            }
        }
        let len = self.discussion.conversation.len() + self.discussion.threads.len();
        self.discussion_cursor = self.discussion_cursor.min(len.saturating_sub(1));
    }

    // local changes: the PR number typed on the Finish page
    pub(super) fn lookup_pr(&mut self, number: u64) {
        self.looking_up = Some(number);
        self.pr_note = format!("looking up #{number}…");
        self.spawn(format!("looking up #{number}"), move |gh| {
            Done::LookedUp(number, gh.open(number).map(|(pr, _)| pr))
        });
    }

    fn pr_looked_up(&mut self, number: u64, result: Result<Pr>) {
        if self.looking_up != Some(number) {
            return;
        }
        self.looking_up = None;
        match result {
            Ok(pr) => {
                self.pr_note.clear();
                self.pr = Some(pr);
                self.fit_event();
            }
            Err(err) => {
                self.pr = None;
                self.pr_note = format!("#{number}: {err:#}");
            }
        }
    }

    // the review, its replies, then the files you've marked viewed, in the background.
    // you're back on the PR list straight away; if it doesn't post, it's kept for
    // when you open the PR again
    pub(super) fn post_review(&mut self) {
        let (Some(pr), Some(review)) = (self.pr.clone(), self.github_review()) else {
            self.status = "no PR picked yet".into();
            return;
        };
        let number = pr.number;
        if self.posting.contains_key(&number) {
            self.status = format!("a review is still posting to #{number}: wait for it");
            return;
        }
        let event = self.event;

        // the "Viewed" ticks you changed here, when it's the PR itself being reviewed
        let (pr_id, mark, unmark) = if self.reviewing_pr() && !self.discussion.pr_id.is_empty() {
            let mut mark: Vec<String> = self
                .viewed
                .difference(&self.github_viewed)
                .cloned()
                .collect();
            let mut unmark: Vec<String> = self
                .github_viewed
                .difference(&self.viewed)
                .cloned()
                .collect();
            mark.sort();
            unmark.sort();
            (self.discussion.pr_id.clone(), mark, unmark)
        } else {
            (String::new(), Vec::new(), Vec::new())
        };

        self.posting.insert(
            number,
            Unposted {
                comments: self.comments.clone(),
                summary: self.summary.clone(),
                event,
            },
        );
        let replies: Vec<(usize, u64, String)> = review
            .replies
            .iter()
            .map(|reply| (reply.index, reply.to, reply.body.clone()))
            .collect();
        let empty = review.is_empty(event);
        let inline_count = review.inline.len();
        let (body, inline) = (review.body, review.inline);

        self.spawn(format!("posting to #{number}"), move |gh| {
            let review = (!empty).then(|| gh.post(&pr, event, &body, &inline));
            let mut posted = Posted {
                review,
                inline: inline_count,
                sent: 0,
                failed: Vec::new(),
                viewed: Ok(0),
            };
            if matches!(posted.review, Some(Err(_))) {
                return Done::Posted(number, posted);
            }
            for (index, to, body) in replies {
                match gh.reply(number, to, &body) {
                    Ok(_) => posted.sent += 1,
                    Err(err) => posted.failed.push((index, format!("{err:#}"))),
                }
            }
            if !pr_id.is_empty() {
                posted.viewed = gh
                    .set_viewed(&pr_id, &mark, &unmark)
                    .map(|()| mark.len() + unmark.len());
            }
            Done::Posted(number, posted)
        });
        self.review_done(format!("posting your review to #{number}…"));
    }

    fn review_posted(&mut self, number: u64, posted: Posted) {
        let Some(draft) = self.posting.remove(&number) else {
            return;
        };
        if let Some(Err(err)) = posted.review {
            self.unposted.insert(number, draft);
            self.status = format!(
                "couldn't post your review to #{number}: {err:#} · it's kept: open #{number} \
                 to try again"
            );
            return;
        }

        let mut parts = Vec::new();
        if let Some(Ok(url)) = &posted.review {
            parts.push(format!(
                "review posted to #{number} ({} line comments): {url}",
                posted.inline
            ));
        }
        if posted.sent > 0 {
            parts.push(format!("{} sent", plural(posted.sent, "reply")));
        }
        match posted.viewed {
            Ok(0) => {}
            Ok(n) => parts.push(format!("viewed ticks synced on {}", plural(n, "file"))),
            Err(err) => parts.push(format!("couldn't sync viewed files: {err:#}")),
        }
        let ok = posted.failed.is_empty();
        if !ok {
            // just the replies that didn't go, for next time
            let comments = posted
                .failed
                .iter()
                .filter_map(|(index, _)| draft.comments.get(*index).cloned())
                .collect();
            self.unposted.insert(
                number,
                Unposted {
                    comments,
                    summary: String::new(),
                    event: Event::Comment,
                },
            );
            parts.push(format!(
                "{} didn't go (kept: open #{number} to try again): {}",
                plural(posted.failed.len(), "reply"),
                posted.failed[0].1
            ));
        }
        self.status = format!("{}{}", if ok { "✓ " } else { "" }, parts.join(", "));
        self.load_prs(); // the list shows the new review
    }

    // a conversation comment, sent as soon as it's written
    pub(super) fn send_chat(&mut self) {
        let Some(Target::Pr(number)) = self.target else {
            return;
        };
        let body = std::mem::take(&mut self.chat_draft);
        self.status = format!("sending to #{number}…");
        self.spawn(format!("sending to #{number}"), move |gh| {
            let result = gh
                .comment(number, &body)
                .map(|url| (url, gh.discussion(number)));
            Done::Chatted(number, body, result)
        });
    }

    fn chat_sent(
        &mut self,
        number: u64,
        body: String,
        result: Result<(String, Result<Discussion>)>,
    ) {
        let here = matches!(self.target, Some(Target::Pr(n)) if n == number);
        match result {
            Ok((url, discussion)) => {
                if here {
                    self.set_discussion(discussion);
                    self.place_threads();
                    self.refresh_comments();
                    // show it where it landed
                    self.discussion_cursor = self.discussion.conversation.len().saturating_sub(1);
                    self.discussion_follow = true;
                }
                self.status = format!("✓ sent to #{number}'s conversation: {url}");
            }
            Err(err) => {
                if here {
                    self.chat_draft = body;
                    self.status = format!("couldn't send it (kept, T to try again): {err:#}");
                } else {
                    self.status = format!("couldn't send your message to #{number}: {err:#}");
                }
            }
        }
    }

    // `R` on the PR list: make sure before pinging anyone
    pub(super) fn confirm_re_review(&mut self) {
        let Some(pr) = self.selected_pr() else {
            return;
        };
        if pr.reviewers.is_empty() {
            self.status = format!("nobody's reviewed #{} yet: no one to ask again", pr.number);
            return;
        }
        self.modal = super::Modal::ConfirmReReview(pr.number, pr.reviewers.clone());
    }

    pub(super) fn re_request_review(&mut self, number: u64, reviewers: Vec<String>) {
        self.status = format!("asking for a re-review on #{number}…");
        self.spawn(format!("re-requesting #{number}"), move |gh| {
            let result = gh.request_review(number, &reviewers);
            Done::ReRequested(number, reviewers, result)
        });
    }

    fn re_requested(&mut self, number: u64, reviewers: Vec<String>, result: Result<()>) {
        // GitHub lists them as asked now; show it without waiting for a refresh
        if result.is_ok()
            && let Some(pr) = self.prs.iter_mut().find(|pr| pr.number == number)
        {
            for who in &reviewers {
                if !pr.requested.contains(who) {
                    pr.requested.push(who.clone());
                }
            }
        }
        self.status = match result {
            Ok(()) => format!("✓ asked {} to review #{number} again", reviewers.join(", ")),
            Err(err) => format!("couldn't re-request review on #{number}: {err:#}"),
        };
    }

    // what quitting now would lose
    pub fn quit_warning(&self) -> Option<String> {
        if let Some(number) = self.posting.keys().next() {
            return Some(format!(
                "A review is still posting to #{number}: quitting now may cut it off."
            ));
        }
        let mut lost = Vec::new();
        match self.comments.len() {
            0 => {}
            n => lost.push(plural(n, "comment")),
        }
        if !self.summary.trim().is_empty() {
            lost.push("your summary".into());
        }
        if !self.chat_draft.trim().is_empty() {
            lost.push("an unsent message".into());
        }
        if !self.unposted.is_empty() {
            lost.push("a review that didn't post".into());
        }
        (!lost.is_empty()).then(|| {
            format!(
                "Quit without exporting? {} will be lost.",
                lost.join(" and ")
            )
        })
    }
}
