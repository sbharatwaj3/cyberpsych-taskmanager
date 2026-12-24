//! City canvas: sky, buildings, windows, traffic and rain on a half-block pixel grid.

use super::{channels, mix, scale};
use crate::contracts::*;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;

/// One column by half a row per pixel, which is close to square in a terminal.
struct Pixels {
    width: i32,
    height: i32,
    data: Vec<Color>,
}

impl Pixels {
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        ((0..self.width).contains(&x) && (0..self.height).contains(&y))
            .then(|| (y * self.width + x) as usize)
    }

    fn set(&mut self, x: i32, y: i32, color: Color) {
        if let Some(i) = self.index(x, y) {
            self.data[i] = color;
        }
    }

    fn blend(&mut self, x: i32, y: i32, color: Color, amount: f32) {
        if let Some(i) = self.index(x, y) {
            self.data[i] = mix(self.data[i], color, amount);
        }
    }
}

fn hash(a: u64, b: u64) -> u64 {
    let mut z = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn unit(h: u64) -> f32 {
    (h % 1024) as f32 / 1024.0
}

/// First pixel row of each column that belongs to a building.
pub(super) fn rooflines(city: &CityState, area: Rect) -> Vec<i32> {
    let height = i32::from(area.height) * 2;
    let mut tops = vec![height; usize::from(area.width)];
    for b in &city.buildings {
        let top = (height - i32::from(b.height_px)).max(0);
        for column in tops.iter_mut().skip(b.x.into()).take(b.width.into()) {
            *column = top.min(*column);
        }
    }
    tops
}

/// Cool below 55, warm to 75, hot above, blended over 10 degrees around each threshold.
/// Two-degree steps keep a drifting sensor from repainting the whole sky every frame.
fn sky_base(palette: &Palette, celsius: f32) -> Color {
    let t = (celsius / 2.0).round() * 2.0;
    let warm = mix(
        palette.bg_sky_cool,
        palette.bg_sky_warm,
        ((t - 50.0) / 10.0).clamp(0.0, 1.0),
    );
    mix(
        warm,
        palette.bg_sky_hot,
        ((t - 70.0) / 10.0).clamp(0.0, 1.0),
    )
}

pub(super) fn draw(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let (city, palette) = (view.city, &view.palette);
    // Optic scan dims the scenery so the signs carry the screen.
    let light = if view.optic.active { 0.6 } else { 1.0 };
    let (width, height) = (i32::from(area.width), i32::from(area.height) * 2);
    let mut px = Pixels {
        width,
        height,
        data: Vec::with_capacity((width * height) as usize),
    };

    let base = sky_base(palette, city.effective_temp_c);
    let horizon = horizon(base);
    for y in 0..height {
        let depth = (y as f32 / height as f32).powf(1.8);
        let color = scale(mix(scale(base, 0.8), horizon, depth), light);
        px.data.resize(px.data.len() + width as usize, color);
    }
    let haze = mix(palette.building_silhouette, horizon, 0.42);
    distant_skyline(&mut px, scale(haze, light));

    for s in city.spinners.iter().filter(|s| s.core_index % 2 == 1) {
        spinner(&mut px, s, palette, light);
    }
    for b in &city.buildings {
        building(&mut px, b, city, palette, light);
    }
    for s in city.spinners.iter().filter(|s| s.core_index % 2 == 0) {
        spinner(&mut px, s, palette, light);
    }
    street(&mut px, city, palette, light);

    for (row, line) in px.data.chunks_exact(2 * width as usize).enumerate() {
        let (upper, lower) = line.split_at(width as usize);
        for (col, (&top, &bottom)) in upper.iter().zip(lower).enumerate() {
            let cell = &mut buf[(area.x + col as u16, area.y + row as u16)];
            cell.set_char(if top == bottom { ' ' } else { '▀' })
                .set_fg(top)
                .set_bg(bottom);
        }
    }
    let tops = rooflines(city, area);
    stars(buf, area, &tops, palette.text_dim, light);
    rain(buf, area, &tops, city, palette, light);
}

/// City glow: the sky color lifted until its strongest channel is clearly visible.
fn horizon(base: Color) -> Color {
    let peak = channels(base).into_iter().max().unwrap_or(0).max(1);
    scale(base, 1.4 + 60.0 / f32::from(peak))
}

/// Whether a glyph can replace this cell without smearing traffic across its other half.
pub(super) fn is_open(cell: &Cell) -> bool {
    let halves = channels(cell.fg).into_iter().zip(channels(cell.bg));
    cell.symbol() != "▀" || halves.into_iter().all(|(a, b)| a.abs_diff(b) < 16)
}

/// Fixed pinpricks in the upper sky.
fn stars(buf: &mut Buffer, area: Rect, tops: &[i32], color: Color, light: f32) {
    for y in 0..area.height / 2 {
        for x in 0..area.width {
            let h = hash(x.into(), y.into());
            let cell = &mut buf[(area.x + x, area.y + y)];
            if h.is_multiple_of(41) && is_open(cell) && i32::from(y) * 2 + 1 < tops[usize::from(x)]
            {
                cell.fg = mix(cell.bg, color, (0.35 + 0.5 * unit(h >> 32)) * light);
                cell.set_char('·');
            }
        }
    }
}

/// Hazy silhouettes behind the real buildings. Fixed, so they never cost a redraw.
fn distant_skyline(px: &mut Pixels, color: Color) {
    let (mut x, mut block) = (0, 0);
    while x < px.width {
        let h = hash(block, 0xC17);
        let width = 4 + (h % 6) as i32;
        let height = px.height * (18 + (h >> 8) as i32 % 30) / 100;
        for dy in 0..height {
            for dx in 0..width {
                px.set(x + dx, px.height - 1 - dy, color);
            }
        }
        x += width;
        block += 1;
    }
}

fn building(px: &mut Pixels, b: &Building, city: &CityState, palette: &Palette, light: f32) {
    let (left, width) = (i32::from(b.x), i32::from(b.width));
    let height = i32::from(b.height_px).min(px.height);
    let top = px.height - height;
    let tone = unit(hash(b.window_seed, 1)) * 0.22;
    let body = scale(
        mix(palette.building_silhouette, palette.building_edge, tone),
        light,
    );
    let edge = scale(palette.building_edge, light);
    let shade = scale(body, 0.6);
    for y in top..px.height {
        for x in 0..width {
            let color = match x {
                _ if y == top => edge,
                0 => edge,
                x if x == width - 1 => shade,
                _ => body,
            };
            px.set(left + x, y, color);
        }
    }
    if b.billboard.is_some() {
        for x in [left + 2, left + width - 3] {
            px.set(x, top - 1, edge);
        }
    }

    let (cols, rows) = (i32::from(b.window_cols), i32::from(b.window_rows));
    if cols == 0 || rows == 0 {
        return;
    }
    let step_x = ((width - 2) / cols).max(2);
    // The row count sets the spacing; the facade is then filled to the roof.
    let step_y = ((height - 2) / rows).max(2);
    let cols = cols.min((width - 1) / step_x);
    let rows = (height - 2) / step_y;
    let inset = (width - (cols - 1) * step_x) / 2;
    // The top of the lit range shows swap pressure.
    let swap_from = city.ram_ratio * (1.0 - city.swap_ratio);
    for row in 0..rows {
        for col in 0..cols {
            let h = hash(b.window_seed, (row * 64 + col) as u64);
            // Each window has a fixed place on the 0..1 gauge, so a steady reading
            // never flickers and a rising one switches windows on one at a time.
            let place = (row as f32 + unit(h)) / rows as f32;
            let color = if place >= city.ram_ratio {
                mix(palette.window_off, palette.building_edge, tone)
            } else {
                let glow = if place >= swap_from {
                    palette.window_swap
                } else {
                    palette.window_lit
                };
                mix(
                    palette.building_silhouette,
                    glow,
                    [0.38, 0.6, 0.9][(h >> 20) as usize % 3],
                )
            };
            px.set(
                left + inset + col * step_x,
                px.height - 3 - row * step_y,
                scale(color, light),
            );
        }
    }
}

fn spinner(px: &mut Pixels, s: &TrafficSpinner, palette: &Palette, light: f32) {
    let color = if s.hot {
        palette.danger
    } else if s.speed < 0.0 {
        palette.accent_secondary
    } else {
        palette.accent_primary
    };
    let back = if s.speed < 0.0 { 1 } else { -1 };
    let (x, length) = (s.x.floor() as i32, i32::from(s.trail_len));
    for k in (1..=length).rev() {
        let fade = 1.0 - k as f32 / (length + 1) as f32;
        px.blend(
            x.saturating_add(back * k),
            s.y_px.into(),
            color,
            fade * 0.75 * light,
        );
    }
    let head = mix(color, palette.text_bright, 0.6);
    px.blend(x, s.y_px.into(), head, light);
}

fn street(px: &mut Pixels, city: &CityState, palette: &Palette, light: f32) {
    let (kerb, road) = (px.height - 2, px.height - 1);
    let kerb_color = scale(
        mix(palette.building_edge, palette.accent_primary, 0.25),
        light,
    );
    let road_color = scale(palette.building_silhouette, 0.5 * light);
    for x in 0..px.width {
        px.set(x, kerb, kerb_color);
        px.set(x, road, road_color);
    }
    for s in &city.shuttles {
        let color = if s.is_write {
            palette.accent_secondary
        } else {
            palette.accent_primary
        };
        let (x, width) = (s.x.floor() as i32, i32::from(s.width));
        for k in 0..width {
            // Brightest at the nose, which is the right end when moving right.
            let from_nose = if s.speed < 0.0 { k } else { width - 1 - k };
            let glow = 1.0 - 0.6 * from_nose as f32 / width as f32;
            px.blend(x.saturating_add(k), kerb, color, glow * light);
            px.blend(x.saturating_add(k), road, color, glow * 0.45 * light);
        }
    }
}

fn rain(
    buf: &mut Buffer,
    area: Rect,
    tops: &[i32],
    city: &CityState,
    palette: &Palette,
    light: f32,
) {
    for drop in &city.rain {
        let (x, y) = (drop.x.floor() as i32, drop.y.floor() as i32);
        let in_view = (0..i32::from(area.width)).contains(&x)
            && (0..i32::from(area.height)).contains(&y)
            && y * 2 + 1 < tops[x as usize].min(i32::from(area.height) * 2 - 2);
        if !in_view {
            continue;
        }
        let cell = &mut buf[(area.x + x as u16, area.y + y as u16)];
        if !is_open(cell) {
            continue;
        }
        let color = mix(cell.bg, palette.accent_primary, 0.42 * light);
        cell.set_char(rain_glyph(drop.slant)).set_fg(color);
    }
}

/// `slant` is columns moved right per row fallen.
fn rain_glyph(slant: f32) -> char {
    match slant {
        s if s.abs() < 0.15 => '│',
        s if s.abs() < 0.35 => '╏',
        s if s < 0.0 => '╱',
        _ => '╲',
    }
}
