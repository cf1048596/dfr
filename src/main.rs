mod app;
mod clipboard;
mod diff;
mod editor;
mod github;
mod review;
mod ui;
mod vcs;

use crate::app::{App, Outcome};
use crate::vcs::Vcs;
use anyhow::Result;
use clap::Parser;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::{execute, terminal};
use std::io::stdout;
use std::path::PathBuf;

/// Review jj or git changes one step at a time: pick changes, comment on lines,
/// check your comments, then confirm and export the review.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Repository path (default: current directory)
    path: Option<PathBuf>,

    /// Review local changes instead of a PR: a jj revset, or a git rev or range like main..feature
    #[arg(short, long)]
    rev: Option<String>,

    /// Review uncommitted changes instead of a PR (the @ commit in jj)
    #[arg(short, long, conflicts_with = "rev")]
    working_copy: bool,

    /// File the Finish page offers to write the review to
    #[arg(short, long, default_value = "review.md")]
    output: String,

    /// Force git even in a jj (colocated) repo
    #[arg(long, conflicts_with = "jj")]
    git: bool,

    /// Force jj
    #[arg(long)]
    jj: bool,

    /// Leave the mouse alone, so the terminal can select text
    #[arg(long)]
    no_mouse: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();

    let force = match (args.git, args.jj) {
        (true, _) => Some(Vcs::Git),
        (_, true) => Some(Vcs::Jj),
        _ => None,
    };
    let path = args.path.unwrap_or_else(|| PathBuf::from("."));
    let repo = vcs::open(&path, force)?;

    let mut app = App::new(repo, args.output);
    if args.working_copy {
        app.start_with_working_copy()?;
    } else if let Some(rev) = &args.rev {
        app.start_with_rev(rev)?;
    }

    let mut terminal = ratatui::init();
    let mouse = !args.no_mouse;
    // lets shift+enter through as its own key in terminals that support it
    let enhanced = terminal::supports_keyboard_enhancement().unwrap_or(false);
    let _ = execute!(stdout(), EnableBracketedPaste);
    if mouse {
        let _ = execute!(stdout(), EnableMouseCapture);
    }
    if enhanced {
        let _ = execute!(
            stdout(),
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }

    let result = run(&mut terminal, &mut app);

    if enhanced {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    if mouse {
        let _ = execute!(stdout(), DisableMouseCapture);
    }
    let _ = execute!(stdout(), DisableBracketedPaste);
    ratatui::restore();
    result?;

    match app.outcome.take() {
        Some(Outcome::Print(text)) => print!("{text}"),
        None => {}
    }
    Ok(())
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.quit {
        terminal.draw(|frame| ui::render(frame, app))?;
        // slow work (fetching) runs after a draw, so "fetching…" is on screen meanwhile
        if app.run_pending() {
            continue;
        }

        match event::read()? {
            // only presses, not releases (windows sends both)
            Event::Key(key) if key.kind != KeyEventKind::Release => app.on_key(key),
            Event::Mouse(mouse) => app.on_mouse(mouse),
            Event::Paste(text) => app.on_paste(&text),
            _ => {}
        }
    }
    Ok(())
}
