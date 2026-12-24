use clap::Parser;
use cyberpsych::app::{App, Options};
use cyberpsych::contracts::{TermCaps, ThemeId};
use cyberpsych::optic::{ActionWorker, DemoTerminator, LiveTerminator};
use cyberpsych::platform::OsBackend;
use cyberpsych::terminal::TerminalGuard;
use cyberpsych::worker::TelemetryWorker;
use ratatui::crossterm::event::{self, Event};
use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant};

/// How long an accepted termination request is watched for the process to exit.
const OBSERVE_EXIT_FOR: Duration = Duration::from_secs(10);
/// Redraw interval while nothing animates.
const STILL_FRAME: Duration = Duration::from_millis(250);

/// Your machine as a neon city: a live system monitor that glitches out under load.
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
    let kills = cyberpsych::contracts::DemoKillSwitch::default();
    let actions = ActionWorker::spawn(
        Box::new(LiveTerminator::new(Box::new(OsBackend), OBSERVE_EXIT_FOR)),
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
    let worker = TelemetryWorker::spawn(control, cli.seed, kills)?;
    let frame_time = Duration::from_nanos(1_000_000_000 / cli.fps);

    let mut last = Instant::now();
    while !app.should_quit() {
        let now = Instant::now();
        let size = guard.terminal.size()?;
        app.resize(size.width, size.height);
        if let Some(sample) = worker.try_take() {
            app.on_sample(sample);
        } else if !worker.is_alive() {
            return Err(io::Error::other(
                "the telemetry worker stopped unexpectedly",
            ));
        }
        app.frame(now, now - last);
        last = now;
        guard.terminal.draw(|f| app.draw(f))?;

        let interval = if app.is_still() {
            STILL_FRAME
        } else {
            frame_time
        };
        let deadline = now + interval;
        loop {
            if !event::poll(deadline.saturating_duration_since(Instant::now()))? {
                break;
            }
            match event::read()? {
                Event::Key(key) => app.on_key(key),
                Event::Resize(..) => {}
                _ => continue,
            }
            if app.control() != control {
                control = app.control();
                worker.set_control(control);
            }
            // Input shows on the next frame; while still, that frame should come right away.
            if app.is_still() || app.should_quit() {
                break;
            }
        }
    }
    Ok(())
}
