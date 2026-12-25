//! The signs over the towers: name and reading, always legible.

use super::{Pen, bold, mix, scale};
use crate::contracts::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use unicode_width::UnicodeWidthStr;

/// Two rows directly above the roof, as wide as the text.
pub(super) fn sign_rect(area: Rect, t: &Tower) -> Option<Rect> {
    let text = t.name.width().max(t.reading.width()) as u16 + 2;
    let width = text.min(t.sign_width).min(area.width);
    if width < 4 || area.height < 3 {
        return None;
    }
    let ground = f32::from(waterline(area.height));
    let roof = ((ground - t.height_px.round()) / 2.0).max(0.0) as u16;
    let y = roof.saturating_sub(2).min(area.height - 2);
    let middle = t.x + t.width / 2;
    let x = middle.saturating_sub(width / 2).min(area.width - width);
    Some(Rect::new(area.x + x, area.y + y, width, 2))
}

pub(super) fn draw(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let area = area.intersection(buf.area);
    let selected = super::canvas::selected_tower(view).map(|t| t.slot);
    for t in &view.city.towers {
        if let Some(rect) = sign_rect(area, t) {
            sign(buf, rect, t, selected == Some(t.slot), view);
        }
    }
}

fn sign(buf: &mut Buffer, rect: Rect, t: &Tower, is_selected: bool, view: &RenderView) {
    let palette = &view.palette;
    let hue = APP_COLORS[t.slot % TOWER_COUNT];
    let is_dark = t.blackout_remaining_ms > 0;
    for pos in rect.positions() {
        let cell = &mut buf[pos];
        // Smoked glass: the city still shows through a little.
        let glass = mix(palette.panel, cell.bg, 0.14);
        cell.reset();
        cell.set_bg(if is_selected { scale(hue, 0.42) } else { glass });
    }
    let reading = if is_dark { "Ended" } else { &t.reading };
    let color = if is_dark {
        palette.text_dim
    } else if t.is_spiking {
        mix(palette.danger, palette.text_bright, 0.55)
    } else {
        mix(hue, palette.text_bright, 0.55)
    };
    for (row, text, color) in [(0, &*t.name, palette.text_bright), (1, reading, color)] {
        let text = fit_text(text, usize::from(rect.width) - 1);
        let pad = rect.width.saturating_sub(text.width() as u16) / 2;
        let line = Rect::new(rect.x + pad, rect.y + row, rect.width - pad, 1);
        let bg = buf[(rect.x, rect.y + row)].bg;
        Pen::new(buf, line).put(&text, bold(color, bg));
    }
}

pub(super) fn blackout_panel(palette: &Palette) -> Color {
    scale(palette.building_silhouette, 0.5)
}
