// the Review page: the diff as a list of rows with one cursor
use super::{App, EditTarget, Page};
use crate::diff::LineKind;
use crate::review::Anchor;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    File(usize),               // file header
    Hunk(usize, usize),        // @@ line
    Line(usize, usize, usize), // file, hunk, line
    Note(usize),               // "binary file" / "no content changes"
}

impl Row {
    pub fn file(self) -> usize {
        match self {
            Row::File(f) | Row::Hunk(f, _) | Row::Line(f, _, _) | Row::Note(f) => f,
        }
    }
}

impl App {
    pub fn rebuild_rows(&mut self) {
        let current = self.rows.get(self.cursor).copied();

        self.rows.clear();
        for (f, file) in self.files.iter().enumerate() {
            self.rows.push(Row::File(f));
            if self.collapsed.contains(&file.path) {
                continue;
            }
            if file.binary || file.hunks.is_empty() {
                self.rows.push(Row::Note(f));
                continue;
            }
            for (h, hunk) in file.hunks.iter().enumerate() {
                self.rows.push(Row::Hunk(f, h));
                self.rows
                    .extend((0..hunk.lines.len()).map(|l| Row::Line(f, h, l)));
            }
        }

        // keep the cursor on the same row, or its file's header if that was collapsed
        if let Some(current) = current {
            self.cursor = self
                .rows
                .iter()
                .position(|&r| r == current)
                .or_else(|| {
                    self.rows
                        .iter()
                        .position(|&r| r == Row::File(current.file()))
                })
                .unwrap_or(0);
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    pub fn cursor_row(&self) -> Option<Row> {
        self.rows.get(self.cursor).copied()
    }

    pub fn current_file(&self) -> Option<usize> {
        self.cursor_row().map(Row::file)
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let last = self.rows.len().saturating_sub(1) as isize;
        self.cursor = (self.cursor as isize + delta).clamp(0, last) as usize;
    }

    pub fn half_page(&self) -> isize {
        (self.page_height / 2).max(1) as isize
    }

    // next/previous row matching `want`, wrapping around
    fn jump(&mut self, forward: bool, want: impl Fn(Row) -> bool) -> bool {
        let len = self.rows.len();
        for step in 1..=len {
            let index = if forward {
                (self.cursor + step) % len
            } else {
                (self.cursor + len - step) % len
            };
            if want(self.rows[index]) {
                self.cursor = index;
                return true;
            }
        }
        false
    }

    pub fn next_file(&mut self, forward: bool) {
        self.jump(forward, |r| matches!(r, Row::File(_)));
    }

    pub fn next_hunk(&mut self, forward: bool) {
        self.jump(forward, |r| matches!(r, Row::Hunk(..)));
    }

    pub fn next_comment(&mut self, forward: bool) {
        let line_comments = &self.line_comments;
        let file_comments = &self.file_comments;
        let thread_rows = &self.thread_rows;
        let found = {
            let rows = &self.rows;
            let len = rows.len();
            (1..=len).find_map(|step| {
                let index = if forward {
                    (self.cursor + step) % len
                } else {
                    (self.cursor + len - step) % len
                };
                let has = match rows[index] {
                    Row::Line(f, h, l) => {
                        line_comments.contains_key(&(f, h, l))
                            || thread_rows.contains_key(&(f, h, l))
                    }
                    Row::File(f) => file_comments.contains_key(&f),
                    _ => false,
                };
                has.then_some(index)
            })
        };
        match found {
            Some(index) => self.cursor = index,
            None => self.status = "no comments in the visible diff".into(),
        }
    }

    // space: mark the file viewed (and fold it away), or unmark it
    pub fn toggle_viewed(&mut self) {
        let Some(file) = self.current_file() else {
            return;
        };
        let path = self.files[file].path.clone();
        if self.viewed.remove(&path) {
            self.collapsed.remove(&path);
            self.rebuild_rows();
            return;
        }

        self.viewed.insert(path.clone());
        self.collapsed.insert(path);
        self.rebuild_rows();
        // and move on to the next file, like ticking "viewed" on a PR
        if let Some(next) = self.rows.iter().position(|&r| r == Row::File(file + 1)) {
            self.cursor = next;
        }
        let viewed = self
            .files
            .iter()
            .filter(|f| self.viewed.contains(&f.path))
            .count();
        if viewed == self.files.len() {
            self.status = "all files viewed, Tab to go over your comments".into();
        }
    }

    pub fn toggle_collapsed(&mut self) {
        let Some(file) = self.current_file() else {
            return;
        };
        let path = self.files[file].path.clone();
        if !self.collapsed.remove(&path) {
            self.collapsed.insert(path);
        }
        self.rebuild_rows();
    }

    pub fn set_all_collapsed(&mut self, collapsed: bool) {
        if collapsed {
            self.collapsed = self.files.iter().map(|f| f.path.clone()).collect();
        } else {
            self.collapsed.clear();
        }
        self.rebuild_rows();
    }

    // others' threads shown under a row
    pub fn threads_at(&self, row: Row) -> &[usize] {
        let found = match row {
            Row::Line(f, h, l) => self.thread_rows.get(&(f, h, l)),
            _ => None,
        };
        found.map_or(&[], Vec::as_slice)
    }

    // comments shown under a row
    pub fn comments_at(&self, row: Row) -> &[usize] {
        let found = match row {
            Row::Line(f, h, l) => self.line_comments.get(&(f, h, l)),
            Row::File(f) => self.file_comments.get(&f),
            _ => None,
        };
        found.map_or(&[], Vec::as_slice)
    }

    // the rows a new comment would cover: the `v` selection, or just the cursor
    pub fn selection(&self) -> (usize, usize) {
        match self.visual {
            Some(anchor) => (anchor.min(self.cursor), anchor.max(self.cursor)),
            None => (self.cursor, self.cursor),
        }
    }

    // enter: edit the comment here if there is one, otherwise write a new one
    pub fn comment_or_edit(&mut self) {
        if self.visual.is_none()
            && let Some(row) = self.cursor_row()
            && let Some(&index) = self.comments_at(row).first()
        {
            self.open_editor(EditTarget::Comment(index));
            return;
        }
        self.new_comment(false);
    }

    pub fn new_comment(&mut self, whole_file: bool) {
        let Some(row) = self.cursor_row() else {
            self.status = "nothing to comment on".into();
            return;
        };
        let file = row.file();
        let path = self.files[file].path.clone();

        // lines of the selection, kept to the cursor's file
        let (start, end) = self.selection();
        let lines: Vec<(usize, usize)> = self.rows[start..=end]
            .iter()
            .filter_map(|r| match *r {
                Row::Line(f, h, l) if f == file => Some((h, l)),
                _ => None,
            })
            .collect();

        if whole_file || lines.is_empty() {
            self.open_editor(EditTarget::NewComment {
                location: format!("{path} (whole file)"),
                path,
                anchor: Anchor::File,
                code: Vec::new(),
            });
            return;
        }

        let file_diff = &self.files[file];
        let line = |&(h, l): &(usize, usize)| &file_diff.hunks[h].lines[l];
        let code = lines
            .iter()
            .map(|pos| (line(pos).sign(), line(pos).text.clone()))
            .collect();
        let start = line(lines.first().expect("not empty")).line_ref();
        let end = line(lines.last().expect("not empty")).line_ref();

        // name the lines by their new numbers, or old ones if they were all removed
        let new: Vec<u32> = lines.iter().filter_map(|pos| line(pos).new).collect();
        let all_removed = lines.iter().all(|pos| line(pos).kind == LineKind::Removed);
        let (numbers, suffix) = if all_removed || new.is_empty() {
            let old: Vec<u32> = lines.iter().filter_map(|pos| line(pos).old).collect();
            (old, " (removed)")
        } else {
            (new, "")
        };
        let first = numbers.iter().min().copied().unwrap_or(0);
        let last = numbers.iter().max().copied().unwrap_or(0);
        let location = if first == last {
            format!("{path}:{first}{suffix}")
        } else {
            format!("{path}:{first}-{last}{suffix}")
        };

        self.open_editor(EditTarget::NewComment {
            path,
            anchor: Anchor::Lines { start, end },
            location,
            code,
        });
    }

    pub fn delete_comment_here(&mut self) {
        let Some(row) = self.cursor_row() else {
            return;
        };
        match self.comments_at(row).first() {
            Some(&index) => self.delete_comment(index),
            None => self.status = "no comment on this line".into(),
        }
    }

    // from the Comments page: show this comment in the diff
    pub fn jump_to_comment(&mut self, index: usize) {
        let Some(Some(pos)) = self.comment_pos.get(index).copied() else {
            self.status = "that comment's file isn't in this diff any more".into();
            return;
        };
        let path = self.files[pos.file].path.clone();
        if self.collapsed.remove(&path) {
            self.rebuild_rows();
        }
        let target = match pos.line {
            Some((h, l)) => Row::Line(pos.file, h, l),
            None => Row::File(pos.file),
        };
        if let Some(row) = self.rows.iter().position(|&r| r == target) {
            self.cursor = row;
        }
        self.visual = None;
        self.page = Page::Review;
    }
}
