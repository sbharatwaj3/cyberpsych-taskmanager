//! Last pass: fit the frame to terminals without truecolor or Unicode.

use super::channels;
use crate::contracts::TermCaps;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;
use unicode_width::UnicodeWidthStr;

pub(super) fn apply(buf: &mut Buffer, area: Rect, caps: TermCaps) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if !caps.unicode && !buf[(x, y)].symbol().is_ascii() {
                let cell = &mut buf[(x, y)];
                let wide = cell.symbol().width() > 1;
                to_ascii(cell);
                let style = cell.style();
                // The hidden half of a wide glyph has no style until it is uncovered.
                if wide && x + 1 < area.right() {
                    buf[(x + 1, y)].set_char(' ').set_style(style);
                }
            }
            if !caps.truecolor {
                let cell = &mut buf[(x, y)];
                cell.fg = quantize(cell.fg);
                cell.bg = quantize(cell.bg);
            }
        }
    }
}

fn to_ascii(cell: &mut Cell) {
    let symbol = cell.symbol().chars().next().unwrap_or(' ');
    let stand_in = match symbol {
        '▀' => return half_block(cell),
        '█' => '#',
        '░' => ':',
        '▒' => '%',
        '▓' => '#',
        '─' | '━' | '═' | '–' | '—' => '-',
        '│' | '┃' | '║' | '╏' => '|',
        '╱' => '/',
        '╲' => '\\',
        '╳' => 'x',
        '…' => '~',
        '°' | '\u{2800}' => ' ',
        '·' => '.',
        '▸' => '+',
        '▾' => '-',
        '▼' => 'v',
        '↑' => '^',
        '↓' => 'v',
        '●' => '*',
        '▌' | '▐' => '|',
        // More dots, denser character.
        '\u{2801}'..='\u{28FF}' => {
            b"..::-=+*#"[(symbol as u32 & 0xFF).count_ones() as usize] as char
        }
        '┏' | '┓' | '┗' | '┛' | '╔' | '╗' | '╚' | '╝' => '+',
        _ => '?',
    };
    cell.set_char(stand_in);
}

/// Shows the brighter half as a mark on the darker one, or nothing when they are close.
fn half_block(cell: &mut Cell) {
    let light = |c: Color| channels(c).iter().map(|&v| u32::from(v)).sum::<u32>();
    let (top, bottom) = (light(cell.fg), light(cell.bg));
    if bottom > top {
        std::mem::swap(&mut cell.fg, &mut cell.bg);
    }
    cell.set_char(match top.abs_diff(bottom) {
        0..60 => ' ',
        60..170 if top > bottom => '"',
        60..170 => '.',
        _ => '#',
    });
}

/// Nearest entry in the xterm 6x6x6 cube or gray ramp.
fn quantize(color: Color) -> Color {
    let Color::Rgb(..) = color else {
        return color;
    };
    let rgb = channels(color).map(i32::from);
    let distance = |c: [i32; 3]| (0..3).map(|i| (c[i] - rgb[i]).pow(2)).sum::<i32>();

    let level = |i: i32| if i == 0 { 0 } else { 55 + 40 * i };
    let cube = rgb.map(|v| if v < 48 { 0 } else { ((v - 35) / 40).max(1) });
    let gray = ((rgb.iter().sum::<i32>() / 3 - 3) / 10).clamp(0, 23);

    let index = if distance([8 + 10 * gray; 3]) < distance(cube.map(level)) {
        232 + gray
    } else {
        16 + 36 * cube[0] + 6 * cube[1] + cube[2]
    };
    Color::Indexed(index as u8)
}
