use super::{text, theme};
use crate::app::{App, Target};
use crate::github::PrSummary;
use crate::vcs;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

const AUTHOR_WIDTH: usize = 14;
const AGE_WIDTH: usize = 9;
const BRANCH_WIDTH: usize = 22;
const STATUS_WIDTH: usize = 36;
const ASKED_WIDTH: usize = 18;
// below this the branch column goes, so titles stay readable
const WIDTH_FOR_BRANCH: usize = 130;

// the open pull requests, newest activity first
pub fn render(frame: &mut Frame, area: Rect, app: &mut App) {
    let [header, list] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(area);

    let count = match (app.prs.len(), app.shown.len()) {
        (0, _) => String::new(),
        (all, shown) if shown == all => format!("{all} open"),
        (all, shown) => format!("{shown} of {all} open"),
    };
    let filter = if app.author_filter.is_empty() {
        String::new()
    } else {
        format!("   author: {}", app.author_filter)
    };
    let reviewing = match (&app.target, app.target.is_some()) {
        (Some(Target::Local(_)), _) => format!("   reviewing {}", app.scope()),
        _ => String::new(),
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::raw(" "),
                Span::styled("Pull requests", Style::new().bold()),
                Span::styled(format!("   {count}"), theme::DIM),
                Span::styled(filter, Color::Cyan),
                Span::styled(reviewing, Style::new().fg(theme::ACCENT)),
            ]),
            Line::styled(
                " enter reviews one, r refreshes, R re-requests review, / a x filter by author, y copies the jj change id · ⧗ who's been asked to review · status is your last review, or the latest by anyone",
                theme::DIM,
            ),
        ]),
        header,
    );

    app.hits.list = list;
    app.hits.list_rows.clear();
    if app.shown.is_empty() {
        let note = if !app.prs.is_empty() {
            "no open pull requests by these authors · esc clears the filter"
        } else if app.prs_note.is_empty() {
            "no open pull requests"
        } else {
            &app.prs_note
        };
        let lines: Vec<Line> = std::iter::once(Line::raw(""))
            .chain(
                text::word_wrap(note, list.width.saturating_sub(8) as usize)
                    .into_iter()
                    .map(Line::raw),
            )
            .collect();
        frame.render_widget(Paragraph::new(lines).centered(), list);
        return;
    }

    let height = list.height as usize;
    if app.select_cursor < app.select_scroll {
        app.select_scroll = app.select_cursor;
    } else if height > 0 && app.select_cursor >= app.select_scroll + height {
        app.select_scroll = app.select_cursor + 1 - height;
    }

    let now = vcs::now();
    let width = list.width as usize;
    let number_width = app
        .shown
        .iter()
        .map(|&i| app.prs[i].number.to_string().len() + 1)
        .max()
        .unwrap_or(4);
    // the head's jj change id after the number, when jj has any of them
    let change_width = if app.shown.iter().any(|&i| !app.prs[i].change.is_empty()) {
        9
    } else {
        0
    };
    let open_number = match app.target {
        Some(Target::Pr(number)) => Some(number),
        _ => None,
    };

    for (offset, (index, pr)) in app
        .shown
        .iter()
        .map(|&i| &app.prs[i])
        .enumerate()
        .skip(app.select_scroll)
        .take(height)
        .enumerate()
    {
        let y = list.y + offset as u16;
        app.hits.list_rows.push((y, index));
        let is_cursor = index == app.select_cursor;

        let mut title = pr.title.clone();
        if pr.draft {
            title = format!("[draft] {title}");
        }
        let marker = if open_number == Some(pr.number) {
            "● "
        } else {
            "  "
        };
        let show_branch = width >= WIDTH_FOR_BRANCH;
        let branch_width = if show_branch { BRANCH_WIDTH + 1 } else { 0 };
        let fixed = 2
            + 2
            + number_width
            + change_width
            + 2
            + 2
            + branch_width
            + AUTHOR_WIDTH
            + 1
            + ASKED_WIDTH
            + 1
            + STATUS_WIDTH
            + 1
            + AGE_WIDTH;
        let title_width = width.saturating_sub(fixed).max(10);
        let (status, status_style) = status(pr);
        let (asked, asked_style) = asked(pr);
        let shown_title = text::truncate(&title, title_width);

        let line = Line::from(vec![
            Span::styled(if is_cursor { " ▶" } else { "  " }, theme::ACCENT),
            Span::styled(marker, theme::ACCENT),
            Span::styled(
                format!("{:<number_width$}", format!("#{}", pr.number)),
                Style::new().fg(Color::Yellow).bold(),
            ),
            Span::styled(
                if change_width > 0 {
                    format!(" {:<8}", pr.change)
                } else {
                    String::new()
                },
                Color::Magenta,
            ),
            Span::raw("  "),
            Span::styled(
                shown_title.clone(),
                if pr.draft { theme::DIM } else { Style::new() },
            ),
            latest_commit(pr, title_width.saturating_sub(text::width(&shown_title))),
            Span::raw("  "),
            Span::styled(
                if show_branch {
                    text::pad(&text::truncate(&pr.branch, BRANCH_WIDTH), BRANCH_WIDTH + 1)
                } else {
                    String::new()
                },
                Color::LightMagenta,
            ),
            Span::styled(
                text::pad(&text::truncate(&pr.author, AUTHOR_WIDTH), AUTHOR_WIDTH),
                Color::Cyan,
            ),
            Span::raw(" "),
            Span::styled(
                text::pad(&text::truncate(&asked, ASKED_WIDTH), ASKED_WIDTH),
                asked_style,
            ),
            Span::raw(" "),
            Span::styled(
                text::pad(&text::truncate(&status, STATUS_WIDTH), STATUS_WIDTH),
                status_style,
            ),
            Span::raw(" "),
            Span::styled(
                format!("{:>AGE_WIDTH$}", text::age(now - pr.updated)),
                theme::DIM,
            ),
        ]);
        let line = if is_cursor {
            line.style(theme::SELECTED_ROW)
        } else {
            line
        };
        frame.render_widget(
            line,
            Rect {
                y,
                height: 1,
                ..list
            },
        );
    }
}

