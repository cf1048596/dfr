use super::{discussion, markdown, text, theme};
use crate::app::{App, Row};
use crate::diff::LineKind;
use crate::review::{Comment, plural};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

const SCROLL_MARGIN: usize = 3;
const MIN_WIDTH_FOR_SIDEBAR: u16 = 90;
const HUNK_HEADER: Color = Color::Rgb(110, 130, 175);
const FILE_BAR_BG: Color = Color::Rgb(24, 68, 88);
const MAX_COMMIT_LINES: usize = 4;
const MAX_BODY_LINES: usize = 3;

pub fn render(frame: &mut Frame, area: Rect, app: &mut App) {
    app.hits.diff_rows.clear();
    app.hits.sidebar = Rect::default();
    app.hits.diff = Rect::default();

    if app.files.is_empty() {
        let message = Paragraph::new(vec![
            Line::raw(""),
            Line::raw("No changes to show for this selection."),
            Line::styled("Shift-Tab goes back to pick something else.", theme::DIM),
        ])
        .centered();
        frame.render_widget(message, area);
        return;
    }

    let commits = commit_lines(app, area.width as usize);
    let [header, commit_area, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(commits.len() as u16),
        Constraint::Fill(1),
    ])
    .areas(area);
    render_header(frame, header, app);
    frame.render_widget(Paragraph::new(commits), commit_area);

    let diff_area = if body.width >= MIN_WIDTH_FOR_SIDEBAR {
        let sidebar_width = (body.width / 4).clamp(28, 48);
        let [sidebar, _, diff] = Layout::horizontal([
            Constraint::Length(sidebar_width),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(body);
        render_sidebar(frame, sidebar, app);
        diff
    } else {
        body
    };
    render_diff(frame, diff_area, app);
}

// the commits being reviewed, under the title: a few of their first lines, and for a
// single commit the start of its message too. a blank line after, to set it off the diff
fn commit_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let commits = &app.commits;
    if commits.is_empty() {
        return Vec::new();
    }
    let label =
        |first: bool| Span::styled(if first { " commits  " } else { "          " }, theme::DIM);
    // jj's change ids ahead of the commit ids, when jj has them, to `jj new` one
    let changes = commits.iter().any(|c| !c.change.is_empty());
    let indent = 10 + 9 + if changes { 9 } else { 0 };
    let text_width = width.saturating_sub(indent);
    let mut lines = Vec::new();

    // newest last, like the PR's commit list; past MAX the oldest are summed up
    let skipped = commits.len().saturating_sub(MAX_COMMIT_LINES);
    if skipped > 0 {
        lines.push(Line::from(vec![
            label(true),
            Span::styled(format!("… {skipped} earlier"), theme::DIM),
        ]));
    }
    for commit in &commits[skipped..] {
        let mut line = vec![label(lines.is_empty())];
        if changes {
            line.push(Span::styled(
                format!("{:<8} ", commit.change),
                Color::Magenta,
            ));
        }
        line.push(Span::styled(format!("{:<8} ", commit.short), Color::Yellow));
        line.push(Span::raw(text::truncate(
            &text::clean(&commit.headline),
            text_width,
        )));
        lines.push(Line::from(line));
    }
    if let [only] = &commits[..]
        && !only.body.is_empty()
    {
        let body = text::word_wrap(&only.body, text_width);
        for row in body.iter().take(MAX_BODY_LINES) {
            lines.push(Line::styled(
                format!("{}{row}", " ".repeat(indent)),
                theme::DIM,
            ));
        }
        if body.len() > MAX_BODY_LINES {
            lines.push(Line::styled(format!("{}…", " ".repeat(indent)), theme::DIM));
        }
    }
    lines.push(Line::raw(""));
    lines
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    let added: usize = app.files.iter().map(|f| f.added).sum();
    let removed: usize = app.files.iter().map(|f| f.removed).sum();
    let viewed = app
        .files
        .iter()
        .filter(|f| app.viewed.contains(&f.path))
        .count();

    let mut spans = vec![
        Span::raw(" "),
        Span::styled(app.scope(), Style::new().bold()),
        Span::styled("  ·  ", theme::DIM),
        Span::raw(format!("{} ", plural(app.files.len(), "file"))),
        Span::styled(format!("+{added} "), theme::ADDED),
        Span::styled(format!("−{removed}"), theme::REMOVED),
        Span::styled("  ·  ", theme::DIM),
        Span::styled(
            format!("{viewed}/{} viewed", app.files.len()),
            if viewed == app.files.len() {
                Style::new().fg(theme::DONE)
            } else {
                theme::DIM
            },
        ),
    ];
    // a PR with commits on top of your last review: which part you're looking at
    if let Some(since) = &app.since_review {
        let short = &since.base[..since.base.len().min(7)];
        spans.push(Span::styled("  ·  ", theme::DIM));
        if app.show_all {
            spans.push(Span::styled("everything", Style::new().fg(Color::Yellow)));
            spans.push(Span::styled(" (a: new since your review)", theme::DIM));
        } else {
            spans.push(Span::styled(
                format!("new since your review on {short}"),
                Style::new().fg(Color::Yellow),
            ));
            spans.push(Span::styled(" (a: everything)", theme::DIM));
        }
    } else if !app.since_tag.is_empty() {
        spans.push(Span::styled("  ·  ", theme::DIM));
        spans.push(Span::styled(app.since_tag, Color::Yellow));
    }
    let said = discussion::counts(app);
    if !said.is_empty() {
        spans.push(Span::styled("  ·  ", theme::DIM));
        spans.push(Span::styled(said, discussion::THREAD));
        spans.push(Span::styled(" (t)", theme::DIM));
    }
    if app.visual.is_some() {
        let (start, end) = app.selection();
        let lines = app.rows[start..=end]
            .iter()
            .filter(|r| matches!(r, Row::Line(..)))
            .count();
        spans.push(Span::styled("  ·  ", theme::DIM));
        spans.push(Span::styled(
            format!(" selecting {lines} lines "),
            Style::new().fg(Color::Black).bg(theme::VISUAL_BG).bold(),
        ));
    }
    frame.render_widget(Line::from(spans), area);
}

