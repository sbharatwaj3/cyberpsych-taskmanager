//! Rooftop billboards and the targeting reticle.

use super::{Pen, TICK_MS, bold, fill, mix, plain, scale};
use crate::contracts::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use unicode_width::UnicodeWidthStr;

/// Two rows directly above the roof: the text, then the load tube.
pub(super) fn sign_rect(area: Rect, b: &Building) -> Option<Rect> {
    if b.billboard.is_none() || b.x >= area.width || area.height < 3 {
        return None;
    }
    let roof = (area.height * 2).saturating_sub(b.height_px) / 2;
    let row = roof.saturating_sub(2).min(area.height - 3);
    let width = b.width.min(area.width - b.x);
    (width > 0).then(|| Rect::new(area.x + b.x, area.y + row, width, 2))
}

pub(super) fn draw(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let area = area.intersection(buf.area);
    for b in &view.city.buildings {
        if let (Some(rect), Some(board)) = (sign_rect(area, b), &b.billboard) {
            sign(buf, rect, board, view);
        }
    }
    let palette = &view.palette;
    if let Some(target) = &view.optic.target {
        if let Some(rect) = target.slot.and_then(|slot| reticle(area, slot, view)) {
            brackets(buf, area, rect, palette.text_bright);
        }
    } else if let Some((identity, _)) = &view.city.psychosis.suggestion
        && view.city.psychosis.tier >= PsychosisTier::SignalBleed
    {
        let suspect = view.city.buildings.iter().find(|b| {
            b.billboard
                .as_ref()
                .is_some_and(|board| board.identity == *identity)
        });
        if let Some(rect) = suspect.and_then(|b| sign_rect(area, b)) {
            brackets(buf, area, rect, palette.warning);
        }
    }
}

fn sign(buf: &mut Buffer, rect: Rect, board: &Billboard, view: &RenderView) {
    let palette = &view.palette;
    let dark = blackout_panel(palette);
    if board.blackout_remaining_ms > 0 {
        fill(buf, rect, plain(palette.text_dim, dark));
        // With motion on, the glitch pass covers the dead sign in static instead.
        if view.reduced_motion {
            centered(buf, row(rect, 0), "OFFLINE", bold(palette.text_dim, dark));
        }
        return;
    }
    let (tube, panel, load_color) = if board.is_spiking {
        let alternate = !view.reduced_motion && view.city.elapsed_ms / TICK_MS % 2 == 1;
        let (tube, strength) = if alternate {
            (palette.accent_secondary, 0.32)
        } else {
            (palette.danger, 0.55)
        };
        (tube, scale(tube, strength), palette.text_bright)
    } else {
        let tube = palette.accent_primary;
        (
            tube,
            mix(palette.building_silhouette, tube, 0.1),
            mix(tube, palette.text_bright, 0.35),
        )
    };
    fill(buf, rect, plain(palette.text_bright, panel));

    let width = usize::from(rect.width);
    // Loads are placeholders until the first rates arrive.
    let measured = view.status.phase != SamplePhase::Warmup;
    let load = if measured {
        format!(" {:.0}%", board.load_percent)
    } else {
        String::new()
    };
    // Only the name is ever shortened.
    let name = fit_text(&board.label, width.saturating_sub(load.width()));
    let used = name.width() + load.width();
    let mut top = row(rect, 0);
    top.x += (width.saturating_sub(used) / 2) as u16;
    top.width = rect.right() - top.x;
    Pen::new(buf, top)
        .put(&name, bold(palette.text_bright, panel))
        .put(&load, bold(load_color, panel));

    let lit = if measured {
        (board.load_percent / 100.0 * width as f32).ceil() as usize
    } else {
        0
    };
    let unlit = mix(panel, tube, 0.3);
    for (i, pos) in row(rect, 1).positions().enumerate() {
        buf[pos]
            .set_char('▀')
            .set_fg(if i < lit { tube } else { unlit });
    }
    if view.optic.active {
        let targeted = view
            .optic
            .target
            .as_ref()
            .is_some_and(|t| t.slot == Some(board.slot_index));
        let style = if targeted {
            bold(palette.bg_sky_cool, palette.text_bright)
        } else {
            bold(palette.text_bright, palette.bg_sky_cool)
        };
        let tag = format!("[{:02}]", board.slot_index + 1);
        centered(buf, row(rect, 1), &tag, style);
    }
}

pub(super) fn blackout_panel(palette: &Palette) -> Color {
    scale(palette.building_silhouette, 0.5)
}

fn row(rect: Rect, offset: u16) -> Rect {
    Rect::new(rect.x, rect.y + offset, rect.width, 1)
}

fn centered(buf: &mut Buffer, mut row: Rect, text: &str, style: ratatui::style::Style) {
    let pad = row.width.saturating_sub(text.width() as u16) / 2;
    row.x += pad;
    row.width -= pad;
    Pen::new(buf, row).put(text, style);
}

fn reticle(area: Rect, slot: usize, view: &RenderView) -> Option<Rect> {
    let find = |slot: usize| {
        view.city
            .buildings
            .iter()
            .find(|b| b.billboard.as_ref().is_some_and(|s| s.slot_index == slot))
            .and_then(|b| sign_rect(area, b))
    };
    let to = find(slot)?;
    let from = view.optic.reticle_from_slot.and_then(find).unwrap_or(to);
    let t = if view.reduced_motion {
        1.0
    } else {
        // Ease out: leave fast, settle gently.
        1.0 - (1.0 - view.optic.reticle_progress.clamp(0.0, 1.0)).powi(2)
    };
    let lerp = |a: u16, b: u16| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u16;
    Some(Rect::new(
        lerp(from.x, to.x),
        lerp(from.y, to.y),
        lerp(from.width, to.width),
        2,
    ))
}

/// Corners one cell outside `rect`, pulled in at the canvas edge but never over the sign.
fn brackets(buf: &mut Buffer, area: Rect, rect: Rect, color: Color) {
    let left = rect.x.saturating_sub(1).max(area.x);
    let right = rect.right().min(area.right() - 1);
    let top = rect.y.saturating_sub(1).max(area.y);
    let bottom = rect.bottom().min(area.bottom() - 1);
    let mut mark = |x: u16, y: u16, symbol: char| {
        if !rect.contains((x, y).into()) {
            buf[(x, y)].set_char(symbol).set_fg(color);
        }
    };
    mark(left, top, '┏');
    mark(right, top, '┓');
    mark(left, bottom, '┗');
    mark(right, bottom, '┛');
    for y in rect.y..rect.bottom() {
        mark(left, y, '┃');
        mark(right, y, '┃');
    }
    if top < rect.y && right - left > 5 {
        for (x, y) in [
            (left + 1, top),
            (right - 1, top),
            (left + 1, bottom),
            (right - 1, bottom),
        ] {
            mark(x, y, '━');
        }
    }
}
