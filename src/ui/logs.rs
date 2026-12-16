//! The logs overlay: engine and application events captured by `tracing`.

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::logging::LogBuffer;
use crate::state::App;
use crate::ui::components;
use crate::ui::theme::{self, color};
use crate::utils::format;

pub fn render(frame: &mut Frame, area: Rect, app: &App, scroll: usize) {
    let width = (area.width as f64 * 0.9) as u16;
    let height = (area.height as f64 * 0.85) as u16;
    let rect = components::centered(area, width.max(40), height.max(8));
    components::popup_frame(frame, rect, "LOGS", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(3),
    );
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    render_entries(frame, inner, &app.logs, scroll);
    components::render_title_right(
        frame,
        rect,
        &format!("{} lines  ·  {}", app.logs.len(), crate::logging::log_path().display()),
        theme::dim(),
    );

    let footer = Rect::new(inner.x, inner.y + inner.height, inner.width, 1);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("[↑/↓]", Style::new().fg(color::highlight())),
            Span::styled(" scroll  ", theme::dim()),
            Span::styled("[G]", Style::new().fg(color::highlight())),
            Span::styled(" newest  ", theme::dim()),
            Span::styled("[Esc]", Style::new().fg(color::highlight())),
            Span::styled(" close", theme::dim()),
        ]))
        .style(Style::new().bg(color::surface())),
        footer,
    );
}

fn render_entries(frame: &mut Frame, area: Rect, logs: &LogBuffer, scroll: usize) {
    let entries = logs.entries();
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(components::empty_state(
                "No log lines yet",
                "Engine output and errors appear here as they happen.",
            ))
            .style(Style::new().bg(color::surface())),
            area,
        );
        return;
    }
    let height = area.height as usize;
    let end = entries.len().saturating_sub(scroll);
    let start = end.saturating_sub(height);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for entry in &entries[start..end] {
        let message = format::truncate(&entry.message, area.width.saturating_sub(20) as usize);
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", entry.time), theme::dim()),
            Span::styled(
                format!("{:<5} ", entry.level_label()),
                theme::log_level(entry.level),
            ),
            Span::styled(message, Style::new().fg(color::text())),
        ]));
    }
    // Keep the newest line at the bottom when the buffer is shorter than the box.
    while lines.len() < height {
        lines.insert(0, Line::from(""));
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        area,
    );
}