fn render_sidebar(frame: &mut Frame, area: Rect, app: &mut App) {
    let [title, list] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(
        Line::from(vec![
            Span::raw(" "),
            Span::styled("Files", Style::new().bold()),
            Span::styled("  n/p to jump", theme::DIM),
        ]),
        title,
    );

    let current = app.current_file().unwrap_or(0);
    let height = list.height as usize;
    let mut scroll = app.hits.sidebar_scroll;
    if current < scroll {
        scroll = current;
    } else if height > 0 && current >= scroll + height {
        scroll = current + 1 - height;
    }
    app.hits.sidebar = list;
    app.hits.sidebar_scroll = scroll;

    let width = list.width as usize;
    for (offset, (index, file)) in app
        .files
        .iter()
        .enumerate()
        .skip(scroll)
        .take(height)
        .enumerate()
    {
        let viewed = app.viewed.contains(&file.path);
        let comments = app.comment_count(index);
        let stats = format!("+{} −{}", file.added, file.removed);
        let count = match comments {
            0 => "    ".to_string(),
            1..=99 => format!(" ●{comments:<2}"),
            _ => " ●99".to_string(),
        };
        let path_width = width
            .saturating_sub(4 + text::width(&stats) + text::width(&count) + 1)
            .max(4);
        let path = text::pad(&text::truncate_left(&file.path, path_width), path_width);

        let mut line = Line::from(vec![
            Span::styled(if index == current { "▶" } else { " " }, theme::ACCENT),
            Span::styled(if viewed { "✓ " } else { "  " }, theme::DONE),
            Span::styled(path, if viewed { theme::DIM } else { Style::new() }),
            Span::raw(" "),
            Span::styled(format!("+{}", file.added), theme::ADDED),
            Span::styled(format!(" −{}", file.removed), theme::REMOVED),
            Span::styled(count, Style::new().fg(Color::LightBlue)),
        ]);
        if index == current {
            line = line.style(theme::SELECTED_ROW);
        }
        frame.render_widget(
            line,
            Rect {
                y: list.y + offset as u16,
                height: 1,
                ..list
            },
        );
    }
}

