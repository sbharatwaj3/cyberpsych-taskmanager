//! The city: sky, moon, two rows of background blocks, one tower per app, traffic, rain, and
//! all of it mirrored in the water. Drawn on a half-block pixel grid.

use super::{TICK_MS, channels, mix, scale};
use crate::contracts::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

const WHITE: Color = Color::Rgb(255, 255, 255);
/// Slow movement is drawn in steps, which saves the terminal most of the work.
const RIPPLE_MS: u64 = 240;
const KOI_MS: u64 = 120;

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
            self.data[i] = mix(self.data[i], color, amount.clamp(0.0, 1.0));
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

pub(super) fn draw(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let (city, palette) = (view.city, &view.palette);
    let (width, height) = (i32::from(area.width), i32::from(area.height) * 2);
    let shore = i32::from(waterline(area.height));
    let mut px = Pixels {
        width,
        height: shore,
        data: Vec::with_capacity((width * height) as usize),
    };
    let still = view.reduced_motion;
    let clock = if still { 0 } else { city.elapsed_ms };

    let glow = sky(&mut px, city, palette);
    moon(&mut px, city);
    blocks(&mut px, city, palette, glow, false, clock);
    if width >= 90 && shore >= 22 {
        koi(&mut px, city, palette, clock / KOI_MS * KOI_MS);
    }
    blocks(&mut px, city, palette, glow, true, clock);
    for s in city.spinners.iter().filter(|s| s.core_index % 2 == 1) {
        spinner(&mut px, s, palette);
    }
    let selected = selected_tower(view).map(|t| t.slot);
    if let Some(t) = selected_tower(view) {
        searchlight(&mut px, t);
    }
    for t in &city.towers {
        let light = if selected.is_none_or(|s| s == t.slot) {
            1.0
        } else {
            0.72
        };
        tower(&mut px, t, palette, light, clock);
    }
    for s in city.spinners.iter().filter(|s| s.core_index % 2 == 0) {
        spinner(&mut px, s, palette);
    }
    quay(&mut px, city, palette);
    water(&mut px, height, palette, clock / RIPPLE_MS);

    for (row, line) in px.data.chunks_exact(2 * width as usize).enumerate() {
        let (upper, lower) = line.split_at(width as usize);
        for (col, (&top, &bottom)) in upper.iter().zip(lower).enumerate() {
            let cell = &mut buf[(area.x + col as u16, area.y + row as u16)];
            cell.set_char(if top == bottom { ' ' } else { '▀' })
                .set_fg(top)
                .set_bg(bottom);
        }
    }
    for t in &city.towers {
        facade(buf, area, t, palette);
    }
    let sky = Rect {
        height: shore as u16 / 2,
        ..area
    };
    stars(buf, sky);
    rain(buf, sky, city, palette);
}

/// The tower of the selected app, once the user has a list to select from.
pub(super) fn selected_tower<'a>(view: &RenderView<'a>) -> Option<&'a Tower> {
    let key = &view.tasks.detail.as_ref()?.app_key;
    view.city.towers.iter().find(|t| t.app_key == *key)
}

/// Fills the canvas and returns the color of the glow over the horizon, which is the load.
fn sky(px: &mut Pixels, city: &CityState, palette: &Palette) -> Color {
    let load = ((city.psychosis.index - 0.2) / 0.6).clamp(0.0, 1.0);
    // By way of magenta: blue straight to orange would pass through gray.
    let between = mix(palette.mid_sky, palette.accent_secondary, 0.62);
    let glow = if load < 0.5 {
        mix(palette.glow_calm, between, load * 2.0)
    } else {
        mix(between, palette.glow_hot, load * 2.0 - 1.0)
    };
    for y in 0..px.height {
        let t = y as f32 / px.height.max(1) as f32;
        let color = if t < 0.5 {
            mix(palette.zenith, palette.mid_sky, t / 0.5)
        } else {
            let near = ((t - 0.5) / 0.5).powf(1.4);
            mix(palette.mid_sky, glow, near * (0.62 + 0.3 * load))
        };
        px.data.resize(px.data.len() + px.width as usize, color);
    }
    glow
}

