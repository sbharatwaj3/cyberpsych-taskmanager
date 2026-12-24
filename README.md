# CYBERPSYCH

Your machine as a neon city. A terminal system monitor whose live telemetry drives a procedural skyline, and whose interface breaks down as the load climbs.

![The demo at Neural Overload](docs/demo.png)

| You see | It means |
| :-- | :-- |
| Lit windows, street level upward | RAM in use |
| Amber windows at the top of the lit part | Swap / page file pressure |
| Light trails between towers | Load per CPU core (more, faster, hot at 80%) |
| Rooftop signs | Top processes by CPU + RAM; crimson flicker means a spike |
| Rain density and slant | Network throughput |
| Sky from indigo to violet to crimson | GPU temperature, or a CPU-based estimate labelled `PROXY` |
| Shuttles on the street | Disk reads and writes |

Four tiers follow a smoothed load index: **Baseline**, **Overclocked** (0.35), **Signal Bleed** (0.65) and **Neural Overload** (0.85). From Signal Bleed up, the header names the main cause and brackets mark a process worth inspecting; at Neural Overload the header names it too. It only ever suggests; nothing is selected or ended for you.

## Install and run

Needs [Rust](https://rustup.rs) 1.95 or newer.

```sh
git clone https://github.com/sbharatwaj3/cyberpsych-taskmanager
cd cyberpsych-taskmanager
cargo run --locked --release -- --demo   # 45-second scripted tour, no real load
cargo run --locked --release             # live
cargo install --locked --path .          # put `cyberpsych` on your PATH
```

Prebuilt binaries for Windows, Linux and macOS are attached to each [CI run](https://github.com/sbharatwaj3/cyberpsych-taskmanager/actions). They are unsigned.

**Windows:** the usual toolchain needs the Visual Studio C++ Build Tools. **Smart App Control**, if it is on, blocks every unsigned program, including ones you compile yourself (`os error 4551`). In that case run it inside WSL, where it reports the Linux guest and not your Windows host.

| Option | |
| :-- | :-- |
| `--demo` | Start in the demo |
| `--theme <name>` | `midnight-grid` (default), `red-circuit`, `amber-rain`, `ghost` |
| `--fps <15..60>` | Default 30 |
| `--seed <n>` | City layout; the same seed gives the same skyline |
| `--reduced-motion` | No particles, glitches or slides; every reading stays |
| `--ascii` | For fonts without block and Braille characters |

On Windows true color is assumed. Elsewhere it is detected from `COLORTERM` or Windows Terminal; if your terminal supports it but the sky looks banded, run with `COLORTERM=truecolor`.

## Keys

| Key | |
| :-- | :-- |
| `Space` / `Tab` | Optic Scan: target signs, open the inspector |
| `j` `k` / `←` `→` | Next / previous target |
| `/` | Find any process; `Enter` locks it, `Esc` closes |
| `Shift+K` | Flatline the target, after a `Y/N` confirmation |
| `t` `d` `p` | Theme, demo on/off, pause |
| `?` | Help |
| `Esc` | Close the topmost overlay |
| `q` / `Ctrl+C` | Quit |

## Ending processes

`Shift+K` asks first, showing the name, the PID and what will happen. Linux and WSL send `SIGTERM`. Windows has no polite equivalent, so it ends the process at once and unsaved work is lost.

The confirmation is tied to one process instance by PID, creation time and owner, held through a kernel handle (Windows) or pidfd (Linux). If the process exits, its PID is reused, or it turns into another program, nothing is sent. CYBERPSYCH refuses processes of other users, critical system processes and services, its own ancestors, terminals, and anything it cannot identify. It never asks for elevated rights and never retries. The rooftop goes dark only after the exit was observed.

On macOS the inspector is read-only, because there is no verified identity-bound way to end a process there.

## Readings

- Sampled once per second. `--` means not available, never zero. Rates appear with the second sample. On Windows, a newly seen process shows its CPU from the third.
- CPU in the footer is 0–100% of the machine. Per process it is 0–100% **per core**, so a process using four cores reads 400%.
- RAM and VRAM: GiB / MiB (1024-based). NET: KB/s, received plus sent (1 KB = 1000 bytes). DISK: MB/s, read plus write (1 MB = 1,000,000 bytes).
- GPU data needs an NVIDIA card and driver, and covers the first GPU. Otherwise temperature is `PROXY`: 38 °C + 0.52 × CPU%.
- Load index = 0.30 CPU + 0.30 RAM + 0.25 thermal (45 °C to 85 °C) + 0.15 process spike, smoothed with α = 0.22 per sample.
- After 3 seconds without a sample the header says `STALE` and live actions are refused.

Known limits: on macOS, an idle process may keep showing its last CPU value (a `sysinfo` behaviour). On Windows, per-process disk figures include all file and device I/O. Ending CYBERPSYCH itself from outside (`kill`) skips the screen cleanup; run `reset` afterwards.

## Performance

Measured with a release build on WSL 2 (Ubuntu 26.04, Ryzen AI 9 465), 20 seconds each, percent of one core, excluding the terminal's own work:

| | |
| :-- | :-- |
| Live, 80x24, 30 FPS | 0.8% |
| Live, 80x24, 60 FPS | 1.6% |
| Live, 160x48, 30 FPS | 1.6% |
| Demo under full load, 160x48 | 2.3% |
| `--reduced-motion`, 80x24 | 0.3% |
| Live, 80x24, 30 FPS, **430 processes** | 3.3% |

All but the last were taken with about 30 processes. Reading every process once a second dominates on a busy machine, so a typical desktop will be over the 2% design target. Native Windows and macOS are not measured.

## What has been tested

| Host | Automated tests | Real program in a terminal |
| :-- | :-- | :-- |
| WSL 2, Ubuntu 26.04 (no NVIDIA GPU) | yes | tmux: live, demo, all overlays, and ending a throwaway process through the UI |
| Windows Server (GitHub Actions) | yes, including ending a throwaway process | ConPTY: live, demo, resize, quit |
| Ubuntu (GitHub Actions) | yes, including ending a throwaway process | pty: live, demo, resize, quit |
| macOS (GitHub Actions) | yes | pty: live, demo, resize, quit |

Not tested: a Windows 11 desktop, Windows Terminal, macOS Terminal, or any machine with an NVIDIA GPU.

## Development

`cargo test --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo fmt --check`. `python scripts/smoke.py <binary>` drives the real program in a real pseudo-terminal (on Windows, `pip install pywinpty` first). CI runs all of it on Windows, Linux and macOS.

The code is split into `contracts` (shared types), `platform` (OS process adapter), `telemetry`, `simulation`, `renderer`, `optic` (targeting and termination) and `app`. Differences from the original spec are listed in [docs/DEVIATIONS.md](docs/DEVIATIONS.md).
