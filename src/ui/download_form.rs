//! The always-visible new-download bar and its confirmation overlay.

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::download::presets::PresetKind;
use crate::state::{AddField, AddDraft, App, Focus};
use crate::ui::components::{self, render_text_input};
use crate::ui::theme::{self, color};
use crate::utils::filesystem;
use crate::utils::format;

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let focused = app.focus == Focus::Url;
    let block = components::panel("NEW DOWNLOAD", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    if inner.height < 3 {
        render_minimal(frame, inner, app);
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    // Row 0: backend and preset selectors, plus hints or probe status.
    let backend_style = if app.backend_ready(app.backend) {
        theme::accent()
    } else {
        theme::danger()
    };
    let mut controls = vec![
        Span::styled("BACKEND ", theme::dim()),
        Span::styled(
            format!(" {} ", app.backend.name()),
            backend_style.add_modifier(Modifier::BOLD),
        ),
        Span::styled("   PRESET ", theme::dim()),
        Span::styled(
            format!(" {} ", app.preset.label()),
            theme::preset(app.preset).add_modifier(Modifier::BOLD),
        ),
    ];
    if !app.backend_ready(app.backend) {
        controls.push(Span::styled(
            "  ⚠ engine not available",
            Style::new().fg(color::warning()),
        ));
        controls.push(Span::styled("  [B]", Style::new().fg(color::highlight())));
    }
    frame.render_widget(
        Paragraph::new(Line::from(controls)).style(theme::panel()),
        rows[0],
    );

    let right = if app.pending_probe.is_some() {
        let dots = ".".repeat((app.spinner % 3 + 1) as usize);
        format!("checking metadata{dots}")
    } else {
        "[B] engine   [P] preset".to_string()
    };
    let right_width = right.width_count() as u16;
    if right_width + 2 < rows[0].width {
        let rect = Rect::new(
            rows[0].x + rows[0].width - right_width,
            rows[0].y,
            right_width,
            1,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(right, theme::dim()))).style(theme::panel()),
            rect,
        );
    }

    // Row 1: URL label.
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled("URL", theme::dim()))).style(theme::panel()),
        rows[1],
    );

    // Row 2: the URL input itself.
    let prompt = components::sym("❯", ">");
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("{prompt} "),
            Style::new().fg(color::accent()).add_modifier(Modifier::BOLD),
        )))
        .style(theme::panel()),
        rows[2],
    );
    let input_area = Rect::new(
        rows[2].x + 2,
        rows[2].y,
        rows[2].width.saturating_sub(2),
        1,
    );
    render_text_input(
        frame,
        input_area,
        &app.url_input,
        "https://example.com/file.zip",
        focused,
        theme::panel(),
    );

    // Row 3: destination and the add button.
    let dir = filesystem::contract_tilde(&app.config.resolved_directory());
    let dir_width = rows[3].width.saturating_sub(20) as usize;
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("SAVE TO ", theme::dim()),
            Span::styled(
                format::truncate(&dir, dir_width),
                Style::new().fg(color::text()),
            ),
        ]))
        .style(theme::panel()),
        rows[3],
    );

    let add = " + ADD DOWNLOAD ";
    let add_width = add.len() as u16;
    if add_width + 2 < rows[3].width {
        let rect = Rect::new(
            rows[3].x + rows[3].width - add_width,
            rows[3].y,
            add_width,
            1,
        );
        let style = if focused {
            Style::new()
                .fg(color::bg())
                .bg(color::accent())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(color::bg()).bg(color::muted())
        };
        frame.render_widget(Paragraph::new(Line::from(Span::styled(add, style))), rect);
        let hint_area = Rect::new(
            rows[3].x + 1,
            rows[3].y,
            rect.x.saturating_sub(rows[3].x + 1),
            1,
        );
        if app.focus == Focus::Url && app.url_input.is_empty() {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    "Enter to add · [D] change folder",
                    theme::dim(),
                ))),
                hint_area,
            );
        }
    }
}

fn render_minimal(frame: &mut Frame, inner: Rect, app: &App) {
    let area = Rect::new(inner.x, inner.y, inner.width, 1);
    render_text_input(
        frame,
        Rect::new(area.x + 2, area.y, area.width.saturating_sub(2), 1),
        &app.url_input,
        "https://…",
        app.focus == Focus::Url,
        theme::panel(),
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("{} ", components::sym("❯", ">")),
            Style::new().fg(color::accent()),
        )))
        .style(theme::panel()),
        area,
    );
}