/// Pale when the machine is cool, orange and then red as it heats up.
fn moon(px: &mut Pixels, city: &CityState) {
    let radius = (px.height as f32 * 0.19).min(px.width as f32 * 0.07);
    if radius < 3.0 {
        return;
    }
    let (cx, cy) = (px.width as f32 * 0.8, px.height as f32 * 0.34);
    let heat = ((city.effective_temp_c - 50.0) / 38.0).clamp(0.0, 1.0);
    // Steps, so that a wandering sensor does not repaint it all the time.
    let heat = (heat * 12.0).round() / 12.0;
    let color = mix(Color::Rgb(214, 224, 255), Color::Rgb(255, 74, 48), heat);
    let reach = radius * 2.1;
    for y in (cy - reach) as i32..=(cy + reach) as i32 {
        for x in (cx - reach) as i32..=(cx + reach) as i32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt() / radius;
            if d > 1.0 {
                px.blend(x, y, color, 0.2 * (1.0 - (d - 1.0) / 1.1).max(0.0).powi(2));
                continue;
            }
            // Bands cut into the lower half, wider towards the bottom.
            let depth = dy / radius;
            if depth > 0.1 && (depth * 7.0).fract() < 0.18 + depth * 0.45 {
                px.blend(x, y, color, 0.16);
                continue;
            }
            let (u, v) = (dx / radius, dy / radius);
            let crater = [(-0.35, -0.3, 0.24), (0.3, -0.5, 0.15), (0.1, -0.05, 0.18)]
                .iter()
                .any(|(a, b, r)| (u - a).hypot(v - b) < *r);
            let shade = 0.95 - 0.28 * (d * d) - if crater { 0.13 } else { 0.0 };
            px.blend(x, y, scale(color, shade.max(0.0)), 0.94);
        }
    }
}

/// Background blocks. Their windows are lit in proportion to memory use.
fn blocks(
    px: &mut Pixels,
    city: &CityState,
    palette: &Palette,
    glow: Color,
    near: bool,
    clock: u64,
) {
    let ground = px.height;
    let (salt, low, spread, haze) = if near {
        (0xB10C, 14, 24, 0.12)
    } else {
        (0xFA4, 26, 30, 0.42)
    };
    let body = mix(palette.building_silhouette, glow, haze);
    let (mut left, mut n) = (-2, 0);
    while left < px.width {
        let h = hash(n, salt);
        let width = if near { 7 } else { 5 } + (h % 9) as i32;
        let height = ground * (low + (h >> 8) as i32 % spread) / 100;
        let roof = ground - height;
        // Some step back towards the top.
        let step = if (h >> 20).is_multiple_of(3) && width > 7 {
            height / 4
        } else {
            0
        };
        for y in roof..ground {
            let inset = if y < roof + step { 2 } else { 0 };
            for x in inset..width - inset {
                let lift = (y - roof) as f32 / height.max(1) as f32;
                let mist = if near { 0.18 } else { 0.3 };
                px.set(left + x, y, mix(body, glow, mist * lift * lift));
            }
        }
        for y in (roof + 2..ground - 2).step_by(2) {
            for x in (1..width - 1).step_by(2) {
                if y < roof + step + 1 && (x < 3 || x >= width - 3) {
                    continue;
                }
                let w = hash(h ^ y as u64, x as u64);
                if unit(w) >= city.ram_ratio {
                    continue;
                }
                let color = match (w >> 16) % 10 {
                    0..=5 => Color::Rgb(255, 208, 142),
                    6..=8 => palette.window_lit,
                    _ => palette.accent_secondary,
                };
                let strength = [0.22, 0.4, 0.68][(w >> 24) as usize % 3];
                px.blend(left + x, y, color, strength * if near { 1.0 } else { 0.5 });
            }
        }
        if (h >> 28).is_multiple_of(4) {
            let mast = 2 + (h >> 32) as i32 % 3;
            for y in 1..=mast {
                px.set(left + width / 2, roof - y, body);
            }
            let is_on = (clock / 1000 + h % 2).is_multiple_of(2);
            let beacon = if is_on { 0.9 } else { 0.25 };
            px.blend(left + width / 2, roof - mast, palette.danger, beacon);
        }
        left += width + (h >> 40) as i32 % if near { 5 } else { 2 };
        n += 1;
    }
}

