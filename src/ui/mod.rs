//! TUI rendering. The dashboard is the only screen; everything else is an overlay.

pub mod components;
pub mod dashboard;
pub mod dialogs;
pub mod download_form;
pub mod download_list;
pub mod layout;
pub mod logs;
pub mod statistics;
pub mod theme;

use ratatui::Frame;

use crate::state::App;

pub fn render(frame: &mut Frame, app: &App) {
    dashboard::render(frame, app);
}
