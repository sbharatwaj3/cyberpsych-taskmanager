//! Inspector drawer and modal overlays.

use super::hud::{braille, percent};
use super::{Pen, bold, fill, plain, scale};
use crate::contracts::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, BorderType, Widget};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) fn drawer(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let (optic, palette) = (view.optic, &view.palette);
    let bg = palette.building_silhouette;
    let (bright, dim) = (bold(palette.text_bright, bg), plain(palette.text_dim, bg));
    let accent = bold(palette.accent_primary, bg);

    // A destructive prompt is never shown half slid in.
    let progress = if optic.pending_flatline.is_some() {
        1.0
    } else {
        optic.drawer_progress.clamp(0.0, 1.0)
    };
    let visible = (progress * f32::from(area.height)).round() as u16;
    if visible == 0 {
        if let Some((message, _)) = &optic.status_banner {
            let text = format!(" {} ", fit_text(message, usize::from(area.width) - 4));
            let width = text.width() as u16;
            let x = area.x + (area.width - width) / 2;
            let chip = Rect::new(x, area.bottom() - 1, width, 1);
            Pen::new(buf, chip).put(&text, bold(palette.bg_sky_cool, palette.warning));
        }
        return;
    }
    let shown = Rect::new(area.x, area.bottom() - visible, area.width, visible);
    fill(buf, shown, bright);
    let row = |i: u16| Rect::new(shown.x + 1, shown.y + i, shown.width - 1, 1).intersection(shown);

    let mut rule = Rect { height: 1, ..shown };
    Pen::new(buf, rule).put(&"═".repeat(shown.width.into()), accent);
    rule.x += 2;
    Pen::new(buf, rule).put(" OPTIC SCAN ", accent);

    if let Some(target) = &optic.target {
        let tag = target
            .slot
            .map_or("[OFF GRID] ".into(), |s| format!("[{:02}] ", s + 1));
        let id = &target.identity;
        let mut pen = Pen::new(buf, row(1));
        pen.put(&tag, accent);
        let room = pen.left().saturating_sub(42).min(48);
        pen.put(&fit_text(&target.name, room), bright)
            .put("  PID ", dim)
            .put(&id.pid.to_string(), bright)
            .put("  OWNER ", dim)
            .put(
                if id.owner_id.is_some() {
                    "KNOWN"
                } else {
                    "UNKNOWN"
                },
                bright,
            );
        if id.owner_id.is_none() || id.creation_id.is_none() {
            pen.put("  ", dim)
                .put(" READ-ONLY ", bold(palette.bg_sky_cool, palette.warning));
        }

        Pen::new(buf, row(2))
            .put("CPU ", dim)
            .put(&percent(target.cpu_percent), bright)
            .put("  RAM ", dim)
            .put(&megabytes(target.memory_bytes), bright)
            .put("  DISK R ", dim)
            .put(&rate(target.disk_read_bytes_per_sec), bright)
            .put("  W ", dim)
            .put(&rate(target.disk_write_bytes_per_sec), bright);

        let mut pen = Pen::new(buf, row(3));
        pen.put("PATH ", dim);
        let path = target.exe_path.as_deref().unwrap_or("--");
        let path = fit_text(path, pen.left().saturating_sub(1));
        pen.put(&path, plain(palette.text_bright, bg));

        // One core is full scale until the process needs more than that.
        let peak = target.cpu_history.iter().copied().fold(0.0, f32::max);
        let scaled: Vec<f32> = target
            .cpu_history
            .iter()
            .map(|v| v / peak.max(100.0))
            .collect();
        let mut pen = Pen::new(buf, row(4));
        pen.put("60s ", dim)
            .put(&braille(&scaled, CPU_HISTORY_LEN / 2), accent);
        if !scaled.is_empty() {
            pen.put("  PEAK ", dim).put(&percent(Some(peak)), bright);
        }
    } else {
        Pen::new(buf, row(1)).put("NO TARGET", bright);
        Pen::new(buf, row(2)).put("Pick a billboard with j / k, or press / to search.", dim);
    }

    if let Some(request) = &optic.pending_flatline {
        let alert = bold(palette.text_bright, scale(palette.danger, 0.55));
        for i in [4, 5] {
            fill(buf, Rect::new(shown.x, shown.y + i, shown.width, 1), alert);
        }
        let mut pen = Pen::new(buf, row(4));
        pen.put("FLATLINE ", alert);
        let pid = format!(" (PID {})?", request.identity.pid);
        let room = pen.left().saturating_sub(pid.width() + 1);
        pen.put(&fit_text(&request.displayed_name, room), alert)
            .put(&pid, alert);
        Pen::new(buf, row(5))
            .put(termination_notice(request.identity.source), alert)
            .put(" ", alert)
            .put("[Y/N]", bold(palette.bg_sky_cool, palette.text_bright));
    } else if let Some((message, _)) = &optic.status_banner {
        let mut pen = Pen::new(buf, row(5));
        let message = fit_text(message, pen.left().saturating_sub(1));
        pen.put(&message, bold(palette.warning, bg));
    } else {
        let mut pen = Pen::new(buf, row(5));
        for (key, what) in [
            ("j/k", " TARGET  "),
            ("/", " FIND  "),
            ("Shift+K", " FLATLINE  "),
            ("Space", " CLOSE"),
        ] {
            pen.put(key, accent).put(what, dim);
        }
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{} MiB", bytes >> 20)
}

fn rate(bytes: Option<u64>) -> String {
    match bytes {
        None => "--".into(),
        Some(b) if b < 1_000_000 => format!("{:.0} KB/s", b as f64 / 1e3),
        Some(b) => format!("{:.1} MB/s", b as f64 / 1e6),
    }
}

pub(super) fn modals(buf: &mut Buffer, area: Rect, view: &RenderView) {
    if view.optic.fuzzy_open {
        finder(buf, area, view);
    }
    if view.optic.show_help {
        help(buf, area, view);
    }
}

/// Clears and frames a centered box, returning its inside.
fn dialog(buf: &mut Buffer, area: Rect, size: (u16, u16), title: &str, palette: &Palette) -> Rect {
    let (width, height) = (size.0.min(area.width), size.1.min(area.height));
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let bg = palette.bg_sky_cool;
    fill(buf, rect, plain(palette.text_bright, bg));
    // A wide glyph reaching under the left border would hide it.
    if rect.x > area.x {
        for y in rect.top()..rect.bottom() {
            let cell = &mut buf[(rect.x - 1, y)];
            if cell.symbol().width() > 1 {
                cell.set_char(' ');
            }
        }
    }
    let block = Block::bordered()
        .border_type(BorderType::Double)
        .border_style(plain(palette.accent_primary, bg))
        .title_style(bold(palette.text_bright, bg))
        .title(title);
    let inside = block.inner(rect);
    block.render(rect, buf);
    inside
}

fn finder(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let (optic, palette) = (view.optic, &view.palette);
    let bg = palette.bg_sky_cool;
    let size = (72.min(area.width.saturating_sub(4)), 14);
    let inside = dialog(buf, area, size, " FIND PROCESS ", palette);
    let row = |i: u16| Rect::new(inside.x, inside.y + i, inside.width, 1).intersection(inside);

    let mut pen = Pen::new(buf, row(0));
    pen.put(" / ", bold(palette.accent_primary, bg));
    // Keep the end of a long query in view, where the typing happens.
    let query = sanitize(&optic.fuzzy_query);
    let mut tail = query.as_str();
    while tail.width() + 1 > pen.left() {
        let first = tail.graphemes(true).next().map_or(tail.len(), str::len);
        tail = &tail[first..];
    }
    pen.put(tail, bold(palette.text_bright, bg))
        .put("█", plain(palette.accent_primary, bg));

    let name_width = usize::from(inside.width).saturating_sub(34);
    let columns = |name: &str, pid: &str, cpu: &str, ram: &str| {
        let pad = " ".repeat(name_width.saturating_sub(name.width()));
        format!("{name}{pad} {pid:>10} {cpu:>6} {ram:>11} ")
    };
    Pen::new(buf, row(1)).put(
        &format!("   {}", columns("NAME", "PID", "CPU", "RAM")),
        plain(palette.text_dim, bg),
    );
    if optic.fuzzy_matches.is_empty() {
        Pen::new(buf, row(2)).put("   NO MATCH", bold(palette.warning, bg));
    }
    for (i, found) in optic
        .fuzzy_matches
        .iter()
        .take(FUZZY_RESULT_LIMIT)
        .enumerate()
    {
        let line = columns(
            &fit_text(&found.name, name_width),
            &found.identity.pid.to_string(),
            &percent(found.cpu_percent),
            &megabytes(found.memory_bytes),
        );
        let (marker, style) = if i == optic.fuzzy_cursor {
            (" ▶ ", bold(bg, palette.accent_primary))
        } else {
            ("   ", plain(palette.text_bright, bg))
        };
        Pen::new(buf, row(2 + i as u16))
            .put(marker, style)
            .put(&line, style);
    }
}

fn help(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = palette.bg_sky_cool;
    let keys = [
        ("Space / Tab", "optic scan on or off"),
        ("← → / k j", "previous / next target"),
        ("/", "find any process"),
        ("Enter", "lock the highlighted match"),
        ("Shift+K", "flatline the target (asks first)"),
        ("Y / N", "answer the confirmation"),
        ("Esc", "close the top overlay"),
        ("t", "next color theme"),
        ("d", "demo mode on or off"),
        ("p", "pause or resume"),
        ("?", "this help"),
        ("q / Ctrl+C", "quit"),
    ];
    let inside = dialog(buf, area, (52, keys.len() as u16 + 2), " KEYS ", palette);
    for (i, (key, what)) in keys.into_iter().enumerate() {
        let row = Rect::new(inside.x, inside.y + i as u16, inside.width, 1);
        let pad = " ".repeat(14 - key.width());
        Pen::new(buf, row.intersection(inside))
            .put(" ", plain(bg, bg))
            .put(key, bold(palette.accent_primary, bg))
            .put(&pad, plain(bg, bg))
            .put(what, plain(palette.text_bright, bg));
    }
}
