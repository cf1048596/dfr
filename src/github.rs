// posting a review to a GitHub pull request, through the `gh` cli

use crate::diff::{self, LineRef, Side};
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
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

pub struct Pr {
    pub number: u64,
    pub title: String,
    pub head_oid: String,
    // every line in the PR's diff, by path and side, mapped to an id for its hunk:
    // GitHub only takes line comments on these, and a range has to stay in one hunk
    lines: HashMap<(String, LineRef), usize>,
}

impl Pr {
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
        commits(last: 1) { nodes { commit { committedDate } } }
        reviews(last: 50) { nodes { author { login } state submittedAt commit { oid } } }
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
    r#"[(.author.login // "ghost"), .state, (.submittedAt // ""), (.commit.oid // "")] "#,
    r#"| join("\u001d")] | join("\u001e"))"#,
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
    pub mine: bool, // you opened it
    pub last_review: Option<LastReview>,
}

// your latest review if you've reviewed it, otherwise the latest by anyone
pub struct LastReview {
    pub by_me: bool,
    pub reviewer: String,
    pub state: String,     // APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED
    pub new_commits: bool, // commits were pushed after it
}

// one PR from the list query, fields split on \x1f, reviews on \x1e, review fields on \x1d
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
    ] = fields[..]
    else {
        return None;
    };

    // (who, state, when, commit) for each submitted review, oldest first. the author's
    // own "reviews" are just replies to threads, so they don't count
    let reviews: Vec<[&str; 4]> = reviews
        .split('\x1e')
        .filter_map(|review| {
            let parts: Vec<&str> = review.split('\x1d').collect();
            let review: [&str; 4] = parts.try_into().ok()?;
            (review[0] != author).then_some(review)
        })
        .collect();
    let last_commit = parse_iso_time(last_commit);
    let last_review = reviews
        .iter()
        .rev()
        .find(|r| !me.is_empty() && r[0] == me)
        .or(reviews.last())
        .map(|&[reviewer, state, at, commit]| LastReview {
            by_me: !me.is_empty() && reviewer == me,
            reviewer: reviewer.to_string(),
            state: state.to_string(),
            // the commit it was made on if GitHub says, otherwise compare times
            new_commits: if commit.is_empty() {
                last_commit > parse_iso_time(at)
            } else {
                commit != head
            },
        });

    Some(PrSummary {
        number: number.parse().ok()?,
        title: title.to_string(),
        branch: branch.to_string(),
        author: author.to_string(),
        updated: parse_iso_time(updated).unwrap_or(0),
        draft: draft == "true",
        mine: !me.is_empty() && author == me,
        last_review,
    })
}

// a comment on lines of the PR's diff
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
                "number,title,headRefOid",
                "--jq",
                r#"[.title, .headRefOid] | join("\u001f")"#,
            ],
            None,
        )?;
        let mut fields = info.trim_end().split('\x1f');
        let title = fields.next().unwrap_or_default().to_string();
        let head_oid = fields.next().unwrap_or_default().to_string();

        let diff_text = self.run(&["pr", "diff", &number_arg, "--color", "never"], None)?;
        let pr = Pr {
            number,
            title,
            head_oid,
            lines: diff_lines(&diff_text),
        };
        Ok((pr, diff_text))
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
        let review =
            |who: &str, state: &str, at: &str, commit: &str| [who, state, at, commit].join("\x1d");
        let line = |reviews: &[String]| {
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
            ]
            .join("\x1f")
        };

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
        let last = pr.last_review.unwrap();
        assert!(last.by_me && last.new_commits);
        assert_eq!(last.state, "APPROVED");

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
