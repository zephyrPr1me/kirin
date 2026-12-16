//! Responsive single-window layout.
//!
//! The dashboard keeps the same regions at every size; only the details panel
//! moves below the queue (or disappears) when the terminal gets small.

use ratatui::layout::{Constraint, Direction, Layout, Rect};

#[derive(Debug, Clone, Copy)]
pub struct DashboardAreas {
    pub header: Rect,
    pub input: Rect,
    pub queue: Rect,
    pub details: Rect,
    pub stats: Rect,
    pub footer: Rect,
    pub show_details: bool,
    pub compact: bool,
}

pub fn compute(area: Rect) -> DashboardAreas {
    if area.height < 14 || area.width < 52 {
        return tiny(area);
    }

    let compact = area.width < 96;
    let header_h = 3;
    let input_h = 6;
    let footer_h = 2;
    let stats_h = if area.height >= 22 { 4 } else { 0 };
    let show_details = area.height >= 20;

    let mut constraints = vec![Constraint::Length(header_h), Constraint::Length(input_h)];
    constraints.push(Constraint::Min(6));
    if stats_h > 0 {
        constraints.push(Constraint::Length(stats_h));
    }
    constraints.push(Constraint::Length(footer_h));

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let header = rows[0];
    let input = rows[1];
    let main = rows[2];
    let stats = if stats_h > 0 { rows[3] } else { Rect::new(area.x, area.y, 0, 0) };
    let footer = *rows.last().unwrap();

    let (queue, details) = if !show_details {
        (main, Rect::new(area.x, area.y, 0, 0))
    } else if compact {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(main);
        (parts[0], parts[1])
    } else {
        let parts = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(main);
        (parts[0], parts[1])
    };

    DashboardAreas {
        header,
        input,
        queue,
        details,
        stats,
        footer,
        show_details,
        compact,
    }
}

/// Very small terminals: keep the queue and a one-line footer.
fn tiny(area: Rect) -> DashboardAreas {
    let header_h = if area.height >= 8 { 2 } else { 1 };
    let input_h = if area.height >= 16 { 4 } else { 3 };
    let footer_h = if area.height >= 6 { 1 } else { 0 };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_h),
            Constraint::Length(input_h),
            Constraint::Min(1),
            Constraint::Length(footer_h),
        ])
        .split(area);
    DashboardAreas {
        header: rows[0],
        input: rows[1],
        queue: rows[2],
        details: Rect::new(area.x, area.y, 0, 0),
        stats: Rect::new(area.x, area.y, 0, 0),
        footer: rows[3],
        show_details: false,
        compact: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_layout_splits_side_by_side() {
        let areas = compute(Rect::new(0, 0, 140, 40));
        assert!(areas.show_details);
        assert!(!areas.compact);
        assert!(areas.details.x > areas.queue.x);
        assert!(areas.details.width > 0);
    }

    #[test]
    fn narrow_layout_stacks_details_below() {
        let areas = compute(Rect::new(0, 0, 80, 34));
        assert!(areas.show_details);
        assert!(areas.details.y > areas.queue.y);
    }

    #[test]
    fn tiny_layout_hides_details_and_stats() {
        let areas = compute(Rect::new(0, 0, 40, 10));
        assert!(!areas.show_details);
        assert_eq!(areas.stats.height, 0);
        assert!(areas.compact);
    }

    #[test]
    fn areas_never_overlap_the_footer() {
        let areas = compute(Rect::new(0, 0, 120, 30));
        assert!(areas.footer.y >= areas.queue.y);
        assert!(areas.footer.y + areas.footer.height <= 30);
    }
}
