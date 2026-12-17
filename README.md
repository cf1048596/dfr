# dfr

**dfr** (short for *differ*) is a terminal code review tool for GitHub pull requests (and local jj or git changes), laid out as four steps you go through with `Tab`:

**1 Select › 2 Review › 3 Comments › 4 Finish**

1. **Select**: the repo's open pull requests (from `gh pr list`), each with its review status: your last review (or the latest by anyone), and **new commits** when something was pushed after it. `enter` opens one, with its diff as GitHub has it.
2. **Review**: the diff with a file list. `enter` comments on a line, `v` selects several lines, `space` marks a file viewed and moves on to the next. A bar pinned above the diff always names the file you're in.
3. **Comments**: check what you wrote: edit, delete, or jump back to the line.
4. **Finish**: add an optional summary, pick where it goes (the PR, clipboard, a file, or print to the terminal), and press `enter` to confirm. A PR review is set to post to that PR already. Once it's sent you're back on the PR list, which reloads to show your review.

In a jj repo, PRs and commits also show their jj **change id** (magenta), so you can `jj new <id>` to check one out and run it. A PR's commits only have one once jj has them: `jj git fetch`, then `r`.

The bottom bar always shows the keys for the page you're on, and `?` lists all of them.

## Install

```sh
cargo install --path .
```

Needs the [GitHub cli](https://cli.github.com) logged in (`gh auth login`), plus `jj` or `git` for local reviews.

## Usage

```sh
dfr                          # open PRs of the repo you're in
dfr  ~/code/project          # some other repo
dfr  -w                      # review uncommitted changes instead (@ in jj)
dfr  -r main..feature        # review a git range, or any jj revset, instead
```

| Flag | |
|---|---|
| `-w, --working-copy` | review uncommitted changes (`@` in jj) |
| `-r, --rev <rev>` | review a jj revset, or a git rev or range (`a..b` diffs from where they split) |
| `-o, --output <file>` | default file for the File option (default `review.md`) |
| `--git` / `--jj` | force one or the other in a colocated repo |
| `--no-mouse` | leave the mouse to the terminal so text can be selected |

## Keys

| Everywhere | |
|---|---|
| `Tab` / `Shift-Tab` | next / previous step |
| `1`–`4` | jump to a step |
| `r` | reload from the repo |
| `?` | all keys |
| `q` | quit (asks first if you'd lose comments) |

| Select | |
|---|---|
| `j` `k` | move |
| `enter` | review the PR |
| `r` | refresh the list |
| `/` | filter by author: `alice bob` shows only theirs, `-dependabot` hides one |
| `a` | only PRs by this PR's author (press again to show everyone) |
| `x` | hide PRs by this PR's author |
| `esc` | clear the author filter |
| `y` | copy the jj change id of the PR's head |

| Review | |
|---|---|
| `j` `k` | move a line |
| `n` `p` | next / previous file |
| `enter` / `c` | comment on the line (enter edits one that's already there) |
| `v` then `c` | comment on several lines |
| `C` | comment on the whole file |
| `space` | mark file viewed |
| `d` `u` | delete comment / undo |
| `y` | copy the jj change id of the newest commit |

In the comment box, `enter` saves, `alt+enter` (or `ctrl+j`) adds a new line, `tab` changes the kind (note, suggestion, issue, question), and `esc` cancels.

## Posting to the PR

Reviewing a PR sets the Finish page to post to it. Choose **Comment**, **Request changes** or **Approve**, and the preview shows exactly what will be posted:

- comments on lines become line comments (multi-line when you selected several lines)
- whole-file comments go into the review text with the code quoted
- your summary goes at the top of the review text

Nothing is sent until you press enter on the post button. For a local review (`-w` / `-r`) pick GitHub PR and type the PR number.

## License

MIT
