//! Overlays: engine and preset pickers, directory, custom profile, job menu,
//! confirmation, help, logs and errors.
//!
//! Every overlay is drawn over the dashboard and closes back into it.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::backend::{backend_for, BackendKind};
use crate::download::job::JobStatus;
use crate::download::presets::PresetKind;
use crate::state::{
    App, ConfirmAction, CustomField, JobAction, Popup,
};
use crate::ui::components::{self, render_text_input};
use crate::ui::download_form;
use crate::ui::logs;
use crate::ui::theme::{self, color};

pub fn render(frame: &mut Frame, area: Rect, popup: &Popup, app: &App) {
    match popup {
        Popup::Backend { index } => render_backend(frame, area, app, *index),
        Popup::Preset { index } => render_preset(frame, area, app, *index),
        Popup::Directory { input } => render_directory(frame, area, input),
        Popup::Add(draft) => download_form::render_add_dialog(frame, area, draft, app),
        Popup::Confirm {
            title,
            message,
            action,
            yes,
        } => render_confirm(frame, area, title, message, action, *yes),
        Popup::JobMenu { index } => render_job_menu(frame, area, app, *index),
        Popup::Custom { index } => render_custom(frame, area, app, *index),
        Popup::Help { scroll } => render_help(frame, area, *scroll),
        Popup::Logs { scroll } => logs::render(frame, area, app, *scroll),
        Popup::Error { title, message } => render_error(frame, area, title, message),
    }
}

fn render_backend(frame: &mut Frame, area: Rect, app: &App, index: usize) {
    let width = 72.min(area.width.saturating_sub(2)).max(46);
    let height = 14.min(area.height.saturating_sub(2)).max(9);
    let rect = components::centered(area, width, height);
    components::popup_frame(frame, rect, "SELECT BACKEND", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, kind) in BackendKind::ALL.iter().enumerate() {
        let selected = i == index;
        let status = app.backend_status(*kind);
        let (label, colour) = match status {
            Some(status) if status.is_ready() => (status.label(), color::success()),
            Some(status) => (status.label(), color::warning()),
            None => ("unknown".to_string(), color::muted()),
        };
        let marker = if selected {
            components::sym("▸ ", "> ")
        } else {
            "  "
        };
        lines.push(
            Line::from(vec![
                Span::styled(
                    marker,
                    Style::new().fg(color::accent()),
                ),
                Span::styled(
                    format!("{}", kind.name()),
                    Style::new()
                        .fg(if selected { color::text() } else { color::text() })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw("  "),
                Span::styled(label, Style::new().fg(colour)),
            ])
            .style(if selected {
                Style::new().bg(color::selection())
            } else {
                Style::new().bg(color::surface())
            }),
        );
        lines.push(
            Line::from(Span::styled(
                format!("  {}", kind.description()),
                Style::new().fg(color::muted()),
            ))
            .style(if selected {
                Style::new().bg(color::selection())
            } else {
                Style::new().bg(color::surface())
            }),
        );
        lines.push(
            Line::from(Span::styled(
                format!(
                    "  {}",
                    status
                        .map(|s| s.hint())
                        .unwrap_or_else(|| kind.binaries().join(" / "))
                ),
                Style::new().fg(color::border()),
            ))
            .style(if selected {
                Style::new().bg(color::selection())
            } else {
                Style::new().bg(color::surface())
            }),
        );
        lines.push(Line::from("").style(Style::new().bg(color::surface())));
    }

    if let Some(kind) = BackendKind::ALL.get(index) {
        let caps = backend_for(*kind).capabilities();
        let features = match *kind {
            BackendKind::Aria2c => "live RPC counters · true pause · retries · speed limit · checksum",
            BackendKind::Hydra => "parsed live progress · resume with -c · speed limit · checksum",
        };
        let _ = caps;
        lines.push(Line::from(Span::styled(
            format!("  {features}"),
            Style::new().fg(color::highlight()),
        )));
    }
    lines.push(Line::from(vec![
        Span::styled("[↑/↓]", Style::new().fg(color::highlight())),
        Span::styled(" choose   ", theme::dim()),
        Span::styled("[Enter]", Style::new().fg(color::highlight())),
        Span::styled(" apply   ", theme::dim()),
        Span::styled("[Esc]", Style::new().fg(color::highlight())),
        Span::styled(" close", theme::dim()),
    ]));

    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        inner,
    );
}

