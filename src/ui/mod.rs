mod comments;
mod discussion;
mod finish;
mod markdown;
mod review;
mod select;
pub mod text;
pub mod theme;

use crate::app::{App, Editor, Modal, Page};
use crate::review::Kind;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

pub fn render(frame: &mut Frame, app: &mut App) {
    let [tab_bar, body, status_bar] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    render_tab_bar(frame, tab_bar, app);
    match app.page {
        Page::Select => select::render(frame, body, app),
        Page::Review => review::render(frame, body, app),
        Page::Comments => comments::render(frame, body, app),
        Page::Finish => finish::render(frame, body, app),
    }
    render_status_bar(frame, status_bar, app);

    match &app.modal {
        Modal::None => {}
        Modal::Help => render_help(frame, app.page),
        Modal::Discussion => discussion::render(frame, app),
        Modal::ConfirmQuit => render_confirm_quit(frame, app),
        Modal::ConfirmReReview(number, reviewers) => {
            render_confirm_re_review(frame, *number, reviewers)
        }
        Modal::Editor(editor) => render_editor(frame, editor),
    }
}

// " 1 Select  ›  2 Review  ›  3 Comments (2)  ›  4 Finish          git · repo "
fn render_tab_bar(frame: &mut Frame, area: Rect, app: &mut App) {
    let repo_name = app
        .repo
        .root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let repo_label = format!(" {} · {} ", app.repo.vcs.name(), repo_name);

    let mut spans = vec![Span::raw(" ")];
    let mut x = area.x + 1;
    app.hits.tabs.clear();
    for (index, page) in Page::ALL.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("  ›  ", theme::DIM));
            x += 5;
        }
        let mut title = format!(" {} {} ", index + 1, page.title());
        if *page == Page::Comments && !app.comments.is_empty() {
            title = format!(" {} {} ({}) ", index + 1, page.title(), app.comments.len());
        }
        let style = if *page == app.page {
            Style::new().fg(Color::Black).bg(theme::ACCENT).bold()
        } else if page.index() < app.page.index() {
            Style::new().fg(theme::ACCENT) // steps behind you
        } else {
            theme::DIM
        };
        let w = text::width(&title) as u16;
        app.hits.tabs.push((x, x + w, *page));
        x += w;
        spans.push(Span::styled(title, style));
    }

    // GitHub work going on in the background
    let busy = app.busy_labels();
    let busy_label = if busy.is_empty() {
        String::new()
    } else {
        format!("⟳ {}  ", busy.join(" · "))
    };
    let [tabs_area, busy_area, repo_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(text::width(&busy_label) as u16),
        Constraint::Length(text::width(&repo_label) as u16),
    ])
    .areas(area);
    frame.render_widget(Line::from(spans), tabs_area);
    frame.render_widget(Span::styled(busy_label, Color::Yellow), busy_area);
    frame.render_widget(
        Span::styled(repo_label, Style::new().fg(theme::ACCENT).bold()),
        repo_area,
    );
}

// the keys that matter on this page, so nobody has to remember them
fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    match (&app.modal, app.page) {
        (Modal::Editor(editor), _) => {
            let mut hints = vec![("enter", "save")];
            if editor.multiline() {
                hints.push(("alt+enter", "new line"));
            }
            if editor.has_kind() {
                hints.push(("tab", "kind"));
            }
            hints.push(("esc", "cancel"));
            hints
        }
        (Modal::ConfirmQuit, _) => vec![("y", "quit"), ("n", "stay")],
        (Modal::ConfirmReReview(..), _) => vec![("y", "ask again"), ("n", "cancel")],
        (Modal::Help, _) => vec![("any key", "close")],
        (Modal::Discussion, _) => vec![
            ("j/k", "scroll"),
            ("n/p", "thread"),
            ("R", "reply"),
            ("c", "new comment"),
            ("enter", "show in diff"),
            ("esc", "close"),
        ],
        (_, Page::Select) => vec![
            ("j/k", "move"),
            ("enter", "review PR"),
            ("R", "re-request review"),
            ("r", "refresh"),
            ("q", "quit"),
        ],
        (_, Page::Review) if app.visual.is_some() => vec![
            ("j/k", "extend"),
            ("c", "comment on lines"),
            ("esc", "cancel"),
        ],
        (_, Page::Review) => vec![
            ("j/k", "move"),
            ("n/p", "file"),
            ("enter", "comment"),
            ("v", "select lines"),
            ("space", "viewed"),
            ("tab", "next"),
        ],
        (_, Page::Comments) => vec![
            ("j/k", "move"),
            ("enter", "edit"),
            ("d", "delete"),
            ("o", "show in diff"),
            ("tab", "next"),
        ],
        (_, Page::Finish) => vec![
            ("j/k", "move"),
            ("enter", "choose"),
            ("s", "summary"),
            ("shift+tab", "back"),
        ],
    }
}

