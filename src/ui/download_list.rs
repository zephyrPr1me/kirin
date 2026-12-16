//! Download queue and the selected-download details panel.

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Sparkline};
use ratatui::Frame;

use crate::download::job::{Job, JobStatus};
use crate::state::{App, Focus};
use crate::ui::components::{self, bar};
use crate::ui::theme::{self, color, sym};
use crate::utils::filesystem;
use crate::utils::format;

pub fn render_queue(frame: &mut Frame, area: Rect, app: &App) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let focused = app.focus == Focus::Queue;
    let block = components::panel("DOWNLOAD QUEUE", focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let jobs = app.jobs_display();
    components::render_title_right(
        frame,
        area,
        &format!(
            "{} job{}  {}",
            jobs.len(),
            if jobs.len() == 1 { "" } else { "s" },
            if jobs.is_empty() {
                String::new()
            } else {
                format!(
                    "{} active",
                    jobs.iter().filter(|j| j.status.is_active()).count()
                )
            }
        ),
        theme::dim(),
    );

    if inner.height == 0 || inner.width == 0 {
        return;
    }
    if jobs.is_empty() {
        frame.render_widget(
            Paragraph::new(components::empty_state(
                "Queue is empty",
                "Paste a URL above and press Enter to add a download.",
            ))
            .style(theme::panel()),
            inner,
        );
        return;
    }

    let selected_index = app
        .selected
        .and_then(|id| jobs.iter().position(|j| j.id == id))
        .unwrap_or(0);
    let per_job = 2usize;
    let visible = (inner.height as usize / per_job).max(1);
    let offset = selected_index.saturating_sub(visible.saturating_sub(1));

    for (slot, job) in jobs.iter().skip(offset).take(visible).enumerate() {
        let y = inner.y + (slot * per_job) as u16;
        if y + 2 > inner.y + inner.height {
            break;
        }
        let row = Rect::new(inner.x, y, inner.width, 2);
        let selected = Some(job.id) == app.selected;
        render_job_row(frame, row, job, selected);
    }

    if jobs.len() > visible {
        let hint = format!("{}/{}", offset + visible.min(jobs.len()), jobs.len());
        components::render_title_right(frame, area, &hint, theme::dim());
    }
}

fn render_job_row(frame: &mut Frame, area: Rect, job: &Job, selected: bool) {
    let width = area.width as usize;
    let base = if selected {
        theme::selected_row()
    } else {
        theme::panel()
    };
    let glyph = if theme::unicode() {
        job.status.symbol()
    } else {
        job.status.ascii_symbol()
    };
    let marker = if selected {
        if theme::unicode() { "▌" } else { ">" }
    } else {
        " "
    };

    let right = match job.status {
        JobStatus::Downloading | JobStatus::Connecting | JobStatus::Verifying => {
            format!(
                "{}  {}",
                job.status.label().to_uppercase(),
                job.progress.percent_label()
            )
        }
        JobStatus::Retrying => format!("RETRYING  #{}", job.attempt),
        status => status.label().to_uppercase(),
    };
    let right_width = format::truncate(&right, width.saturating_sub(6)).width_count();
    let name_budget = width.saturating_sub(2 + 2 + right_width + 1);
    let name = format::pad_right(&job.filename, name_budget);

    let line1 = Line::from(vec![
        Span::styled(format!("{marker} "), Style::new().fg(color::accent())),
        Span::styled(
            format!("{glyph} "),
            theme::status(job.status),
        ),
        Span::styled(
            name,
            if selected {
                Style::new()
                    .fg(color::text())
                    .add_modifier(ratatui::style::Modifier::BOLD)
            } else {
                Style::new().fg(color::text())
            },
        ),
        Span::styled(right, theme::status(job.status)),
    ]);

    let bar_width = ((width as f64) * 0.40).clamp(8.0, 48.0) as usize;
    let progress = bar(job.fraction(), bar_width, job.status, false);
    let detail = detail_text(job);
    let line2 = Line::from(vec![
        Span::styled("   ", theme::dim()),
        Span::styled(
            progress,
            Style::new().fg(theme::progress_colour(job.status, job.fraction())),
        ),
        Span::styled("  ", theme::dim()),
        Span::styled(
            format::truncate(&detail, width.saturating_sub(bar_width + 6)),
            theme::dim(),
        ),
    ]);

    frame.render_widget(
        Paragraph::new(vec![line1, line2]).style(base),
        area,
    );
}

fn detail_text(job: &Job) -> String {
    match job.status {
        JobStatus::Downloading | JobStatus::Connecting | JobStatus::Verifying => {
            let mut parts = vec![job.progress.size_label()];
            if job.progress.speed > 1.0 {
                parts.push(format::speed(job.progress.speed));
            }
            if let Some(eta) = job.progress.eta() {
                parts.push(format!("ETA {}", format::duration(eta)));
            }
            parts.join(" · ")
        }
        JobStatus::Paused => {
            format!(
                "{} · {} · resume with [Space]",
                job.progress.size_label(),
                job.preset.short()
            )
        }
        JobStatus::Waiting => format!("queued · {} · {}", job.preset.short(), job.backend.name()),
        JobStatus::Retrying => format!(
            "{} · retry #{} · {}",
            job.progress.size_label(),
            job.attempt,
            job.preset.short()
        ),
        JobStatus::Completed => format!(
            "{} · {} · {}",
            job.progress
                .total
                .map(format::bytes)
                .unwrap_or_else(|| format::bytes(job.progress.downloaded)),
            job.backend.name(),
            job.preset.short()
        ),
        JobStatus::Failed => job
            .error
            .clone()
            .unwrap_or_else(|| "download failed — see logs".to_string()),
        JobStatus::Cancelled => "cancelled · partial file may remain".to_string(),
    }
}