fn render_preset(frame: &mut Frame, area: Rect, app: &App, index: usize) {
    let width = 78.min(area.width.saturating_sub(2)).max(50);
    let height = 15.min(area.height.saturating_sub(2)).max(10);
    let rect = components::centered(area, width, height);
    components::popup_frame(frame, rect, "DOWNLOAD PROFILE", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, preset) in PresetKind::ALL.iter().enumerate() {
        let selected = i == index;
        let marker = if selected {
            components::sym("▸ ", "> ")
        } else {
            "  "
        };
        let settings = app.resolve_settings(*preset, None);
        let summary = format!("{} conn · retries {}", settings.connections, settings.retries);
        lines.push(
            Line::from(vec![
                Span::styled(marker, Style::new().fg(color::accent())),
                Span::styled(
                    format!("{:<14}", preset.label()),
                    theme::preset(*preset).add_modifier(Modifier::BOLD),
                ),
                Span::styled(preset.description().to_string(), Style::new().fg(color::muted())),
            ])
            .style(if selected {
                Style::new().bg(color::selection())
            } else {
                Style::new().bg(color::surface())
            }),
        );
        if selected {
            lines.push(
                Line::from(Span::styled(
                    format!("      {summary}"),
                    Style::new().fg(color::highlight()),
                ))
                .style(Style::new().bg(color::selection())),
            );
        }
    }
    if let Some(preset) = PresetKind::ALL.get(index) {
        let settings = app.resolve_settings(*preset, None);
        let detail = if settings.notes.is_empty() {
            settings.summary()
        } else {
            format!("{} · {}", settings.summary(), settings.notes.join("; "))
        };
        lines.push(Line::from(Span::styled(
            format!("  {detail}"),
            Style::new().fg(color::text()),
        )));
    }
    lines.push(Line::from(vec![
        Span::styled("[Enter]", Style::new().fg(color::highlight())),
        Span::styled(" apply   ", theme::dim()),
        Span::styled("[Esc]", Style::new().fg(color::highlight())),
        Span::styled(" close", theme::dim()),
    ]));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        inner,
    );
}

fn render_directory(frame: &mut Frame, area: Rect, input: &crate::ui::components::TextInput) {
    let rect = components::centered(area, 74.min(area.width), 6.min(area.height));
    components::popup_frame(frame, rect, "DOWNLOAD DIRECTORY", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    if inner.height < 3 {
        return;
    }
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Save new downloads to (supports ~):",
            theme::dim(),
        )))
        .style(Style::new().bg(color::surface())),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    let input_area = Rect::new(inner.x, inner.y + 1, inner.width, 1);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("{} ", components::sym("❯", ">")),
            Style::new().fg(color::accent()),
        )))
        .style(Style::new().bg(color::surface())),
        input_area,
    );
    render_text_input(
        frame,
        Rect::new(input_area.x + 2, input_area.y, input_area.width.saturating_sub(2), 1),
        input,
        "~/Downloads",
        true,
        Style::new().bg(color::surface()).fg(color::text()),
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("[Enter]", Style::new().fg(color::highlight())),
            Span::styled(" apply   ", theme::dim()),
            Span::styled("[Esc]", Style::new().fg(color::highlight())),
            Span::styled(" cancel", theme::dim()),
        ]))
        .style(Style::new().bg(color::surface())),
        Rect::new(inner.x, inner.y + 2, inner.width, 1),
    );
}

fn render_confirm(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    message: &str,
    action: &ConfirmAction,
    yes: bool,
) {
    let rect = components::centered(area, 68.min(area.width), 9.min(area.height));
    components::popup_frame(frame, rect, title, true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    if inner.height < 4 {
        return;
    }
    let mut lines: Vec<Line<'static>> = Vec::new();
    for line in wrap(message, inner.width as usize) {
        lines.push(Line::from(Span::styled(
            line,
            Style::new().fg(color::text()),
        )));
    }
    lines.push(Line::from(""));
    let destructive = matches!(
        action,
        ConfirmAction::CancelJob(_) | ConfirmAction::RemoveJob(_)
    );
    let yes_style = if yes {
        Style::new()
            .fg(color::bg())
            .bg(if destructive { color::error() } else { color::accent() })
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(color::muted())
    };
    let no_style = if !yes {
        Style::new()
            .fg(color::bg())
            .bg(color::muted())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(color::muted())
    };
    lines.push(Line::from(vec![
        Span::styled("  [ Yes ]  ", yes_style),
        Span::styled("   ", Style::new()),
        Span::styled("  [ No ]  ", no_style),
        Span::styled("    ←/→ choose · Enter confirm · Esc cancel", theme::dim()),
    ]));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        inner,
    );
}