fn render_status_bar(frame: &mut Frame, area: Rect, app: &App) {
    let [left, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(8)]).areas(area);

    let mut spans = vec![Span::raw(" ")];
    if app.status.is_empty() {
        // as many hints as fit, whole ones only
        let mut used = 1;
        for (index, (key, what)) in hints(app).into_iter().enumerate() {
            let separator = if index > 0 { "  ·  " } else { "" };
            let w = text::width(separator) + text::width(key) + 1 + text::width(what);
            if used + w > left.width as usize {
                break;
            }
            used += w;
            spans.push(Span::styled(separator, theme::DIM));
            spans.push(Span::styled(key, Style::new().fg(theme::KEY).bold()));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(what, Color::Gray));
        }
    } else {
        spans.push(Span::styled(app.status.clone(), Color::Yellow));
    }
    frame.render_widget(Line::from(spans), left);
    frame.render_widget(
        Line::from(vec![
            Span::styled("?", Style::new().fg(theme::KEY).bold()),
            Span::styled(" help ", Color::Gray),
        ])
        .right_aligned(),
        right,
    );
}

pub fn centered(screen: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(screen.width);
    let height = height.min(screen.height);
    Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    )
}

pub fn popup_block(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::ACCENT)
        .title(format!(" {title} ").bold())
}

const HELP_GLOBAL: &[(&str, &str)] = &[
    ("Tab / Shift-Tab", "next / previous step"),
    ("1 2 3 4", "jump to a step"),
    ("r", "reload from the repo"),
    (
        "t",
        "PR: what's been said (n/p move, R reply, c comment, enter show)",
    ),
    ("T", "PR: write in the conversation (sends right away)"),
    ("q  Ctrl-C", "quit"),
];

fn page_help(page: Page) -> &'static [(&'static str, &'static str)] {
    match page {
        Page::Select => &[
            ("j k  ↑ ↓", "move"),
            ("enter", "review this pull request"),
            ("r", "refresh the list"),
            (
                "R",
                "ask everyone who's reviewed this PR to review it again",
            ),
            ("/", "filter by author: alice bob -dependabot"),
            ("a", "only this PR's author (again shows everyone)"),
            ("x", "hide this PR's author"),
            ("esc", "clear the author filter"),
            ("y", "copy the jj change id of the PR's head, to jj new it"),
            ("g G", "top / bottom"),
            ("mouse", "click a PR, click again to open it"),
        ],
        Page::Review => &[
            ("j k  ↑ ↓", "move a line"),
            ("C-d C-u  PgDn PgUp", "half / full page"),
            ("n p  ] [  → ←", "next / previous file"),
            ("} {", "next / previous hunk"),
            ("m M", "next / previous comment"),
            ("g G", "top / bottom"),
            (
                "enter  c",
                "comment on this line (enter edits an existing one)",
            ),
            ("v", "select lines, then c to comment on all of them"),
            ("C", "comment on the whole file"),
            ("e  d  u", "edit / delete comment here, undo delete"),
            ("space", "mark file viewed (folds it, goes to the next)"),
            ("o  z Z", "fold this file / fold all / unfold all"),
            (
                "y",
                "copy the jj change id of the newest commit, to jj new it",
            ),
            (
                "a",
                "PR: only what's new since your last review / everything",
            ),
            (
                "R",
                "reply in the thread on this line (sent with your review)",
            ),
            ("mouse", "wheel scrolls, click a file or line to go there"),
        ],
        Page::Comments => &[
            ("j k", "move"),
            ("enter  e", "edit comment (empty it to delete)"),
            ("d  u", "delete / undo"),
            ("o  space", "show it in the diff"),
            ("s", "write the overall summary"),
        ],
        Page::Finish => &[
            ("j k", "move between fields"),
            ("enter", "edit field / change option / export"),
            ("h l", "change where the review goes, or how it's posted"),
            (
                "GitHub PR",
                "finds the PR for the branch; enter on PR types a number",
            ),
            ("s", "write the overall summary"),
            ("J K  PgDn PgUp", "scroll the preview"),
        ],
    }
}

fn render_help(frame: &mut Frame, page: Page) {
    let key_style = Style::new().fg(theme::KEY);
    let mut lines = vec![Line::from(format!(" {}", page.title()).bold())];
    for (keys, what) in page_help(page) {
        lines.push(Line::from(vec![
            Span::styled(format!("  {keys:<22}"), key_style),
            Span::raw(*what),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(" Everywhere".bold()));
    for (keys, what) in HELP_GLOBAL {
        lines.push(Line::from(vec![
            Span::styled(format!("  {keys:<22}"), key_style),
            Span::raw(*what),
        ]));
    }

    let area = centered(frame.area(), 80, lines.len() as u16 + 2);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(popup_block("dfr keys")), area);
}

fn render_confirm_quit(frame: &mut Frame, app: &App) {
    let warning = app.quit_warning().unwrap_or_default();
    let lines = vec![
        Line::raw(""),
        Line::raw(format!("  {}", text::truncate(&warning, 74))),
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled("y", Style::new().fg(theme::KEY).bold()),
            Span::raw(" quit    "),
            Span::styled("n", Style::new().fg(theme::KEY).bold()),
            Span::raw(" stay (Tab to Finish to export)"),
        ]),
    ];
    let area = centered(frame.area(), 80, 6);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(popup_block("Quit?")), area);
}