// "✓ you approved", "✗ bob asked for changes · new commits", "not reviewed yet"
fn status(pr: &PrSummary) -> (String, Style) {
    let Some(review) = &pr.last_review else {
        let what = if pr.mine {
            "your PR, not reviewed yet"
        } else {
            "not reviewed yet"
        };
        return (what.to_string(), theme::DIM);
    };

    let who = if review.by_me {
        "you".to_string()
    } else {
        review.reviewer.clone()
    };
    let (verdict, color) = match review.state.as_str() {
        "APPROVED" => (format!("✓ {who} approved"), theme::DONE),
        "CHANGES_REQUESTED" => (format!("✗ {who} asked for changes"), theme::REMOVED),
        "DISMISSED" => (format!("{who}'s review dismissed"), Color::Gray),
        _ => (format!("● {who} commented"), Color::LightBlue),
    };
    if review.new_commits {
        // the part that matters, so the name gets cut rather than this
        let suffix = " · new commits";
        let room = STATUS_WIDTH - text::width(suffix);
        return (
            format!("{}{suffix}", text::truncate(&verdict, room)),
            Style::new().fg(Color::Yellow).bold(),
        );
    }
    let style = Style::new().fg(color);
    (verdict, if review.by_me { style.bold() } else { style })
}

// who's been asked to review and hasn't yet, you first: "⧗ you, bob", "⧗ acme/backend"
fn asked(pr: &PrSummary) -> (String, Style) {
    if pr.requested.is_empty() && !pr.asked_me {
        return (String::new(), Style::new());
    }
    let mut who: Vec<&str> = Vec::new();
    if pr.asked_me {
        who.push("you");
    }
    who.extend(pr.requested.iter().map(String::as_str));
    let style = if pr.asked_me {
        Style::new().fg(theme::ACCENT).bold()
    } else {
        Style::new().fg(Color::LightCyan)
    };
    (format!("⧗ {}", who.join(", ")), style)
}

// the newest commit's first line after the title, in whatever room it leaves
fn latest_commit(pr: &PrSummary, room: usize) -> Span<'static> {
    let latest = pr.latest_commit.trim();
    if latest.is_empty() || latest == pr.title.trim() || room < 12 {
        return Span::raw(" ".repeat(room));
    }
    let text = text::truncate(&format!("  · {latest}"), room);
    Span::styled(text::pad(&text, room), theme::DIM)
}
