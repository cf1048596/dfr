// posting a review to a GitHub pull request, through the `gh` cli

use crate::diff::{self, LineRef, Side};
use crate::vcs::CommitInfo;
use anyhow::{Context, Result, bail};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Comment,
    RequestChanges,
    Approve,
}

impl Event {
    pub const ALL: [Event; 3] = [Event::Comment, Event::RequestChanges, Event::Approve];

    pub fn name(self) -> &'static str {
        match self {
            Event::Comment => "Comment",
            Event::RequestChanges => "Request changes",
            Event::Approve => "Approve",
        }
    }

    fn api_name(self) -> &'static str {
        match self {
            Event::Comment => "COMMENT",
            Event::RequestChanges => "REQUEST_CHANGES",
            Event::Approve => "APPROVE",
        }
    }
}

#[derive(Clone)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub head_oid: String,
    pub mine: bool,               // you opened it
    pub commits: Vec<CommitInfo>, // oldest first
    // every line in the PR's diff, by path and side, mapped to an id for its hunk:
    // GitHub only takes line comments on these, and a range has to stay in one hunk
    lines: HashMap<(String, LineRef), usize>,
}

impl Pr {
    // GitHub won't let you approve or request changes on your own PR (HTTP 422)
    pub fn events(&self) -> &'static [Event] {
        if self.mine {
            &[Event::Comment]
        } else {
            &Event::ALL
        }
    }

    pub fn hunk_of(&self, path: &str, line: LineRef) -> Option<usize> {
        self.lines.get(&(path.to_string(), line)).copied()
    }
}

// just what the PR list shows: ~50 nodes a PR instead of thousands
const LIST_QUERY: &str = "
query($owner: String!, $name: String!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 100, orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes {
        number title headRefName isDraft updatedAt headRefOid
        author { login }
        commits(last: 1) { nodes { commit { committedDate messageHeadline } } }
        reviews(last: 50) { nodes { author { __typename login } state submittedAt commit { oid } } }
        reviewRequests(first: 20) {
          nodes { requestedReviewer { ... on User { login } ... on Bot { login } ... on Mannequin { login } ... on Team { combinedSlug } } }
        }
      }
    }
  }
}";

// one line per PR: you, then the fields parse_pr reads
const LIST_JQ: &str = concat!(
    r#".data.viewer.login as $me | .data.repository.pullRequests.nodes[] | ["#,
    r#"$me, (.number | tostring), .title, .headRefName, (.author.login // "ghost"), "#,
    r#".updatedAt, (.isDraft | tostring), .headRefOid, "#,
    r#"((.commits.nodes | last | .commit.committedDate) // ""), "#,
    r#"([.reviews.nodes[] | select(.state != "PENDING") | "#,
    r#"[(.author.login // "ghost"), .state, (.submittedAt // ""), (.commit.oid // ""), "#,
    r#"(.author.__typename // "")] "#,
    r#"| join("\u001d")] | join("\u001e")), "#,
    r#"([.reviewRequests.nodes[] | .requestedReviewer | (.login // .combinedSlug)] "#,
    r#"| map(select(. != null)) | join("\u001e")), "#,
    r#"((.commits.nodes | last | .commit.messageHeadline) // "")"#,
    r#"] | join("\u001f")"#,
);

// a row of the PR list
pub struct PrSummary {
    pub number: u64,
    pub title: String,
    pub branch: String,
    pub author: String,
    pub updated: i64, // unix seconds
    pub draft: bool,
    pub latest_commit: String, // first line of the newest commit's message
    pub head: String,          // the newest commit's id
    pub change: String,        // its jj change id, if jj has it
    pub mine: bool,            // you opened it
    pub last_review: Option<LastReview>,
    // people other than you who've reviewed it, latest first: who a re-review goes to
    pub reviewers: Vec<String>,
    // who else has been asked to review and hasn't yet: logins, and org/team for teams
    pub requested: Vec<String>,
    pub asked_me: bool, // you've been asked, by name rather than through a team
}

// your latest review if you've reviewed it, otherwise the latest by anyone
pub struct LastReview {
    pub by_me: bool,
    pub reviewer: String,
    pub state: String,     // APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED
    pub new_commits: bool, // commits were pushed after it
    pub commit: String,    // the head it was made on, if GitHub says
}

