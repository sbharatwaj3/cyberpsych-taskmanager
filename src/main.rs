use clap::Parser;
use cyberpsych::app::{App, Options};
use cyberpsych::contracts::{TermCaps, ThemeId};
use cyberpsych::optic::{ActionWorker, DemoTerminator, LiveTerminator};
use cyberpsych::platform::{OsBackend, ProcessBackend};
use cyberpsych::terminal::{TerminalGuard, background_panic};
use cyberpsych::worker::TelemetryWorker;
use ratatui::crossterm::event::{self, Event};
use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// How long an accepted termination request is watched for the process to exit.
const OBSERVE_EXIT_FOR: Duration = Duration::from_secs(10);
/// Redraw interval while nothing animates.
const STILL_FRAME: Duration = Duration::from_millis(250);

/// Your task manager as a neon city: see what is slowing the machine down, and end it.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Start in the scripted 45-second stress demo (toggle with `d`)
    #[arg(long)]
    demo: bool,
    /// midnight-grid, red-circuit, amber-rain or ghost (cycle with `t`)
    #[arg(long, value_name = "NAME", default_value = "midnight-grid", value_parser = parse_theme)]
    theme: ThemeId,
    /// Frames per second
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(15..=60))]
    fps: u64,
    /// Seed for the city layout and demo
    #[arg(long, default_value_t = 2077)]
    seed: u64,
    /// No particles, glitches or slides; every reading stays visible
    #[arg(long)]
    reduced_motion: bool,
    /// Inside WSL: watch the Linux guest instead of Windows
    #[arg(long)]
    guest: bool,
    /// Draw with ASCII characters only
    #[arg(long)]
    ascii: bool,
}

fn parse_theme(name: &str) -> Result<ThemeId, String> {
    match name.to_ascii_lowercase().as_str() {
        "midnight-grid" => Ok(ThemeId::MidnightGrid),
        "red-circuit" => Ok(ThemeId::RedCircuit),
        "amber-rain" => Ok(ThemeId::AmberRain),
        "ghost" => Ok(ThemeId::Ghost),
        _ => Err("expected midnight-grid, red-circuit, amber-rain or ghost".into()),
    }
}

fn detect_caps(ascii: bool) -> TermCaps {
    let var = |name| std::env::var(name).unwrap_or_default().to_ascii_lowercase();
    let truecolor = cfg!(windows)
        || matches!(var("COLORTERM").as_str(), "truecolor" | "24bit")
        || !var("WT_SESSION").is_empty();
    TermCaps {
        truecolor,
        unicode: !ascii && var("TERM") != "linux",
    }
}

#[cfg(target_os = "linux")]
fn can_reach_windows_host() -> bool {
    cyberpsych::platform::windows_host::is_available()
}

#[cfg(not(target_os = "linux"))]
fn can_reach_windows_host() -> bool {
    false
}

/// Must match the telemetry source: a PID means nothing on the other side.
fn live_backend(windows_host: bool) -> Box<dyn ProcessBackend> {
    #[cfg(target_os = "linux")]
    if windows_host {
        return Box::new(cyberpsych::platform::windows_host::WindowsHostBackend::new());
    }
    let _ = windows_host;
    Box::new(OsBackend)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        // The guard inside `run` has restored the terminal by now, so this is visible.
        Err(e) => {
            eprintln!("cyberpsych: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> io::Result<()> {
    let mut guard = TerminalGuard::enter()?;
    let windows_host = !cli.guest && can_reach_windows_host();
    let kills = cyberpsych::contracts::DemoKillSwitch::default();
    let actions = ActionWorker::spawn(
        Box::new(LiveTerminator::new(
            live_backend(windows_host),
            OBSERVE_EXIT_FOR,
        )),
        Box::new(DemoTerminator::new(kills.clone())),
    );
    let options = Options {
        demo: cli.demo,
        theme: cli.theme,
        seed: cli.seed,
        reduced_motion: cli.reduced_motion,
        caps: detect_caps(cli.ascii),
    };
    let mut app = App::new(options, actions);
    let mut control = app.control();
    let worker = TelemetryWorker::spawn(control, cli.seed, kills, windows_host)?;
    let frame_time = Duration::from_nanos(1_000_000_000 / cli.fps);

    let mut last = Instant::now();
    while !app.should_quit() {
        let now = Instant::now();
        let size = guard.terminal.size()?;
        app.resize(size.width, size.height);
        if let Some(sample) = worker.try_take() {
            app.on_sample(sample);
        } else if !worker.is_alive() {
            let cause = background_panic().unwrap_or_default();
            return Err(io::Error::other(format!("telemetry stopped: {cause}")));
        }
        app.frame(now, now - last);
        last = now;
        guard.terminal.draw(|f| app.draw(f))?;

        let interval = if app.is_still() {
            STILL_FRAME
        } else {
            frame_time
        };
        let mut deadline = now + interval;
        while event::poll(deadline.saturating_duration_since(Instant::now()))? {
            match event::read()? {
                Event::Key(key) => app.on_key(key, Instant::now()),
                Event::Mouse(mouse) => app.on_mouse(mouse),
                _ => {}
            }
            if app.control() != control {
                control = app.control();
                worker.set_control(control);
            }
            // While still, show input or a new size at the normal frame rate.
            deadline = deadline.min(now + frame_time);
            if app.should_quit() || Instant::now() >= deadline {
                break;
            }
        }
    }
    Ok(())
}
