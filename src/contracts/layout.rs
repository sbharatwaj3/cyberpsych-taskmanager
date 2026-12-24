//! Screen geometry shared by the application (city size) and the renderer (drawing).

use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    /// 80x24 and above: bordered canvas.
    Full,
    /// 60x16 up to Full: no border.
    Compact,
    /// Resize message only. Confirmations must be cancelled.
    TooSmall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenLayout {
    pub mode: LayoutMode,
    /// Two rows.
    pub header: Rect,
    /// Border box in Full mode; equals `city` in Compact mode.
    pub city_frame: Rect,
    /// The only region visual effects may touch.
    pub city: Rect,
    /// Six rows directly above the footer, overlaying the city.
    pub drawer: Rect,
    /// One row.
    pub footer: Rect,
}

pub fn screen_layout(area: Rect) -> ScreenLayout {
    let mode = if area.width >= 80 && area.height >= 24 {
        LayoutMode::Full
    } else if area.width >= 60 && area.height >= 16 {
        LayoutMode::Compact
    } else {
        let none = Rect::new(area.x, area.y, 0, 0);
        return ScreenLayout {
            mode: LayoutMode::TooSmall,
            header: none,
            city_frame: none,
            city: none,
            drawer: none,
            footer: none,
        };
    };
    let row = |offset: u16, height: u16| Rect::new(area.x, area.y + offset, area.width, height);
    let city_frame = row(2, area.height - 3);
    let city = match mode {
        LayoutMode::Full => Rect::new(
            city_frame.x + 1,
            city_frame.y + 1,
            city_frame.width - 2,
            city_frame.height - 2,
        ),
        _ => city_frame,
    };
    ScreenLayout {
        mode,
        header: row(0, 2),
        city_frame,
        city,
        drawer: row(area.height - 7, 6),
        footer: row(area.height - 1, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_switch_at_the_documented_sizes() {
        let mode = |w, h| screen_layout(Rect::new(0, 0, w, h)).mode;
        assert_eq!(mode(80, 24), LayoutMode::Full);
        assert_eq!(mode(79, 24), LayoutMode::Compact);
        assert_eq!(mode(80, 23), LayoutMode::Compact);
        assert_eq!(mode(60, 16), LayoutMode::Compact);
        assert_eq!(mode(59, 16), LayoutMode::TooSmall);
        assert_eq!(mode(60, 15), LayoutMode::TooSmall);
        assert_eq!(mode(0, 0), LayoutMode::TooSmall);
    }

    #[test]
    fn regions_stay_inside_the_screen() {
        for (w, h) in [(60, 16), (80, 24), (160, 48), (200, 60)] {
            let area = Rect::new(0, 0, w, h);
            let l = screen_layout(area);
            for r in [l.header, l.city_frame, l.city, l.drawer, l.footer] {
                assert_eq!(area.intersection(r), r, "{w}x{h}");
            }
            assert_eq!(l.drawer.bottom(), l.footer.y);
        }
    }
}