// one PR from the list query, fields split on \x1f, reviews and requested reviewers on
// \x1e, review fields on \x1d
fn parse_pr(line: &str, me: &str) -> Option<PrSummary> {
    let fields: Vec<&str> = line.split('\x1f').collect();
    let [
        number,
        title,
        branch,
        author,
        updated,
        draft,
        head,
        last_commit,
        reviews,
        requested,
        latest_commit,
    ] = fields[..]
    else {
        return None;
    };

    // (who, state, when, commit, User or Bot) for each submitted review, oldest first.
    // the author's own "reviews" are just replies to threads, so they don't count
    let reviews: Vec<[&str; 5]> = reviews
        .split('\x1e')
        .filter_map(|review| {
            let parts: Vec<&str> = review.split('\x1d').collect();
            let review: [&str; 5] = parts.try_into().ok()?;
            (review[0] != author).then_some(review)
        })
        .collect();
    // bots can't be asked again through the API, and asking yourself makes no sense
    let mut reviewers: Vec<String> = Vec::new();
    for &[who, .., kind] in reviews.iter().rev() {
        if kind != "Bot" && who != me && who != "ghost" && !reviewers.iter().any(|r| r == who) {
            reviewers.push(who.to_string());
        }
    }
    let last_commit = parse_iso_time(last_commit);
    let last_review = reviews
        .iter()
        .rev()
        .find(|r| !me.is_empty() && r[0] == me)
        .or(reviews.last())
        .map(|&[reviewer, state, at, commit, _]| LastReview {
            by_me: !me.is_empty() && reviewer == me,
            reviewer: reviewer.to_string(),
            state: state.to_string(),
            // the commit it was made on if GitHub says, otherwise compare times
            new_commits: if commit.is_empty() {
                last_commit > parse_iso_time(at)
            } else {
                commit != head
            },
            commit: commit.to_string(),
        });

    Some(PrSummary {
        number: number.parse().ok()?,
        title: title.to_string(),
        branch: branch.to_string(),
        author: author.to_string(),
        updated: parse_iso_time(updated).unwrap_or(0),
        draft: draft == "true",
        latest_commit: latest_commit.to_string(),
        head: head.to_string(),
        change: String::new(),
        mine: !me.is_empty() && author == me,
        last_review,
        reviewers,
        asked_me: !me.is_empty() && requested.split('\x1e').any(|who| who == me),
        requested: requested
            .split('\x1e')
            .filter(|who| !who.is_empty() && *who != me)
            .map(str::to_string)
            .collect(),
    })
}

// what people have already said on a PR
#[derive(Default)]
pub struct Discussion {
    pub threads: Vec<Thread>,    // on lines of the diff, in GitHub's order
    pub conversation: Vec<Post>, // PR comments and review summaries, oldest first
    pub pr_id: String,           // the PR's node id, which marking files viewed needs
    // files you've ticked "Viewed" on GitHub, and not changed since: GitHub drops
    // the tick (DISMISSED) when new commits touch a file
    pub viewed: HashSet<String>,
}

// a comment on lines and its replies
pub struct Thread {
    pub id: u64, // its first comment's, which replies go to
    pub path: String,
    pub line: Option<LineRef>, // where it is in the PR's diff now; None once outdated
    pub original_line: u32,    // where it was written, for outdated ones
    pub code: Vec<(char, String)>, // the lines it's on, sign and text, as when written
    pub resolved: bool,
    pub posts: Vec<Post>, // the comment, then the replies
}

pub struct Post {
    pub author: String,
    pub at: i64,       // unix seconds
    pub state: String, // for a review: APPROVED, CHANGES_REQUESTED, …; else COMMENTED
    pub body: String,
}

const DISCUSSION_QUERY: &str = "
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      id
      files(first: 100) { nodes { path viewerViewedState } }
      reviewThreads(first: 100) {
        nodes {
          path line diffSide isResolved originalLine originalStartLine
          head: comments(first: 1) { nodes { databaseId diffHunk } }
          comments(first: 50) { nodes { author { login } body createdAt } }
        }
      }
      comments(first: 100) { nodes { author { login } body createdAt } }
      reviews(first: 100) { nodes { author { login } state body submittedAt } }
    }
  }
}";

