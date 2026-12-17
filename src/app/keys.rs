use super::{App, Dest, EditTarget, Field, Modal, Page, Row};
use crate::editor::InputResult;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

const WHEEL_STEP: isize = 3;

impl App {
    pub fn on_key(&mut self, key: KeyEvent) {
        // messages stay up until the next key
        self.status.clear();

        match std::mem::replace(&mut self.modal, Modal::None) {
            Modal::Editor(mut editor) => {
                match key.code {
                    KeyCode::Tab if editor.has_kind() => editor.kind = editor.kind.cycle(1),
                    KeyCode::BackTab if editor.has_kind() => editor.kind = editor.kind.cycle(-1),
                    _ => match editor.input.on_key(key, editor.multiline()) {
                        InputResult::Submit => {
                            self.save_editor(*editor);
                            self.editor_closed();
                            return;
                        }
                        InputResult::Cancel => {
                            self.editor_closed();
                            return;
                        }
                        InputResult::Handled | InputResult::Ignored => {}
                    },
                }
                self.modal = Modal::Editor(editor);
            }
            Modal::ConfirmQuit => match key.code {
                KeyCode::Char('y' | 'q') | KeyCode::Enter => self.quit = true,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.quit = true;
                }
                _ => {}
            },
            Modal::Discussion => {
                let page = self.half_page().max(1) as usize;
                let scroll = &mut self.discussion_scroll;
                match key.code {
                    KeyCode::Char('j') | KeyCode::Down => *scroll += 1,
                    KeyCode::Char('k') | KeyCode::Up => *scroll = scroll.saturating_sub(1),
                    KeyCode::Char('d') | KeyCode::PageDown | KeyCode::Char(' ') => {
                        *scroll += page;
                    }
                    KeyCode::Char('u') | KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
                    KeyCode::Char('g') | KeyCode::Home => *scroll = 0,
                    KeyCode::Char('G') | KeyCode::End => *scroll = usize::MAX, // clamped on draw
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.request_quit();
                    }
                    KeyCode::Char('n') | KeyCode::Char(']') | KeyCode::Tab => {
                        self.move_discussion_cursor(1);
                    }
                    KeyCode::Char('p') | KeyCode::Char('[') | KeyCode::BackTab => {
                        self.move_discussion_cursor(-1);
                    }
                    KeyCode::Char('R' | 'r') => return self.reply_from_discussion(),
                    KeyCode::Char('c' | 'T') => return self.chat_from_discussion(),
                    KeyCode::Enter | KeyCode::Char('o') => return self.jump_to_thread(),
                    KeyCode::Esc | KeyCode::Char('q' | 't') => return,
                    _ => {}
                }
                if matches!(self.modal, Modal::None) {
                    self.modal = Modal::Discussion;
                }
            }
            Modal::ConfirmReReview(number, reviewers) => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => self.re_request_review(number, reviewers),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.request_quit();
                }
                _ => {}
            },
            // any key closes help, and ? / q / esc do nothing else
            Modal::Help => {
                if !matches!(key.code, KeyCode::Char('?' | 'q') | KeyCode::Esc) {
                    self.on_page_key(key);
                }
            }
            Modal::None => self.on_page_key(key),
        }
    }

    pub fn on_paste(&mut self, text: &str) {
        if let Modal::Editor(editor) = &mut self.modal {
            if editor.multiline() {
                editor.input.insert(text);
            } else {
                editor.input.insert(&text.replace(['\r', '\n'], ""));
            }
        }
    }

    fn on_page_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        // the same everywhere
        match key.code {
            KeyCode::Char('c') if ctrl => return self.request_quit(),
            KeyCode::Char('q') => return self.request_quit(),
            KeyCode::Char('?') => {
                self.modal = Modal::Help;
                return;
            }
            KeyCode::Tab => return self.switch_page(1),
            KeyCode::BackTab => return self.switch_page(-1),
            KeyCode::Char(c @ '1'..='4') => {
                return self.go_to(Page::ALL[c as usize - '1' as usize]);
            }
            KeyCode::Char('r') if !ctrl => return self.reload(),
            KeyCode::Char('t') if self.page != Page::Select => return self.open_discussion(),
            KeyCode::Char('T') if self.page != Page::Select => return self.new_chat(None),
            _ => {}
        }

        match self.page {
            Page::Select => self.on_select_key(key),
            Page::Review => self.on_review_key(key),
            Page::Comments => self.on_comments_key(key),
            Page::Finish => self.on_finish_key(key),
        }
    }

    fn on_select_key(&mut self, key: KeyEvent) {
        let last = self.shown.len().saturating_sub(1);
        let cursor = &mut self.select_cursor;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => *cursor = (*cursor + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => *cursor = 0,
            KeyCode::Char('G') | KeyCode::End => *cursor = last,
            KeyCode::PageDown => *cursor = (*cursor + 10).min(last),
            KeyCode::PageUp => *cursor = cursor.saturating_sub(10),
            KeyCode::Enter | KeyCode::Char(' ') => self.open_selected_pr(),
            KeyCode::Char('/') => self.open_editor(EditTarget::AuthorFilter),
            KeyCode::Char('a') => self.only_cursor_author(),
            KeyCode::Char('x') => self.hide_cursor_author(),
            KeyCode::Char('R') => self.confirm_re_review(),
            KeyCode::Char('y') => {
                if let Some(pr) = self.selected_pr() {
                    let (change, what) = (pr.change.clone(), format!("#{}", pr.number));
                    self.copy_change(&change, &what);
                }
            }
            KeyCode::Esc => self.set_author_filter(Default::default()),
            _ => {}
        }
    }

    fn on_review_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-1),
            KeyCode::Char('d') if ctrl => self.move_cursor(self.half_page()),
            KeyCode::Char('u') if ctrl => self.move_cursor(-self.half_page()),
            KeyCode::Char('f') if ctrl => self.move_cursor(2 * self.half_page()),
            KeyCode::Char('b') if ctrl => self.move_cursor(-2 * self.half_page()),
            KeyCode::PageDown => self.move_cursor(2 * self.half_page()),
            KeyCode::PageUp => self.move_cursor(-2 * self.half_page()),
            KeyCode::Char('g') | KeyCode::Home => self.cursor = 0,
            KeyCode::Char('G') | KeyCode::End => self.cursor = self.rows.len().saturating_sub(1),

            KeyCode::Char('n') | KeyCode::Char(']') | KeyCode::Right => self.next_file(true),
            KeyCode::Char('p') | KeyCode::Char('[') | KeyCode::Left => self.next_file(false),
            KeyCode::Char('}') => self.next_hunk(true),
            KeyCode::Char('{') => self.next_hunk(false),
            KeyCode::Char('m') => self.next_comment(true),
            KeyCode::Char('M') => self.next_comment(false),

            KeyCode::Char(' ') => self.toggle_viewed(),
            KeyCode::Char('o') => self.toggle_collapsed(),
            KeyCode::Char('z') => self.set_all_collapsed(true),
            KeyCode::Char('Z') => self.set_all_collapsed(false),

            KeyCode::Char('v') | KeyCode::Char('V') => {
                self.visual = match self.visual {
                    Some(_) => None,
                    None => Some(self.cursor),
                };
            }
            KeyCode::Esc => self.visual = None,
            // on a file header enter folds it, unless there's a file comment to edit
            KeyCode::Enter => match self.cursor_row() {
                Some(row @ Row::File(_))
                    if self.visual.is_none() && self.comments_at(row).is_empty() =>
                {
                    self.toggle_collapsed();
                }
                _ => self.comment_or_edit(),
            },
            KeyCode::Char('c') => self.new_comment(false),
            KeyCode::Char('C') => self.new_comment(true),
            KeyCode::Char('e') => self.comment_or_edit(),
            KeyCode::Char('d') | KeyCode::Char('x') => self.delete_comment_here(),
            KeyCode::Char('u') => self.undo_delete(),
            KeyCode::Char('a') => self.toggle_show_all(),
            KeyCode::Char('y') => {
                let change = self.commits.last().map(|c| c.change.clone());
                let what = match &self.pr {
                    Some(pr) => format!("#{}", pr.number),
                    None => self.target_label.clone(),
                };
                self.copy_change(&change.unwrap_or_default(), &what);
            }
            KeyCode::Char('R') => self.reply_here(),
            _ => {}
        }
    }

    fn on_comments_key(&mut self, key: KeyEvent) {
        let len = self.comments.len();
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.comment_cursor = (self.comment_cursor + 1).min(len.saturating_sub(1));
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.comment_cursor = self.comment_cursor.saturating_sub(1);
            }
            KeyCode::Char('g') | KeyCode::Home => self.comment_cursor = 0,
            KeyCode::Char('G') | KeyCode::End => self.comment_cursor = len.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char('e') if len > 0 => {
                self.open_editor(EditTarget::Comment(self.comment_cursor));
            }
            KeyCode::Char('d') | KeyCode::Char('x') | KeyCode::Delete if len > 0 => {
                self.delete_comment(self.comment_cursor);
            }
            KeyCode::Char('u') => self.undo_delete(),
            KeyCode::Char('o') | KeyCode::Char(' ') if len > 0 => {
                self.jump_to_comment(self.comment_cursor);
            }
            KeyCode::Char('s') => self.open_editor(EditTarget::Summary),
            _ => {}
        }
    }

    fn on_finish_key(&mut self, key: KeyEvent) {
        let fields = self.finish_fields();
        let index = fields.iter().position(|&f| f == self.field).unwrap_or(0);
        let cycle_dest = |app: &mut App, delta: isize| {
            let len = Dest::ALL.len() as isize;
            let i = Dest::ALL.iter().position(|&d| d == app.dest).unwrap_or(0) as isize;
            app.set_dest(Dest::ALL[(i + delta).rem_euclid(len) as usize]);
        };
        let cycle_event = |app: &mut App, delta: isize| {
            let all = app.events();
            let i = all.iter().position(|&e| e == app.event).unwrap_or(0) as isize;
            app.event = all[(i + delta).rem_euclid(all.len() as isize) as usize];
        };

        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.field = fields[(index + 1).min(fields.len() - 1)];
            }
            KeyCode::Char('k') | KeyCode::Up => self.field = fields[index.saturating_sub(1)],
            KeyCode::Char('h') | KeyCode::Left => match self.field {
                Field::Dest => cycle_dest(self, -1),
                Field::Event => cycle_event(self, -1),
                _ => {}
            },
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Char(' ') => match self.field {
                Field::Dest => cycle_dest(self, 1),
                Field::Event => cycle_event(self, 1),
                _ => {}
            },
            KeyCode::Enter => match self.field {
                Field::Summary => self.open_editor(EditTarget::Summary),
                Field::Dest => cycle_dest(self, 1),
                Field::Path => self.open_editor(EditTarget::OutputPath),
                Field::Pr if self.reviewing_pr() => {
                    self.status = "this review goes on the PR you opened".into();
                }
                Field::Pr => self.open_editor(EditTarget::PrNumber),
                Field::Event => cycle_event(self, 1),
                Field::Export => self.export(),
            },
            KeyCode::Char('s') => self.open_editor(EditTarget::Summary),
            KeyCode::Char('J') | KeyCode::PageDown => self.preview_scroll += 5,
            KeyCode::Char('K') | KeyCode::PageUp => {
                self.preview_scroll = self.preview_scroll.saturating_sub(5);
            }
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        if matches!(self.modal, Modal::Discussion) {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.discussion_scroll += WHEEL_STEP as usize,
                MouseEventKind::ScrollUp => {
                    self.discussion_scroll =
                        self.discussion_scroll.saturating_sub(WHEEL_STEP as usize);
                }
                _ => {}
            }
            return;
        }
        if !matches!(self.modal, Modal::None) {
            return;
        }
        let at = Position::new(mouse.column, mouse.row);
        let inside = |rect: Rect| rect.contains(at);

        match mouse.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let delta = if mouse.kind == MouseEventKind::ScrollDown {
                    WHEEL_STEP
                } else {
                    -WHEEL_STEP
                };
                match self.page {
                    Page::Select => {
                        let last = self.shown.len().saturating_sub(1) as isize;
                        self.select_cursor =
                            (self.select_cursor as isize + delta).clamp(0, last) as usize;
                    }
                    Page::Review => self.move_cursor(delta),
                    Page::Comments => {
                        let last = self.comments.len().saturating_sub(1) as isize;
                        self.comment_cursor =
                            (self.comment_cursor as isize + delta).clamp(0, last) as usize;
                    }
                    Page::Finish => {
                        self.preview_scroll =
                            (self.preview_scroll as isize + delta).max(0) as usize;
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.status.clear();
                if let Some(&(_, _, page)) = self
                    .hits
                    .tabs
                    .iter()
                    .find(|(x0, x1, _)| mouse.row == 0 && (*x0..*x1).contains(&mouse.column))
                {
                    self.go_to(page);
                    return;
                }

                let list_row = |rect: Rect, scroll: usize| (mouse.row - rect.y) as usize + scroll;
                match self.page {
                    Page::Select => {
                        let hit = self.hits.list_rows.iter().find(|(y, _)| *y == mouse.row);
                        if let Some(&(_, index)) = hit {
                            // a second click on the same PR opens it
                            if index == self.select_cursor {
                                self.open_selected_pr();
                            }
                            self.select_cursor = index;
                        }
                    }
                    Page::Review if inside(self.hits.sidebar) => {
                        let file = list_row(self.hits.sidebar, self.hits.sidebar_scroll);
                        if let Some(row) = self.rows.iter().position(|&r| r == Row::File(file)) {
                            self.cursor = row;
                        }
                    }
                    Page::Review if inside(self.hits.diff) => {
                        if let Some(&(_, row)) =
                            self.hits.diff_rows.iter().find(|(y, _)| *y == mouse.row)
                        {
                            self.cursor = row;
                        }
                    }
                    Page::Comments if inside(self.hits.list) => {
                        let index = list_row(self.hits.list, self.hits.list_scroll);
                        if index < self.comments.len() {
                            self.comment_cursor = index;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
