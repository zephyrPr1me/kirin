//! Reusable TUI components: text input, panels, bars and badges.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, BorderType, Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;
use unicode_width::UnicodeWidthStr;

use crate::download::job::{Job, JobStatus};
use crate::ui::theme::{self, color};
pub use crate::ui::theme::sym;

const MAX_INPUT: usize = 4096;

/// A single-line text input with a cursor measured in characters.
#[derive(Debug, Clone, Default)]
pub struct TextInput {
    value: String,
    /// Byte index, always on a char boundary.
    cursor: usize,
}

impl TextInput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_value(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.len();
        Self { value, cursor }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.len();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn insert(&mut self, ch: char) {
        if self.value.chars().count() >= MAX_INPUT {
            return;
        }
        self.value.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    pub fn insert_str(&mut self, text: &str) {
        for ch in text.chars() {
            self.insert(ch);
        }
    }

    pub fn backspace(&mut self) {
        if let Some((index, ch)) = self.value[..self.cursor].char_indices().last() {
            self.value.remove(index);
            self.cursor = index;
            let _ = ch;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.value.len() {
            self.value.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        if let Some((index, _)) = self.value[..self.cursor].char_indices().last() {
            self.cursor = index;
        }
    }

    pub fn right(&mut self) {
        if self.cursor < self.value.len() {
            if let Some(ch) = self.value[self.cursor..].chars().next() {
                self.cursor += ch.len_utf8();
            }
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }

    pub fn cursor_position(&self) -> usize {
        self.value[..self.cursor].chars().count()
    }

    /// Display-column offset of the cursor.
    pub fn cursor_width(&self) -> usize {
        self.value[..self.cursor]
            .chars()
            .map(|c| c.width().unwrap_or(1))
            .sum()
    }

    /// Handle the editing keys, returning `true` when the key was consumed.
    pub fn handle_key(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.insert(c);
                true
            }
            KeyCode::Backspace => {
                self.backspace();
                true
            }
            KeyCode::Delete => {
                self.delete();
                true
            }
            KeyCode::Left => {
                self.left();
                true
            }
            KeyCode::Right => {
                self.right();
                true
            }
            KeyCode::Home => {
                self.home();
                true
            }
            KeyCode::End => {
                self.end();
                true
            }
            _ => false,
        }
    }
}

/// Render a text input and place the terminal cursor when focused.
pub fn render_text_input(
    frame: &mut Frame,
    area: Rect,
    input: &TextInput,
    placeholder: &str,
    focused: bool,
    base: Style,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let cursor = input.cursor_width();
    let scroll = if cursor >= width {
        cursor + 1 - width
    } else {
        0
    };

    let mut line = String::new();
    let mut used = 0usize;
    for ch in input.value().chars() {
        let w = ch.width().unwrap_or(1);
        if used + w <= scroll {
            used += w;
            continue;
        }
        if used + w > scroll + width {
            break;
        }
        if used < scroll {
            used += w;
            continue;
        }
        line.push(ch);
        used += w;
    }

    let style = if focused { base } else { base.fg(color::muted()) };
    if input.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                crate::utils::format::truncate(placeholder, width),
                Style::new().fg(color::border()),
            ))),
            area,
        );
    } else {
        frame.render_widget(Paragraph::new(Line::from(Span::styled(line, style))), area);
    }

    if focused {
        let x = area.x + (cursor.saturating_sub(scroll) as u16).min(area.width.saturating_sub(1));
        frame.set_cursor_position((x, area.y));
    }
}

/// A rounded panel with a title.
pub fn panel(title: impl Into<String>, focused: bool) -> Block<'static> {
    let title = title.into();
    let style = if focused {
        theme::accent().add_modifier(Modifier::BOLD)
    } else {
        theme::dim()
    };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::border_style(focused))
        .title(Span::styled(format!(" {title} "), style))
        .style(theme::panel())
}

/// Draw a right-aligned label over a panel's top border.
pub fn render_title_right(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    if area.width < 4 {
        return;
    }
    let text = crate::utils::format::truncate(text, area.width.saturating_sub(3) as usize);
    let width = text.width() as u16;
    if width + 2 > area.width {
        return;
    }
    let x = area.x + area.width.saturating_sub(width + 2);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(format!(" {text} "), style))),
        Rect::new(x, area.y, width + 2, 1),
    );
}