// a T line for each thread followed by P lines for its posts, then C lines for the
// conversation. fields split on \x1f, newlines in bodies swapped for \x1e
const DISCUSSION_JQ: &str = concat!(
    r#"def flat: gsub("\r"; "") | gsub("\n"; "\u001e"); "#,
    r#".data.repository.pullRequest | "#,
    r#"(["I", .id] | join("\u001f")), "#,
    r#"(.files.nodes[] | select(.viewerViewedState == "VIEWED") | ["F", .path] "#,
    r#"| join("\u001f")), "#,
    r#"(.reviewThreads.nodes[] | "#,
    r#"(["T", .path, .diffSide, ((.line // "") | tostring), (.isResolved | tostring), "#,
    r#"((.originalLine // "") | tostring), ((.originalStartLine // "") | tostring), "#,
    r#"(.head.nodes[0].databaseId // 0 | tostring), (.head.nodes[0].diffHunk // "" | flat)] "#,
    r#"| join("\u001f")), "#,
    r#"(.comments.nodes[] | ["P", (.author.login // "ghost"), .createdAt, (.body | flat)] "#,
    r#"| join("\u001f"))), "#,
    r#"(.comments.nodes[] | ["C", "COMMENTED", (.author.login // "ghost"), .createdAt, "#,
    r#"(.body | flat)] | join("\u001f")), "#,
    r#"(.reviews.nodes[] | select(.body != "" and .state != "PENDING") | "#,
    r#"["C", .state, (.author.login // "ghost"), (.submittedAt // ""), (.body | flat)] "#,
    r#"| join("\u001f"))"#,
);

fn parse_discussion(output: &str) -> Discussion {
    let mut discussion = Discussion::default();
    let post = |state: &str, author: &str, at: &str, body: &str| Post {
        author: author.to_string(),
        at: parse_iso_time(at).unwrap_or(0),
        state: state.to_string(),
        body: tidy_body(&body.replace('\x1e', "\n")),
    };
    for line in output.lines() {
        let fields: Vec<&str> = line.split('\x1f').collect();
        match fields[..] {
            [
                "T",
                path,
                side,
                line,
                resolved,
                original,
                original_start,
                id,
                hunk,
            ] => {
                let side = if side == "LEFT" { Side::Old } else { Side::New };
                let original_line: u32 = original.parse().unwrap_or(0);
                // a range shows all its lines, a single line a few before it too
                let span = original_start
                    .parse::<u32>()
                    .map_or(1, |start| original_line.saturating_sub(start) + 1);
                let wanted = (span as usize).clamp(MIN_THREAD_CODE, MAX_THREAD_CODE);
                discussion.threads.push(Thread {
                    id: id.parse().unwrap_or(0),
                    path: path.to_string(),
                    line: line.parse().ok().map(|no| LineRef { side, no }),
                    original_line,
                    code: hunk_tail(&hunk.replace('\x1e', "\n"), wanted),
                    resolved: resolved == "true",
                    posts: Vec::new(),
                });
            }
            ["P", author, at, body] => {
                if let Some(thread) = discussion.threads.last_mut() {
                    thread.posts.push(post("COMMENTED", author, at, body));
                }
            }
            ["C", state, author, at, body] => {
                discussion.conversation.push(post(state, author, at, body));
            }
            ["I", id] => discussion.pr_id = id.to_string(),
            ["F", path] => {
                discussion.viewed.insert(path.to_string());
            }
            _ => {}
        }
    }
    discussion.threads.retain(|thread| !thread.posts.is_empty());
    discussion.conversation.sort_by_key(|post| post.at);
    discussion
}

const MIN_THREAD_CODE: usize = 4;
const MAX_THREAD_CODE: usize = 15;

// GitHub's hunk for a thread ends on the line it's on: its last few lines
fn hunk_tail(hunk: &str, wanted: usize) -> Vec<(char, String)> {
    let lines: Vec<(char, String)> = hunk
        .lines()
        .filter(|line| !line.starts_with("@@") && !line.starts_with('\\'))
        .map(|line| {
            let mut chars = line.chars();
            let sign = chars.next().unwrap_or(' ');
            (sign, chars.as_str().to_string())
        })
        .collect();
    lines[lines.len().saturating_sub(wanted)..].to_vec()
}