fn render_job_menu(frame: &mut Frame, area: Rect, app: &App, index: usize) {
    let rect = components::centered(area, 62.min(area.width), 11.min(area.height));
    components::popup_frame(frame, rect, "DOWNLOAD ACTIONS", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some(job) = app.selected_job() {
        lines.push(
            Line::from(Span::styled(
                crate::utils::format::truncate(&job.filename, inner.width as usize),
                Style::new().fg(color::text()).add_modifier(Modifier::BOLD),
            ))
            .style(Style::new().bg(color::surface())),
        );
        lines.push(
            Line::from(Span::styled(
                format!("{} · {}", job.status.label(), job.backend.name()),
                theme::status(job.status),
            ))
            .style(Style::new().bg(color::surface())),
        );
    }
    for (i, action) in JobAction::ALL.iter().enumerate() {
        let selected = i == index;
        let enabled = action_enabled(app, *action);
        let marker = if selected {
            components::sym("▸ ", "> ")
        } else {
            "  "
        };
        let style = if !enabled {
            Style::new().fg(color::border())
        } else if selected {
            Style::new().fg(color::text()).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(color::text())
        };
        lines.push(
            Line::from(vec![
                Span::styled(marker, Style::new().fg(color::accent())),
                Span::styled(action.label(), style),
                Span::styled(format!("   {}", action.hint()), theme::dim()),
            ])
            .style(if selected && enabled {
                Style::new().bg(color::selection())
            } else {
                Style::new().bg(color::surface())
            }),
        );
    }
    lines.push(Line::from(vec![
        Span::styled("[Enter]", Style::new().fg(color::highlight())),
        Span::styled(" run   ", theme::dim()),
        Span::styled("[Esc]", Style::new().fg(color::highlight())),
        Span::styled(" close", theme::dim()),
    ]));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        inner,
    );
}

fn action_enabled(app: &App, action: JobAction) -> bool {
    let Some(job) = app.selected_job() else {
        return false;
    };
    match action {
        JobAction::TogglePause => job.status.is_pausable() || job.status == JobStatus::Paused || job.status == JobStatus::Waiting,
        JobAction::Cancel => !job.status.is_terminal(),
        JobAction::Retry => job.status.is_terminal(),
        JobAction::Remove => true,
    }
}

fn render_custom(frame: &mut Frame, area: Rect, app: &App, index: usize) {
    let rect = components::centered(area, 66.min(area.width), 14.min(area.height));
    components::popup_frame(frame, rect, "CUSTOM PROFILE", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(
        Line::from(Span::styled(
            "Used when the dashboard preset is CUSTOM.",
            theme::dim(),
        ))
        .style(Style::new().bg(color::surface())),
    );
    for (i, field) in CustomField::ALL.iter().enumerate() {
        let selected = i == index;
        let marker = if selected {
            components::sym("▸ ", "> ")
        } else {
            "  "
        };
        let value = field.value(&app.custom);
        let value_width = inner.width.saturating_sub(24) as usize;
        let value_style = if field.is_toggle() {
            if value == "On" {
                Style::new().fg(color::success())
            } else {
                Style::new().fg(color::muted())
            }
        } else {
            Style::new().fg(color::highlight())
        };
        lines.push(
            Line::from(vec![
                Span::styled(marker, Style::new().fg(color::accent())),
                Span::styled(
                    format!("{:<20}", field.label()),
                    if selected {
                        Style::new().fg(color::text()).add_modifier(Modifier::BOLD)
                    } else {
                        Style::new().fg(color::text())
                    },
                ),
                Span::styled(
                    crate::utils::format::pad_left(&value, value_width.min(20)),
                    value_style,
                ),
            ])
            .style(if selected {
                Style::new().bg(color::selection())
            } else {
                Style::new().bg(color::surface())
            }),
        );
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("[←/→]", Style::new().fg(color::highlight())),
        Span::styled(" adjust   ", theme::dim()),
        Span::styled("[Enter]", Style::new().fg(color::highlight())),
        Span::styled(" toggle   ", theme::dim()),
        Span::styled("[Esc]", Style::new().fg(color::highlight())),
        Span::styled(" close", theme::dim()),
    ]));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        inner,
    );
}

