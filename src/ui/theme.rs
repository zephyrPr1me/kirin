//! GitHub Dark colour system, with a safe fallback for 16-colour terminals.
//!
//! No raw ANSI colours are used outside this module: every widget asks the theme
//! for a colour, and the theme decides whether true colour is available.

use std::sync::OnceLock;

use ratatui::style::{Color, Modifier, Style};
use tracing::Level;

use crate::download::job::JobStatus;
use crate::download::presets::PresetKind;

fn truecolor() -> bool {
    static SUPPORT: OnceLock<bool> = OnceLock::new();
    *SUPPORT.get_or_init(|| {
        if std::env::var_os("NO_COLOR").is_some() {
            return false;
        }
        match std::env::var("COLORTERM") {
            Ok(value) => {
                let value = value.to_ascii_lowercase();
                value.contains("truecolor") || value.contains("24bit")
            }
            Err(_) => matches!(
                std::env::var("TERM").unwrap_or_default().as_str(),
                "xterm-256color" | "screen-256color" | "tmux-256color" | "alacritty" | "kitty" | "wezterm"
            ),
        }
    })
}

fn pick(rgb: (u8, u8, u8), fallback: Color) -> Color {
    if truecolor() {
        Color::Rgb(rgb.0, rgb.1, rgb.2)
    } else {
        fallback
    }
}

pub mod color {
    use super::*;

    pub fn bg() -> Color {
        pick((0x0D, 0x11, 0x17), Color::Black)
    }
    pub fn surface() -> Color {
        pick((0x16, 0x1B, 0x22), Color::DarkGray)
    }
    pub fn elevated() -> Color {
        pick((0x21, 0x26, 0x2D), Color::DarkGray)
    }
    pub fn border() -> Color {
        pick((0x30, 0x36, 0x3D), Color::Gray)
    }
    pub fn text() -> Color {
        pick((0xE6, 0xED, 0xF3), Color::White)
    }
    pub fn muted() -> Color {
        pick((0x8B, 0x94, 0x9E), Color::Gray)
    }
    pub fn accent() -> Color {
        pick((0x2F, 0x81, 0xF7), Color::Blue)
    }
    pub fn highlight() -> Color {
        pick((0x58, 0xA6, 0xFF), Color::LightBlue)
    }
    pub fn success() -> Color {
        pick((0x3F, 0xB9, 0x50), Color::Green)
    }
    pub fn warning() -> Color {
        pick((0xD2, 0x99, 0x22), Color::Yellow)
    }
    pub fn error() -> Color {
        pick((0xF8, 0x51, 0x49), Color::Red)
    }
    pub fn purple() -> Color {
        pick((0xA3, 0x71, 0xF7), Color::Magenta)
    }
    pub fn track() -> Color {
        pick((0x30, 0x36, 0x3D), Color::DarkGray)
    }
    pub fn selection() -> Color {
        pick((0x1F, 0x2D, 0x3D), Color::DarkGray)
    }
}

/// Whether the terminal can render the Unicode box-drawing set.
pub fn unicode() -> bool {
    static SUPPORT: OnceLock<bool> = OnceLock::new();
    *SUPPORT.get_or_init(|| {
        let locale = std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LC_CTYPE"))
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if locale.is_empty() {
            // Linux terminals are UTF-8 by default; only an explicit C/POSIX
            // locale turns symbols off.
            return true;
        }
        !(locale == "c" || locale == "posix")
    })
}

/// Choose a Unicode glyph or its ASCII fallback.
pub fn sym(rich: &'static str, ascii: &'static str) -> &'static str {
    if unicode() { rich } else { ascii }
}

pub fn base() -> Style {
    Style::new().fg(color::text()).bg(color::bg())
}

pub fn dim() -> Style {
    Style::new().fg(color::muted())
}

pub fn accent() -> Style {
    Style::new().fg(color::accent())
}

pub fn success() -> Style {
    Style::new().fg(color::success())
}

pub fn warning() -> Style {
    Style::new().fg(color::warning())
}

pub fn danger() -> Style {
    Style::new().fg(color::error())
}

pub fn title() -> Style {
    Style::new()
        .fg(color::text())
        .add_modifier(Modifier::BOLD)
}

pub fn brand() -> Style {
    Style::new()
        .fg(color::highlight())
        .add_modifier(Modifier::BOLD)
}

pub fn panel() -> Style {
    Style::new().fg(color::text()).bg(color::surface())
}

pub fn elevated() -> Style {
    Style::new().fg(color::text()).bg(color::elevated())
}

pub fn border_style(focused: bool) -> Style {
    if focused {
        Style::new().fg(color::accent())
    } else {
        Style::new().fg(color::border())
    }
}

pub fn selected_row() -> Style {
    Style::new()
        .bg(color::selection())
        .fg(color::text())
        .add_modifier(Modifier::BOLD)
}

pub fn status(status: JobStatus) -> Style {
    match status {
        JobStatus::Downloading | JobStatus::Connecting => Style::new().fg(color::accent()),
        JobStatus::Retrying => Style::new().fg(color::warning()),
        JobStatus::Verifying => Style::new().fg(color::purple()),
        JobStatus::Completed => Style::new().fg(color::success()),
        JobStatus::Failed => Style::new().fg(color::error()),
        JobStatus::Cancelled => Style::new().fg(color::muted()),
        JobStatus::Paused => Style::new().fg(color::warning()),
        JobStatus::Waiting => Style::new().fg(color::muted()),
    }
}

pub fn preset(preset: PresetKind) -> Style {
    let colour = match preset {
        PresetKind::Smart => color::highlight(),
        PresetKind::Turbo => color::purple(),
        PresetKind::LargeFile => color::accent(),
        PresetKind::Gentle => color::success(),
        PresetKind::Compatibility => color::warning(),
        PresetKind::Custom => color::text(),
    };
    Style::new().fg(colour)
}

pub fn log_level(level: Level) -> Style {
    match level {
        Level::ERROR => Style::new().fg(color::error()),
        Level::WARN => Style::new().fg(color::warning()),
        Level::INFO => Style::new().fg(color::accent()),
        Level::DEBUG => Style::new().fg(color::muted()),
        Level::TRACE => Style::new().fg(color::border()),
    }
}

/// Colour of a progress bar for a job status.
pub fn progress_colour(status: JobStatus, ratio: f64) -> Color {
    if ratio >= 0.999 {
        color::success()
    } else {
        match status {
            JobStatus::Paused => color::warning(),
            JobStatus::Failed => color::error(),
            JobStatus::Cancelled => color::muted(),
            JobStatus::Verifying => color::purple(),
            _ => color::accent(),
        }
    }
}