// bots hide markers in <!-- --> comments; they're noise in a terminal
fn tidy_body(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("-->") {
            Some(end) => &rest[start + end + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out.trim().to_string()
}

// a comment on lines of the PR's diff
#[derive(Clone)]
pub struct Inline {
    pub path: String,
    pub start: Option<LineRef>, // for comments on several lines
    pub end: LineRef,
    pub body: String,
}

// `gh` finds the repo from git remotes; a jj repo that isn't colocated keeps git elsewhere
pub struct Gh {
    root: PathBuf,
    git_dir: Option<PathBuf>,
}

impl Gh {
    pub fn new(root: &Path) -> Self {
        let jj_git = root.join(".jj/repo/store/git");
        let git_dir = (!root.join(".git").exists() && jj_git.is_dir()).then_some(jj_git);
        Gh {
            root: root.to_path_buf(),
            git_dir,
        }
    }

    // open PRs, most recently updated first
    // open PRs, most recently updated first. a query of our own rather than
    // `gh pr list --json commits,reviews`: that one fetches every commit's authors
    // and trips GitHub's 500k node limit on busy repos
    pub fn list(&self) -> Result<Vec<PrSummary>> {
        let output = self.run(
            &[
                "api",
                "graphql",
                "-F",
                "owner={owner}",
                "-F",
                "name={repo}",
                "-f",
                &format!("query={LIST_QUERY}"),
                "--jq",
                LIST_JQ,
            ],
            None,
        )?;
        Ok(output
            .lines()
            .filter_map(|line| {
                let (me, rest) = line.split_once('\x1f')?;
                parse_pr(rest, me)
            })
            .collect())
    }

    // the PR and its diff, as GitHub has them
    pub fn open(&self, number: u64) -> Result<(Pr, String)> {
        let number_arg = number.to_string();
        let info = self.run(
            &[
                "pr",
                "view",
                &number_arg,
                "--json",
                "title,headRefOid,commits",
                "--jq",
                // a line for the PR, then one per commit with its newlines swapped out
                concat!(
                    r#"([.title, .headRefOid] | join("\u001f")), "#,
                    r#"(.commits[] | [.oid, .messageHeadline, "#,
                    r#"(.messageBody | gsub("\n"; "\u001e"))] | join("\u001f"))"#,
                ),
            ],
            None,
        )?;
        let mut lines = info.lines();
        let mut fields = lines.next().unwrap_or_default().split('\x1f');
        let title = fields.next().unwrap_or_default().to_string();
        let head_oid = fields.next().unwrap_or_default().to_string();
        let commits = lines
            .filter_map(|line| {
                let mut fields = line.split('\x1f');
                let id = fields.next()?;
                let headline = fields.next().unwrap_or_default();
                let body = fields.next().unwrap_or_default().replace('\x1e', "\n");
                Some(CommitInfo::new(id, &format!("{headline}\n{body}")))
            })
            .collect();

        // whether it's yours alongside the diff. if that can't be told, all the
        // choices stay and GitHub has the last word
        let (mine, diff_text) = std::thread::scope(|scope| {
            let mine = scope.spawn(|| self.viewer_did_author(number).unwrap_or(false));
            let diff = self.run(&["pr", "diff", &number_arg, "--color", "never"], None);
            (mine.join().unwrap_or(false), diff)
        });
        let diff_text = diff_text?;
        let pr = Pr {
            number,
            title,
            head_oid,
            mine,
            commits,
            lines: diff_lines(&diff_text),
        };
        Ok((pr, diff_text))
    }

    fn viewer_did_author(&self, number: u64) -> Result<bool> {
        let output = self.run(
            &[
                "api",
                "graphql",
                "-F",
                "owner={owner}",
                "-F",
                "name={repo}",
                "-F",
                &format!("number={number}"),
                "-f",
                "query=query($owner: String!, $name: String!, $number: Int!) { \
                 repository(owner: $owner, name: $name) { \
                 pullRequest(number: $number) { viewerDidAuthor } } }",
                "--jq",
                ".data.repository.pullRequest.viewerDidAuthor",
            ],
            None,
        )?;
        Ok(output.trim() == "true")
    }

    // the threads, replies and comments already on the PR
    pub fn discussion(&self, number: u64) -> Result<Discussion> {
        let output = self.run(
            &[
                "api",
                "graphql",
                "-F",
                "owner={owner}",
                "-F",
                "name={repo}",
                "-F",
                &format!("number={number}"),
                "-f",
                &format!("query={DISCUSSION_QUERY}"),
                "--jq",
                DISCUSSION_JQ,
            ],
            None,
        )?;
        Ok(parse_discussion(&output))
    }

    // tick or untick files' "Viewed" box on GitHub, all in one request
    pub fn set_viewed(&self, pr_id: &str, mark: &[String], unmark: &[String]) -> Result<()> {
        if mark.is_empty() && unmark.is_empty() {
            return Ok(());
        }
        let calls: Vec<String> = mark
            .iter()
            .map(|path| ("markFileAsViewed", path))
            .chain(unmark.iter().map(|path| ("unmarkFileAsViewed", path)))
            .enumerate()
            .map(|(i, (mutation, path))| {
                format!(
                    "f{i}: {mutation}(input: {{pullRequestId: {}, path: {}}}) {{ clientMutationId }}",
                    json_string(pr_id),
                    json_string(path)
                )
            })
            .collect();
        let query = format!("mutation {{ {} }}", calls.join(" "));
        self.run(&["api", "graphql", "-f", &format!("query={query}")], None)?;
        Ok(())
    }

    // a comment on the PR's conversation, as opposed to on its code. returns its url
    pub fn comment(&self, number: u64, body: &str) -> Result<String> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/issues/{number}/comments");
        let url = self.run(
            &[
                "api",
                "--method",
                "POST",
                &endpoint,
                "-f",
                &format!("body={body}"),
                "--jq",
                ".html_url",
            ],
            None,
        )?;
        Ok(url.trim().to_string())
    }

    // answer in a thread, after its first comment. returns the reply's url
    pub fn reply(&self, number: u64, to: u64, body: &str) -> Result<String> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{number}/comments/{to}/replies");
        let url = self.run(
            &[
                "api",
                "--method",
                "POST",
                &endpoint,
                "-f",
                &format!("body={body}"),
                "--jq",
                ".html_url",
            ],
            None,
        )?;
        Ok(url.trim().to_string())
    }

    // what changed from `base` to `head`, if `head` builds on it. None when the branch
    // was force-pushed since (or `base` is gone): there's no telling what's new then
    pub fn since(&self, base: &str, head: &str) -> Result<Option<String>> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/compare/{base}...{head}");
        let status = match self.run(&["api", &endpoint, "--jq", ".status"], None) {
            Ok(status) => status,
            Err(_) => return Ok(None),
        };
        // "ahead": base is an ancestor of head. "identical" can't happen as base != head
        if status.trim() != "ahead" {
            return Ok(None);
        }
        let diff = self.run(
            &[
                "api",
                "-H",
                "Accept: application/vnd.github.diff",
                &endpoint,
            ],
            None,
        )?;
        Ok(Some(diff))
    }

    // ask people who've reviewed already to look again, as GitHub's re-request button does
    pub fn request_review(&self, number: u64, reviewers: &[String]) -> Result<()> {
        let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{number}/requested_reviewers");
        let fields: Vec<String> = reviewers
            .iter()
            .map(|login| format!("reviewers[]={login}"))
            .collect();
        let mut args = vec!["api", "--method", "POST", &endpoint, "--silent"];
        for field in &fields {
            args.extend(["-f", field]);
        }
        self.run(&args, None)?;
        Ok(())
    }

    // returns the review's url
    pub fn post(&self, pr: &Pr, event: Event, body: &str, comments: &[Inline]) -> Result<String> {
        let payload = review_json(pr, event, body, comments);
        let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{}/reviews", pr.number);
        let url = self.run(
            &[
                "api",
                "--method",
                "POST",
                &endpoint,
                "--input",
                "-",
                "--jq",
                ".html_url",
            ],
            Some(&payload),
        )?;
        Ok(url.trim().to_string())
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> Result<String> {
        let mut cmd = Command::new("gh");
        cmd.current_dir(&self.root)
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1")
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(git_dir) = &self.git_dir {
            cmd.env("GIT_DIR", git_dir);
        }

        let mut child = cmd
            .spawn()
            .context("couldn't run gh: install the GitHub cli (https://cli.github.com)")?;
        if let Some(input) = stdin {
            child
                .stdin
                .take()
                .expect("stdin is piped")
                .write_all(input.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let message = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            };
            bail!("gh failed: {message}");
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

// "2026-12-14T09:57:43Z" -> unix seconds
fn parse_iso_time(s: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| s.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);

    // days since 1970-01-01, from Howard Hinnant's days_from_civil
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

fn diff_lines(text: &str) -> HashMap<(String, LineRef), usize> {
    let mut lines = HashMap::new();
    let mut hunk_id = 0;
    for file in diff::parse(text) {
        for hunk in &file.hunks {
            for line in &hunk.lines {
                lines.insert((file.path.clone(), line.line_ref()), hunk_id);
            }
            hunk_id += 1;
        }
    }
    lines
}

fn side(line: LineRef) -> &'static str {
    match line.side {
        Side::Old => "LEFT",
        Side::New => "RIGHT",
    }
}

fn review_json(pr: &Pr, event: Event, body: &str, comments: &[Inline]) -> String {
    let comments: Vec<String> = comments
        .iter()
        .map(|c| {
            let mut fields = vec![
                format!("\"path\":{}", json_string(&c.path)),
                format!("\"line\":{}", c.end.no),
                format!("\"side\":\"{}\"", side(c.end)),
                format!("\"body\":{}", json_string(&c.body)),
            ];
            if let Some(start) = c.start {
                fields.push(format!("\"start_line\":{}", start.no));
                fields.push(format!("\"start_side\":\"{}\"", side(start)));
            }
            format!("{{{}}}", fields.join(","))
        })
        .collect();

    let mut fields = vec![
        format!("\"commit_id\":{}", json_string(&pr.head_oid)),
        format!("\"event\":\"{}\"", event.api_name()),
        format!("\"comments\":[{}]", comments.join(",")),
    ];
    if !body.trim().is_empty() {
        fields.push(format!("\"body\":{}", json_string(body.trim())));
    }
    format!("{{{}}}", fields.join(","))
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_review_payload() {
        let pr = Pr {
            number: 7,
            title: "t".into(),
            head_oid: "abc".into(),
            mine: false,
            commits: Vec::new(),
            lines: HashMap::new(),
        };
        let new = |no| LineRef {
            side: Side::New,
            no,
        };
        let comments = [
            Inline {
                path: "src/a.rs".into(),
                start: None,
                end: new(3),
                body: "say \"hi\"\nplease".into(),
            },
            Inline {
                path: "b.rs".into(),
                start: Some(new(1)),
                end: new(4),
                body: "x".into(),
            },
        ];
        let json = review_json(&pr, Event::RequestChanges, "overall", &comments);
        assert_eq!(
            json,
            concat!(
                r#"{"commit_id":"abc","event":"REQUEST_CHANGES","comments":["#,
                r#"{"path":"src/a.rs","line":3,"side":"RIGHT","body":"say \"hi\"\nplease"},"#,
                r#"{"path":"b.rs","line":4,"side":"RIGHT","body":"x","start_line":1,"start_side":"RIGHT"}"#,
                r#"],"body":"overall"}"#
            )
        );
    }

    #[test]
    fn finds_the_last_review_and_new_commits() {
        let review = |who: &str, state: &str, at: &str, commit: &str| {
            [who, state, at, commit, "User"].join("\x1d")
        };
        let line_asking = |reviews: &[String], requested: &str| {
            [
                "12",
                "Add login",
                "pr-login",
                "alice",
                "2026-12-14T09:00:00Z",
                "false",
                "head2",
                "2026-12-14T08:00:00Z",
                &reviews.join("\x1e"),
                requested,
                "add login",
            ]
            .join("\x1f")
        };
        let line = |reviews: &[String]| line_asking(reviews, "");

        // mine is picked over a newer one by someone else, and it was on an old commit
        let pr = parse_pr(
            &line(&[
                review("me", "APPROVED", "2026-12-13T00:00:00Z", "head1"),
                review("bob", "CHANGES_REQUESTED", "2026-12-14T09:00:00Z", "head2"),
                review("alice", "COMMENTED", "2026-12-14T09:30:00Z", "head2"),
            ]),
            "me",
        )
        .unwrap();
        assert_eq!(pr.reviewers, ["bob"]);
        let last = pr.last_review.unwrap();
        assert!(last.by_me && last.new_commits);
        assert_eq!(last.state, "APPROVED");
        assert_eq!(last.commit, "head1");

        // someone else's, with no commit id: compared by time
        let pr = parse_pr(
            &line(&[review("bob", "COMMENTED", "2026-12-14T08:30:00Z", "")]),
            "me",
        )
        .unwrap();
        let last = pr.last_review.unwrap();
        assert!(!last.by_me && !last.new_commits);

        // the author replying doesn't count as a review
        let pr = parse_pr(
            &line(&[review("alice", "COMMENTED", "2026-12-14T08:30:00Z", "")]),
            "me",
        )
        .unwrap();
        assert!(pr.last_review.is_none());
        assert!(pr.reviewers.is_empty());

        // latest first, once each, and no bots
        let bot = ["copilot", "COMMENTED", "2026-12-14T08:40:00Z", "", "Bot"].join("\x1d");
        let pr = parse_pr(
            &line(&[
                review("bob", "COMMENTED", "2026-12-14T08:00:00Z", ""),
                review("carol", "APPROVED", "2026-12-14T08:10:00Z", ""),
                review("bob", "APPROVED", "2026-12-14T08:20:00Z", ""),
                bot,
            ]),
            "me",
        )
        .unwrap();
        assert_eq!(pr.reviewers, ["bob", "carol"]);
        assert!(pr.requested.is_empty() && !pr.asked_me);

        // people and teams asked to review who haven't yet
        let pr = parse_pr(&line_asking(&[], "me\x1eacme/backend"), "me").unwrap();
        assert_eq!(pr.requested, ["acme/backend"]);
        assert!(pr.asked_me);
    }

    #[test]
    fn parses_discussion() {
        let output = [
            "T\x1fsrc/a.rs\x1fRIGHT\x1f12\x1ffalse\x1f10\x1f9\x1f501\x1f@@ -1,6 +1,7 @@\x1ea\x1e b\x1e c\x1e-d\x1e+e\x1e+f",
            "P\x1fbob\x1f2026-12-10T16:00:00Z\x1fwhy?\x1e<!-- bot -->second line",
            "P\x1falice\x1f2026-12-10T17:00:00Z\x1fbecause",
            "T\x1fsrc/b.rs\x1fLEFT\x1f\x1ftrue\x1f7\x1f\x1f502\x1f@@ -7 +7 @@\x1e-x",
            "P\x1fbob\x1f2026-12-10T16:00:00Z\x1fold",
            "C\x1fAPPROVED\x1fbob\x1f2026-12-11T00:00:00Z\x1flgtm",
            "C\x1fCOMMENTED\x1fcarol\x1f2026-12-09T00:00:00Z\x1ffirst",
            "I\x1fPR_kw123",
            "F\x1fsrc/a.rs",
        ]
        .join("\n");
        let d = parse_discussion(&output);
        assert_eq!(d.threads.len(), 2);
        let first = &d.threads[0];
        assert_eq!(
            first.line,
            Some(LineRef {
                side: Side::New,
                no: 12
            })
        );
        assert_eq!(first.posts[0].body, "why?\nsecond line");
        assert_eq!(first.posts[1].author, "alice");
        assert_eq!(first.id, 501);
        // a range of two lines still shows four
        let code: Vec<String> = first.code.iter().map(|(s, t)| format!("{s}{t}")).collect();
        assert_eq!(code, [" c", "-d", "+e", "+f"]);
        let second = &d.threads[1];
        assert!(second.resolved && second.line.is_none());
        assert_eq!(second.original_line, 7);
        assert_eq!(second.code, [('-', "x".to_string())]);
        // sorted by time
        assert_eq!(d.conversation[0].author, "carol");
        assert_eq!(d.conversation[1].state, "APPROVED");
        assert_eq!(d.pr_id, "PR_kw123");
        assert!(d.viewed.contains("src/a.rs") && d.viewed.len() == 1);
    }

    #[test]
    fn parses_github_times() {
        assert_eq!(parse_iso_time("1970-01-02T00:00:01Z"), Some(86_401));
        assert_eq!(parse_iso_time("2026-12-14T09:57:43Z"), Some(1_797_242_263));
    }

    #[test]
    fn indexes_pr_diff_lines_by_hunk() {
        let text = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-a\n+b\n c\n@@ -10 +10 @@\n-d\n+e\n";
        let lines = diff_lines(text);
        let at = |side, no| lines.get(&("x".to_string(), LineRef { side, no })).copied();
        assert_eq!(at(Side::Old, 1), Some(0));
        assert_eq!(at(Side::New, 2), Some(0));
        assert_eq!(at(Side::New, 10), Some(1));
        assert_eq!(at(Side::New, 5), None);
    }
}
