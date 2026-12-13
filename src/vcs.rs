use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

// a fresh clone of node_modules shouldn't turn into a 100k file diff
const MAX_UNTRACKED: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vcs {
    Git,
    Jj,
}

impl Vcs {
    pub fn name(self) -> &'static str {
        match self {
            Vcs::Git => "git",
            Vcs::Jj => "jj",
        }
    }
}

pub struct Repo {
    pub vcs: Vcs,
    pub root: PathBuf,
}

// what to diff when reviewing local changes (-w / -r)
#[derive(Clone)]
pub enum DiffSpec {
    Jj(String),
    Git {
        base: String,
        newest: Option<String>, // None: the working tree
    },
}

// a commit in what's being reviewed, for the header over the diff
#[derive(Clone, Debug, PartialEq)]
pub struct CommitInfo {
    pub short: String,
    pub headline: String,
    pub body: String,
}

impl CommitInfo {
    // split a full message into its first line and the rest
    pub fn new(short: &str, message: &str) -> Self {
        let message = message.trim();
        let (headline, body) = message.split_once('\n').unwrap_or((message, ""));
        CommitInfo {
            short: short.to_string(),
            headline: headline.trim().to_string(),
            body: body.trim().to_string(),
        }
    }
}

pub fn open(path: &Path, force: Option<Vcs>) -> Result<Repo> {
    let (vcs, root) = find_repo_root(path, force)?;
    Ok(Repo { vcs, root })
}

impl Repo {
    // uncommitted changes: jj's @ commit, or git's working tree against HEAD
    pub fn working_copy(&self) -> Result<DiffSpec> {
        Ok(match self.vcs {
            Vcs::Jj => DiffSpec::Jj("@".into()),
            Vcs::Git => DiffSpec::Git {
                base: match git(&self.root, &["rev-parse", "--verify", "-q", "HEAD"]) {
                    Ok(head) => head.trim().to_string(),
                    Err(_) => empty_tree(&self.root)?,
                },
                newest: None,
            },
        })
    }

    // a jj revset, or a git rev ("abc123": that commit) or range ("main..feature": the
    // branch since it left main, like a PR shows it)
    pub fn revset(&self, rev: &str) -> Result<DiffSpec> {
        if self.vcs == Vcs::Jj {
            return Ok(DiffSpec::Jj(rev.to_string()));
        }
        let root = &self.root;
        if let Some((from, to)) = rev.split_once("..") {
            let to = to.trim_start_matches('.');
            let to = if to.is_empty() { "HEAD" } else { to };
            let from = if from.is_empty() { "HEAD" } else { from };
            let base = git(root, &["merge-base", from, to])?.trim().to_string();
            let newest = git(root, &["rev-parse", "--verify", to])?
                .trim()
                .to_string();
            return Ok(DiffSpec::Git {
                base,
                newest: Some(newest),
            });
        }
        let commit = git(
            root,
            &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
        )?
        .trim()
        .to_string();
        let parent = format!("{commit}^");
        let base = if git_ok(root, &["rev-parse", "--verify", "-q", &parent]) {
            parent
        } else {
            empty_tree(root)?
        };
        Ok(DiffSpec::Git {
            base,
            newest: Some(commit),
        })
    }

    // the commits a diff covers, oldest first. uncommitted git changes have none
    pub fn commits(&self, spec: &DiffSpec) -> Result<Vec<CommitInfo>> {
        let output = match spec {
            DiffSpec::Jj(revset) => jj(
                &self.root,
                &[
                    "log",
                    "--no-graph",
                    "--reversed",
                    "--ignore-working-copy",
                    "--color",
                    "never",
                    "-r",
                    revset,
                    "-T",
                    r#"commit_id.short(7) ++ "\x1f" ++ description ++ "\x1e""#,
                ],
            )?,
            DiffSpec::Git {
                base,
                newest: Some(newest),
            } => git(
                &self.root,
                &[
                    "log",
                    "--reverse",
                    "--format=%h%x1f%B%x1e",
                    &format!("{base}..{newest}"),
                    "--",
                ],
            )?,
            DiffSpec::Git { newest: None, .. } => return Ok(Vec::new()),
        };
        Ok(output
            .split('\x1e')
            .filter_map(|record| {
                let (short, message) = record.trim_start_matches('\n').split_once('\x1f')?;
                Some(CommitInfo::new(short, message))
            })
            .collect())
    }

    pub fn diff(&self, spec: &DiffSpec) -> Result<String> {
        match spec {
            DiffSpec::Jj(revset) => jj(
                &self.root,
                &["diff", "--git", "--color", "never", "-r", revset],
            ),
            DiffSpec::Git { base, newest } => self.git_diff(base, newest.as_deref()),
        }
    }

    fn git_diff(&self, base: &str, newest: Option<&str>) -> Result<String> {
        let root = &self.root;
        let mut args = vec![
            "-c",
            "core.quotepath=off",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base,
        ];
        args.extend(newest);
        args.push("--");
        let mut diff = git(root, &args)?;
        if newest.is_some() {
            return Ok(diff);
        }

        // `git diff` leaves out files git doesn't know about yet, show those as added
        let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        for path in untracked
            .split('\0')
            .filter(|p| !p.is_empty())
            .take(MAX_UNTRACKED)
        {
            let output = Command::new("git")
                .current_dir(root)
                .args([
                    "-c",
                    "core.quotepath=off",
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-index",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    "--",
                    "/dev/null",
                    path,
                ])
                .output()
                .context("failed to run git")?;
            // --no-index exits 1 when the files differ, which they always do here
            diff.push_str(&String::from_utf8_lossy(&output.stdout));
        }
        Ok(diff)
    }
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

// walk up from `start` until we find a .jj or .git directory
fn find_repo_root(start: &Path, force: Option<Vcs>) -> Result<(Vcs, PathBuf)> {
    let start = start
        .canonicalize()
        .with_context(|| format!("cannot resolve {}", start.display()))?;

    for dir in start.ancestors() {
        let has_jj = dir.join(".jj").is_dir();
        let has_git = dir.join(".git").exists(); // a file for worktrees/submodules

        let found = match force {
            Some(Vcs::Jj) if has_jj => Some(Vcs::Jj),
            Some(Vcs::Git) if has_git => Some(Vcs::Git),
            Some(_) => None,
            // prefer jj in colocated repos since it also sees the working-copy commit
            None if has_jj => Some(Vcs::Jj),
            None if has_git => Some(Vcs::Git),
            None => None,
        };

        if let Some(vcs) = found {
            return Ok((vcs, dir.to_path_buf()));
        }
    }

    bail!("no jj or git repository at or above {}", start.display())
}

fn empty_tree(root: &Path) -> Result<String> {
    Ok(git(root, &["hash-object", "-t", "tree", "/dev/null"])?
        .trim()
        .to_string())
}

fn git_ok(root: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .is_ok_and(|out| out.status.success())
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).args(args);
    run(&mut cmd, "git")
}

fn jj(root: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("jj");
    cmd.current_dir(root).args(args);
    run(&mut cmd, "jj")
}

fn run(cmd: &mut Command, name: &str) -> Result<String> {
    let output = cmd
        .output()
        .with_context(|| format!("failed to run {name}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("{name} failed: {}", stderr.trim());
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
