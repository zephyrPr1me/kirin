//! Aggregate statistics for the whole queue.

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::download::job::JobStatus;
use crate::state::App;
use crate::ui::components;
use crate::ui::theme::{self, color};
use crate::utils::format;

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let block = components::panel("STATISTICS", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let jobs = app.jobs_display();
    let active: Vec<_> = jobs.iter().filter(|j| j.status.is_active()).collect();
    let speed: f64 = active.iter().map(|j| j.progress.speed).sum();
    let waiting = jobs
        .iter()
        .filter(|j| matches!(j.status, JobStatus::Waiting | JobStatus::Paused))
        .count();
    let completed = jobs
        .iter()
        .filter(|j| j.status == JobStatus::Completed)
        .count();
    let failed = jobs.iter().filter(|j| j.status == JobStatus::Failed).count();

    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(24),
            Constraint::Percentage(16),
            Constraint::Percentage(20),
            Constraint::Percentage(18),
            Constraint::Percentage(22),
        ])
        .split(inner);

    let cells = [
        (
            "TOTAL SPEED",
            format::speed(speed),
            if speed > 0.0 { color::success() } else { color::muted() },
        ),
        (
            "ACTIVE",
            active.len().to_string(),
            if active.is_empty() { color::muted() } else { color::accent() },
        ),
        ("COMPLETED", completed.to_string(), color::success()),
        ("QUEUED", waiting.to_string(), color::text()),
        (
            "FAILED",
            failed.to_string(),
            if failed == 0 { color::muted() } else { color::error() },
        ),
    ];

    for (rect, (label, value, colour)) in columns.iter().zip(cells.iter()) {
        let rect = *rect;
        if rect.width == 0 || rect.height == 0 {
            continue;
        }
        let lines = vec![
            Line::from(Span::styled(*label, theme::dim())),
            Line::from(Span::styled(
                format::truncate(value, rect.width as usize),
                Style::new().fg(*colour).add_modifier(ratatui::style::Modifier::BOLD),
            )),
        ];
        frame.render_widget(Paragraph::new(lines).style(theme::panel()), rect);
    }
}