pub fn render_details(frame: &mut Frame, area: Rect, app: &App) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let block = components::panel("SELECTED DOWNLOAD", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let Some(job) = app.selected_job() else {
        frame.render_widget(
            Paragraph::new(components::empty_state(
                "Nothing selected",
                "Pick a download in the queue with ↑ ↓.",
            ))
            .style(theme::panel()),
            inner,
        );
        return;
    };

    let width = inner.width as usize;
    let graph_height = if inner.height >= 20 { 4 } else { 0 };
    let content_height = inner.height.saturating_sub(graph_height);
    let content_area = Rect::new(inner.x, inner.y, inner.width, content_height);

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(components::job_headline(&job));
    lines.push(Line::from(vec![
        Span::styled(
            format::truncate(&job.host(), width.saturating_sub(24)),
            Style::new().fg(color::highlight()),
        ),
        Span::styled("  ·  ", theme::dim()),
        Span::styled(job.backend.name().to_string(), theme::accent()),
        Span::styled("  ·  ", theme::dim()),
        Span::styled(job.preset.short().to_string(), theme::preset(job.preset)),
    ]));
    lines.push(Line::from(""));

    lines.push(Line::from(vec![
        Span::styled("Progress", theme::dim()),
        Span::raw("  "),
        Span::styled(job.progress.percent_label(), theme::status(job.status)),
        Span::raw(" "),
        Span::styled(
            format::pad_left(&job.status.label().to_uppercase(), 12),
            theme::status(job.status),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        bar(
            job.fraction(),
            width.saturating_sub(1),
            job.status,
            false,
        ),
        Style::new().fg(theme::progress_colour(job.status, job.fraction())),
    )));
    lines.push(Line::from(""));

    lines.push(kv("Downloaded", &job.progress.size_label(), width));
    lines.push(kv("Speed", &job.progress.speed_label(), width));
    lines.push(kv("Average", &job.progress.avg_speed_label(), width));
    lines.push(kv("ETA", &job.progress.eta_label(), width));
    lines.push(kv(
        "Connections",
        &match job.progress.connections {
            0 => format!("{} (profile)", job.settings.connections),
            n => format!("{n} / {}", job.settings.connections),
        },
        width,
    ));
    lines.push(kv("Retries", &job.progress.retries.to_string(), width));
    lines.push(kv("Attempt", &format!("#{}", job.attempt.max(1)), width));
    lines.push(kv("Profile", job.settings.summary().as_str(), width));
    lines.push(kv(
        "Save to",
        &filesystem::contract_tilde(&job.directory),
        width,
    ));

    if let Some(error) = &job.error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format::truncate(error, width),
            Style::new().fg(color::error()),
        )));
    } else if job.status == JobStatus::Downloading {
        for note in job.settings.notes.iter().take(1) {
            lines.push(Line::from(Span::styled(
                format::truncate(note, width),
                Style::new().fg(color::warning()),
            )));
        }
    }

    let hints = Line::from(vec![
        Span::styled("[Space]", Style::new().fg(color::highlight())),
        Span::styled(" pause ", theme::dim()),
        Span::styled("[C]", Style::new().fg(color::highlight())),
        Span::styled(" cancel ", theme::dim()),
        Span::styled("[R]", Style::new().fg(color::highlight())),
        Span::styled(" retry ", theme::dim()),
        Span::styled("[X]", Style::new().fg(color::highlight())),
        Span::styled(" remove", theme::dim()),
    ]);
    if lines.len() + 3 < content_height as usize {
        lines.push(Line::from(""));
        lines.push(hints);
    }

    frame.render_widget(
        Paragraph::new(lines).style(theme::panel()),
        content_area,
    );

    if graph_height >= 3 {
        let graph_area = Rect::new(
            inner.x,
            inner.y + content_height,
            inner.width,
            graph_height,
        );
        render_graph(frame, graph_area, &job);
    }
}

fn render_graph(frame: &mut Frame, area: Rect, job: &Job) {
    let label = components::section("SPEED HISTORY");
    let label_area = Rect::new(area.x, area.y, area.width, 1);
    frame.render_widget(Paragraph::new(vec![label]).style(theme::panel()), label_area);
    let summary = if job.progress.samples.is_empty() {
        "waiting for engine samples".to_string()
    } else {
        format::history_summary(&job.progress.samples.iter().copied().collect::<Vec<_>>())
    };
    components::render_title_right(frame, Rect::new(area.x, area.y, area.width, 1), &summary, theme::dim());

    let data: Vec<u64> = if job.progress.samples.is_empty() {
        vec![0, 0]
    } else {
        job.progress.samples.iter().copied().collect()
    };
    if area.height < 2 {
        return;
    }
    let graph_area = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    let sparkline = Sparkline::default()
        .data(&data)
        .style(Style::new().fg(color::accent()).bg(color::surface()));
    frame.render_widget(sparkline, graph_area);
}

fn kv(label: &str, value: &str, width: usize) -> Line<'static> {
    let label_width = 12usize.min(width);
    let value_width = width.saturating_sub(label_width + 1);
    Line::from(vec![
        Span::styled(format::pad_right(label, label_width), theme::dim()),
        Span::styled(
            format::truncate(value, value_width),
            Style::new().fg(color::text()),
        ),
    ])
}

/// Small width helper used above; kept local to avoid pulling a trait into scope.
trait WidthCount {
    fn width_count(&self) -> usize;
}

impl WidthCount for String {
    fn width_count(&self) -> usize {
        unicode_width::UnicodeWidthStr::width(self.as_str())
    }
}