/// A holographic koi that drifts over the city.
fn koi(px: &mut Pixels, city: &CityState, palette: &Palette, clock: u64) {
    let t = clock as f32 / 1000.0;
    let length = (px.width as f32 * 0.17).min(px.height as f32 * 1.05);
    let (w, h) = (px.width as f32, px.height as f32);
    let (cx, cy) = (
        w * (0.42 + 0.34 * (t * 0.09).sin()),
        h * (0.27 + 0.07 * (t * 0.23).sin()),
    );
    let facing = if (t * 0.09).cos() >= 0.0 { 1.0 } else { -1.0 };
    let is_alarmed = city.psychosis.tier >= PsychosisTier::SignalBleed;
    let (pale, patch) = if is_alarmed {
        (palette.danger, palette.glow_hot)
    } else {
        (
            mix(palette.accent_primary, WHITE, 0.45),
            palette.accent_secondary,
        )
    };
    let thick = length * 0.125;
    for i in 0..=length as i32 {
        // 0 at the nose, 1 at the tip of the tail.
        let s = i as f32 / length;
        let bend = (s * 5.0 - t * 2.4).sin() * thick * 0.55 * s;
        let half = if s < 0.74 {
            thick * (std::f32::consts::PI * (s / 0.8).powf(0.62)).sin().max(0.0)
        } else {
            // The tail fans out in two lobes.
            thick * (0.24 + (s - 0.74) * 4.6)
        };
        let x = cx + facing * (0.5 - s) * length;
        let reach = half.ceil() as i32;
        for dy in -reach..=reach {
            let v = dy as f32 / half.max(0.1);
            if v.abs() > 1.0 || (s > 0.86 && v.abs() < (s - 0.86) * 5.0) {
                continue;
            }
            let (x, y) = (x as i32, (cy + bend) as i32 + dy);
            let spots = ((s * 9.0).sin() + (v * 2.1 + s * 5.0).cos()) > 0.75;
            let line = if y.rem_euclid(3) == 0 { 0.2 } else { 0.5 };
            let edge = if v.abs() > 0.72 { 0.18 } else { 0.0 };
            let fade = if s > 0.74 { 0.8 } else { 1.0 };
            px.blend(x, y, if spots { patch } else { pale }, (line + edge) * fade);
        }
        // Side fins.
        if (0.26..0.4).contains(&s) {
            let sweep = (s - 0.26) / 0.14;
            let flap = (t * 2.4).sin() * 0.25 + 1.0;
            for k in 0..(thick * sweep * flap) as i32 {
                let y = (cy + bend + half) as i32 + k;
                px.blend(x as i32, y, pale, 0.34 - 0.02 * k as f32);
            }
        }
    }
    let eye = cx + facing * 0.41 * length;
    px.blend(eye as i32, (cy - thick * 0.25) as i32, WHITE, 0.9);
}

/// Two beams that cross on the selected tower.
fn searchlight(px: &mut Pixels, t: &Tower) {
    let center = f32::from(t.x) + f32::from(t.width) / 2.0;
    let color = mix(APP_COLORS[t.slot % TOWER_COUNT], WHITE, 0.55);
    let ground = px.height as f32;
    for y in 0..px.height {
        let up = 1.0 - y as f32 / ground;
        for lean in [-0.32, 0.32] {
            let middle = center + lean * up * ground * 0.8;
            let half = 0.6 + up * f32::from(t.width) * 0.34;
            for x in (middle - half) as i32..=(middle + half) as i32 {
                let off = ((x as f32 - middle) / half).abs().min(1.0);
                px.blend(x, y, color, 0.16 * (1.0 - off) * (1.0 - up * 0.55));
            }
        }
    }
}

/// Which pixels belong to the tower, `x` from its left edge and `y` down from its roof.
fn is_built(t: &Tower, x: i32, y: i32, width: i32, height: i32) -> bool {
    let middle = width / 2;
    let off = (x - middle).abs();
    match t.style % 5 {
        // Setbacks.
        0 => {
            off <= middle
                - if y < height / 8 {
                    3
                } else {
                    i32::from(y < height / 3)
                }
        }
        // A stepped pyramid.
        1 => off <= 2 + (y / 2 * 2) * middle / (height * 2 / 5).max(1),
        // Twins, joined by bridges and a common base.
        2 => off >= 2 || y > height * 3 / 5 || (y > 3 && y % 9 < 2),
        // A dome.
        3 => {
            let rise = (middle / 2 - y).max(0) * 2;
            off * off + rise * rise <= middle * middle + 1
        }
        // A blade with a slanted roof.
        _ => y >= x * 2 / 3,
    }
}