fn render_confirm_re_review(frame: &mut Frame, number: u64, reviewers: &[String]) {
    let who = text::word_wrap(&reviewers.join(", "), 72);
    let mut lines = vec![
        Line::raw(""),
        Line::raw(format!("  Ask for another review on #{number} from:")),
    ];
    lines.extend(
        who.into_iter()
            .map(|line| Line::styled(format!("    {line}"), Color::Cyan)),
    );
    lines.extend([
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled("y", Style::new().fg(theme::KEY).bold()),
            Span::raw(" ask again    "),
            Span::styled("n", Style::new().fg(theme::KEY).bold()),
            Span::raw(" cancel"),
        ]),
    ]);
    let area = centered(frame.area(), 80, lines.len() as u16 + 2);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(popup_block("Re-request review?")),
        area,
    );
}

fn render_editor(frame: &mut Frame, editor: &Editor) {
    let screen = frame.area();
    let width = screen.width.saturating_sub(8).clamp(30, 100);
    let inner_width = width.saturating_sub(4) as usize;

    let (rows, (cursor_x, cursor_y)) = editor.input.layout(inner_width);
    let code_rows = editor.code.len().min(6);
    let text_height = if editor.multiline() {
        rows.len().clamp(4, 12)
    } else {
        1
    };
    let kind_rows = if editor.has_kind() { 2 } else { 0 };
    let code_block = if code_rows > 0 { code_rows + 1 } else { 0 };
    // text box borders, help line, popup borders
    let height = (code_block + kind_rows + text_height + 2 + 1 + 2) as u16;

    let area = centered(screen, width, height);
    frame.render_widget(Clear, area);
    let block = popup_block(&editor.title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let inner = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };

    let [code_area, kind_area, text_area, help_area] = Layout::vertical([
        Constraint::Length(code_block as u16),
        Constraint::Length(kind_rows as u16),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    // the code being commented on, so it's in view while writing
    if code_rows > 0 {
        let mut lines: Vec<Line> = editor
            .code
            .iter()
            .take(code_rows)
            .map(|(sign, code)| {
                let color = match sign {
                    '+' => theme::ADDED,
                    '-' => theme::REMOVED,
                    _ => Color::Gray,
                };
                Line::styled(
                    text::truncate(&format!("{sign}{}", text::clean(code)), inner_width),
                    color,
                )
            })
            .collect();
        if editor.code.len() > code_rows {
            let more = editor.code.len() - code_rows;
            if let Some(last) = lines.last_mut() {
                *last = Line::styled(format!("  … and {} more lines", more + 1), theme::DIM);
            }
        }
        frame.render_widget(Paragraph::new(lines), code_area);
    }

    if editor.has_kind() {
        let mut spans = vec![Span::styled("Kind  ", theme::DIM)];
        for kind in Kind::ALL {
            let style = if kind == editor.kind {
                Style::new().fg(Color::Black).bg(theme::kind(kind)).bold()
            } else {
                Style::new().fg(theme::kind(kind))
            };
            spans.push(Span::styled(format!(" {} ", kind.name()), style));
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled("  (tab to change)", theme::DIM));
        frame.render_widget(Line::from(spans), kind_area);
    }

    // the text box, scrolled so the cursor row shows
    let box_block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Color::Gray);
    let box_inner = box_block.inner(Rect {
        y: text_area.y,
        height: text_area.height,
        ..text_area
    });
    frame.render_widget(box_block, text_area);
    let visible = box_inner.height as usize;
    let skip = (cursor_y + 1).saturating_sub(visible);
    let lines: Vec<Line> = rows
        .iter()
        .skip(skip)
        .take(visible)
        .map(|row| Line::raw(row.clone()))
        .collect();
    if editor.input.text.is_empty() {
        let placeholder = match editor.target {
            crate::app::EditTarget::Summary => "an overall note for the top of the review",
            crate::app::EditTarget::OutputPath => "review.md",
            crate::app::EditTarget::PrNumber => "123",
            crate::app::EditTarget::AuthorFilter => "alice bob -dependabot",
            _ => "what should change here?",
        };
        frame.render_widget(Span::styled(placeholder, theme::DIM), box_inner);
    } else {
        frame.render_widget(Paragraph::new(lines), box_inner);
    }
    frame.set_cursor_position((
        box_inner.x + cursor_x as u16,
        box_inner.y + (cursor_y - skip) as u16,
    ));

    let mut help = vec![
        Span::styled("enter", Style::new().fg(theme::KEY).bold()),
        Span::raw(" save   "),
    ];
    if editor.multiline() {
        help.push(Span::styled(
            "alt+enter",
            Style::new().fg(theme::KEY).bold(),
        ));
        help.push(Span::raw(" new line   "));
    }
    help.push(Span::styled("esc", Style::new().fg(theme::KEY).bold()));
    help.push(Span::raw(" cancel"));
    frame.render_widget(Line::from(help).right_aligned(), help_area);
}
