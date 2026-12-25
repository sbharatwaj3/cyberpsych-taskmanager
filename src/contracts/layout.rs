//! Screen geometry shared by the application (sizes, mouse) and the renderer (drawing).

use super::{Metric, UserAction};
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    Normal,
    /// Below 60x16: resize message only. Confirmations must be cancelled.
    TooSmall,
}

/// What the middle of the screen shows. The `v` key cycles through these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    Split,
    List,
    City,
}

impl ViewMode {
    pub fn next(self) -> Self {
        match self {
            Self::Split => Self::List,
            Self::List => Self::City,
            Self::City => Self::Split,
        }
    }
}

/// Regions top to bottom. One that is not shown has no rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenLayout {
    pub mode: LayoutMode,
    pub header: Rect,
    /// The one-sentence answer to "what is slowing my machine down".
    pub summary: Rect,
    /// The only region visual effects may touch.
    pub city: Rect,
    /// Totals: a line of readings, then graph rows if there is room.
    pub meters: Rect,
    /// Column titles, then one row per app or process.
    pub table: Rect,
    /// The selected app, beside the list on wide screens.
    pub detail: Rect,
    pub footer: Rect,
}

pub fn screen_layout(area: Rect, view: ViewMode) -> ScreenLayout {
    let none = Rect::new(area.x, area.y, 0, 0);
    if area.width < 60 || area.height < 16 {
        return ScreenLayout {
            mode: LayoutMode::TooSmall,
            header: none,
            summary: none,
            city: none,
            meters: none,
            table: none,
            detail: none,
            footer: none,
        };
    }
    let meter_rows = match area.height {
        34.. => 3,
        22.. => 2,
        _ => 1,
    };
    let free = area.height - 3 - meter_rows;
    let city_rows = match view {
        ViewMode::Split if area.height >= 50 => free / 2,
        ViewMode::Split => free * 9 / 20,
        ViewMode::List => 0,
        ViewMode::City => free,
    };
    let mut y = area.y;
    let mut take = |height: u16| {
        let row = Rect::new(area.x, y, area.width, height);
        y += height;
        row
    };
    let header = take(1);
    let summary = take(1);
    let city = take(city_rows);
    let meters = take(meter_rows);
    let mut table = take(free - city_rows);
    let footer = take(1);
    let mut detail = none;
    if area.width >= 124 && table.height > 0 {
        let width = (area.width * 2 / 5).min(92);
        table.width -= width;
        detail = Rect::new(table.right(), table.y, width, table.height);
    }
    ScreenLayout {
        mode: LayoutMode::Normal,
        header,
        summary,
        city,
        meters,
        table,
        detail,
        footer,
    }
}

/// `(column, x, width)`; the name takes everything to the left of the first.
pub fn table_columns(table: Rect) -> [(Metric, u16, u16); 4] {
    let mut x = table.right().saturating_sub(1);
    let mut columns = [
        (Metric::Cpu, 0, 9),
        (Metric::Memory, 0, 10),
        (Metric::Gpu, 0, 8),
        (Metric::Io, 0, 12),
    ];
    for (_, at, width) in columns.iter_mut().rev() {
        x = x.saturating_sub(*width);
        *at = x;
    }
    columns
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    pub x: u16,
    pub width: u16,
    pub key: &'static str,
    pub label: &'static str,
    pub action: Option<UserAction>,
}

/// Key hints of the footer, which are also buttons. The least important go first when it is
/// narrow.
pub fn footer_hints(footer: Rect) -> Vec<Hint> {
    use UserAction::*;
    let all = [
        (2, "↑↓", "Select", None),
        (3, "Enter", "Open", Some(ToggleExpand)),
        (0, "Del", "End task", Some(AskEndTask)),
        (4, "/", "Search", Some(OpenFilter)),
        (5, "s", "Sort", Some(NextSort)),
        (6, "v", "View", Some(NextView)),
        (7, "t", "Colors", Some(CycleTheme)),
        (8, "d", "Demo", Some(ToggleDemoMode)),
        (1, "?", "Help", Some(ToggleHelp)),
        (1, "q", "Quit", Some(Quit)),
    ];
    let width = |key: &str, label: &str| (key.width() + label.width() + 3) as u16;
    let mut limit = 9;
    let total = |limit| -> u16 {
        let kept = all.iter().filter(|h| h.0 < limit);
        kept.map(|h| width(h.1, h.2)).sum()
    };
    while limit > 0 && total(limit) > footer.width {
        limit -= 1;
    }
    let mut x = footer.x;
    all.into_iter()
        .filter(|h| h.0 < limit)
        .map(|(_, key, label, action)| {
            let hint = Hint {
                x,
                width: width(key, label),
                key,
                label,
                action,
            };
            x += hint.width;
            hint
        })
        .collect()
}

/// The question box and its `End task` and `Cancel` buttons.
pub fn confirm_layout(area: Rect) -> [Rect; 3] {
    let (width, height) = (area.width.min(58), area.height.min(7));
    let dialog = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let y = dialog.bottom().saturating_sub(2);
    [
        dialog,
        Rect::new(dialog.x + 3, y, 14, 1),
        Rect::new(dialog.x + 19, y, 12, 1),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_tile_the_screen_in_every_view() {
        for (w, h) in [(60, 16), (80, 24), (120, 30), (160, 48), (280, 73)] {
            for view in [ViewMode::Split, ViewMode::List, ViewMode::City] {
                let area = Rect::new(0, 0, w, h);
                let l = screen_layout(area, view);
                let rows = [l.header, l.summary, l.city, l.meters, l.table, l.footer];
                let mut y = 0;
                for r in rows {
                    assert_eq!(r.y, y, "{w}x{h} {view:?}");
                    y += r.height;
                }
                assert_eq!(y, h);
                assert_eq!(l.table.width + l.detail.width, w);
                assert_eq!(l.city.height == 0, view == ViewMode::List);
                assert_eq!(l.table.height == 0, view == ViewMode::City);
            }
        }
        for (w, h) in [(59, 16), (60, 15), (0, 0)] {
            let l = screen_layout(Rect::new(0, 0, w, h), ViewMode::Split);
            assert_eq!(l.mode, LayoutMode::TooSmall);
        }
    }

    #[test]
    fn end_task_help_and_quit_fit_every_width() {
        for w in 60..300 {
            let hints = footer_hints(Rect::new(0, 0, w, 1));
            assert!(hints.last().is_some_and(|h| h.x + h.width <= w));
            for key in ["Del", "?", "q"] {
                assert!(hints.iter().any(|h| h.key == key), "{key} at {w}");
            }
        }
    }

    #[test]
    fn columns_leave_room_for_names() {
        for w in [60, 80, 160] {
            let columns = table_columns(Rect::new(0, 0, w, 9));
            assert!(columns[0].1 >= 20);
            assert!(columns.windows(2).all(|c| c[0].1 + c[0].2 == c[1].1));
        }
    }
}
