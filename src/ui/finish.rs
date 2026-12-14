use super::{text, theme};
use crate::app::{App, Dest, Field};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

pub fn render(frame: &mut Frame, area: Rect, app: &mut App) {
    let [form, preview] = if area.width >= 100 {
        Layout::horizontal([Constraint::Percentage(45), Constraint::Fill(1)]).areas(area)
    } else {
        Layout::vertical([Constraint::Length(18), Constraint::Fill(1)]).areas(area)
    };
    render_form(frame, form, app);
    render_preview(frame, preview, app);
}

fn render_form(frame: &mut Frame, area: Rect, app: &App) {
    let area = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(2),
        ..area
    };
    let width = area.width as usize;
    let focus = |field: Field| app.field == field;
    let label = |field: Field, name: &str| {
        let style = if focus(field) {
            Style::new().fg(theme::ACCENT).bold()
        } else {
            Style::new().fg(Color::Gray)
        };
        let pointer = if focus(field) { "▶ " } else { "  " };
        Span::styled(format!("{pointer}{name:<10}"), style)
    };

    let comments = app.comments.len();
    let outdated = app
        .comments
        .iter()
        .zip(&app.comment_pos)
        .filter(|(c, pos)| app.is_outdated(c, **pos))
        .count();
    let viewed = app
        .files
        .iter()
        .filter(|f| app.viewed.contains(&f.path))
        .count();

    let mut lines = vec![
        Line::from(Span::styled(
            "Ready to send your review",
            Style::new().bold(),
        )),
        Line::styled(app.scope(), theme::DIM),
        Line::raw(""),
        Line::from(vec![
            Span::styled(
                format!("  {comments}"),
                Style::new().fg(theme::ACCENT).bold(),
            ),
            Span::raw(if comments == 1 {
                " comment"
            } else {
                " comments"
            }),
            Span::styled(
                if outdated > 0 {
                    format!(" ({outdated} on lines no longer in the diff)")
                } else {
                    String::new()
                },
                theme::DIM,
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!("  {viewed}/{}", app.files.len()),
                Style::new().fg(theme::ACCENT).bold(),
            ),
            Span::raw(" files marked viewed"),
        ]),
        Line::raw(""),
    ];

    // summary: a few lines of it, or a nudge
    lines.push(Line::from(label(Field::Summary, "Summary")));
    if app.summary.trim().is_empty() {
        lines.push(Line::styled(
            "    (optional) enter to write an overall note",
            theme::DIM,
        ));
    } else {
        let wrapped = text::word_wrap(&app.summary, width.saturating_sub(4));
        let shown = wrapped.len().min(4);
        for row in &wrapped[..shown] {
            lines.push(Line::raw(format!("    {row}")));
        }
        if wrapped.len() > shown {
            lines.push(Line::styled("    …", theme::DIM));
        }
    }
    lines.push(Line::raw(""));

    // where it goes, one option per line
    for (i, dest) in Dest::ALL.into_iter().enumerate() {
        let chosen = dest == app.dest;
        let style = match (chosen, focus(Field::Dest)) {
            (true, true) => Style::new().fg(Color::Black).bg(theme::ACCENT).bold(),
            (true, false) => Style::new().fg(theme::ACCENT).bold(),
            _ => theme::DIM,
        };
        let first = if i == 0 {
            label(Field::Dest, "Send to")
        } else {
            Span::raw(" ".repeat(12))
        };
        lines.push(Line::from(vec![
            first,
            Span::styled(
                format!(" {} {} ", if chosen { "●" } else { "○" }, dest.name()),
                style,
            ),
        ]));
    }
    if focus(Field::Dest) {
        lines.push(Line::styled(
            "            ↑ ↓ moves on, ← → or enter changes",
            theme::DIM,
        ));
    }

    let value = |field: Field, value: String| {
        Span::styled(
            format!(" {value} "),
            if focus(field) {
                Style::new().fg(Color::Black).bg(theme::ACCENT)
            } else {
                Style::new().fg(theme::ACCENT)
            },
        )
    };
    match app.dest {
        Dest::File => {
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                label(Field::Path, "File"),
                value(
                    Field::Path,
                    text::truncate_left(&app.output_path, width.saturating_sub(16)),
                ),
            ]));
            if std::path::Path::new(&app.output_path).exists() {
                lines.push(Line::styled(
                    "            exists, will be overwritten",
                    Color::Yellow,
                ));
            }
        }
        Dest::GitHub => {
            lines.push(Line::raw(""));
            let pr = match &app.pr {
                Some(pr) => format!("#{} {}", pr.number, pr.title),
                None => "none".to_string(),
            };
            lines.push(Line::from(vec![
                label(Field::Pr, "PR"),
                value(Field::Pr, text::truncate(&pr, width.saturating_sub(16))),
            ]));
            if !app.pr_note.is_empty() {
                for row in text::word_wrap(&app.pr_note, width.saturating_sub(14)) {
                    lines.push(Line::styled(format!("             {row}"), Color::Yellow));
                }
            } else if focus(Field::Pr) {
                lines.push(Line::styled(
                    "             enter to use another PR number",
                    theme::DIM,
                ));
            }

            let mut event_spans = vec![label(Field::Event, "As")];
            let allowed = app.events();
            for event in crate::github::Event::ALL {
                let chosen = event == app.event;
                if !allowed.contains(&event) {
                    event_spans.push(Span::raw(" "));
                    event_spans.push(Span::styled(
                        format!("○ {}", event.name()),
                        theme::DIM.crossed_out(),
                    ));
                    event_spans.push(Span::raw(" "));
                    continue;
                }
                let style = match (chosen, focus(Field::Event)) {
                    (true, true) => Style::new().fg(Color::Black).bg(theme::ACCENT).bold(),
                    (true, false) => Style::new().fg(theme::ACCENT).bold(),
                    _ => theme::DIM,
                };
                event_spans.push(Span::styled(
                    format!(" {} {} ", if chosen { "●" } else { "○" }, event.name()),
                    style,
                ));
            }
            lines.push(Line::from(event_spans));
            if allowed.len() < crate::github::Event::ALL.len() && focus(Field::Event) {
                lines.push(Line::styled(
                    "             it's your own PR: GitHub only takes comments on those",
                    theme::DIM,
                ));
            }
        }
        _ => {}
    }
    lines.push(Line::raw(""));

    // the big button
    let button_style = if focus(Field::Export) {
        Style::new().fg(Color::Black).bg(theme::DONE).bold()
    } else {
        Style::new().fg(theme::DONE)
    };
    let action = match app.dest {
        Dest::Clipboard => "Copy to clipboard",
        Dest::File => "Write file",
        Dest::Stdout => "Print & quit",
        Dest::GitHub => match &app.pr {
            Some(_) => "Post review to GitHub",
            None => "Post review to GitHub (pick a PR first)",
        },
    };
    lines.push(Line::from(vec![
        Span::styled(if focus(Field::Export) { "▶ " } else { "  " }, theme::DONE),
        Span::styled(format!("  ✓ {action}  "), button_style),
    ]));
    if focus(Field::Export) {
        let after = if app.dest == Dest::Stdout {
            "    press enter to confirm"
        } else {
            "    press enter to confirm, then it's back to the PR list"
        };
        lines.push(Line::styled(after, theme::DIM));
    }

    frame.render_widget(Paragraph::new(lines), area);
}

