//! Everything with text around the city: the header, totals, task list and details. These
//! stay steady and readable whatever the city does.

use super::{Pen, bold, fill, mix, plain, scale};
use crate::contracts::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use unicode_width::UnicodeWidthStr;

/// Room for names before the bars start.
const NAME_COLUMNS: usize = 40;

pub(super) fn too_small(buf: &mut Buffer, area: Rect, palette: &Palette) {
    let bg = palette.panel;
    fill(buf, area, plain(palette.text_bright, bg));
    let size = format!("{}x{}, needs 60x16", area.width, area.height);
    let lines = [
        ("q quits", palette.accent_primary),
        (size.as_str(), palette.text_bright),
        ("Window too small", palette.warning),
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

fn load_state(tier: PsychosisTier, palette: &Palette) -> (&'static str, Color) {
    match tier {
        PsychosisTier::Baseline => ("Calm", palette.accent_primary),
        PsychosisTier::Overclocked => ("Busy", palette.warning),
        PsychosisTier::SignalBleed => ("Heavy load", palette.glow_hot),
        PsychosisTier::NeuralOverload => ("Overloaded", palette.danger),
    }
}

pub(super) fn header(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = palette.panel;
    let (bright, dim) = (plain(palette.text_bright, bg), plain(palette.text_dim, bg));
    fill(buf, area, bright);

    let (state, color) = load_state(view.city.psychosis.tier, palette);
    let right = format!(" {state} ");
    let mut badge = area;
    badge.x = area.right().saturating_sub(right.len() as u16);
    badge.width = area.right() - badge.x;
    let is_known = view.snapshot.is_some();
    if is_known {
        Pen::new(buf, badge).put(&right, bold(palette.panel, color));
    }

    let mut left = area;
    left.width = badge.x - area.x;
    let mut pen = Pen::new(buf, left);
    pen.put(" CYBERTASK ", bold(palette.panel, palette.accent_primary))
        .put(" ", bright)
        .put(view.status.label, bright);
    let chip = |text: &str, color| (format!(" {text} "), bold(palette.panel, color));
    if view.status.phase == SamplePhase::Stale {
        let (text, style) = chip("Not updating", palette.danger);
        pen.put("  ", dim).put(&text, style);
    }
    if view.status.paused {
        let (text, style) = chip("Paused", palette.text_bright);
        pen.put("  ", dim).put(&text, style);
    }
    if let Some(thermal) = view.snapshot.and_then(SystemSnapshot::thermal) {
        let about = if thermal.is_proxy { "about " } else { "" };
        let text = format!("{about}{:.0}°C  ", thermal.celsius);
        if pen.left() > text.width() + 2 {
            pen.x = pen.end - text.width() as u16;
            pen.put(&text, dim);
        }
    }
}

pub(super) fn summary(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = palette.panel;
    fill(buf, area, plain(palette.text_bright, bg));
    let (_, color) = load_state(view.city.psychosis.tier, palette);
    let text = match (view.status.phase, view.snapshot) {
        (SamplePhase::Stale, _) => "No answer from the system. Trying again...",
        (_, None) if view.status.kind == SourceKind::Demo => "Starting the demo...",
        (_, None) => "Connecting. The first reading takes a few seconds.",
        _ => view.tasks.summary.as_str(),
    };
    let mut pen = Pen::new(buf, area);
    pen.put(" ● ", plain(color, bg));
    let text = fit_text(text, pen.left());
    pen.put(&text, bold(palette.text_bright, bg));
}

/// Filled graph of values in 0..=1, one string per row from the top. The full width is one
/// minute, with now at the right edge.
fn graph(values: &[Option<f32>], columns: usize, rows: usize) -> Vec<String> {
    // Dots filled from the bottom, for the left and right half of one character.
    const LEFT: [u32; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0x00, 0x80, 0xA0, 0xB0, 0xB8];
    let missing = HISTORY_LEN.saturating_sub(values.len());
    let dots = |i: usize, row: usize| {
        let at = i * HISTORY_LEN / (columns * 2);
        let value = at.checked_sub(missing).and_then(|at| *values.get(at)?);
        value.map_or(0, |v| {
            // A measured zero still shows as a line along the bottom.
            let filled = (v.clamp(0.0, 1.0) * (rows * 4) as f32).ceil().max(1.0) as usize;
            filled.saturating_sub((rows - 1 - row) * 4).min(4)
        })
    };
    (0..rows)
        .map(|row| {
            (0..columns)
                .filter_map(|c| {
                    char::from_u32(0x2800 + LEFT[dots(c * 2, row)] + RIGHT[dots(c * 2 + 1, row)])
                })
                .collect()
        })
        .collect()
}

/// Scales rates to the highest recent one, so quiet times still show a shape.
fn relative(values: &[Option<f32>], at_least: f32) -> Vec<Option<f32>> {
    let peak = values.iter().flatten().copied().fold(at_least, f32::max);
    values.iter().map(|v| v.map(|v| v / peak)).collect()
}

pub(super) fn meters(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = mix(palette.panel, palette.building_edge, 0.28);
    fill(buf, area, plain(palette.text_bright, bg));
    let snapshot = view.snapshot;
    let is_wide = area.width >= 160;
    let whole = |v: Option<f32>| v.map_or("--".into(), |v| format!("{v:.0}%"));
    let sum = |a: Option<u64>, b: Option<u64>| Some(a? + b?);
    let share = |values: &[Option<f32>]| -> Vec<Option<f32>> {
        values.iter().map(|v| v.map(|v| v / 100.0)).collect()
    };

    let memory = snapshot.filter(|s| s.ram_total_bytes > 0);
    let memory_text = memory.map_or("--".into(), |s| {
        let percent = whole(Some(s.ram_ratio() * 100.0));
        if is_wide {
            let gb = |b: u64| b as f64 / f64::from(1 << 30);
            let (used, total) = (gb(s.ram_used_bytes), gb(s.ram_total_bytes));
            format!("{percent}  {used:.1} of {total:.1} GB")
        } else {
            percent
        }
    });
    let gpu = snapshot.and_then(|s| s.gpu.as_ref()?.utilization_percent);
    let disk = snapshot.and_then(|s| sum(s.disk_read_bytes_per_sec, s.disk_write_bytes_per_sec));
    let net = snapshot.and_then(|s| sum(s.net_rx_bytes_per_sec, s.net_tx_bytes_per_sec));
    let trends = view.trends;
    let cpu = snapshot.and_then(|s| s.cpu_total_percent);
    let ram = memory.map(|s| s.ram_ratio() * 100.0);
    let tiles = [
        ("CPU", whole(cpu), cpu, share(&trends.cpu)),
        ("Memory", memory_text, ram, share(&trends.memory)),
        ("GPU", whole(gpu), gpu, share(&trends.gpu)),
        ("Disk", rate(disk), None, relative(&trends.disk, 1e6)),
        (
            if area.width < 100 { "Net" } else { "Network" },
            rate(net),
            None,
            relative(&trends.network, 1e5),
        ),
    ];
    let pitch = area.width / tiles.len() as u16;
    for (i, (label, value, percent, history)) in tiles.into_iter().enumerate() {
        let tile = Rect::new(area.x + i as u16 * pitch, area.y, pitch - 1, 1);
        let is_high = percent.is_some_and(|p| p >= 85.0);
        let color = if is_high {
            palette.warning
        } else {
            palette.text_bright
        };
        Pen::new(buf, tile)
            .put(" ", plain(bg, bg))
            .put(label, plain(palette.text_dim, bg))
            .put(" ", plain(bg, bg))
            .put(&value, bold(color, bg));
        let rows = area.height - 1;
        let line = if is_high {
            palette.warning
        } else {
            mix(palette.accent_primary, bg, 0.25)
        };
        let columns = usize::from(pitch.saturating_sub(3));
        for (r, dots) in graph(&history, columns, rows.into()).iter().enumerate() {
            let row = Rect::new(tile.x + 1, area.y + 1 + r as u16, pitch - 2, 1);
            Pen::new(buf, row).put(dots, plain(line, bg));
        }
    }
}

/// Right-aligned in its column, with a space after it.
fn put_right(buf: &mut Buffer, cell: Rect, text: &str, style: ratatui::style::Style) {
    let width = (text.width() as u16 + 1).min(cell.width);
    let mut row = cell;
    row.x = cell.right() - width;
    row.width = width;
    Pen::new(buf, row).put(text, style);
}

fn app_color(view: &RenderView, key: &str) -> Option<Color> {
    let tower = view.city.towers.iter().find(|t| t.app_key == key)?;
    Some(APP_COLORS[tower.slot % TOWER_COUNT])
}

pub(super) fn table(buf: &mut Buffer, area: Rect, view: &RenderView) {
    if area.height == 0 {
        return;
    }
    let (palette, tasks) = (&view.palette, view.tasks);
    let bg = palette.panel;
    fill(buf, area, plain(palette.text_bright, bg));
    let columns = table_columns(area);
    let line = |i: u16| Rect::new(area.x, area.y + i, area.width, 1);
    let cell = |x: u16, width: u16, i: u16| Rect::new(x, area.y + i, width, 1);

    let head_bg = mix(palette.panel, palette.building_edge, 0.55);
    fill(buf, line(0), plain(palette.text_dim, head_bg));
    let mut names = line(0);
    names.width = columns[0].1 - area.x;
    let mut pen = Pen::new(buf, names);
    if tasks.typing || !tasks.filter.is_empty() {
        pen.put(" Search: ", bold(palette.accent_primary, head_bg));
        let shown = fit_text(&tasks.filter, pen.left().saturating_sub(2));
        pen.put(&shown, bold(palette.text_bright, head_bg));
        if tasks.typing {
            pen.put("█", plain(palette.accent_primary, head_bg));
        }
    } else {
        let count = format!(
            "{} apps, {} processes",
            tasks.app_count, tasks.process_count
        );
        pen.put(" Name  ", bold(palette.text_bright, head_bg));
        let count = fit_text(&count, pen.left());
        pen.put(&count, plain(palette.text_dim, head_bg));
    }
    for (metric, x, width) in columns {
        let (text, style) = if metric == tasks.sort {
            let text = format!("▼ {}", metric.label());
            (text, bold(palette.accent_primary, head_bg))
        } else {
            (metric.label().into(), plain(palette.text_dim, head_bg))
        };
        put_right(buf, cell(x, width, 0), &text, style);
    }

    let page = usize::from(area.height - 1);
    if tasks.rows.is_empty() {
        let text = if view.snapshot.is_none() {
            "   Waiting for the list of running apps..."
        } else {
            "   Nothing matches. Esc clears the search."
        };
        if page > 0 {
            Pen::new(buf, line(1)).put(text, plain(palette.text_dim, bg));
        }
        return;
    }
    let ram_total = view.snapshot.map_or(0, |s| s.ram_total_bytes);
    let shares = tasks
        .rows
        .iter()
        .map(|r| r.usage.share(tasks.sort, ram_total));
    let longest = shares.fold(0.01, f32::max);
    let rows = tasks.rows.iter().enumerate().skip(tasks.offset).take(page);
    for (i, (index, row)) in (1..).zip(rows) {
        let is_selected = tasks.selected == Some(index);
        let is_child = matches!(row.key, RowKey::Process(_));
        let row_bg = if is_selected {
            mix(bg, palette.accent_primary, 0.24)
        } else {
            bg
        };
        fill(buf, line(i), plain(palette.text_bright, row_bg));
        let color = app_color(view, &row.app_key);
        let mut names = line(i);
        names.width = columns[0].1 - area.x - 1;
        let mut pen = Pen::new(buf, names);
        let edge = if is_selected { "▌" } else { " " };
        pen.put(edge, plain(palette.accent_primary, row_bg));
        match (is_child, color) {
            (true, _) => pen.put("     ", plain(row_bg, row_bg)),
            (_, Some(color)) => pen.put("██ ", plain(color, row_bg)),
            _ => pen.put("·· ", plain(palette.building_edge, row_bg)),
        };
        if !is_child {
            let marker = match (row.count > 1, row.expanded) {
                (false, _) => "  ",
                (_, false) => "▸ ",
                (_, true) => "▾ ",
            };
            pen.put(marker, plain(palette.text_dim, row_bg));
        }
        let count = if row.count > 1 {
            format!(" ({})", row.count)
        } else {
            String::new()
        };
        // On a wide list a bar bridges the gap between the name and its numbers.
        let bar = pen.left().saturating_sub(NAME_COLUMNS);
        let bar = if bar >= 12 { bar.min(64) } else { 0 };
        pen.end -= bar as u16;
        let name = fit_text(&row.name, pen.left().saturating_sub(count.len()));
        let ink = if row.is_locked || is_child {
            mix(palette.text_dim, palette.text_bright, 0.25)
        } else {
            palette.text_bright
        };
        let style = if is_selected {
            bold(palette.text_bright, row_bg)
        } else {
            plain(ink, row_bg)
        };
        pen.put(&name, style)
            .put(&count, plain(palette.text_dim, row_bg));
        if bar > 0 {
            let part = row.usage.share(tasks.sort, ram_total) / longest;
            let filled = (part * (bar - 2) as f32).round() as usize;
            let ink = color.unwrap_or(palette.text_dim);
            let at = Rect::new(columns[0].1 - bar as u16, area.y + i, bar as u16 - 2, 1);
            Pen::new(buf, at).put(&"━".repeat(filled), plain(ink, row_bg));
        }

        // The heavier the use, the warmer the cell, as in Task Manager.
        for (metric, x, width) in columns {
            let share = row.usage.share(metric, ram_total);
            let share = if metric == Metric::Io {
                share * share
            } else {
                share.sqrt()
            };
            let heat = mix(row_bg, palette.glow_hot, (share * 0.62).min(0.5));
            let at = cell(x, width, i);
            fill(buf, at, plain(palette.text_bright, heat));
            let text = row.usage.reading(metric);
            let is_quiet =
                row.usage.amount(metric) <= 0.0 || text.starts_with("0 ") || text == "0.0%";
            let ink = if is_quiet {
                palette.text_dim
            } else {
                palette.text_bright
            };
            let style = if metric == tasks.sort && !is_quiet {
                bold(ink, heat)
            } else {
                plain(ink, heat)
            };
            put_right(buf, at, &text, style);
        }
    }
    scrollbar(buf, area, tasks, page, palette);
}

fn scrollbar(buf: &mut Buffer, area: Rect, tasks: &TaskListState, page: usize, palette: &Palette) {
    let total = tasks.rows.len();
    if page == 0 || total <= page {
        return;
    }
    let size = (page * page / total).max(1);
    let start = tasks.offset * (page - size) / (total - page).max(1);
    for i in 0..page {
        let is_thumb = (start..start + size).contains(&i);
        let color = if is_thumb {
            palette.text_dim
        } else {
            palette.building_silhouette
        };
        let cell = &mut buf[(area.right() - 1, area.y + 1 + i as u16)];
        cell.set_char('▐').set_fg(color).set_bg(palette.panel);
    }
}

pub(super) fn detail(buf: &mut Buffer, area: Rect, view: &RenderView) {
    if area.height == 0 {
        return;
    }
    let palette = &view.palette;
    let bg = mix(palette.panel, palette.building_edge, 0.16);
    fill(buf, area, plain(palette.text_bright, bg));
    let Some(d) = &view.tasks.detail else { return };
    let (bright, dim) = (bold(palette.text_bright, bg), plain(palette.text_dim, bg));
    let inside = Rect::new(area.x + 2, area.y, area.width - 3, area.height);
    let row = |i: u16| Rect::new(inside.x, inside.y + i, inside.width, 1).intersection(inside);
    let color = app_color(view, &d.app_key).unwrap_or(palette.text_dim);
    let head_bg = mix(palette.panel, palette.building_edge, 0.55);
    let head = Rect { height: 1, ..area };
    fill(buf, head, plain(palette.text_bright, head_bg));

    let mut pen = Pen::new(buf, head);
    pen.put(" ██ ", plain(color, head_bg));
    let count = match d.count {
        1 => String::new(),
        n => format!("  {n} processes"),
    };
    let name = fit_text(&d.name, pen.left().saturating_sub(count.len() + 1));
    pen.put(&name, bold(palette.text_bright, head_bg))
        .put(&count, plain(palette.text_dim, head_bg));

    let mut pen = Pen::new(buf, row(1));
    for metric in Metric::ALL {
        pen.put(metric.label(), dim)
            .put(" ", dim)
            .put(&d.usage.reading(metric), bright)
            .put("   ", dim);
    }
    let path = d.path.as_deref().unwrap_or("Location not available");
    Pen::new(buf, row(2)).put(&fit_text(path, inside.width.into()), dim);

    // Two graphs side by side: the shape of the last minute.
    let half = inside.width / 2;
    let rows = match area.height {
        22.. => 4,
        14.. => 3,
        9.. => 2,
        _ => 0,
    };
    if rows > 0 {
        let cpu_peak = d.cpu_history.iter().copied().fold(0.0, f32::max);
        let memory_peak = d.memory_history.iter().copied().fold(0.0, f32::max);
        // Nothing measured yet is not a peak of zero.
        let peak = |value: String| match d.cpu_history.is_empty() {
            true => String::new(),
            false => format!("  peak {value}"),
        };
        let graphs = [
            (
                format!("CPU, last minute{}", peak(percent(Some(cpu_peak)))),
                &d.cpu_history,
                cpu_peak.max(2.0) * 1.1,
            ),
            (
                format!("Memory{}", peak(bytes(memory_peak as u64))),
                &d.memory_history,
                memory_peak.max(1.0) * 1.1,
            ),
        ];
        for (i, (title, values, top)) in graphs.into_iter().enumerate() {
            let x = inside.x + i as u16 * half;
            let at = |line: u16| Rect::new(x, inside.y + line, half - 1, 1);
            Pen::new(buf, at(4)).put(&fit_text(&title, usize::from(half) - 1), dim);
            let values: Vec<_> = values.iter().map(|v| Some(v / top)).collect();
            let columns = usize::from(half - 3);
            for (r, dots) in graph(&values, columns, rows.into()).iter().enumerate() {
                let ink = mix(color, palette.text_bright, 0.2);
                Pen::new(buf, at(5 + r as u16)).put(dots, plain(ink, bg));
            }
        }
    }

    let first = if rows > 0 { 6 + rows } else { 4 };
    let last = area.height - 1;
    if first + 1 < last {
        let columns = |pid: &str, cpu: &str, memory: &str, io: &str| {
            format!("{pid:<12}{cpu:>8}{memory:>11}{io:>12}")
        };
        let title = columns("Process", "CPU", "Memory", "I/O");
        Pen::new(buf, row(first)).put(&title, dim);
        let room = usize::from(last - first - 1);
        let shown = if d.processes.len() > room {
            room - 1
        } else {
            room
        };
        for (i, (pid, usage)) in (first + 1..).zip(d.processes.iter().take(shown)) {
            let text = columns(
                &format!("PID {pid}"),
                &usage.reading(Metric::Cpu),
                &usage.reading(Metric::Memory),
                &usage.reading(Metric::Io),
            );
            Pen::new(buf, row(i)).put(&text, plain(palette.text_bright, bg));
        }
        if d.processes.len() > shown {
            let more = format!("and {} more", d.processes.len() - shown);
            Pen::new(buf, row(first + 1 + shown as u16)).put(&more, dim);
        }
    }
    let hint = if d.endable == 0 {
        "Part of the system, so it can't be ended here.".to_owned()
    } else if d.endable < d.count {
        format!(
            "Del ends {} of its {} processes, after asking.",
            d.endable, d.count
        )
    } else if d.count > 1 {
        format!("Del ends all {} processes, after asking.", d.count)
    } else {
        "Del ends it, after asking.".to_owned()
    };
    if area.height > 5 {
        Pen::new(buf, row(last)).put(&hint, plain(palette.text_dim, bg));
    }
}

pub(super) fn footer(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = mix(palette.panel, palette.building_edge, 0.28);
    fill(buf, area, plain(palette.text_bright, bg));
    if let Some((message, _)) = &view.tasks.banner {
        let style = bold(palette.panel, palette.warning);
        fill(buf, area, style);
        let text = fit_text(message, usize::from(area.width) - 2);
        Pen::new(buf, area).put(" ", style).put(&text, style);
        return;
    }
    for hint in footer_hints(area) {
        let at = Rect::new(hint.x, area.y, hint.width, 1);
        Pen::new(buf, at)
            .put(" ", plain(bg, bg))
            .put(hint.key, bold(palette.accent_primary, bg))
            .put(" ", plain(bg, bg))
            .put(hint.label, plain(palette.text_bright, bg));
    }
}

/// Clears and frames a box, returning its inside.
fn dialog(buf: &mut Buffer, rect: Rect, title: &str, color: Color, palette: &Palette) -> Rect {
    let bg = palette.panel;
    fill(buf, rect, plain(palette.text_bright, bg));
    // A wide glyph reaching under the left edge would hide it.
    if rect.x > buf.area.x {
        for y in rect.top()..rect.bottom() {
            let cell = &mut buf[(rect.x - 1, y)];
            if cell.symbol().width() > 1 {
                cell.set_char(' ');
            }
        }
    }
    let head = Rect { height: 1, ..rect };
    let style = bold(palette.panel, color);
    fill(buf, head, style);
    let title = fit_text(title, usize::from(rect.width) - 2);
    Pen::new(buf, head).put(" ", style).put(&title, style);
    for y in rect.top() + 1..rect.bottom() {
        for (x, glyph) in [(rect.x, '▌'), (rect.right() - 1, '▐')] {
            buf[(x, y)].set_char(glyph).set_fg(color);
        }
    }
    Rect::new(rect.x + 3, rect.y + 1, rect.width - 5, rect.height - 1)
}

/// What confirming will do to unsaved work.
fn consequence(view: &RenderView, source: SourceKind) -> &'static str {
    match source {
        SourceKind::Demo => "This is the demo. No real program is touched.",
        SourceKind::Live if view.status.label == "Windows" => {
            "It closes at once. Unsaved work in it is lost."
        }
        SourceKind::Live => "It is asked to close and may take a moment.",
    }
}

pub(super) fn question(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let (Some(task), palette) = (&view.tasks.confirm, &view.palette) else {
        return;
    };
    let [rect, yes, no] = confirm_layout(area);
    let title = fit_text(&task.title, usize::from(rect.width) - 8);
    let inside = dialog(buf, rect, &format!("End {title}?"), palette.danger, palette);
    let bg = palette.panel;
    let row = |i: u16| Rect::new(inside.x, inside.y + i, inside.width, 1);
    let scope = match task.targets.as_slice() {
        [only] if task.app_size == 1 => {
            format!("{}, PID {}.", only.displayed_name, only.identity.pid)
        }
        some if some.len() < task.app_size => format!(
            "{} of its {} processes. The others are not yours to end.",
            some.len(),
            task.app_size
        ),
        // The title is whatever its publisher wrote, so the program is named as well.
        all => format!(
            "All {} of its processes ({}).",
            all.len(),
            all[0].displayed_name
        ),
    };
    Pen::new(buf, row(1)).put(&scope, bold(palette.text_bright, bg));
    let text = consequence(view, task.source);
    Pen::new(buf, row(2)).put(text, plain(palette.text_bright, bg));
    let red = bold(palette.text_bright, scale(palette.danger, 0.62));
    let gray = bold(palette.text_bright, palette.building_edge);
    for (at, text, style) in [(yes, " Y  End task  ", red), (no, " N  Cancel  ", gray)] {
        fill(buf, at, style);
        Pen::new(buf, at).put(text, style);
    }
}

pub(super) fn help(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let palette = &view.palette;
    let bg = palette.panel;
    let lines = [
        ("Up Down", "choose an app (or click it, or its tower)"),
        ("Enter", "show the processes inside an app"),
        ("Del", "end the chosen app or process; asks first"),
        ("/", "search by name or PID; Esc clears"),
        ("s", "sort by the next column (or click its title)"),
        ("v", "city and list, list only, city only"),
        ("t", "next color theme"),
        ("d", "simulated demo on or off"),
        ("p", "pause or resume"),
        ("q", "quit"),
        ("", ""),
        (
            "Towers",
            "the taller, the more it uses of the sorted column",
        ),
        ("Windows", "background windows lit: memory in use"),
        ("Horizon", "glows from blue to red as the load grows"),
        ("Moon", "turns from white to red with the temperature"),
        ("Traffic", "one light per busy processor core"),
        ("Rain, quay", "network and disk activity"),
    ];
    let (width, height) = (area.width.min(66), area.height.min(lines.len() as u16 + 2));
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let color = palette.accent_primary;
    let inside = dialog(
        buf,
        rect,
        "Help                      Esc closes",
        color,
        palette,
    );
    for (i, (key, what)) in lines.into_iter().enumerate() {
        let row = Rect::new(inside.x, inside.y + i as u16, inside.width, 1).intersection(inside);
        let pad = " ".repeat(12 - key.width());
        Pen::new(buf, row)
            .put(key, bold(palette.accent_primary, bg))
            .put(&pad, plain(bg, bg))
            .put(what, plain(palette.text_bright, bg));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphs_fill_from_the_bottom_with_the_newest_at_the_right() {
        let minute = |old, new| -> Vec<_> { [[old; 30], [new; 30]].concat() };
        assert_eq!(graph(&minute(Some(1.0), Some(0.0)), 2, 1), ["⣿⣀"]);
        assert_eq!(graph(&minute(Some(1.0), Some(0.5)), 1, 2), ["⡇", "⣿"]);
        assert_eq!(
            graph(&minute(None, None), 1, 1),
            ["⠀"],
            "a gap is not a zero"
        );
        assert_eq!(
            graph(&[Some(1.0); 30], 2, 1),
            ["⠀⣿"],
            "history grows from the right"
        );
        assert_eq!(graph(&[], 3, 0), Vec::<String>::new());
        assert_eq!(relative(&[Some(5.0), None, Some(10.0)], 1.0)[0], Some(0.5));
        assert_eq!(relative(&[Some(0.1)], 1.0), [Some(0.1)]);
    }
}