fn render_diff(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.rows.is_empty() || area.height < 2 {
        return;
    }
    let [bar, area] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    render_file_bar(frame, bar, app);
    app.hits.diff = area;
    app.page_height = area.height as usize;
    let width = area.width as usize;
    scroll_to_cursor(app, width, area.height as usize);

    let (sel_start, sel_end) = app.selection();
    let bottom = area.y + area.height;
    let mut y = area.y;
    let mut index = app.scroll;
    while y < bottom && index < app.rows.len() {
        let is_cursor = index == app.cursor;
        let selected = app.visual.is_some() && (sel_start..=sel_end).contains(&index);
        for line in row_lines(app, app.rows[index], width, is_cursor, selected) {
            if y >= bottom {
                break;
            }
            frame.render_widget(
                line,
                Rect {
                    y,
                    height: 1,
                    ..area
                },
            );
            app.hits.diff_rows.push((y, index));
            y += 1;
        }
        index += 1;
    }
}

// pinned over the diff: the file the cursor is in, wherever its header has scrolled to
fn render_file_bar(frame: &mut Frame, area: Rect, app: &App) {
    let Some(f) = app.current_file() else {
        return;
    };
    let file = &app.files[f];
    let rest = Style::new().fg(Color::Rgb(200, 215, 225)).bg(FILE_BAR_BG);
    let mut spans = vec![
        Span::styled(" ▌ ", Style::new().fg(theme::ACCENT).bg(FILE_BAR_BG)),
        Span::styled(
            file.path.clone(),
            Style::new().fg(Color::White).bg(FILE_BAR_BG).bold(),
        ),
        Span::styled(format!("   {}  ", file.status.name()), rest),
        Span::styled(
            format!("+{}", file.added),
            Style::new().fg(theme::ADDED).bg(FILE_BAR_BG),
        ),
        Span::styled(
            format!(" −{}", file.removed),
            Style::new().fg(theme::REMOVED).bg(FILE_BAR_BG),
        ),
        Span::styled(format!("   file {} of {}", f + 1, app.files.len()), rest),
    ];
    let comments = app.comment_count(f);
    if comments > 0 {
        spans.push(Span::styled(
            format!("   ● {}", plural(comments, "comment")),
            Style::new().fg(Color::LightBlue).bg(FILE_BAR_BG),
        ));
    }
    if app.viewed.contains(&file.path) {
        spans.push(Span::styled(
            "   ✓ viewed",
            Style::new().fg(theme::DONE).bg(FILE_BAR_BG),
        ));
    }
    frame.render_widget(Line::from(spans).style(Style::new().bg(FILE_BAR_BG)), area);
}

// move app.scroll so the cursor, plus a few rows around it, is on screen
fn scroll_to_cursor(app: &mut App, width: usize, height: usize) {
    let last = app.rows.len() - 1;
    let margin = SCROLL_MARGIN.min(height / 4);
    let want_start = app.cursor.saturating_sub(margin);
    let want_end = (app.cursor + margin).min(last);

    app.scroll = app.scroll.min(last);
    if app.scroll > want_start {
        app.scroll = want_start;
    }

    // does scroll..=want_end fit? stop adding up once it doesn't
    let mut total = 0;
    let fits = (app.scroll..=want_end).all(|i| {
        total += row_height(app, app.rows[i], width);
        total <= height
    });
    if fits {
        return;
    }

    // it doesn't: walk back up from want_end until the screen is full
    let mut total = 0;
    let mut start = want_end + 1;
    while start > 0 {
        let h = row_height(app, app.rows[start - 1], width);
        if total + h > height {
            break;
        }
        total += h;
        start -= 1;
    }
    app.scroll = start.min(app.cursor);
}