fn tower(px: &mut Pixels, t: &Tower, palette: &Palette, light: f32, clock: u64) {
    let (left, width) = (i32::from(t.x), i32::from(t.width));
    let height = (t.height_px.round() as i32).clamp(0, px.height);
    let roof = px.height - height;
    let hue = APP_COLORS[t.slot % TOWER_COUNT];
    let is_dark = t.blackout_remaining_ms > 0;
    let is_flashing = t.is_spiking && clock / TICK_MS % 2 == 1;
    let neon = match (is_dark, is_flashing) {
        (true, _) => palette.building_edge,
        (_, true) => palette.danger,
        _ => mix(hue, WHITE, 0.16),
    };
    let body = mix(
        palette.building_silhouette,
        hue,
        if is_dark { 0.0 } else { 0.2 },
    );
    // Busier apps have more windows lit, and those change more often.
    let lit = 0.26 + 0.7 * t.glow.sqrt();
    let shift = if t.glow > 0.02 { clock / 2_000 } else { 0 };
    let middle = width / 2;

    for y in 0..height {
        for x in 0..width {
            if !is_built(t, x, y, width, height) {
                continue;
            }
            let inside = |x, y| (0..width).contains(&x) && is_built(t, x, y, width, height);
            let is_edge = !inside(x - 1, y) || !inside(x + 1, y);
            let is_top = !inside(x, y - 1) || y == 0;
            let round = 1.0 - 0.45 * ((x - middle) as f32 / (middle + 1) as f32).powi(2);
            let shade = match t.style % 5 {
                3 => round,
                _ if x > middle => 0.78,
                _ => 1.0,
            };
            let mut color = scale(body, shade);
            if is_top {
                color = neon;
            } else if is_edge {
                color = mix(color, neon, if x < middle { 0.75 } else { 0.5 });
            } else if t.style % 5 == 4 && x == middle {
                color = mix(color, neon, 0.85);
            } else if t.style % 5 == 3 && y % 10 == 9 {
                color = mix(color, neon, 0.6);
            } else if y % 2 == 1 && (x + middle) % 2 == 1 && !is_dark {
                let at = (y * 64 + x) as u64;
                // One window in eight takes part in each change.
                let phase = if hash(t.style, at) % 8 == shift % 8 {
                    shift
                } else {
                    0
                };
                let w = hash(t.style ^ phase, at);
                if unit(w) < lit {
                    let strength = [0.45, 0.7, 0.95][(w >> 20) as usize % 3];
                    color = mix(color, mix(hue, WHITE, 0.5), strength);
                }
            }
            px.set(left + x, roof + y, scale(color, light));
        }
    }
}

/// The lit edge of the water, with one shuttle per bit of disk traffic.
fn quay(px: &mut Pixels, city: &CityState, palette: &Palette) {
    let y = px.height - 1;
    for x in 0..px.width {
        px.blend(x, y - 1, palette.panel, 0.55);
    }
    let base = mix(palette.building_silhouette, palette.building_edge, 0.8);
    for x in 0..px.width {
        let lamp = if x % 6 == 2 { 0.6 } else { 0.0 };
        px.set(x, y, mix(base, Color::Rgb(255, 208, 142), lamp));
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
            px.blend(x.saturating_add(k), y, mix(color, WHITE, 0.3), glow);
            px.blend(x.saturating_add(k), y - 1, color, glow * 0.6);
        }
    }
}

