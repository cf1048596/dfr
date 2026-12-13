// parses `git diff` / `jj diff --git` output into files, hunks and lines

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Side {
    Old,
    New,
}

// a line on one side of the diff: removed lines only have an old number, the rest a new one
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct LineRef {
    pub side: Side,
    pub no: u32,
}

#[derive(Debug)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

impl DiffLine {
    pub fn line_ref(&self) -> LineRef {
        match (self.kind, self.old, self.new) {
            (LineKind::Removed, Some(no), _) => LineRef {
                side: Side::Old,
                no,
            },
            (_, _, Some(no)) => LineRef {
                side: Side::New,
                no,
            },
            (_, old, _) => LineRef {
                side: Side::Old,
                no: old.unwrap_or(0),
            },
        }
    }

    pub fn sign(&self) -> char {
        match self.kind {
            LineKind::Context => ' ',
            LineKind::Added => '+',
            LineKind::Removed => '-',
        }
    }
}

#[derive(Debug)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl FileStatus {
    pub fn name(self) -> &'static str {
        match self {
            FileStatus::Modified => "modified",
            FileStatus::Added => "new",
            FileStatus::Deleted => "deleted",
            FileStatus::Renamed => "renamed",
        }
    }
}

#[derive(Debug)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>, // set for renames and copies
    pub status: FileStatus,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    pub added: usize,
    pub removed: usize,
    pub max_line_no: u32, // for sizing the line number gutter
}

impl FileDiff {
    fn new(header: &str) -> Self {
        FileDiff {
            path: path_from_header(header),
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            hunks: Vec::new(),
            added: 0,
            removed: 0,
            max_line_no: 0,
        }
    }
}

pub fn parse(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    // lines still expected in the current hunk, from its @@ header
    let mut old_left = 0u32;
    let mut new_left = 0u32;
    let mut old_no = 0u32;
    let mut new_no = 0u32;

    for line in text.lines() {
        if (old_left > 0 || new_left > 0)
            && let Some(file) = files.last_mut()
            && let Some(hunk) = file.hunks.last_mut()
        {
            let (kind, body) = match line.as_bytes().first() {
                Some(b'+') => (LineKind::Added, &line[1..]),
                Some(b'-') => (LineKind::Removed, &line[1..]),
                Some(b' ') => (LineKind::Context, &line[1..]),
                None => (LineKind::Context, ""), // some tools strip the space off empty lines
                Some(b'\\') => continue,         // "\ No newline at end of file"
                Some(_) => {
                    // malformed, stop treating lines as hunk content
                    old_left = 0;
                    new_left = 0;
                    (LineKind::Context, "")
                }
            };

            if old_left > 0 || new_left > 0 {
                let (old, new) = match kind {
                    LineKind::Context => {
                        old_left = old_left.saturating_sub(1);
                        new_left = new_left.saturating_sub(1);
                        old_no += 1;
                        new_no += 1;
                        (Some(old_no - 1), Some(new_no - 1))
                    }
                    LineKind::Added => {
                        new_left = new_left.saturating_sub(1);
                        new_no += 1;
                        file.added += 1;
                        (None, Some(new_no - 1))
                    }
                    LineKind::Removed => {
                        old_left = old_left.saturating_sub(1);
                        old_no += 1;
                        file.removed += 1;
                        (Some(old_no - 1), None)
                    }
                };
                file.max_line_no = file.max_line_no.max(old_no).max(new_no);
                hunk.lines.push(DiffLine {
                    kind,
                    old,
                    new,
                    text: body.trim_end_matches('\r').to_string(),
                });
                continue;
            }
        }

        if let Some(header) = line.strip_prefix("diff --git ") {
            files.push(FileDiff::new(header));
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };

        if line.starts_with("@@") {
            if let Some((old_start, old_len, new_start, new_len)) = parse_hunk_header(line) {
                old_no = old_start;
                new_no = new_start;
                old_left = old_len;
                new_left = new_len;
                file.hunks.push(Hunk {
                    header: line.to_string(),
                    lines: Vec::new(),
                });
            }
        } else if line.starts_with("new file mode") {
            file.status = FileStatus::Added;
        } else if line.starts_with("deleted file mode") {
            file.status = FileStatus::Deleted;
        } else if let Some(from) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("copy from "))
        {
            file.old_path = Some(unquote(from));
            file.status = FileStatus::Renamed;
        } else if let Some(to) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            file.path = unquote(to);
        } else if let Some(old) = line.strip_prefix("--- ") {
            if old.trim_end() == "/dev/null" {
                file.status = FileStatus::Added;
            }
        } else if let Some(new) = line.strip_prefix("+++ ") {
            let new = unquote(new.trim_end_matches('\t'));
            match new.strip_prefix("b/") {
                Some(path) => file.path = path.to_string(),
                None if new == "/dev/null" => file.status = FileStatus::Deleted,
                None => {}
            }
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            file.binary = true;
        }
    }

    files
}