fn gutter_digits(app: &App, file: usize) -> usize {
    app.files[file].max_line_no.max(1).to_string().len().max(2)
}

// marker + old + space + new + space + sign + space
fn gutter_width(digits: usize) -> usize {
    2 * digits + 5
}

fn row_height(app: &App, row: Row, width: usize) -> usize {
    let own = match row {
        Row::Line(f, h, l) => {
            let text_width = width.saturating_sub(gutter_width(gutter_digits(app, f)));
            let line = &app.files[f].hunks[h].lines[l];
            text::hard_wrap_count(&text::clean(&line.text), text_width)
        }
        _ => 1,
    };
    let indent = comment_indent(app, row);
    let comments: usize = app
        .comments_at(row)
        .iter()
        .map(|&i| comment_box_height(&app.comments[i], width.saturating_sub(indent)))
        .sum();
    let threads: usize = app
        .threads_at(row)
        .iter()
        .map(|&i| discussion::thread_box(&app.discussion.threads[i], indent, width, 0).len())
        .sum();
    own + comments + threads
}

fn comment_indent(app: &App, row: Row) -> usize {
    match row {
        Row::Line(f, ..) => gutter_width(gutter_digits(app, f)),
        _ => 3,
    }
}

// must agree with comment_box below
fn comment_box_height(comment: &Comment, width: usize) -> usize {
    let box_width = width.max(10);
    2 + markdown::height(&comment.text, box_width.saturating_sub(3).max(8))
}