/// Extends the canvas down to `height` with a rippling mirror image.
fn water(px: &mut Pixels, height: i32, palette: &Palette, tick: u64) {
    let shore = px.height;
    let depth = (height - shore).max(1) as f32;
    let deep = mix(palette.zenith, palette.panel, 0.4);
    let t = tick as f32 * RIPPLE_MS as f32 / 1000.0;
    for d in 0..height - shore {
        let far = d as f32 / depth;
        // Squeezed, so more of the city fits into the reflection.
        let from = (shore - 3 - (d as f32 * 1.9) as i32).max(0);
        for x in 0..px.width {
            let wave = (d as f32 * 1.7 + t * 2.1 + x as f32 * 0.06).sin()
                + (d as f32 * 0.6 - t * 1.3 + x as f32 * 0.021).sin();
            let at = (x + (wave * (0.4 + 1.8 * far)).round() as i32).clamp(0, px.width - 1);
            let mirrored = px.index(at, from).map_or(deep, |i| px.data[i]);
            let glint = if wave > 1.55 { 0.09 } else { 0.0 };
            // Bands of darker water break the image up, more so further out.
            let band = if (d as f32 * 2.3 + t + x as f32 * 0.015).sin() > 0.35 {
                0.2
            } else {
                0.0
            };
            let color = mix(mirrored, deep, 0.36 + 0.34 * far + band);
            px.data.push(mix(color, WHITE, glint));
        }
    }
    px.height = height;
}

fn spinner(px: &mut Pixels, s: &TrafficSpinner, palette: &Palette) {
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
        px.blend(x.saturating_add(back * k), s.y_px.into(), color, fade * 0.7);
    }
    px.blend(x, s.y_px.into(), mix(color, WHITE, 0.6), 1.0);
}

/// The app's name in neon, down the front of its tower.
fn facade(buf: &mut Buffer, area: Rect, t: &Tower, palette: &Palette) {
    let bottom = waterline(area.height) / 2 - 2;
    let roof = (f32::from(waterline(area.height)) - t.height_px) / 2.0;
    // Below the sign, the roof and any setback.
    let top = roof.max(0.0) as u16 + 2 + t.height_px as u16 / 14;
    let program = t.app_key.split('\t').next().unwrap_or_default();
    let letters: Vec<char> = program.to_uppercase().chars().collect();
    let is_plain_text = letters.iter().all(char::is_ascii_alphanumeric);
    let room = usize::from(bottom.saturating_sub(top));
    if t.width < 7 || letters.is_empty() || !is_plain_text || letters.len() > room {
        return;
    }
    let is_dark = t.blackout_remaining_ms > 0;
    let hue = APP_COLORS[t.slot % TOWER_COUNT];
    let ink = if is_dark {
        palette.building_edge
    } else {
        mix(hue, WHITE, 0.42)
    };
    let x = area.x + t.x + t.width / 2;
    // Right after a resize the city can still be wider than the screen.
    if x + 1 >= area.right() {
        return;
    }
    let plate = mix(
        palette.building_silhouette,
        hue,
        if is_dark { 0.0 } else { 0.1 },
    );
    for (y, letter) in (area.y + top..).zip(letters) {
        for x in [x - 1, x, x + 1] {
            buf[(x, y)].set_char(' ').set_bg(plate);
        }
        buf[(x, y)].set_char(letter).set_fg(ink);
    }
}

/// Fixed pinpricks in the upper sky.
fn stars(buf: &mut Buffer, sky: Rect) {
    for y in 0..sky.height * 6 / 10 {
        for x in 0..sky.width {
            let h = hash(x.into(), y.into());
            let (x, y) = (sky.x + x, sky.y + y);
            if h.is_multiple_of(43) && is_plain(buf, x, y) {
                let cell = &mut buf[(x, y)];
                cell.fg = mix(cell.bg, WHITE, 0.16 + 0.5 * unit(h >> 32));
                cell.set_char('·');
            }
        }
    }
}

fn rain(buf: &mut Buffer, sky: Rect, city: &CityState, palette: &Palette) {
    for drop in &city.rain {
        let (x, y) = (drop.x.floor() as u16, drop.y.floor() as u16);
        if x >= sky.width || y >= sky.height || !is_plain(buf, sky.x + x, sky.y + y) {
            continue;
        }
        let cell = &mut buf[(sky.x + x, sky.y + y)];
        cell.fg = mix(cell.bg, palette.accent_primary, 0.34);
        cell.set_char(match drop.slant {
            s if s < 0.45 => '│',
            _ => '╲',
        });
    }
}

/// Whether the two halves of a cell are close enough to put a character on it.
pub(super) fn is_plain(buf: &Buffer, x: u16, y: u16) -> bool {
    let cell = &buf[(x, y)];
    let halves = channels(cell.fg).into_iter().zip(channels(cell.bg));
    cell.symbol() == " " || halves.into_iter().all(|(a, b)| a.abs_diff(b) < 16)
}