// "@@ -12,5 +12,7 @@ fn foo" -> (12, 5, 12, 7), a missing length means 1
fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let mut parts = line.split_whitespace().skip(1);
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;

    let range = |s: &str| -> Option<(u32, u32)> {
        match s.split_once(',') {
            Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let (old_start, old_len) = range(old)?;
    let (new_start, new_len) = range(new)?;
    Some((old_start, old_len, new_start, new_len))
}

// "a/src/x.rs b/src/x.rs" -> "src/x.rs". only a fallback for when there's no +++ line
// (binary files, mode changes), and paths with spaces are ambiguous here, so assume both
// sides are the same path, which they are unless it's a rename (handled separately)
fn path_from_header(header: &str) -> String {
    if let Some(rest) = header.strip_prefix('"')
        && let Some(end) = rest.find("\" ")
    {
        let old = unquote(&header[..end + 2]);
        return old.strip_prefix("a/").unwrap_or(&old).to_string();
    }
    let len = header.len();
    if len >= 5 && (len - 5).is_multiple_of(2) && header.starts_with("a/") {
        let path = &header[2..2 + (len - 5) / 2];
        if header.ends_with(&format!(" b/{path}")) {
            return path.to_string();
        }
    }
    match header.rsplit_once(" b/") {
        Some((_, path)) => path.to_string(),
        None => header.to_string(),
    }
}

// git puts paths with odd characters in C-style quotes: "a/sp\303\251cial \"name\""
fn unquote(s: &str) -> String {
    let Some(inner) = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return s.to_string();
    };

    let mut bytes = Vec::new();
    let mut chars = inner.bytes().peekable();
    while let Some(b) = chars.next() {
        if b != b'\\' {
            bytes.push(b);
            continue;
        }
        match chars.next() {
            Some(b'n') => bytes.push(b'\n'),
            Some(b't') => bytes.push(b'\t'),
            Some(d @ b'0'..=b'7') => {
                let mut value = (d - b'0') as u32;
                for _ in 0..2 {
                    if let Some(&next @ b'0'..=b'7') = chars.peek() {
                        value = value * 8 + (next - b'0') as u32;
                        chars.next();
                    }
                }
                bytes.push(value as u8);
            }
            Some(other) => bytes.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,4 +1,5 @@ fn main() {
 fn main() {
-    println!(\"hi\");
+    println!(\"hello\");
+    println!(\"world\");

 }
\\ No newline at end of file
diff --git a/new file.txt b/new file.txt
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/new file.txt
@@ -0,0 +1 @@
+--- not a header
diff --git a/old.rs b/renamed.rs
similarity index 100%
rename from old.rs
rename to renamed.rs
diff --git a/logo.png b/logo.png
Binary files a/logo.png and b/logo.png differ
";

    #[test]
    fn parses_files_hunks_and_lines() {
        let files = parse(SAMPLE);
        assert_eq!(files.len(), 4);

        let main = &files[0];
        assert_eq!(main.path, "src/main.rs");
        assert_eq!((main.added, main.removed), (2, 1));
        let lines = &main.hunks[0].lines;
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[1].kind, LineKind::Removed);
        assert_eq!(lines[1].old, Some(2));
        assert_eq!(lines[3].new, Some(3));
        assert_eq!(lines[4].text, ""); // empty context line

        let new = &files[1];
        assert_eq!(new.path, "new file.txt");
        assert_eq!(new.status, FileStatus::Added);
        assert_eq!(new.hunks[0].lines[0].text, "--- not a header");

        let renamed = &files[2];
        assert_eq!(renamed.path, "renamed.rs");
        assert_eq!(renamed.old_path.as_deref(), Some("old.rs"));
        assert_eq!(renamed.status, FileStatus::Renamed);

        assert!(files[3].binary);
        assert_eq!(files[3].path, "logo.png");
    }

    #[test]
    fn unquotes_paths() {
        assert_eq!(unquote(r#""a/sp\303\251cial \"x\"""#), "a/spécial \"x\"");
        assert_eq!(path_from_header("a/x y b/x y"), "x y");
    }
}