fn row_lines(
    app: &App,
    row: Row,
    width: usize,
    is_cursor: bool,
    selected: bool,
) -> Vec<Line<'static>> {
    let has_comments = !app.comments_at(row).is_empty();
    let marker = if is_cursor {
        Span::styled("▌", theme::ACCENT)
    } else if has_comments {
        Span::styled("●", Color::LightBlue)
    } else if !app.threads_at(row).is_empty() {
        Span::styled("◆", discussion::THREAD)
    } else {
        Span::raw(" ")
    };
    let highlight = if is_cursor {
        Some(theme::CURSOR_BG)
    } else if selected {
        Some(theme::VISUAL_BG)
    } else {
        None
    };

    let mut lines = match row {
        Row::File(f) => {
            let file = &app.files[f];
            let folded = app.collapsed.contains(&file.path);
            let viewed = app.viewed.contains(&file.path);
            let mut spans = vec![
                marker,
                Span::raw(if folded { "▸ " } else { "▾ " }),
                Span::styled(file.path.clone(), Style::new().bold()),
            ];
            if let Some(old) = &file.old_path {
                spans.push(Span::styled(format!("  ← {old}"), theme::DIM));
            }
            spans.push(Span::styled(
                format!("  {}  ", file.status.name()),
                theme::DIM,
            ));
            spans.push(Span::styled(format!("+{}", file.added), theme::ADDED));
            spans.push(Span::styled(format!(" −{}", file.removed), theme::REMOVED));
            if viewed {
                spans.push(Span::styled("   ✓ viewed", theme::DONE));
            }
            let comments = app.comment_count(f);
            if comments > 0 {
                spans.push(Span::styled(
                    format!("   ● {}", plural(comments, "comment")),
                    Color::LightBlue,
                ));
            }
            if folded && !viewed {
                spans.push(Span::styled("   folded, enter to open", theme::DIM));
            }
            let bg = highlight.unwrap_or(theme::FILE_BG);
            vec![Line::from(spans).style(Style::new().bg(bg))]
        }
        Row::Hunk(f, h) => {
            let indent = " ".repeat(gutter_width(gutter_digits(app, f)) - 1);
            let header = &app.files[f].hunks[h].header;
            let header =
                text::truncate(&text::clean(header), width.saturating_sub(indent.len() + 1));
            let line = Line::from(vec![
                marker,
                Span::raw(indent),
                Span::styled(header, HUNK_HEADER),
            ]);
            vec![match highlight {
                Some(bg) => line.style(Style::new().bg(bg)),
                None => line,
            }]
        }
        Row::Note(f) => {
            let file = &app.files[f];
            let note = if file.binary {
                "binary file, not shown"
            } else {
                "no content changes (rename or mode change)"
            };
            let line = Line::from(vec![marker, Span::styled(format!("  {note}"), theme::DIM)]);
            vec![match highlight {
                Some(bg) => line.style(Style::new().bg(bg)),
                None => line,
            }]
        }
        Row::Line(f, h, l) => {
            let digits = gutter_digits(app, f);
            let text_width = width.saturating_sub(gutter_width(digits));
            let line = &app.files[f].hunks[h].lines[l];
            let number = |n: Option<u32>| n.map_or(String::new(), |n| n.to_string());
            let (fg, bg) = match line.kind {
                LineKind::Added => (theme::ADDED, Some(theme::ADDED_BG)),
                LineKind::Removed => (theme::REMOVED, Some(theme::REMOVED_BG)),
                LineKind::Context => (Color::Reset, None),
            };
            let bg = highlight.or(bg);
            let code_style = match line.kind {
                LineKind::Context => Style::new(),
                _ => Style::new().fg(fg),
            };

            let pieces = text::hard_wrap(&text::clean(&line.text), text_width);
            let mut marker = Some(marker);
            pieces
                .into_iter()
                .enumerate()
                .map(|(i, piece)| {
                    let gutter = if i == 0 {
                        format!(
                            "{:>digits$} {:>digits$} ",
                            number(line.old),
                            number(line.new)
                        )
                    } else {
                        " ".repeat(2 * digits + 2)
                    };
                    let sign = if i == 0 { line.sign() } else { ' ' };
                    let spans = vec![
                        marker.take().unwrap_or(Span::raw(" ")),
                        Span::styled(gutter, theme::DIM),
                        Span::styled(format!("{sign} "), Style::new().fg(fg).bold()),
                        Span::styled(piece, code_style),
                    ];
                    let line = Line::from(spans);
                    match bg {
                        Some(bg) => line.style(Style::new().bg(bg)),
                        None => line,
                    }
                })
                .collect()
        }
    };

    // what others said first, then yours
    let indent = comment_indent(app, row);
    let threads = app.threads_at(row);
    if !threads.is_empty() {
        let now = crate::vcs::now();
        for &index in threads {
            lines.extend(discussion::thread_box(
                &app.discussion.threads[index],
                indent,
                width,
                now,
            ));
        }
    }
    for &index in app.comments_at(row) {
        lines.extend(comment_box(&app.comments[index], indent, width));
    }
    lines
}

//   ╭─ issue ───────────────────
//   │ text of the comment
//   ╰───────────────────────────
fn comment_box(comment: &Comment, indent: usize, width: usize) -> Vec<Line<'static>> {
    let box_width = width.saturating_sub(indent).max(10);
    let color = super::theme::kind(comment.kind);
    let pad = " ".repeat(indent);
    let label = format!("─ {} ", comment.kind.name());
    let top_rule = "─".repeat(box_width.saturating_sub(1 + text::width(&label)));

    let mut lines = vec![Line::from(vec![
        Span::raw(pad.clone()),
        Span::styled(format!("╭{label}"), Style::new().fg(color).bold()),
        Span::styled(top_rule, color),
    ])];
    for row in markdown::rows(
        &comment.text,
        box_width.saturating_sub(3).max(8),
        Style::new(),
    ) {
        let mut spans = vec![Span::raw(pad.clone()), Span::styled("│ ", color)];
        spans.extend(row);
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(vec![
        Span::raw(pad),
        Span::styled(
            format!("╰{}", "─".repeat(box_width.saturating_sub(1))),
            color,
        ),
    ]));
    lines
}
