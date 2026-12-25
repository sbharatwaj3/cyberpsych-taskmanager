//! Post-process effects, confined to the city canvas.

use super::{TICK_MS, canvas, mix, signs};
use crate::contracts::*;
use rand::{Rng, SeedableRng, seq::SliceRandom};
use rand_chacha::ChaCha8Rng;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

pub(super) fn apply(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let area = area.intersection(buf.area);
    if area.is_empty() || view.reduced_motion {
        return;
    }
    let (city, palette) = (view.city, &view.palette);
    let rng = &mut ChaCha8Rng::seed_from_u64(city.elapsed_ms / TICK_MS);
    let tier = city.psychosis.tier;

    if tier >= PsychosisTier::SignalBleed {
        // Attempts, not hits: most land on buildings and are skipped.
        let spacing = if tier == PsychosisTier::NeuralOverload {
            90
        } else {
            220
        };
        let scatter = area.area() as usize / spacing;
        corrupt_sky(buf, area, view, rng, scatter);
    }
    match tier {
        PsychosisTier::Baseline | PsychosisTier::Overclocked => {}
        PsychosisTier::SignalBleed => {
            for _ in 0..rng.gen_range(1..=2) {
                let row = rng.gen_range(0..area.height);
                shear(buf, area, city, row, shift(rng, 2));
            }
        }
        PsychosisTier::NeuralOverload => {
            for _ in 0..rng.gen_range(2..=3) {
                let first = rng.gen_range(0..area.height);
                let by = shift(rng, 3);
                for row in first..(first + rng.gen_range(2..=3)).min(area.height) {
                    shear(buf, area, city, row, by);
                }
            }
            for _ in 0..usize::from(area.height / 2) {
                let y = area.y + rng.gen_range(0..area.height);
                let x = area.x + rng.gen_range(0..area.width);
                let end = (x + rng.gen_range(4..=area.width / 5 + 4)).min(area.right());
                for x in x..end {
                    let cell = &mut buf[(x, y)];
                    cell.set_fg(mix(cell.fg, palette.danger, 0.55));
                }
            }
        }
    }
    // Last, so a dead sign reads as static whatever else happened to its row.
    for t in city.towers.iter().filter(|t| t.blackout_remaining_ms > 0) {
        if let Some(rect) = signs::sign_rect(area, t) {
            for pos in rect.positions() {
                let noise = [' ', '░', '░', '▒', '▓'].choose(rng).copied();
                let panel = signs::blackout_panel(palette);
                buf[pos]
                    .set_char(noise.unwrap_or(' '))
                    .set_fg(mix(panel, palette.text_bright, rng.gen_range(0.15..0.6)))
                    .set_bg(panel);
            }
        }
    }
}

fn shift(rng: &mut ChaCha8Rng, max: i32) -> i32 {
    let cells = rng.gen_range(1..=max);
    if rng.gen_bool(0.5) { cells } else { -cells }
}

/// Rotates one canvas row sideways, unless a sign is on it: those stay readable.
fn shear(buf: &mut Buffer, area: Rect, city: &CityState, row: u16, by: i32) {
    let y = area.y + row;
    let mut signs = city.towers.iter().filter_map(|t| signs::sign_rect(area, t));
    if signs.any(|r| (r.top()..r.bottom()).contains(&y)) {
        return;
    }
    let start = buf.index_of(area.x, area.y + row);
    let line = &mut buf.content[start..start + usize::from(area.width)];
    let cells = by.unsigned_abs() as usize % line.len();
    if by > 0 {
        line.rotate_right(cells);
    } else {
        line.rotate_left(cells);
    }
    // A wide glyph cut by the edge would spill into the border.
    if let Some(last) = line.last_mut()
        && last.symbol().width() > 1
    {
        last.set_char(' ');
    }
}

fn corrupt_sky(
    buf: &mut Buffer,
    area: Rect,
    view: &RenderView,
    rng: &mut ChaCha8Rng,
    count: usize,
) {
    let boards: Vec<Rect> = view
        .city
        .towers
        .iter()
        .filter_map(|t| signs::sign_rect(area, t))
        .collect();
    for _ in 0..count {
        let text = ["0xFA", "░", "▓", "╳"].choose(rng).copied().unwrap_or("╳");
        let width = text.width() as u16;
        let x = rng.gen_range(0..area.width);
        let y = rng.gen_range(0..area.height);
        let spot = Rect::new(area.x + x, area.y + y, width, 1);
        let is_sky = spot.right() <= area.right()
            && !boards.iter().any(|r| r.intersects(spot))
            && spot.positions().all(|p| canvas::is_plain(buf, p.x, p.y));
        if is_sky {
            for (pos, symbol) in spot.positions().zip(text.chars()) {
                let cell = &mut buf[pos];
                cell.fg = mix(cell.bg, view.palette.accent_secondary, 0.7);
                cell.set_char(symbol);
            }
        }
    }
}
