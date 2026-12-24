//! Prints a fixture scene as 24-bit ANSI text, for judging the look by eye.
//!
//! `cargo run --example gallery -- <scene> <theme> <columns> <rows> [256|ascii]`

use cyberpsych::contracts::*;
use cyberpsych::renderer;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

const SCENES: &str =
    "baseline overclocked bleed overload optic finder help confirm blackout warmup";
const THEMES: [(&str, ThemeId); 4] = [
    ("midnight", ThemeId::MidnightGrid),
    ("red", ThemeId::RedCircuit),
    ("amber", ThemeId::AmberRain),
    ("ghost", ThemeId::Ghost),
];

/// The fixture city with varied tower heights and short infill between the towers.
fn skyline(city: &mut CityState) {
    let stride = (city.width / 7).clamp(16, 22);
    let mut towers = std::mem::take(&mut city.buildings);
    let sky = city.height * 2;
    towers.truncate(usize::from(city.width / stride));
    for (i, mut tower) in towers.into_iter().enumerate() {
        let i = i as u16;
        tower.x = i * stride + 1;
        tower.width = 11 + i * 5 % 4;
        tower.height_px = sky * (48 + i * 17 % 34) / 100;
        tower.window_cols = tower.width / 2 - 1;
        tower.window_rows = tower.height_px / 3;
        let x = tower.x + tower.width + 1;
        let infill = Building {
            x,
            width: (stride - tower.width - 1)
                .max(6)
                .min(city.width.saturating_sub(x)),
            height_px: sky * (22 + i * 13 % 20) / 100,
            window_cols: 2,
            window_seed: tower.window_seed + 900,
            billboard: None,
            ..tower.clone()
        };
        city.buildings.push(infill);
        city.buildings.push(tower);
    }
}

fn ansi(buf: &Buffer) -> String {
    let paint = |c: Color, layer: u8| match c {
        Color::Rgb(r, g, b) => format!("\x1b[{layer}8;2;{r};{g};{b}m"),
        Color::Indexed(i) => format!("\x1b[{layer}8;5;{i}m"),
        _ => format!("\x1b[{layer}9m"),
    };
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut x = 0;
        while x < buf.area.width {
            let cell = &buf[(x, y)];
            out += &paint(cell.fg, 3);
            out += &paint(cell.bg, 4);
            out += cell.symbol();
            x += unicode_width::UnicodeWidthStr::width(cell.symbol()).max(1) as u16;
        }
        out += "\x1b[0m\n";
    }
    out
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let scene = arg(0).unwrap_or("baseline");
    let theme = arg(1).unwrap_or("midnight");
    let theme = THEMES.iter().find(|(name, _)| *name == theme);
    let (Some((_, theme)), true) = (theme, SCENES.split(' ').any(|s| s == scene)) else {
        return Err(format!("scenes: {SCENES}; themes: midnight red amber ghost").into());
    };
    let columns: u16 = arg(2).unwrap_or("80").parse()?;
    let rows: u16 = arg(3).unwrap_or("24").parse()?;

    let (tier, celsius, ram, swap) = match scene {
        "baseline" | "warmup" | "help" => (PsychosisTier::Baseline, 46.0, 0.4, 0.05),
        "bleed" | "blackout" => (PsychosisTier::SignalBleed, 72.0, 0.75, 0.3),
        "overload" => (PsychosisTier::NeuralOverload, 88.0, 0.95, 0.5),
        _ => (PsychosisTier::Overclocked, 60.0, 0.58, 0.15),
    };
    let canvas = screen_layout(Rect::new(0, 0, columns, rows)).city;
    let mut city = fixtures::city(canvas.width, canvas.height, tier);
    skyline(&mut city);
    city.effective_temp_c = celsius;
    (city.ram_ratio, city.swap_ratio) = (ram, swap);
    if scene == "blackout"
        && let Some(sign) = city.buildings.iter_mut().find_map(|b| b.billboard.as_mut())
    {
        sign.blackout_remaining_ms = 900;
    }

    let snapshot = match scene {
        "warmup" => fixtures::warmup_snapshot(1),
        "overload" => fixtures::overload_snapshot(SourceKind::Live, 1, 10),
        _ => fixtures::snapshot(SourceKind::Live, 1, 10),
    };
    let mut optic = OpticOverlayState {
        show_help: scene == "help",
        fuzzy_open: scene == "finder",
        ..Default::default()
    };
    if matches!(scene, "optic" | "confirm") {
        let p = &snapshot.processes[1];
        optic.active = true;
        optic.drawer_progress = 1.0;
        optic.reticle_progress = 1.0;
        optic.target = Some(TargetDetails {
            identity: p.identity.clone(),
            name: p.name.clone(),
            cpu_percent: p.cpu_percent,
            memory_bytes: p.memory_bytes,
            disk_read_bytes_per_sec: p.disk_read_bytes_per_sec,
            disk_write_bytes_per_sec: p.disk_write_bytes_per_sec,
            exe_path: p.exe_path.clone(),
            cpu_history: (0..60)
                .map(|i| 40.0 + 38.0 * (i as f32 / 5.0).sin())
                .collect(),
            slot: Some(1),
        });
        optic.pending_flatline = (scene == "confirm").then(|| FlatlineRequest {
            identity: p.identity.clone(),
            displayed_name: p.name.clone(),
            source_generation: 1,
        });
    }
    if scene == "finder" {
        optic.fuzzy_query = "ch".into();
        optic.fuzzy_cursor = 1;
        optic.fuzzy_matches = snapshot.processes[..10]
            .iter()
            .map(|p| FuzzyMatch {
                identity: p.identity.clone(),
                name: p.name.clone(),
                cpu_percent: p.cpu_percent,
                memory_bytes: p.memory_bytes,
            })
            .collect();
    }

    let view = RenderView {
        city: &city,
        snapshot: Some(&snapshot),
        optic: &optic,
        palette: theme.palette(),
        status: SourceStatus {
            kind: SourceKind::Live,
            label: "LIVE",
            phase: if scene == "warmup" {
                SamplePhase::Warmup
            } else {
                SamplePhase::Fresh
            },
            paused: false,
        },
        reduced_motion: false,
        caps: TermCaps {
            truecolor: !matches!(arg(4), Some("256" | "ascii")),
            unicode: arg(4) != Some("ascii"),
        },
    };
    let mut terminal = Terminal::new(TestBackend::new(columns, rows))?;
    terminal.draw(|frame| renderer::draw(frame, &view))?;
    print!("{}", ansi(terminal.backend().buffer()));
    Ok(())
}