fn render_help(frame: &mut Frame, area: Rect, scroll: usize) {
    let width = ((area.width as f64) * 0.9) as u16;
    let height = ((area.height as f64) * 0.9) as u16;
    let rect = components::centered(area, width.max(50), height.max(10));
    components::popup_frame(frame, rect, "KEYBOARD SHORTCUTS", true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(3),
    );
    let entries: &[(&str, &str)] = &[
        ("↑ ↓", "move through the queue"),
        ("← →", "switch panels / input cursor"),
        ("Tab", "focus URL input or queue"),
        ("Enter", "add URL / open selected download actions"),
        ("Esc", "close popup, leave input"),
        ("N", "jump to the URL field"),
        ("Space", "pause or resume selected download"),
        ("C", "cancel selected download"),
        ("R", "retry failed or cancelled download"),
        ("X / Del", "remove selected entry from the queue"),
        ("P", "choose a download preset"),
        ("B", "choose a download engine"),
        ("D", "change the destination directory"),
        ("Y", "edit the CUSTOM profile"),
        ("F", "clear finished jobs"),
        ("L", "open the logs overlay"),
        ("H / ?", "this help"),
        ("Q / Ctrl+C", "save state and quit"),
    ];

    let half = (entries.len() + 1) / 2;
    let column_width = (inner.width as usize / 2).max(20);
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        "KIRIN — single-window terminal download manager",
        Style::new().fg(color::highlight()).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        "Everything happens on this dashboard; overlays only confirm or configure.",
        theme::dim(),
    )));
    lines.push(Line::from(""));
    let rows = half.max(entries.len() - half);
    for i in 0..rows {
        let left = entries.get(i);
        let right = entries.get(i + half);
        let mut spans = Vec::new();
        if let Some((key, desc)) = left {
            spans.push(Span::styled(
                format!("{:<10}", key),
                Style::new().fg(color::highlight()),
            ));
            spans.push(Span::styled(
                crate::utils::format::pad_right(desc, column_width.saturating_sub(11)),
                theme::dim(),
            ));
            spans.push(Span::raw(" "));
        }
        if let Some((key, desc)) = right {
            spans.push(Span::styled(
                format!("{:<10}", key),
                Style::new().fg(color::highlight()),
            ));
            spans.push(Span::styled(desc.to_string(), theme::dim()));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Esc closes this help.",
        Style::new().fg(color::muted()),
    )));

    let _ = scroll;
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().bg(color::surface()))
            .wrap(Wrap { trim: false }),
        inner,
    );
}

fn render_error(frame: &mut Frame, area: Rect, title: &str, message: &str) {
    let width = 76.min(area.width.saturating_sub(2)).max(40);
    let height = 12.min(area.height.saturating_sub(2)).max(7);
    let rect = components::centered(area, width, height);
    components::popup_frame(frame, rect, title, true);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        components::sym("✗ ", "x "),
        Style::new().fg(color::error()).add_modifier(Modifier::BOLD),
    )));
    for line in wrap(message, inner.width as usize) {
        lines.push(Line::from(Span::styled(
            line,
            Style::new().fg(color::text()),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "[Enter] or [Esc] dismiss · details are in [L] Logs",
        theme::dim(),
    )));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        inner,
    );
}

/// Wrap text on word boundaries, preserving explicit newlines.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let w = word.width();
            if !line.is_empty() && line.width() + 1 + w > width {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_long_lines_on_words() {
        let lines = wrap("the quick brown fox jumps over the lazy dog", 16);
        assert!(lines.iter().all(|l| l.width() <= 16));
        assert!(lines.len() > 1);
    }

    #[test]
    fn preserves_paragraphs() {
        let lines = wrap("one\n\ntwo", 20);
        assert_eq!(lines, vec!["one", "", "two"]);
    }
}