/// The add-download overlay: metadata, editable filename and engine choices.
pub fn render_add_dialog(frame: &mut Frame, area: Rect, draft: &AddDraft, app: &App) {
    let width = 78.min(area.width.saturating_sub(4)).max(40);
    let height = 15.min(area.height.saturating_sub(2)).max(10);
    let rect = components::centered(area, width, height);
    components::popup_frame(frame, rect, "ADD DOWNLOAD", true);
    let inner = Rect::new(rect.x + 2, rect.y + 1, rect.width.saturating_sub(4), rect.height.saturating_sub(2));
    if inner.height < 6 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("URL       ", theme::dim()),
        Span::styled(
            format::truncate(draft.url.as_str(), inner.width as usize - 12),
            Style::new().fg(color::highlight()),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Size      ", theme::dim()),
        Span::styled(
            draft
                .metadata
                .total
                .map(format::bytes)
                .unwrap_or_else(|| "unknown".to_string()),
            Style::new().fg(color::text()),
        ),
        Span::styled("    Ranges  ", theme::dim()),
        Span::styled(
            draft.metadata.range_label(),
            Style::new().fg(if draft.metadata.accept_ranges == Some(false) {
                color::warning()
            } else {
                color::text()
            }),
        ),
        Span::styled("    Type  ", theme::dim()),
        Span::styled(
            format::truncate(
                draft.metadata.content_type.as_deref().unwrap_or("unknown"),
                24,
            ),
            Style::new().fg(color::muted()),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Save to   ", theme::dim()),
        Span::styled(
            format::truncate(
                &filesystem::contract_tilde(&draft.directory),
                inner.width as usize - 12,
            ),
            Style::new().fg(color::text()),
        ),
    ]));
    lines.push(Line::from(""));

    let filename_selected = draft.field == AddField::Filename;
    lines.push(Line::from(vec![
        Span::styled(
            "Filename  ",
            if filename_selected {
                theme::accent()
            } else {
                theme::dim()
            },
        ),
        Span::styled(
            format!(
                "{} ",
                if filename_selected { components::sym("▸", ">") } else { " " }
            ),
            Style::new().fg(color::accent()),
        ),
    ]));
    lines.push(Line::from(""));

    let backend_selected = draft.field == AddField::Backend;
    lines.push(Line::from(vec![
        Span::styled(
            "Backend   ",
            if backend_selected {
                theme::accent()
            } else {
                theme::dim()
            },
        ),
        Span::styled(
            format!(" {} ", draft.backend.name()),
            if app.backend_ready(draft.backend) {
                theme::accent()
            } else {
                theme::danger()
            },
        ),
        Span::styled(
            if backend_selected { "  ◂ ▸" } else { "" },
            theme::dim(),
        ),
        Span::styled(
            format!(
                "   {}",
                app.backend_status(draft.backend)
                    .map(|s| s.label())
                    .unwrap_or_else(|| "unknown".into())
            ),
            theme::dim(),
        ),
    ]));

    let preset_selected = draft.field == AddField::Preset;
    lines.push(Line::from(vec![
        Span::styled(
            "Preset    ",
            if preset_selected {
                theme::accent()
            } else {
                theme::dim()
            },
        ),
        Span::styled(
            format!(" {} ", draft.preset.label()),
            theme::preset(draft.preset),
        ),
        Span::styled(
            if preset_selected { "  ◂ ▸" } else { "" },
            theme::dim(),
        ),
        Span::styled(
            format!("   {}", draft.preset.description()),
            theme::dim(),
        ),
    ]));

    if draft.exists() {
        lines.push(Line::from(Span::styled(
            "⚠ A file with this name exists; you will be asked to confirm.",
            Style::new().fg(color::warning()),
        )));
    }
    if let Some(warning) = draft.metadata.warnings.first() {
        lines.push(Line::from(Span::styled(
            format!("⚠ {warning}"),
            Style::new().fg(color::warning()),
        )));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("[Enter]", Style::new().fg(color::highlight())),
        Span::styled(" add   ", theme::dim()),
        Span::styled("[Tab]", Style::new().fg(color::highlight())),
        Span::styled(" next field   ", theme::dim()),
        Span::styled("[←/→]", Style::new().fg(color::highlight())),
        Span::styled(" engine / preset   ", theme::dim()),
        Span::styled("[Esc]", Style::new().fg(color::highlight())),
        Span::styled(" cancel", theme::dim()),
    ]));

    let text_area = Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(0));
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(color::surface())),
        text_area,
    );

    // Filename input sits on its own line (5th content line, zero based).
    if filename_selected && inner.height > 5 {
        let input_area = Rect::new(
            inner.x + 12,
            inner.y + 4,
            inner.width.saturating_sub(12),
            1,
        );
        render_text_input(
            frame,
            input_area,
            &draft.filename,
            "filename",
            true,
            Style::new().bg(color::surface()).fg(color::text()),
        );
    } else if inner.height > 5 {
        let input_area = Rect::new(
            inner.x + 12,
            inner.y + 4,
            inner.width.saturating_sub(12),
            1,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format::truncate(draft.filename.value(), input_area.width as usize),
                Style::new().fg(color::text()).bg(color::surface()),
            ))),
            input_area,
        );
    }
}

/// Neutral preset colour helper for the picker.
pub fn preset_colour(preset: PresetKind) -> Style {
    theme::preset(preset)
}

/// Small width helper local to this module.
trait WidthCount {
    fn width_count(&self) -> usize;
}

impl WidthCount for String {
    fn width_count(&self) -> usize {
        unicode_width::UnicodeWidthStr::width(self.as_str())
    }
}
