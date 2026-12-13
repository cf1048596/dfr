mod github;
mod keys;
mod review;

use crate::diff::{self, FileDiff};
use crate::editor::TextInput;
use crate::github::{Gh, PrSummary};
use crate::review::{Anchor, Comment, ExportInfo, Kind};
use crate::vcs::{DiffSpec, Repo};
use anyhow::Result;
use ratatui::layout::Rect;
use std::collections::{HashMap, HashSet};

pub use review::Row;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Select,
    Review,
    Comments,
    Finish,
}

impl Page {
    pub const ALL: [Page; 4] = [Page::Select, Page::Review, Page::Comments, Page::Finish];

    pub fn title(self) -> &'static str {
        match self {
            Page::Select => "Select",
            Page::Review => "Review",
            Page::Comments => "Comments",
            Page::Finish => "Finish",
        }
    }

    pub fn index(self) -> usize {
        Page::ALL.iter().position(|&p| p == self).unwrap_or(0)
    }
}

// what the Review page shows
pub enum Target {
    Pr(u64),         // an open PR, diffed by GitHub
    Local(DiffSpec), // -w / -r
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dest {
    Clipboard,
    File,
    GitHub,
    Stdout,
}

impl Dest {
    pub const ALL: [Dest; 4] = [Dest::Clipboard, Dest::File, Dest::GitHub, Dest::Stdout];

    pub fn name(self) -> &'static str {
        match self {
            Dest::Clipboard => "Clipboard",
            Dest::File => "File",
            Dest::GitHub => "GitHub PR",
            Dest::Stdout => "Print to terminal",
        }
    }
}

// the rows of the form on the Finish page
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Summary,
    Dest,
    Path,
    Pr,
    Event,
    Export,
}

// printed once the terminal is restored
pub enum Outcome {
    Print(String),
}

pub enum EditTarget {
    NewComment {
        path: String,
        anchor: Anchor,
        location: String,
        code: Vec<(char, String)>,
    },
    Comment(usize),
    Conversation, // a message on the PR's conversation, sent as soon as it's saved
    Summary,
    OutputPath,
    PrNumber,
}

// slow work, run by the main loop after a draw so its "…" message shows
pub enum Pending {
    LoadPrs,
    OpenPr(u64),   // review this PR
    LookupPr(u64), // post local changes' review to this PR
    Post,
    SendChat, // chat_draft, to the PR's conversation
}

pub struct Editor {
    pub target: EditTarget,
    pub input: TextInput,
    pub kind: Kind,
    pub title: String,
    pub code: Vec<(char, String)>, // shown above the text box for context
}

impl Editor {
    pub fn has_kind(&self) -> bool {
        matches!(
            self.target,
            EditTarget::NewComment { .. } | EditTarget::Comment(_)
        )
    }

    pub fn multiline(&self) -> bool {
        !matches!(self.target, EditTarget::OutputPath | EditTarget::PrNumber)
    }
}

pub enum Modal {
    None,
    Editor(Box<Editor>),
    ConfirmQuit,
    Help,
    Discussion, // everything already said on the PR
}

// a PR you've reviewed before that's had commits added on top since
pub struct SinceReview {
    pub base: String,                         // the commit you reviewed
    pub diff: String,                         // from there to the PR's head
    pub commits: Vec<crate::vcs::CommitInfo>, // the ones added since, oldest first
}

// the commits after `base`, which is a full id where the list has short ones
fn commits_after(commits: &[crate::vcs::CommitInfo], base: &str) -> Vec<crate::vcs::CommitInfo> {
    match commits
        .iter()
        .position(|c| !c.short.is_empty() && base.starts_with(&c.short))
    {
        Some(index) => commits[index + 1..].to_vec(),
        None => commits.to_vec(),
    }
}

// something said on the PR, by its index in the conversation or the threads
pub enum Said {
    Post(usize),
    Thread(usize),
}

// where a comment sits in the current diff
#[derive(Clone, Copy)]
pub struct Pos {
    pub file: usize,
    pub line: Option<(usize, usize)>, // hunk, line. None for file comments and lost lines
}

// screen areas from the last draw, for mouse clicks
#[derive(Default)]
pub struct Hits {
    pub tabs: Vec<(u16, u16, Page)>,
    pub list: Rect,
    pub list_scroll: usize,
    pub list_rows: Vec<(u16, usize)>, // select page: screen y -> PR
    pub sidebar: Rect,
    pub sidebar_scroll: usize,
    pub diff: Rect,
    pub diff_rows: Vec<(u16, usize)>, // screen y -> row
    pub preview: Rect,
}

