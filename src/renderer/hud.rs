//! Header, footer and city border: the parts that must stay steady and readable.

use super::{Pen, bold, fill, mix, plain};
use crate::contracts::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, BorderType, Widget};
use unicode_width::UnicodeWidthStr;

const MIN_WAVE: usize = 6;

pub(super) fn too_small(buf: &mut Buffer, area: Rect, palette: &Palette) {
    let bg = palette.bg_sky_cool;
    fill(buf, area, plain(palette.text_bright, bg));
    let size = format!("{}x{}, needs 60x16", area.width, area.height);
    let lines = [
        ("q quits", palette.accent_primary),
        (size.as_str(), palette.text_bright),
        ("TERMINAL TOO SMALL", palette.warning),
    ];
    // Bottom up, so the way out is the last thing to be lost.
    let count = lines.len().min(area.height.into());
    let bottom = area.y + (area.height + count as u16) / 2;
    for (i, (text, color)) in lines.into_iter().take(count).enumerate() {
        let pad = area.width.saturating_sub(text.width() as u16) / 2;
        let row = Rect::new(area.x + pad, bottom - 1 - i as u16, area.width - pad, 1);
        Pen::new(buf, row).put(text, bold(color, bg));
    }
}

pub(super) fn tier_color(tier: PsychosisTier, palette: &Palette) -> Color {
    match tier {
        PsychosisTier::Baseline => palette.accent_primary,
        PsychosisTier::Overclocked | PsychosisTier::SignalBleed => palette.warning,
        PsychosisTier::NeuralOverload => palette.danger,
    }
}

pub(super) fn border(buf: &mut Buffer, frame: Rect, view: &RenderView) {
    let palette = &view.palette;
    let color = match view.city.psychosis.tier {
        PsychosisTier::Baseline => mix(palette.building_edge, palette.accent_primary, 0.3),
        _ => palette.warning,
    };
    Block::bordered()
        .border_type(BorderType::Double)
        .border_style(plain(color, palette.bg_sky_cool))
        .render(frame, buf);
}

/// The last `cells * 2` values (0..=1, newest at the right edge) as Braille columns.
pub(super) fn braille(values: &[f32], cells: usize) -> String {
    // Dots filled from the bottom, for the left and right column of one character.
    const LEFT: [u32; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0x00, 0x80, 0xA0, 0xB0, 0xB8];
    let recent = &values[values.len().saturating_sub(cells * 2)..];
    let missing = cells * 2 - recent.len();
    let dots = |i: usize| {
        i.checked_sub(missing).map_or(0, |i| {
            (recent[i].clamp(0.0, 1.0) * 4.0).ceil().max(1.0) as usize
        })
    };
    (0..cells)
        .filter_map(|c| char::from_u32(0x2800 + LEFT[dots(c * 2)] + RIGHT[dots(c * 2 + 1)]))
        .collect()
}

pub(super) fn header(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = palette.bg_sky_cool;
    let (bright, dim) = (plain(palette.text_bright, bg), plain(palette.text_dim, bg));
    fill(buf, area, bright);
    let row = |i: u16| Rect::new(area.x, area.y + i, area.width, 1);
    let psychosis = &view.city.psychosis;
    let alarm = tier_color(psychosis.tier, palette);

    // Row 0: title, source, states on the left; tier badge on the right.
    let (level, tier) = match psychosis.tier {
        PsychosisTier::Baseline => (0, "BASELINE"),
        PsychosisTier::Overclocked => (1, "OVERCLOCKED"),
        PsychosisTier::SignalBleed => (2, "SIGNAL BLEED"),
        PsychosisTier::NeuralOverload => (3, "NEURAL OVERLOAD"),
    };
    let badge = format!(" T{level} {tier} {:.2} ", psychosis.index);
    let badge_style = if level == 0 {
        bold(palette.text_bright, palette.building_edge)
    } else {
        bold(bg, alarm)
    };
    let mut left = row(0);
    left.width = area.width.saturating_sub(badge.width() as u16);
    let badge_row = Rect::new(left.right(), area.y, badge.width() as u16, 1);
    Pen::new(buf, badge_row).put(&badge, badge_style);

    let phase = match view.status.phase {
        SamplePhase::Warmup => " WARMUP ",
        SamplePhase::Fresh => "",
        SamplePhase::Stale => " STALE ",
    };
    let paused = if view.status.paused { " PAUSED " } else { "" };
    let mut pen = Pen::new(buf, left);
    pen.put(" CYBERPSYCH ", bold(bg, palette.accent_primary));
    // States matter more than the full source label, so the label gives way.
    let room = pen.left().saturating_sub(phase.len() + paused.len() + 2);
    pen.put(" ", bright)
        .put(&fit_text(view.status.label, room), bright)
        .put(" ", bright);
    let phase_color = if view.status.phase == SamplePhase::Stale {
        palette.danger
    } else {
        palette.warning
    };
    pen.put(phase, bold(bg, phase_color))
        .put(paused, bold(bg, palette.text_bright));

    // Row 1: breach details (or the theme name) and the neural-load waveform.
    let mut pen = Pen::new(buf, row(1));
    pen.end = pen.end.saturating_sub(1);
    pen.put(" ", dim);
    if let Some(reason) = &psychosis.breach_reason {
        let suspect = match &psychosis.suggestion {
            Some((_, name)) if psychosis.tier == PsychosisTier::NeuralOverload => Some(name),
            _ => None,
        };
        pen.put("// BREACH // ", bold(alarm, bg));
        let room = pen.left().saturating_sub(MIN_WAVE + 1);
        let reserved = if suspect.is_some() {
            "  INSPECT: ".len() + 8
        } else {
            0
        };
        pen.put(
            &fit_text(reason, room.saturating_sub(reserved)),
            bold(palette.text_bright, bg),
        );
        if let Some(name) = suspect {
            pen.put("  INSPECT: ", plain(palette.warning, bg));
            let room = pen.left().saturating_sub(MIN_WAVE + 1).min(24);
            pen.put(&fit_text(name, room), bold(palette.text_bright, bg));
        }
    } else {
        pen.put(palette.name, dim);
    }
    pen.put(" ", dim);
    let cells = pen.left().min(NEURAL_HISTORY_LEN / 2);
    let label = "NEURAL LOAD ";
    let gap = pen.left() - cells;
    if gap > label.len() + 1 {
        pen.x += (gap - label.len()) as u16;
        pen.put(label, dim);
    } else {
        pen.x += gap as u16;
    }
    pen.put(&braille(&psychosis.neural_history, cells), plain(alarm, bg));
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 30) as f64
}