fn render_preview(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::DIM)
        .title(" Preview ".bold())
        .title_bottom(Line::styled(" J/K scroll ", theme::DIM).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.hits.preview = inner;

    let width = inner.width.saturating_sub(1) as usize;
    let mut in_code = false;
    let mut lines: Vec<Line> = Vec::new();
    let text = if app.dest == Dest::GitHub {
        app.github_preview()
    } else {
        app.export_text()
    };
    for raw in text.lines() {
        if raw.starts_with("```") {
            in_code = !in_code;
            lines.push(Line::styled(format!(" {raw}"), theme::DIM));
            continue;
        }
        let style = if in_code {
            match raw.chars().next() {
                Some('+') => Style::new().fg(theme::ADDED),
                Some('-') => Style::new().fg(theme::REMOVED),
                _ => Style::new().fg(Color::Gray),
            }
        } else if raw.starts_with('#') {
            Style::new().fg(theme::ACCENT).bold()
        } else {
            Style::new()
        };
        let pieces = if in_code {
            vec![text::truncate(&text::clean(raw), width)]
        } else {
            text::word_wrap(raw, width)
        };
        lines.extend(
            pieces
                .into_iter()
                .map(|piece| Line::styled(format!(" {piece}"), style)),
        );
    }

    let max_scroll = lines.len().saturating_sub(inner.height as usize);
    app.preview_scroll = app.preview_scroll.min(max_scroll);
    frame.render_widget(
        Paragraph::new(lines).scroll((app.preview_scroll as u16, 0)),
        inner,
    );
}
