# CYBERPSYCH

Your task manager as a neon city. Type `cybertask` in any terminal on Windows to see what is slowing the machine down, and end it.

![The list and the city, with sample data](docs/list.png)

The list works like Task Manager: processes are grouped into apps, every column sorts, and the heavier the use, the warmer the cell. The sentence at the top names the bottleneck. The city is the same data as a picture: each of the biggest apps is a tower, in the same color as its row.

| You see | It means |
| :-- | :-- |
| A tower | One app. The taller, the more it uses of the column you sort by; the exact value is on its sign |
| Lit windows in a tower | How busy that app is |
| Lit windows in the background | Memory in use |
| Glow on the horizon, blue to magenta to orange | Overall load |
| Moon, white to red | Temperature |
| Lights in the sky | Busy processor cores |
| Rain, and the shuttles on the quay | Network, and disk reads and writes |

Under heavy load the city starts to glitch. The list, the totals and the signs stay steady.

![The demo, overloaded](docs/demo.png)

## Install

### Windows, through WSL (recommended with Smart App Control)

Windows **Smart App Control** blocks every unsigned program, including ones you compile yourself, and has no exception list. So the program runs inside WSL and reads *Windows* through Windows' own PowerShell. Nothing has to be turned off.

Needs WSL with Ubuntu, and [Rust](https://rustup.rs) and a C compiler inside it. Then, in PowerShell:

```powershell
git clone https://github.com/sbharatwaj3/cyberpsych-taskmanager
cd cyberpsych-taskmanager
powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1
```

This builds the program, puts a small launcher in `%USERPROFILE%\.cybertask\bin` and adds that folder to your user `PATH`. Open a new terminal and type `cybertask`. If WSL has been idle, it takes about 5 seconds to wake up; the first readings follow about 3 seconds later.

### Natively on Windows, Linux or macOS

```sh
cargo install --locked --path .   # Rust 1.95 or newer
cyberpsych
```

Unsigned prebuilt programs are attached to each [CI run](https://github.com/sbharatwaj3/cyberpsych-taskmanager/actions).

| Option | |
| :-- | :-- |
| `--demo` | Start in the simulated 45-second demo |
| `--guest` | Inside WSL: show the Linux guest instead of Windows |
| `--theme <name>` | `midnight-grid` (default), `red-circuit`, `amber-rain`, `ghost` |
| `--fps <15..60>` | Default 30 |
| `--seed <n>` | Movement of rain and traffic |
| `--reduced-motion` | Nothing moves by itself |
| `--ascii` | For fonts without block and Braille characters |

## Keys

Everything can also be clicked: rows, column titles, towers, the hints at the bottom, and the buttons of the question. The wheel scrolls. Hold `Shift` to select text with the mouse.

| Key | |
| :-- | :-- |
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | Choose an app |
| `Enter` / `→` `←` | Show or hide the processes of an app |
| `Del` | End the chosen app or process, after a `Y/N` question |
| `/` | Search by name or PID; `Esc` clears |
| `s` | Sort by the next column |
| `v` | City and list, list only, city only |
| `t` `d` `p` | Colors, demo, pause |
| `?` `q` | Help, quit |

## Ending tasks

`Del` asks first and says how many processes are meant. On Windows they end at once, so unsaved work is lost. Linux programs are asked to close (`SIGTERM`).

Every process is tied to its PID, creation time and owner, and is held open while those are checked and while it is ended. If it exits, or its PID goes to another program, nothing is sent. Programs that only share a file name are separate apps. Refused are processes of other users, services, critical Windows processes, terminals, and whatever `cybertask` itself runs in; an app that hosts it, such as an editor with a built-in terminal, is left alone as a whole. It never asks for administrator rights and never retries. A tower goes dark only when its app was seen to end.

On macOS nothing can be ended, because there is no verified way to hold on to one exact process there.

## Readings

- One sample per second. `--` means not available, never zero.
- CPU is a share of the whole machine, as in Task Manager. The total is Windows' *% Processor Time*; Task Manager's own total can differ, because it may use a different counter.
- Memory of a process on Windows is its private working set, as in Task Manager. GB and MB are 1024-based.
- GPU shows the busiest engine. Per app it is available on the Windows host only.
- I/O per app is everything it reads and writes, which on Windows includes the network and other devices. The Disk total covers the disks only.
- Temperature comes from an NVIDIA GPU, or from the machine's own sensor. Without either it is estimated from the CPU load and marked `about`.
- Load = 0.30 CPU + 0.30 memory + 0.25 temperature (45 to 85 °C) + 0.15 for a sudden jump of one process, smoothed.
- After 4 seconds without a sample the header says `Not updating` and nothing can be ended.

Known limits: ending the program from outside (`kill`) skips the screen cleanup; run `reset` afterwards. On macOS an idle process may keep showing its last CPU value.

## Performance

On a Ryzen AI 9 465 with about 430 Windows processes, seen from WSL: the program itself uses about 3% of one core, and its PowerShell reader about 11% of one core. Together that is about 0.7% of the machine. Your terminal needs some more to draw a large animated window; `--reduced-motion` avoids that.

## What has been tested

| Host | Automated tests | Real program in a terminal |
| :-- | :-- | :-- |
| Windows 11 through WSL 2 | yes, including reading the real host and ending a throwaway Windows process | Windows console: start, list, mouse, sorting, quit. Total CPU, memory and disk compared with `Get-Counter` |
| Windows Server, native (GitHub Actions) | yes, including ending a throwaway process | ConPTY: live, demo, resize, quit |
| Ubuntu (GitHub Actions) | yes, including ending a throwaway process | pty: live, demo, resize, quit |
| macOS (GitHub Actions) | yes | pty: live, demo, resize, quit |

Not tested: ending a task by hand through the finished interface on Windows, any machine with an NVIDIA GPU, and Windows in a language other than English.

## Development

`cargo test --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo fmt --check`. `python scripts/smoke.py <binary>` drives the real program in a pseudo-terminal (on Windows, `pip install pywinpty` first). `cargo run --example gallery -- windows 20 midnight 160 48` prints one screen with sample data. CI runs the tests on Windows, Linux and macOS.

The code is split into `contracts` (shared types), `platform` (reading and ending processes), `telemetry`, `simulation` (the city's state), `renderer`, `tasks` (the list), `optic` (termination policy) and `app`. Differences from the original spec are listed in [docs/DEVIATIONS.md](docs/DEVIATIONS.md).
