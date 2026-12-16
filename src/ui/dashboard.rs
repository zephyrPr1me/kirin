//! The single dashboard that composes every region.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;

use crate::backend::BackendKind;
use crate::state::{App, ToastLevel};
use crate::ui::components;
use crate::ui::theme::{self, color, sym};
use crate::ui::{dialogs, download_form, download_list, layout, statistics};
use crate::utils::filesystem;
use crate::utils::format;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn render(frame: &mut Frame, app: &App) {
    let area = frame.area();
    frame.render_widget(Block::default().style(theme::base()), area);

    let areas = layout::compute(area);
    render_header(frame, areas.header, app);
    download_form::render(frame, areas.input, app);
    download_list::render_queue(frame, areas.queue, app);
    if areas.show_details {
        download_list::render_details(frame, areas.details, app);
    }
    if areas.stats.height > 0 {
        statistics::render(frame, areas.stats, app);
    }
    render_footer(frame, areas.footer, app, areas.compact);
    render_toast(frame, area, app);

    if let Some(popup) = &app.popup {
        dialogs::render(frame, area, popup, app);
    }
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let ready = app.backend_ready(app.backend);
    let (status_text, status_style) = if app.manager.active_count() > 0 {
        (
            "DOWNLOADING".to_string(),
            Style::new().fg(color::accent()).add_modifier(Modifier::BOLD),
        )
    } else if ready {
        (
            "READY".to_string(),
            Style::new().fg(color::success()).add_modifier(Modifier::BOLD),
        )
    } else {
        (
            "NO ENGINE".to_string(),
            Style::new().fg(color::error()).add_modifier(Modifier::BOLD),
        )
    };

    let dot = if theme::unicode() { "●" } else { "*" };
    let mut line1 = vec![
        Span::styled(
            "KIRIN",
            Style::new()
                .fg(color::highlight())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  TERMINAL DOWNLOAD MANAGER", theme::dim()),
    ];
    if area.width > 70 {
        line1.push(Span::styled(
            format!("   {}", app.config.resolved_directory().display()),
            Style::new().fg(color::border()),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(line1)).style(theme::base()),
        Rect::new(area.x, area.y, area.width, 1),
    );

    let right = format!("{dot} {status_text}   v{VERSION}");
    render_right(frame, Rect::new(area.x, area.y, area.width, 1), &right, status_style);

    if area.height > 1 {
        let mut engines: Vec<Span<'static>> = Vec::new();
        for kind in BackendKind::ALL {
            let (label, style) = match app.backend_status(kind) {
                Some(status) if status.is_ready() => (
                    status.label(),
                    Style::new().fg(color::success()),
                ),
                Some(status) => (status.label(), Style::new().fg(color::warning())),
                None => ("unknown".to_string(), Style::new().fg(color::muted())),
            };
            let selected = kind == app.backend;
            engines.push(Span::styled(
                format!(
                    "{} {}",
                    kind.name(),
                    label
                ),
                if selected {
                    style.add_modifier(Modifier::BOLD)
                } else {
                    style
                },
            ));
            engines.push(Span::styled("   ", theme::dim()));
        }
        engines.push(Span::styled(
            format!(
                "queue {} · active {}",
                app.manager.len(),
                app.manager.active_count()
            ),
            theme::dim(),
        ));
        frame.render_widget(
            Paragraph::new(Line::from(engines)).style(theme::base()),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );

        let sep = sym("─", "-").repeat(area.width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                sep,
                Style::new().fg(color::border()),
            )))
            .style(theme::base()),
            Rect::new(area.x, area.y + area.height - 1, area.width, 1),
        );
    }
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App, compact: bool) {
    if area.height == 0 {
        return;
    }
    let mut first: Vec<Span<'static>> = Vec::new();
    let mut second: Vec<Span<'static>> = Vec::new();
    let keys_first: [(&'static str, &'static str); 5] = [
        ("N", "New"),
        ("Space", "Pause"),
        ("C", "Cancel"),
        ("B", "Backend"),
        ("P", "Preset"),
    ];
    let keys_second: [(&'static str, &'static str); 6] = [
        ("D", "Directory"),
        ("R", "Retry"),
        ("X", "Remove"),
        ("L", "Logs"),
        ("H", "Help"),
        ("Q", "Quit"),
    ];
    for (i, (key, label)) in keys_first.iter().enumerate() {
        if i > 0 {
            first.push(Span::styled("  ", theme::dim()));
        }
        first.extend(components::key_hint(key, label));
    }
    for (i, (key, label)) in keys_second.iter().enumerate() {
        if i > 0 {
            second.push(Span::styled("  ", theme::dim()));
        }
        second.extend(components::key_hint(key, label));
    }

    if compact || area.height < 2 {
        first.push(Span::styled("  ", theme::dim()));
        first.extend(components::key_hint("H", "Help"));
        frame.render_widget(
            Paragraph::new(Line::from(first)).style(theme::base()),
            Rect::new(area.x, area.y, area.width, 1),
        );
        return;
    }

    frame.render_widget(
        Paragraph::new(vec![Line::from(first), Line::from(second)]).style(theme::base()),
        area,
    );

    // The context indicator sits on the right of the first hint line.
    let context = match app.focus {
        crate::state::Focus::Url => "typing URL",
        crate::state::Focus::Queue => "queue focus",
    };
    let dir = filesystem::contract_tilde(&app.config.resolved_directory());
    render_right(
        frame,
        Rect::new(area.x, area.y, area.width, 1),
        &format!("{context} · {dir}"),
        Style::new().fg(color::border()),
    );
}

fn render_toast(frame: &mut Frame, area: Rect, app: &App) {
    let Some(toast) = &app.toast else {
        return;
    };
    if area.height < 6 || area.width < 30 {
        return;
    }
    let max_width = area.width.saturating_sub(4).min(72);
    let text = format::truncate(&toast.text, max_width.saturating_sub(4) as usize);
    let width = (text.len() as u16 + 4).min(max_width).max(20);
    let height = 3;
    let rect = Rect::new(
        area.x + area.width.saturating_sub(width + 2),
        area.y + area.height.saturating_sub(height + 3),
        width,
        height,
    );
    let (glyph, colour) = match toast.level {
        ToastLevel::Info => ("◦", color::accent()),
        ToastLevel::Success => (if theme::unicode() { "✓" } else { "+" }, color::success()),
        ToastLevel::Warning => ("!", color::warning()),
        ToastLevel::Error => (if theme::unicode() { "✗" } else { "x" }, color::error()),
    };
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(ratatui::widgets::Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::new().fg(colour))
        .style(Style::new().bg(color::surface()));
    let inner = Rect::new(rect.x + 1, rect.y + 1, rect.width.saturating_sub(2), 1);
    frame.render_widget(block, rect);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!("{glyph} "), Style::new().fg(colour)),
            Span::styled(text, Style::new().fg(color::text())),
        ]))
        .style(Style::new().bg(color::surface())),
        inner,
    );
}

fn render_right(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    let width = unicode_width::UnicodeWidthStr::width(text) as u16;
    if width == 0 || width + 1 > area.width {
        return;
    }
    let rect = Rect::new(area.x + area.width - width, area.y, width, 1);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(text.to_string(), style))).style(theme::base()),
        rect,
    );
}