pub struct App {
    pub repo: Repo,
    pub page: Page,
    pub modal: Modal,
    pub status: String,
    pub quit: bool,
    pub outcome: Option<Outcome>,
    pub hits: Hits,

    // select page: the open PRs
    pub prs: Vec<PrSummary>,
    pub prs_note: String, // "loading…", an error, or why the list is empty
    prs_loaded: bool,
    pub select_cursor: usize,
    pub select_scroll: usize,
    pending: Option<Pending>,

    // what's being reviewed
    pub target: Option<Target>,
    pub target_label: String,
    pub commits: Vec<crate::vcs::CommitInfo>, // what it's made of, oldest first
    pr_diff: String,                          // the whole PR's diff
    pub since_review: Option<SinceReview>,    // just what's new since your last review
    pub show_all: bool,                       // show the whole PR even so
    pub since_note: String,                   // why there's no since_review, if you'd expect one
    pub since_tag: &'static str,              // the same in a few words, for the header
    pub discussion: crate::github::Discussion, // what others have said on the PR
    pub discussion_note: String,              // why there's none, if fetching it failed
    pub discussion_scroll: usize,
    pub discussion_cursor: usize, // the thread `R` answers in the `t` view
    pub discussion_follow: bool,  // scroll to it on the next draw
    back_to_discussion: bool,     // a reply's editor was opened from the `t` view
    chat_draft: String,           // a conversation comment on its way, or kept after failing
    pub thread_rows: HashMap<(usize, usize, usize), Vec<usize>>, // diff line -> threads on it

    // review page
    pub files: Vec<FileDiff>,
    pub viewed: HashSet<String>,
    pub collapsed: HashSet<String>,
    pub rows: Vec<Row>,
    pub cursor: usize,
    pub scroll: usize,
    pub visual: Option<usize>, // row a `v` selection started on
    pub page_height: usize,

    // comments, kept sorted in diff order
    pub comments: Vec<Comment>,
    pub comment_pos: Vec<Option<Pos>>,
    pub line_comments: HashMap<(usize, usize, usize), Vec<usize>>,
    pub file_comments: HashMap<usize, Vec<usize>>,
    pub comment_cursor: usize,
    pub comment_scroll: usize,
    last_deleted: Option<Comment>,

    // finish page
    pub summary: String,
    pub dest: Dest,
    pub output_path: String,
    pub field: Field,
    pub preview_scroll: usize,
    pub pr: Option<crate::github::Pr>,
    pub pr_note: String, // why there's no PR, or that it's being looked up
    pub event: crate::github::Event, // comment, request changes or approve
}

