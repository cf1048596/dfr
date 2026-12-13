// what others have already said on the PR: threads on lines in the diff, and the
// `t` popup with all of it, the conversation and outdated threads included
use super::{markdown, text, theme};
use crate::app::App;
use crate::diff::Side;
use crate::github::{Post, Thread};
use crate::review::{Anchor, Comment};
use ratatui::Frame;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

pub const THREAD: Color = Color::Rgb(150, 155, 170);
const AUTHOR: Color = Color::Rgb(215, 220, 230);
// a post shown under a diff line is cut off past this; `t` shows it whole
const MAX_INLINE_LINES: usize = 8;

// "bob · 2d ago", or "bob · approved · 2d ago" for a review
fn post_header(post: &Post, now: i64) -> Vec<Span<'static>> {
    let mut spans = vec![Span::styled(
        post.author.clone(),
        Style::new().fg(AUTHOR).bold(),
    )];
    let (verdict, color) = match post.state.as_str() {
        "APPROVED" => ("approved", theme::DONE),
        "CHANGES_REQUESTED" => ("requested changes", theme::REMOVED),
        "DISMISSED" => ("review dismissed", THREAD),
        _ => ("", THREAD),
    };
    if !verdict.is_empty() {
        spans.push(Span::styled(" · ", theme::DIM));
        spans.push(Span::styled(verdict, Style::new().fg(color).bold()));
    }
    spans.push(Span::styled(
        format!(" · {}", text::age(now - post.at)),
        theme::DIM,
    ));
    spans
}

// under a diff line:
//   ┌ bob · 2d ago ─────────
//   │ why this?
//   ├ alice · 1d ago
//   │ because
//   └───────────────────────
// a resolved thread is just one line, to stay out of the way
pub fn thread_box(thread: &Thread, indent: usize, width: usize, now: i64) -> Vec<Line<'static>> {
    let box_width = width.saturating_sub(indent).max(10);
    let text_width = box_width.saturating_sub(3).max(8);
    let pad = " ".repeat(indent);

    if thread.resolved {
        let first = &thread.posts[0];
        let summary = format!(
            "✓ resolved · {}: {}{}",
            first.author,
            first.body.lines().next().unwrap_or(""),
            match thread.posts.len() {
                1 => String::new(),
                n => format!(" (+{} more)", n - 1),
            }
        );
        return vec![Line::from(vec![
            Span::raw(pad),
            Span::styled(
                text::truncate(&text::clean(&summary), box_width),
                theme::DIM,
            ),
        ])];
    }

    let mut lines = Vec::new();
    for (i, post) in thread.posts.iter().enumerate() {
        let corner = if i == 0 { "┌ " } else { "├ " };
        let mut spans = vec![Span::raw(pad.clone()), Span::styled(corner, THREAD)];
        spans.extend(post_header(post, now));
        lines.push(Line::from(spans));

        let rows = markdown::rows(&post.body, text_width, Style::new().fg(THREAD));
        let total = rows.len();
        for row in rows.into_iter().take(MAX_INLINE_LINES) {
            let mut spans = vec![Span::raw(pad.clone()), Span::styled("│ ", THREAD)];
            spans.extend(row);
            lines.push(Line::from(spans));
        }
        if total > MAX_INLINE_LINES {
            lines.push(Line::from(vec![
                Span::raw(pad.clone()),
                Span::styled("│ ", THREAD),
                Span::styled(
                    format!(
                        "… {} more lines, t to read it all",
                        total - MAX_INLINE_LINES
                    ),
                    theme::DIM,
                ),
            ]));
        }
    }
    lines.push(Line::from(vec![
        Span::raw(pad),
        Span::styled(
            format!("└{}", "─".repeat(box_width.saturating_sub(1))),
            THREAD,
        ),
    ]));
    lines
}

// "3 threads (1 resolved), 2 comments"
pub fn counts(app: &App) -> String {
    let d = &app.discussion;
    let resolved = d.threads.iter().filter(|t| t.resolved).count();
    let mut parts = Vec::new();
    if !d.threads.is_empty() {
        let mut part = crate::review::plural(d.threads.len(), "thread");
        if resolved > 0 {
            part.push_str(&format!(" ({resolved} resolved)"));
        }
        parts.push(part);
    }
    if !d.conversation.is_empty() {
        parts.push(crate::review::plural(d.conversation.len(), "comment"));
    }
    parts.join(", ")
}

fn body_lines(lines: &mut Vec<Line<'static>>, body: &str, indent: usize, width: usize) {
    if body.trim().is_empty() {
        return;
    }
    let width = width.saturating_sub(indent).max(8);
    for row in markdown::rows(body, width, Style::new()) {
        let mut spans = vec![Span::raw(" ".repeat(indent))];
        spans.extend(row);
        lines.push(Line::from(spans));
    }
}

