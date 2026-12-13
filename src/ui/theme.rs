use crate::review::Kind;
use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Cyan;
pub const KEY: Color = Color::Yellow;
pub const ADDED: Color = Color::Green;
pub const REMOVED: Color = Color::Red;
pub const ADDED_BG: Color = Color::Rgb(18, 42, 26);
pub const REMOVED_BG: Color = Color::Rgb(52, 20, 24);
pub const FILE_BG: Color = Color::Rgb(32, 36, 46);
pub const CURSOR_BG: Color = Color::Rgb(45, 58, 85);
pub const VISUAL_BG: Color = Color::Rgb(70, 52, 100);
pub const DONE: Color = Color::Green;

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const SELECTED_ROW: Style = Style::new().bg(CURSOR_BG).add_modifier(Modifier::BOLD);

pub fn kind(kind: Kind) -> Color {
    match kind {
        Kind::Note => Color::LightBlue,
        Kind::Suggestion => Color::LightMagenta,
        Kind::Issue => Color::LightRed,
        Kind::Question => Color::Yellow,
    }
}