/// Center a rectangle inside `area`, clamped to its bounds.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Clear a popup area so the dashboard does not bleed through.
pub fn popup_frame<'a>(frame: &mut Frame<'a>, area: Rect, title: &str, focused: bool) -> Block<'a> {
    frame.render_widget(Clear, area);
    let block = panel(title, focused).style(
        Style::new()
            .bg(color::surface())
            .fg(color::text()),
    );
    frame.render_widget(block.clone(), area);
    block
}

/// A progress bar string of exactly `width` columns.
pub fn bar(ratio: f64, width: usize, status: JobStatus, ascii: bool) -> String {
    if width == 0 {
        return String::new();
    }
    let ratio = ratio.clamp(0.0, 1.0);
    let filled = ((ratio * width as f64).round() as usize).min(width);
    let (full, empty) = if ascii {
        ('#', '-')
    } else if theme::unicode() {
        ('█', '░')
    } else {
        ('#', '-')
    };
    let _ = status;
    let _ = ascii;
    let mut out = String::with_capacity(width);
    for i in 0..width {
        out.push(if i < filled { full } else { empty });
    }
    out
}

/// `Span` for a job status: glyph plus label.
pub fn status_span(status: JobStatus) -> Span<'static> {
    let glyph = if theme::unicode() {
        status.symbol()
    } else {
        status.ascii_symbol()
    };
    Span::styled(format!("{glyph} {}", status.label()), theme::status(status))
}

/// A compact key hint: `[N] New`.
pub fn key_hint(key: &'static str, label: &'static str) -> Vec<Span<'static>> {
    vec![
        Span::styled(
            format!("[{key}]"),
            Style::new()
                .fg(color::highlight())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {label}"), theme::dim()),
    ]
}

/// A filled badge with a background colour.
pub fn badge(text: impl Into<String>, fg: ratatui::style::Color) -> Span<'static> {
    Span::styled(
        format!(" {} ", text.into()),
        Style::new()
            .fg(color::bg())
            .bg(fg)
            .add_modifier(Modifier::BOLD),
    )
}

/// One line summarising a job for the details panel header.
pub fn job_headline(job: &Job) -> Line<'static> {
    let glyph = if theme::unicode() {
        job.status.symbol()
    } else {
        job.status.ascii_symbol()
    };
    Line::from(vec![
        Span::styled(
            format!("{glyph} "),
            theme::status(job.status),
        ),
        Span::styled(
            job.filename.clone(),
            Style::new()
                .fg(color::text())
                .add_modifier(Modifier::BOLD),
        ),
    ])
}

/// A divider line with a caption.
pub fn section(label: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {} ", label), theme::dim()),
        Span::styled(
            sym("─", "-").repeat(2),
            Style::new().fg(color::border()),
        ),
    ])
}

/// Placeholder used across empty panels.
pub fn empty_state(title: &str, hint: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(""),
        Line::from(Span::styled(
            title.to_string(),
            Style::new().fg(color::muted()).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(hint.to_string(), theme::dim())),
    ]
}

/// Right-align a line inside a `Rect` using a paragraph.
pub fn right_text(text: impl Into<String>, style: Style) -> Paragraph<'static> {
    Paragraph::new(Line::from(Span::styled(text.into(), style))).alignment(Alignment::Right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_respects_char_boundaries() {
        let mut input = TextInput::new();
        input.insert_str("héllo");
        assert_eq!(input.cursor_position(), 5);
        input.backspace();
        assert_eq!(input.value(), "héll");
        input.home();
        input.right();
        input.right();
        input.insert('X');
        assert_eq!(input.value(), "héXll");
    }

    #[test]
    fn bars_are_exact_width() {
        assert_eq!(bar(0.5, 10, JobStatus::Downloading, true), "#####-----");
        assert_eq!(bar(0.0, 4, JobStatus::Waiting, true), "----");
        assert_eq!(bar(1.0, 4, JobStatus::Completed, true), "####");
    }

    #[test]
    fn centered_never_exceeds_area() {
        let area = Rect::new(0, 0, 40, 20);
        let rect = centered(area, 80, 30);
        assert_eq!(rect.width, 40);
        assert_eq!(rect.height, 20);
    }
}