impl App {
    pub fn new(repo: Repo, output_path: String) -> Self {
        let mut app = App {
            repo,
            page: Page::Select,
            modal: Modal::None,
            status: String::new(),
            quit: false,
            outcome: None,
            hits: Hits::default(),
            prs: Vec::new(),
            prs_note: String::new(),
            prs_loaded: false,
            select_cursor: 0,
            select_scroll: 0,
            pending: None,
            target: None,
            target_label: String::new(),
            commits: Vec::new(),
            pr_diff: String::new(),
            since_review: None,
            show_all: false,
            since_note: String::new(),
            since_tag: "",
            discussion: Default::default(),
            discussion_note: String::new(),
            discussion_scroll: 0,
            discussion_cursor: 0,
            discussion_follow: false,
            back_to_discussion: false,
            chat_draft: String::new(),
            thread_rows: HashMap::new(),
            files: Vec::new(),
            viewed: HashSet::new(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            cursor: 0,
            scroll: 0,
            visual: None,
            page_height: 20,
            comments: Vec::new(),
            comment_pos: Vec::new(),
            line_comments: HashMap::new(),
            file_comments: HashMap::new(),
            comment_cursor: 0,
            comment_scroll: 0,
            last_deleted: None,
            summary: String::new(),
            dest: Dest::Clipboard,
            output_path,
            field: Field::Export,
            preview_scroll: 0,
            pr: None,
            pr_note: String::new(),
            event: crate::github::Event::Comment,
        };
        app.load_prs_soon();
        app
    }

    // `-w`: straight to reviewing uncommitted changes
    pub fn start_with_working_copy(&mut self) -> Result<()> {
        let spec = self.repo.working_copy()?;
        self.review_local(spec, "uncommitted changes".into())
    }

    // `-r rev`: straight to reviewing exactly that
    pub fn start_with_rev(&mut self, rev: &str) -> Result<()> {
        let spec = self.repo.revset(rev)?;
        self.review_local(spec, rev.to_string())
    }

    fn review_local(&mut self, spec: DiffSpec, label: String) -> Result<()> {
        let text = self.repo.diff(&spec)?;
        self.since_review = None;
        self.since_note.clear();
        self.since_tag = "";
        self.discussion = Default::default();
        self.discussion_note.clear();
        self.commits = self.repo.commits(&spec).unwrap_or_default();
        self.show_diff(&text, false);
        self.target = Some(Target::Local(spec));
        self.target_label = label;
        self.pr = None;
        self.page = Page::Review;
        Ok(())
    }

    // the PR list is fetched after the next draw, so "loading…" shows meanwhile
    fn load_prs_soon(&mut self) {
        if self.pending.is_none() {
            self.prs_note = "loading open pull requests…".into();
            self.pending = Some(Pending::LoadPrs);
        }
    }

    fn load_prs(&mut self) {
        self.prs_loaded = true;
        match Gh::new(&self.repo.root).list() {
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
        self.select_cursor = self.select_cursor.min(self.prs.len().saturating_sub(1));
    }

    pub fn open_selected_pr(&mut self) {
        if let Some(pr) = self.prs.get(self.select_cursor) {
            self.status = format!("loading #{}…", pr.number);
            self.pending = Some(Pending::OpenPr(pr.number));
        }
    }

    // fetch a PR's diff from GitHub and review it: if you've reviewed it before and
    // it's only had commits added since, just those to start with
    fn open_pr(&mut self, number: u64) {
        let same = matches!(self.target, Some(Target::Pr(n)) if n == number);
        let gh = Gh::new(&self.repo.root);
        match gh.open(number) {
            Ok((pr, text)) => {
                let reviewed_at = self
                    .prs
                    .iter()
                    .find(|summary| summary.number == number)
                    .and_then(|summary| summary.last_review.as_ref())
                    .filter(|review| review.by_me && !review.commit.is_empty())
                    .map(|review| review.commit.clone())
                    .filter(|commit| *commit != pr.head_oid);
                self.since_note.clear();
                self.since_tag = "";
                self.since_review = reviewed_at.and_then(|base| {
                    let short = &base[..base.len().min(7)];
                    match gh.since(&base, &pr.head_oid) {
                        Ok(Some(diff)) => Some(SinceReview {
                            commits: commits_after(&pr.commits, &base),
                            base,
                            diff,
                        }),
                        Ok(None) => {
                            self.since_tag = "force-pushed since your review";
                            self.since_note = format!(
                                "force-pushed since your review on {short}: showing everything"
                            );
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
                }
                self.pr_diff = text;
                if !same {
                    self.discussion_scroll = 0;
                    self.discussion_cursor = 0;
                    self.chat_draft.clear();
                }
                self.load_discussion(&gh, number);
                self.target_label = format!("#{} {}", pr.number, pr.title);
                self.target = Some(Target::Pr(number));
                self.pr = Some(pr);
                self.show_pr_diff(same);
                if !self.since_note.is_empty() {
                    self.status = self.since_note.clone();
                }
                self.pr_note.clear();
                self.dest = Dest::GitHub; // it's a PR, so that's where the review goes
                if self.page == Page::Select {
                    self.page = Page::Review;
                }
            }
            Err(err) => self.status = format!("couldn't load #{number}: {err:#}"),
        }
    }

    // the PR's changes since your last review, or all of them
    fn show_pr_diff(&mut self, keep_cursor: bool) {
        let text = match (&self.since_review, self.show_all) {
            (Some(since), false) => {
                self.commits = since.commits.clone();
                since.diff.clone()
            }
            _ => {
                self.commits = self
                    .pr
                    .as_ref()
                    .map(|pr| pr.commits.clone())
                    .unwrap_or_default();
                self.pr_diff.clone()
            }
        };
        self.show_diff(&text, keep_cursor);
    }

    // threads on lines of the diff on screen. GitHub gives their lines in the PR's
    // whole diff: new-side lines are the head's, so they're in a since-review diff too,
    // but old-side ones are the PR base's and only line up in the whole diff
    fn place_threads(&mut self) {
        self.thread_rows.clear();
        let whole = self.viewing_since().is_none();
        for (index, thread) in self.discussion.threads.iter().enumerate() {
            let Some(at) = thread.line else { continue };
            if at.side == crate::diff::Side::Old && !whole {
                continue;
            }
            let Some((f, file)) = self
                .files
                .iter()
                .enumerate()
                .find(|(_, file)| file.path == thread.path)
            else {
                continue;
            };
            let found = file.hunks.iter().enumerate().find_map(|(h, hunk)| {
                let l = hunk.lines.iter().position(|line| line.line_ref() == at)?;
                Some((f, h, l))
            });
            if let Some(key) = found {
                self.thread_rows.entry(key).or_default().push(index);
            }
        }
    }

    // the diff line a thread is shown under, by its id
    pub fn thread_row(&self, id: u64) -> Option<(usize, usize, usize)> {
        let index = self.discussion.threads.iter().position(|t| t.id == id)?;
        self.thread_rows
            .iter()
            .find(|(_, threads)| threads.contains(&index))
            .map(|(&key, _)| key)
    }

    // write an answer in a thread: it goes with your review, like your other comments
    pub fn reply_to_thread(&mut self, index: usize) {
        let Some(thread) = self.discussion.threads.get(index) else {
            return;
        };
        if thread.id == 0 {
            self.status = "GitHub didn't say which comment that thread starts with".into();
            return;
        }
        let author = thread.posts[0].author.clone();
        let no = thread.line.map_or(thread.original_line, |at| at.no);
        let target = EditTarget::NewComment {
            path: thread.path.clone(),
            anchor: Anchor::Reply {
                to: thread.id,
                author: author.clone(),
            },
            location: format!("{}:{no} (reply to {author})", thread.path),
            code: thread.code.clone(),
        };
        self.open_editor(target);
    }

    // not worth failing the PR over: say so and carry on without it
    fn load_discussion(&mut self, gh: &Gh, number: u64) {
        match gh.discussion(number) {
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

    // what the `t` view has selected: conversation first, then the threads
    pub fn selected_said(&self) -> Option<Said> {
        let posts = self.discussion.conversation.len();
        let i = self.discussion_cursor;
        if i < posts {
            Some(Said::Post(i))
        } else if i - posts < self.discussion.threads.len() {
            Some(Said::Thread(i - posts))
        } else {
            None
        }
    }

    // `T`, or `c` in the `t` view: write in the PR's conversation. with a post, it's
    // quoted and its author mentioned, which is how a reply goes there
    pub fn new_chat(&mut self, quote: Option<usize>) {
        if !self.reviewing_pr() {
            self.status = "only pull requests have a conversation to write in".into();
            return;
        }
        let text = match quote.and_then(|i| self.discussion.conversation.get(i)) {
            Some(post) => {
                const MAX_QUOTED: usize = 6;
                let lines: Vec<&str> = post.body.lines().collect();
                let mut quoted: String = lines
                    .iter()
                    .take(MAX_QUOTED)
                    .map(|line| format!("> {line}\n"))
                    .collect();
                if lines.len() > MAX_QUOTED {
                    quoted.push_str("> …\n");
                }
                format!("{quoted}\n@{} ", post.author)
            }
            None => self.chat_draft.clone(),
        };
        self.open_editor(EditTarget::Conversation);
        if let Modal::Editor(editor) = &mut self.modal {
            editor.input = TextInput::new(&text);
        }
    }

    fn send_chat(&mut self) {
        let Some(Target::Pr(number)) = self.target else {
            return;
        };
        let body = std::mem::take(&mut self.chat_draft);
        let gh = Gh::new(&self.repo.root);
        match gh.comment(number, &body) {
            Ok(url) => {
                self.load_discussion(&gh, number);
                self.place_threads();
                self.refresh_comments();
                // show it where it landed
                self.discussion_cursor = self.discussion.conversation.len().saturating_sub(1);
                self.discussion_follow = true;
                self.status = format!("✓ sent to #{number}'s conversation: {url}");
            }
            Err(err) => {
                self.chat_draft = body;
                self.status = format!("couldn't send it (kept, T to try again): {err:#}");
            }
        }
    }

    // in the `t` view: n/p between what's been said
    pub fn move_discussion_cursor(&mut self, delta: isize) {
        let len = self.discussion.conversation.len() + self.discussion.threads.len();
        if len == 0 {
            return;
        }
        let at = self.discussion_cursor as isize + delta;
        self.discussion_cursor = at.clamp(0, len as isize - 1) as usize;
        self.discussion_follow = true;
    }

    // `R` there: answer the selected thread, then come back
    pub fn reply_from_discussion(&mut self) {
        self.back_to_discussion = true;
        match self.selected_said() {
            Some(Said::Thread(index)) => self.reply_to_thread(index),
            Some(Said::Post(index)) => self.new_chat(Some(index)),
            None => self.new_chat(None),
        }
        if !matches!(self.modal, Modal::Editor(_)) {
            self.back_to_discussion = false;
            self.modal = Modal::Discussion;
        }
    }

    // `c` there: a new comment on the conversation, then back
    pub fn chat_from_discussion(&mut self) {
        self.back_to_discussion = true;
        self.new_chat(None);
        if !matches!(self.modal, Modal::Editor(_)) {
            self.back_to_discussion = false;
            self.modal = Modal::Discussion;
        }
    }

    // enter there: show the selected thread in the diff
    pub fn jump_to_thread(&mut self) {
        let Some(Said::Thread(index)) = self.selected_said() else {
            self.status = "that's on the conversation, not on a line (R to reply to it)".into();
            self.modal = Modal::Discussion;
            return;
        };
        let thread = &self.discussion.threads[index];
        let Some((f, h, l)) = self.thread_row(thread.id) else {
            self.status =
                "that thread isn't on a line of this diff (outdated, or press a for everything)"
                    .into();
            self.modal = Modal::Discussion;
            return;
        };
        let path = self.files[f].path.clone();
        if self.collapsed.remove(&path) {
            self.rebuild_rows();
        }
        if let Some(row) = self.rows.iter().position(|&r| r == Row::Line(f, h, l)) {
            self.cursor = row;
        }
        self.visual = None;
        self.page = Page::Review;
    }

    // after a reply's editor closes, the `t` view it came from comes back
    pub fn editor_closed(&mut self) {
        if std::mem::take(&mut self.back_to_discussion) && matches!(self.modal, Modal::None) {
            self.modal = Modal::Discussion;
        }
    }

    // `R` on the Review page: answer the thread on this line, an open one first
    pub fn reply_here(&mut self) {
        let Some(row) = self.cursor_row() else { return };
        let threads = self.threads_at(row);
        let pick = threads
            .iter()
            .copied()
            .find(|&i| !self.discussion.threads[i].resolved)
            .or(threads.first().copied());
        match pick {
            Some(index) => self.reply_to_thread(index),
            None => self.status = "no thread on this line (t lists them all)".into(),
        }
    }

    // `t`: everything already said on the PR
    pub fn open_discussion(&mut self) {
        if !self.reviewing_pr() {
            self.status = "only pull requests have a discussion to show".into();
        } else if !self.discussion_note.is_empty() {
            self.status = self.discussion_note.clone();
        } else {
            self.modal = Modal::Discussion;
        }
    }

    // the commit the diff on screen starts from, when it's not the PR's base
    pub fn viewing_since(&self) -> Option<&str> {
        match (&self.since_review, self.show_all) {
            (Some(since), false) => Some(&since.base),
            _ => None,
        }
    }

    // `a`: between what's new since your last review and the whole PR
    pub fn toggle_show_all(&mut self) {
        if self.since_review.is_none() {
            self.status = if !self.since_note.is_empty() {
                self.since_note.clone()
            } else if self.reviewing_pr() {
                "showing the whole PR: there's no review of yours from before newer commits".into()
            } else {
                "only for pull requests you've reviewed before".into()
            };
            return;
        }
        self.show_all = !self.show_all;
        self.show_pr_diff(false);
        self.status = if self.show_all {
            "showing the whole PR".into()
        } else {
            "showing only what's new since your last review".into()
        };
    }

    fn show_diff(&mut self, text: &str, same_target: bool) {
        self.files = diff::parse(text);
        self.place_threads();
        self.visual = None;
        if !same_target {
            self.cursor = 0;
            self.scroll = 0;
        }
        self.rebuild_rows();
        self.refresh_comments();
        if self.files.is_empty() {
            self.status = "nothing changed in this diff".into();
        }
    }

    pub fn go_to(&mut self, page: Page) {
        if page != Page::Select && self.target.is_none() {
            if self.status.is_empty() {
                self.status = "pick a pull request first: enter opens it".into();
            }
            return;
        }
        if page == Page::Select && !self.prs_loaded {
            self.load_prs_soon();
        }
        if page == Page::Finish {
            self.field = Field::Export;
            self.preview_scroll = 0;
        }
        self.page = page;
    }

    pub fn switch_page(&mut self, delta: isize) {
        let len = Page::ALL.len() as isize;
        let index = (self.page.index() as isize + delta).clamp(0, len - 1);
        self.go_to(Page::ALL[index as usize]);
    }

    // `r`: the PR list on Select, otherwise the diff being reviewed
    fn reload(&mut self) {
        if self.page == Page::Select {
            self.load_prs_soon();
            return;
        }
        match &self.target {
            Some(Target::Pr(number)) => {
                self.status = format!("reloading #{number}…");
                self.pending = Some(Pending::OpenPr(*number));
            }
            Some(Target::Local(spec)) => match self.repo.diff(spec) {
                Ok(text) => {
                    self.commits = self.repo.commits(spec).unwrap_or_default();
                    self.show_diff(&text, true);
                    self.status = "reloaded".into();
                }
                Err(err) => self.status = format!("reload failed: {err:#}"),
            },
            None => {}
        }
    }

    // slow work (gh calls), run by the main loop after a draw
    pub fn run_pending(&mut self) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        match pending {
            Pending::LoadPrs => self.load_prs(),
            Pending::OpenPr(number) => self.open_pr(number),
            Pending::LookupPr(number) => self.lookup_pr(number),
            Pending::Post => self.post_review(),
            Pending::SendChat => self.send_chat(),
        }
        true
    }

    // "#123 fix the parser", "uncommitted changes", "main..feature"
    pub fn scope(&self) -> String {
        if self.target.is_none() {
            return "nothing picked".into();
        }
        self.target_label.clone()
    }

    pub fn has_unsaved_work(&self) -> bool {
        !self.comments.is_empty()
            || !self.summary.trim().is_empty()
            || !self.chat_draft.trim().is_empty()
    }

    pub fn request_quit(&mut self) {
        if self.has_unsaved_work() {
            self.modal = Modal::ConfirmQuit;
        } else {
            self.quit = true;
        }
    }

    pub fn finish_fields(&self) -> Vec<Field> {
        let mut fields = vec![Field::Summary, Field::Dest];
        match self.dest {
            Dest::File => fields.push(Field::Path),
            Dest::GitHub => fields.extend([Field::Pr, Field::Event]),
            _ => {}
        }
        fields.push(Field::Export);
        fields
    }

    pub fn export_text(&self) -> String {
        let info = ExportInfo {
            scope: &self.scope(),
            summary: &self.summary,
            files: self.files.len(),
            added: self.files.iter().map(|f| f.added).sum(),
            removed: self.files.iter().map(|f| f.removed).sum(),
        };
        let comments: Vec<(&Comment, bool)> = self
            .comments
            .iter()
            .zip(&self.comment_pos)
            .map(|(comment, pos)| (comment, self.is_outdated(comment, *pos)))
            .collect();
        crate::review::export(&info, &comments)
    }

    pub fn is_outdated(&self, comment: &Comment, pos: Option<Pos>) -> bool {
        match (pos, &comment.anchor) {
            (_, Anchor::Reply { to, .. }) => !self.discussion.threads.iter().any(|t| t.id == *to),
            (None, _) => true,
            (Some(pos), Anchor::Lines { .. }) => pos.line.is_none(),
            (Some(_), Anchor::File) => false,
        }
    }

    fn export(&mut self) {
        // approving needs no text, so this goes before the "nothing to export" check
        if self.dest == Dest::GitHub {
            if self.pr.is_none() {
                self.status = "no PR yet: pick the PR field and enter its number".into();
            } else if !self.has_unsaved_work() && self.event != crate::github::Event::Approve {
                self.status = "nothing to post yet: add comments or a summary".into();
            } else if self.review_needs_body() {
                self.status =
                    "GitHub needs some text to request changes: s writes a summary".into();
            } else {
                self.status = "posting the review…".into();
                self.pending = Some(Pending::Post);
            }
            return;
        }
        if !self.has_unsaved_work() {
            self.status =
                "nothing to export yet: add comments on the Review page or write a summary".into();
            return;
        }
        let text = self.export_text();
        let count = match self.comments.len() {
            1 => "1 comment".to_string(),
            n => format!("{n} comments"),
        };

        let done = match self.dest {
            Dest::Clipboard => match crate::clipboard::copy(&text) {
                Ok(how) => format!("✓ review ({count}) copied to the clipboard with {how}"),
                Err(err) => {
                    self.status = format!("couldn't copy: {err:#}");
                    return;
                }
            },
            Dest::File => {
                let path = self.output_path.trim();
                if path.is_empty() {
                    self.status = "enter a file name first".into();
                    return;
                }
                if let Err(err) = std::fs::write(path, &text) {
                    self.status = format!("couldn't write {path}: {err}");
                    return;
                }
                format!("✓ review ({count}) written to {path}")
            }
            // the terminal only has room for it once dfr is gone
            Dest::Stdout => {
                self.outcome = Some(Outcome::Print(text));
                self.quit = true;
                return;
            }
            Dest::GitHub => unreachable!("posted above"),
        };
        self.review_done(done);
    }

    // sent: start over on the PR list, which reloads to show the new review
    pub(super) fn review_done(&mut self, message: String) {
        self.comments.clear();
        self.last_deleted = None;
        self.refresh_comments();
        self.comment_cursor = 0;
        self.summary.clear();
        self.viewed.clear();
        self.collapsed.clear();
        self.files.clear();
        self.rows.clear();
        self.cursor = 0;
        self.scroll = 0;
        self.visual = None;
        self.target = None;
        self.target_label.clear();
        self.commits.clear();
        self.pr_diff.clear();
        self.since_review = None;
        self.show_all = false;
        self.since_note.clear();
        self.since_tag = "";
        self.discussion = Default::default();
        self.discussion_note.clear();
        self.thread_rows.clear();
        self.pr = None;
        self.pr_note.clear();
        self.dest = Dest::Clipboard;
        self.event = crate::github::Event::Comment;
        self.page = Page::Select;
        self.load_prs_soon();
        self.status = message;
    }

    // open the text box for a comment, the summary or the output path
    fn open_editor(&mut self, target: EditTarget) {
        let (text, kind, title, code) = match &target {
            EditTarget::NewComment { location, code, .. } => (
                String::new(),
                Kind::Note,
                format!("New comment · {location}"),
                code.clone(),
            ),
            EditTarget::Comment(index) => {
                let comment = &self.comments[*index];
                (
                    comment.text.clone(),
                    comment.kind,
                    format!("Edit comment · {}", comment.location),
                    comment.code.clone(),
                )
            }
            EditTarget::Summary => (
                self.summary.clone(),
                Kind::Note,
                "Overall summary".to_string(),
                Vec::new(),
            ),
            EditTarget::Conversation => (
                String::new(), // new_chat fills it in
                Kind::Note,
                match self.target {
                    Some(Target::Pr(number)) => {
                        format!("#{number}'s conversation · enter sends it right away")
                    }
                    _ => "Conversation".to_string(),
                },
                Vec::new(),
            ),
            EditTarget::OutputPath => (
                self.output_path.clone(),
                Kind::Note,
                "Write the review to".to_string(),
                Vec::new(),
            ),
            EditTarget::PrNumber => (
                self.pr
                    .as_ref()
                    .map(|pr| pr.number.to_string())
                    .unwrap_or_default(),
                Kind::Note,
                "PR number".to_string(),
                Vec::new(),
            ),
        };
        self.modal = Modal::Editor(Box::new(Editor {
            target,
            input: TextInput::new(&text),
            kind,
            title,
            code,
        }));
    }

    fn save_editor(&mut self, editor: Editor) {
        let text = editor.input.text.trim_end().to_string();
        match editor.target {
            EditTarget::NewComment {
                path,
                anchor,
                location,
                code,
            } => {
                if text.trim().is_empty() {
                    self.status = "empty comment discarded".into();
                    return;
                }
                self.comments.push(Comment {
                    path,
                    anchor,
                    kind: editor.kind,
                    text,
                    location,
                    code,
                    since: self.viewing_since().map(String::from),
                });
                self.visual = None;
                self.refresh_comments();
                self.status = format!(
                    "comment added ({} total), Tab twice to finish",
                    self.comments.len()
                );
            }
            EditTarget::Comment(index) => {
                if text.trim().is_empty() {
                    self.delete_comment(index);
                    return;
                }
                let comment = &mut self.comments[index];
                comment.text = text;
                comment.kind = editor.kind;
                self.status = "comment updated".into();
            }
            EditTarget::Summary => self.summary = text,
            EditTarget::Conversation => {
                if text.trim().is_empty() {
                    self.chat_draft.clear();
                    self.status = "empty message discarded".into();
                    return;
                }
                self.chat_draft = text;
                self.status = "sending…".into();
                self.pending = Some(Pending::SendChat);
            }
            EditTarget::OutputPath => self.output_path = text.trim().to_string(),
            EditTarget::PrNumber => match text.trim().trim_start_matches('#').parse() {
                Ok(number) => {
                    self.pr_note = format!("looking up #{number}…");
                    self.pending = Some(Pending::LookupPr(number));
                }
                Err(_) => self.status = "that's not a PR number".into(),
            },
        }
    }

    fn delete_comment(&mut self, index: usize) {
        if index >= self.comments.len() {
            return;
        }
        let comment = self.comments.remove(index);
        self.last_deleted = Some(comment);
        self.refresh_comments();
        self.comment_cursor = self
            .comment_cursor
            .min(self.comments.len().saturating_sub(1));
        self.status = "comment deleted, u to undo".into();
    }

    fn undo_delete(&mut self) {
        match self.last_deleted.take() {
            Some(comment) => {
                self.comments.push(comment);
                self.refresh_comments();
                self.status = "comment restored".into();
            }
            None => self.status = "nothing to undo".into(),
        }
    }

    // find where each comment sits in the current diff, sort them into diff order,
    // and index them by row for drawing
    pub fn refresh_comments(&mut self) {
        let file_index: HashMap<&str, usize> = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.as_str(), i))
            .collect();

        let positions: Vec<Option<Pos>> = self
            .comments
            .iter()
            .map(|comment| {
                let file = *file_index.get(comment.path.as_str())?;
                let line = match &comment.anchor {
                    Anchor::File => None,
                    // under the thread it answers, wherever that is
                    Anchor::Reply { to, .. } => self.thread_row(*to).map(|(_, h, l)| (h, l)),
                    // an old-side line is only the same line in a diff from the same commit
                    Anchor::Lines { end, .. }
                        if end.side == crate::diff::Side::Old
                            && comment.since.as_deref() != self.viewing_since() =>
                    {
                        None
                    }
                    Anchor::Lines { end, .. } => self.files[file]
                        .hunks
                        .iter()
                        .enumerate()
                        .find_map(|(h, hunk)| {
                            let l = hunk.lines.iter().position(|l| l.line_ref() == *end)?;
                            Some((h, l))
                        }),
                };
                Some(Pos { file, line })
            })
            .collect();

        // stable sort, so comments on the same line stay in the order written
        let mut order: Vec<usize> = (0..self.comments.len()).collect();
        order.sort_by_key(|&i| match positions[i] {
            Some(pos) => (
                pos.file,
                pos.line.map(|(h, l)| (h, l + 1)).unwrap_or((0, 0)),
            ),
            None => (usize::MAX, (0, 0)),
        });
        let mut comments: Vec<Option<Comment>> = std::mem::take(&mut self.comments)
            .into_iter()
            .map(Some)
            .collect();
        self.comments = order
            .iter()
            .map(|&i| comments[i].take().expect("each index once"))
            .collect();
        self.comment_pos = order.iter().map(|&i| positions[i]).collect();

        self.line_comments.clear();
        self.file_comments.clear();
        for (i, pos) in self.comment_pos.iter().enumerate() {
            let Some(pos) = pos else { continue };
            match pos.line {
                Some((h, l)) => self
                    .line_comments
                    .entry((pos.file, h, l))
                    .or_default()
                    .push(i),
                None => self.file_comments.entry(pos.file).or_default().push(i),
            }
        }
    }

    pub fn comment_count(&self, file: usize) -> usize {
        self.comment_pos
            .iter()
            .filter(|pos| pos.is_some_and(|p| p.file == file))
            .count()
    }
}
