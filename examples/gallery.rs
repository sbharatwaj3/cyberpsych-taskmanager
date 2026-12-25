//! Prints one screen as 24-bit ANSI text, for judging the look by eye.
//!
//! `cargo run --example gallery -- <windows|demo> <seconds> <theme> <columns> <rows> [keys] [256|ascii]`
//!
//! `windows` is an invented but typical desktop; `keys` are typed at the end (`_` is Down,
//! `>` is Enter, `!` is Delete).

use cyberpsych::app::{App, Options};
use cyberpsych::contracts::*;
use cyberpsych::optic::{ActionWorker, DemoTerminator};
use cyberpsych::telemetry::DemoStressTelemetrySource;
use cyberpsych::worker::Published;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `(program, title, processes, CPU percent of the machine, memory MB, GPU percent, KB/s)`.
const DESKTOP: [(&str, &str, u32, f32, u64, f32, u64); 16] = [
    ("chrome", "Google Chrome", 23, 11.4, 3400, 6.0, 900),
    ("claude", "Claude", 14, 5.2, 2100, 2.0, 340),
    ("Code", "Visual Studio Code", 11, 3.1, 1500, 1.0, 120),
    ("vmmemWSL", "", 1, 2.4, 2600, 0.0, 0),
    ("Spotify", "Spotify", 5, 1.2, 420, 0.6, 45),
    ("dwm", "Desktop Window Manager", 1, 1.0, 180, 8.0, 0),
    ("Discord", "Discord", 6, 0.8, 610, 0.3, 22),
    ("explorer", "Windows Explorer", 1, 0.5, 210, 0.1, 4),
    (
        "svchost",
        "Host Process for Windows Services",
        84,
        0.4,
        890,
        0.0,
        60,
    ),
    ("System", "", 1, 0.4, 4, 0.0, 700),
    ("MsMpEng", "", 1, 0.3, 260, 0.0, 180),
    ("WindowsTerminal", "Windows Terminal", 1, 0.3, 96, 0.4, 0),
    (
        "EpicGamesLauncher",
        "Epic Games Launcher",
        1,
        0.1,
        340,
        0.0,
        0,
    ),
    ("OneDrive", "Microsoft OneDrive", 2, 0.0, 130, 0.0, 0),
    (
        "msedgewebview2",
        "Microsoft Edge WebView2",
        12,
        0.0,
        480,
        0.0,
        0,
    ),
    ("SearchHost", "", 1, 0.0, 88, 0.0, 0),
];

fn desktop(generation: u64, second: u64) -> SystemSnapshot {
    let mut s = fixtures::snapshot(SourceKind::Live, generation, second);
    let wave = |i: usize| 1.0 + 0.35 * ((second as f32) * 0.7 + i as f32 * 1.9).sin();
    s.processes.clear();
    for (i, (name, title, count, cpu, mb, gpu, kb)) in DESKTOP.into_iter().enumerate() {
        for n in 0..count {
            // The first process of an app does most of the work.
            let part = if n == 0 {
                0.5 + 0.5 / count as f32
            } else {
                0.5 / count as f32
            };
            s.processes.push(ProcessSample {
                identity: fixtures::identity(SourceKind::Live, 1000 * (i as u32 + 1) + n * 4),
                name: name.into(),
                title: (!title.is_empty()).then(|| title.into()),
                cpu_percent: Some(cpu * wave(i) * part * 16.0),
                memory_bytes: (mb as f32 * part) as u64 * (1 << 20),
                gpu_percent: Some(gpu * wave(i + 3) * part),
                disk_read_bytes_per_sec: Some((kb as f32 * 700.0 * part * wave(i)) as u64),
                disk_write_bytes_per_sec: Some((kb as f32 * 300.0 * part) as u64),
                exe_path: Some(format!("C:\\Program Files\\{title}\\{name}.exe")),
            });
        }
    }
    s.cpu_total_percent = Some(24.0 * wave(0));
    s.cpu_per_core = (0..16).map(|i| 24.0 * wave(i)).collect();
    s.ram_used_bytes = 20 * fixtures::GIB;
    s.gpu = Some(GpuMetrics {
        name: "GPU".into(),
        temp_celsius: None,
        utilization_percent: Some(14.0 * wave(2)),
        vram_bytes: None,
    });
    s.sensor_celsius = Some(52.0);
    s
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
    let arg = |i: usize, default: &'static str| args.get(i).map_or(default, String::as_str);
    let is_demo = arg(0, "windows") == "demo";
    let seconds: u64 = arg(1, "20").parse()?;
    let theme = match arg(2, "midnight") {
        "red" => ThemeId::RedCircuit,
        "amber" => ThemeId::AmberRain,
        "ghost" => ThemeId::Ghost,
        _ => ThemeId::MidnightGrid,
    };
    let (columns, rows): (u16, u16) = (arg(3, "120").parse()?, arg(4, "30").parse()?);

    let kills = DemoKillSwitch::default();
    // Both lanes are simulated: a preview must never be able to end anything.
    let lane = || Box::new(DemoTerminator::new(kills.clone()));
    let options = Options {
        demo: is_demo,
        theme,
        seed: 2077,
        reduced_motion: false,
        caps: TermCaps {
            truecolor: !matches!(arg(6, ""), "256" | "ascii"),
            unicode: arg(6, "") != "ascii",
        },
    };
    let mut app = App::new(options, ActionWorker::spawn(lane(), lane()));
    app.resize(columns, rows);
    let generation = app.control().generation;
    let mut demo = DemoStressTelemetrySource::new(2077, generation, kills.clone());
    let mut now = Instant::now();
    for second in 0..seconds {
        let snapshot = if is_demo {
            demo.sample()
        } else {
            Some(desktop(generation, second))
        };
        if let Some(snapshot) = snapshot {
            app.on_sample(Published {
                snapshot: Arc::new(snapshot),
                label: if is_demo {
                    "Demo (simulated)"
                } else {
                    "Windows"
                },
                captured: now,
            });
        }
        for _ in 0..20 {
            now += Duration::from_millis(50);
            app.frame(now, Duration::from_millis(50));
        }
    }
    for c in arg(5, "").chars() {
        let code = match c {
            '_' => KeyCode::Down,
            '>' => KeyCode::Enter,
            '!' => KeyCode::Delete,
            c => KeyCode::Char(c),
        };
        now += Duration::from_millis(400);
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), now);
        app.frame(now, Duration::from_millis(50));
    }
    let mut terminal = Terminal::new(TestBackend::new(columns, rows))?;
    terminal.draw(|frame| app.draw(frame))?;
    print!("{}", ansi(terminal.backend().buffer()));
    Ok(())
}