pub(super) fn percent(value: Option<f32>) -> String {
    value.map_or("--".into(), |v| format!("{v:.0}%"))
}

pub(super) fn footer(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = palette.bg_sky_cool;
    fill(buf, area, plain(palette.text_bright, bg));

    let snap = view.snapshot;
    let wide = area.width >= 100;
    // `None` in either half makes the sum unavailable, not a smaller number.
    let sum = |a: Option<u64>, b: Option<u64>| Some(a? as f64 + b? as f64);
    let rate = |value: Option<f64>, unit: f64, digits: usize, name: &str| {
        value.map_or("--".into(), |v| format!("{:.digits$} {name}", v / unit))
    };
    let memory = |used: u64, total: u64| {
        if wide {
            format!("{:.1}/{:.1} GiB", gib(used), gib(total))
        } else {
            format!("{:.1} GiB", gib(used))
        }
    };
    let thermal = snap.and_then(SystemSnapshot::thermal);
    let vram = snap.and_then(|s| s.gpu.as_ref()?.vram_bytes);

    // Left to right on screen; the number is the priority, lowest kept longest.
    let fields: [(u8, &str, String); 12] = [
        (0, "CPU", percent(snap.and_then(|s| s.cpu_total_percent))),
        (
            1,
            "RAM",
            snap.filter(|s| s.ram_total_bytes > 0)
                .map_or("--".into(), |s| memory(s.ram_used_bytes, s.ram_total_bytes)),
        ),
        (
            2,
            match thermal {
                None => "TEMP",
                Some(t) if t.is_proxy => "PROXY",
                Some(_) => "GPU",
            },
            thermal.map_or("--".into(), |t| format!("{:.0}°C", t.celsius)),
        ),
        (7, "VRAM", vram.map_or(String::new(), |(u, t)| memory(u, t))),
        (
            3,
            "NET",
            rate(
                snap.and_then(|s| sum(s.net_rx_bytes_per_sec, s.net_tx_bytes_per_sec)),
                1e3,
                0,
                "KB/s",
            ),
        ),
        (
            4,
            "DISK",
            rate(
                snap.and_then(|s| sum(s.disk_read_bytes_per_sec, s.disk_write_bytes_per_sec)),
                1e6,
                1,
                "MB/s",
            ),
        ),
        (5, "?", "HELP".into()),
        (8, "SPACE", "SCAN".into()),
        (9, "/", "FIND".into()),
        (10, "t", "THEME".into()),
        (11, "d", "DEMO".into()),
        (6, "q", "QUIT".into()),
    ];
    let width = |f: &(u8, &str, String)| f.1.width() + f.2.width() + 3;
    let mut room = usize::from(area.width);
    let mut keep = [false; 12];
    for priority in 0..12 {
        for (i, field) in fields.iter().enumerate() {
            if field.0 == priority && !field.2.is_empty() && width(field) <= room {
                room -= width(field);
                keep[i] = true;
            }
        }
    }
    let mut pen = Pen::new(buf, area);
    for (field, _) in fields.iter().zip(keep).filter(|(_, keep)| *keep) {
        let is_hint = field.0 == 5 || field.0 == 6 || field.0 >= 8;
        let (label, value): (Style, Style) = if is_hint {
            (
                bold(palette.accent_primary, bg),
                plain(palette.text_dim, bg),
            )
        } else {
            (plain(palette.text_dim, bg), bold(palette.text_bright, bg))
        };
        // Hints sit against the right edge, away from the readings.
        if is_hint {
            pen.x += std::mem::take(&mut room) as u16;
        }
        pen.put(" ", value)
            .put(field.1, label)
            .put(" ", value)
            .put(&field.2, value)
            .put(" ", value);
    }
}
