use super::{markdown, text, theme};
use crate::app::App;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

const KIND_WIDTH: usize = 11;

pub fn render(frame: &mut Frame, area: Rect, app: &mut App) {
    let [header, body] = Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(area);

    let count = app.comments.len();
    let summary_note = if app.summary.trim().is_empty() {
        Span::styled("no summary yet (s to write one)", theme::DIM)
    } else {
        Span::styled("summary written", Style::new().fg(theme::DONE))
    };
    frame.render_widget(
        Line::from(vec![
            Span::raw(" "),
            Span::styled(
                match count {
                    0 => "No comments yet".to_string(),
                    1 => "1 comment".to_string(),
                    n => format!("{n} comments"),
                },
                Style::new().bold(),
            ),
            Span::styled("  ·  ", theme::DIM),
            summary_note,
            Span::styled("  ·  check them over, then Tab to finish", theme::DIM),
        ]),
        header,
    );

    if count == 0 {
        app.hits.list = Rect::default();
        let message = Paragraph::new(vec![
            Line::raw(""),
            Line::raw("Nothing here yet."),
            Line::styled(
                "On the Review page, put the cursor on a line and press enter to comment on it.",
                theme::DIM,
            ),
        ])
        .centered();
        frame.render_widget(message, body);
        return;
    }
    app.comment_cursor = app.comment_cursor.min(count - 1);

    let selected = &app.comments[app.comment_cursor];
    let code_lines = match selected.code.len() {
        0 => 0,
        n => n.min(8) + usize::from(n > 8) + 1, // + "… more" + blank line
    };
    let text_lines = markdown::height(&selected.text, body.width.saturating_sub(4) as usize);
    let detail_height = ((code_lines + text_lines + 2) as u16).clamp(4, (body.height / 2).max(4));
    let [list, detail] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(detail_height)]).areas(body);

    // the list
    let height = list.height as usize;
    if app.comment_cursor < app.comment_scroll {
        app.comment_scroll = app.comment_cursor;
    } else if height > 0 && app.comment_cursor >= app.comment_scroll + height {
        app.comment_scroll = app.comment_cursor + 1 - height;
    }
    app.hits.list = list;
    app.hits.list_scroll = app.comment_scroll;

    let width = list.width as usize;
    let location_width = (width / 3).clamp(16, 48);
    for (offset, (index, comment)) in app
        .comments
        .iter()
        .enumerate()
        .skip(app.comment_scroll)
        .take(height)
        .enumerate()
    {
        let outdated = app.is_outdated(comment, app.comment_pos[index]);
        let first_line = comment.text.lines().next().unwrap_or("");
        let text_width = width.saturating_sub(6 + KIND_WIDTH + location_width + 2);
        let mut location = text::truncate_left(&comment.location, location_width);
        if outdated {
            location = text::truncate_left(&format!("{location} (gone)"), location_width);
        }

        let mut line = Line::from(vec![
            Span::styled(
                if index == app.comment_cursor {
                    " ▶"
                } else {
                    "  "
                },
                theme::ACCENT,
            ),
            Span::styled(format!("{:>2}  ", index + 1), theme::DIM),
            Span::styled(
                text::pad(comment.kind.name(), KIND_WIDTH),
                Style::new().fg(theme::kind(comment.kind)).bold(),
            ),
            Span::styled(
                text::pad(&location, location_width),
                if outdated {
                    theme::DIM
                } else {
                    Style::new().fg(theme::ACCENT)
                },
            ),
            Span::raw("  "),
            Span::raw(text::truncate(&text::clean(first_line), text_width)),
        ]);
        if index == app.comment_cursor {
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

    // the selected comment in full
    let comment = &app.comments[app.comment_cursor];
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::kind(comment.kind))
        .title(format!(" {} · {} ", comment.kind.name(), comment.location).bold());
    let inner = block.inner(detail);
    frame.render_widget(block, detail);

    let inner_width = inner.width.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = comment
        .code
        .iter()
        .take(8)
        .map(|(sign, code)| {
            let color = match sign {
                '+' => theme::ADDED,
                '-' => theme::REMOVED,
                _ => Color::Gray,
            };
            Line::styled(
                format!(
                    " {}",
                    text::truncate(&format!("{sign}{}", text::clean(code)), inner_width)
                ),
                color,
            )
        })
        .collect();
    if comment.code.len() > 8 {
        lines.push(Line::styled(
            format!("  … {} more lines", comment.code.len() - 8),
            theme::DIM,
        ));
    }
    if !lines.is_empty() {
        lines.push(Line::raw(""));
    }
    lines.extend(
        markdown::rows(&comment.text, inner_width, Style::new())
            .into_iter()
            .map(|row| Line::from([vec![Span::raw(" ")], row].concat())),
    );
    frame.render_widget(Paragraph::new(lines), inner);
}