// the lines a thread is on, as they were when it was written
fn code_lines(
    lines: &mut Vec<Line<'static>>,
    code: &[(char, String)],
    indent: usize,
    width: usize,
) {
    let width = width.saturating_sub(indent + 2).max(8);
    for (sign, code) in code {
        let color = match sign {
            '+' => theme::ADDED,
            '-' => theme::REMOVED,
            _ => Color::Gray,
        };
        let bg = match sign {
            '+' => theme::ADDED_BG,
            '-' => theme::REMOVED_BG,
            _ => theme::FILE_BG,
        };
        let row = text::pad(&text::truncate(&text::clean(code), width), width);
        lines.push(Line::from(vec![
            Span::raw(" ".repeat(indent)),
            Span::styled(format!("{sign} {row}"), Style::new().fg(color).bg(bg)),
        ]));
    }
}

// your replies to a thread that haven't gone yet
fn drafts(app: &App, id: u64) -> impl Iterator<Item = &Comment> {
    app.comments
        .iter()
        .filter(move |c| matches!(c.anchor, Anchor::Reply { to, .. } if to == id))
}

// all of it, and the line each thread starts on, for moving between them
fn all_lines(app: &App, width: usize) -> (Vec<Line<'static>>, Vec<usize>) {
    let now = crate::vcs::now();
    let d = &app.discussion;
    let mut lines = Vec::new();

    lines.push(Line::from(" Conversation".bold()));
    if d.conversation.is_empty() {
        lines.push(Line::styled("   nothing yet", theme::DIM));
    }
    let mut starts = Vec::new();
    for (index, post) in d.conversation.iter().enumerate() {
        lines.push(Line::raw(""));
        starts.push(lines.len());
        let selected = index == app.discussion_cursor;
        let mut spans = vec![Span::styled(
            if selected { " ▶ " } else { "   " },
            theme::ACCENT,
        )];
        spans.extend(post_header(post, now));
        lines.push(Line::from(spans));
        body_lines(&mut lines, &post.body, 5, width);
    }

    lines.push(Line::raw(""));
    lines.push(Line::from(" Threads on the code".bold()));
    if d.threads.is_empty() {
        lines.push(Line::styled("   none", theme::DIM));
    }
    for (index, thread) in d.threads.iter().enumerate() {
        lines.push(Line::raw(""));
        starts.push(lines.len());
        let selected = d.conversation.len() + index == app.discussion_cursor;
        let (no, outdated) = match thread.line {
            Some(at) => (at.no, false),
            None => (thread.original_line, true),
        };
        let removed = matches!(thread.line, Some(at) if at.side == Side::Old);
        let mut spans = vec![
            Span::styled(if selected { " ▶ " } else { "   " }, theme::ACCENT),
            Span::styled(
                format!("{}:{no}", thread.path),
                if selected {
                    Style::new().fg(theme::ACCENT).bold()
                } else {
                    Style::new().fg(theme::ACCENT)
                },
            ),
        ];
        if removed {
            spans.push(Span::styled(" (removed)", theme::DIM));
        }
        if outdated {
            spans.push(Span::styled(" · outdated", Color::Yellow));
        } else if !app
            .thread_rows
            .values()
            .any(|threads| threads.contains(&index))
        {
            spans.push(Span::styled(" · not in this diff", theme::DIM));
        }
        if thread.resolved {
            spans.push(Span::styled(" · ✓ resolved", theme::DONE));
        }
        lines.push(Line::from(spans));
        code_lines(&mut lines, &thread.code, 5, width);
        for (i, post) in thread.posts.iter().enumerate() {
            let mut spans = vec![Span::styled(if i == 0 { "     " } else { "   ↳ " }, THREAD)];
            spans.extend(post_header(post, now));
            lines.push(Line::from(spans));
            body_lines(&mut lines, &post.body, 7, width);
        }
        for draft in drafts(app, thread.id) {
            lines.push(Line::from(vec![
                Span::styled("   ↳ ", THREAD),
                Span::styled("you", Style::new().fg(Color::LightBlue).bold()),
                Span::styled(" · draft, goes with your review", theme::DIM),
            ]));
            body_lines(&mut lines, &draft.text, 7, width);
        }
    }
    (lines, starts)
}

pub fn render(frame: &mut Frame, app: &mut App) {
    let screen = frame.area();
    let area = super::centered(
        screen,
        screen.width.saturating_sub(8).min(110),
        screen.height.saturating_sub(4),
    );
    let block = super::popup_block("Discussion on the PR");
    let inner = block.inner(area);
    let (lines, starts) = all_lines(app, inner.width.saturating_sub(1) as usize);

    let height = inner.height as usize;
    let max_scroll = lines.len().saturating_sub(height);
    // n/p moved the selection: bring that thread to the top, with its blank line over it
    if app.discussion_follow {
        app.discussion_follow = false;
        if let Some(&start) = starts.get(app.discussion_cursor) {
            app.discussion_scroll = start.saturating_sub(1);
        }
    }
    app.discussion_scroll = app.discussion_scroll.min(max_scroll);
    let scroll = app.discussion_scroll;
    let block = if max_scroll > 0 {
        block.title_bottom(
            Line::styled(
                format!(
                    " {}–{} of {} ",
                    scroll + 1,
                    (scroll + height).min(lines.len()),
                    lines.len()
                ),
                theme::DIM,
            )
            .right_aligned(),
        )
    } else {
        block
    };

    let shown: Vec<Line> = lines.into_iter().skip(scroll).take(height).collect();
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(shown).block(block), area);
}
