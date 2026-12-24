//! Drawing. A pure function of `RenderView`. Agent 3.

mod canvas;
mod caps;
mod glitch;
mod hud;
mod overlay;
mod signs;

use crate::contracts::*;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

/// Everything that flickers changes on this one clock, so effects never add up to more
/// than three changes per second in the same place.
const TICK_MS: u64 = 333;

pub fn draw(frame: &mut Frame, view: &RenderView) {
    let area = frame.area();
    render(frame.buffer_mut(), area, view);
}

fn render(buf: &mut Buffer, area: Rect, view: &RenderView) {
    let layout = screen_layout(area);
    if layout.mode == LayoutMode::TooSmall {
        hud::too_small(buf, area, &view.palette);
    } else {
        canvas::draw(buf, layout.city, view);
        signs::draw(buf, layout.city, view);
        glitch::apply(buf, layout.city, view);
        if layout.mode == LayoutMode::Full {
            hud::border(buf, layout.city_frame, view);
        }
        hud::header(buf, layout.header, view);
        hud::footer(buf, layout.footer, view);
        // The confirmation lives in the drawer and is always the topmost overlay.
        if view.optic.pending_flatline.is_some() {
            overlay::modals(buf, area, view);
            overlay::drawer(buf, layout.drawer, view);
        } else {
            overlay::drawer(buf, layout.drawer, view);
            overlay::modals(buf, area, view);
        }
    }
    caps::apply(buf, area, view.caps);
}

fn channels(color: Color) -> [u8; 3] {
    match color {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [0; 3],
    }
}

/// `t = 0` is `a`, `t = 1` is `b`.
fn mix(a: Color, b: Color, t: f32) -> Color {
    let (a, b) = (channels(a), channels(b));
    let c = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8;
    Color::Rgb(c(0), c(1), c(2))
}

fn scale(color: Color, factor: f32) -> Color {
    mix(Color::Rgb(0, 0, 0), color, factor)
}

fn bold(fg: Color, bg: Color) -> Style {
    plain(fg, bg).add_modifier(Modifier::BOLD)
}

fn plain(fg: Color, bg: Color) -> Style {
    Style::new().fg(fg).bg(bg)
}

fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    for pos in area.intersection(buf.area).positions() {
        let cell = &mut buf[pos];
        cell.reset();
        cell.set_style(style);
    }
}

/// Writes text left to right, clipped to a single row.
struct Pen<'a> {
    buf: &'a mut Buffer,
    x: u16,
    y: u16,
    end: u16,
}

impl<'a> Pen<'a> {
    fn new(buf: &'a mut Buffer, row: Rect) -> Self {
        let row = row.intersection(buf.area);
        Self {
            buf,
            x: row.x,
            y: row.y,
            // A zero-height row accepts nothing.
            end: if row.height == 0 { row.x } else { row.right() },
        }
    }

    fn left(&self) -> usize {
        usize::from(self.end.saturating_sub(self.x))
    }

    fn put(&mut self, text: &str, style: Style) -> &mut Self {
        if self.left() > 0 {
            let left = self.left();
            self.x = self.buf.set_stringn(self.x, self.y, text, left, style).0;
        }
        self
    }
}

#[cfg(test)]
mod tests;
