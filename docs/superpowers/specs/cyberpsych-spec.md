# MASTER EXECUTION PROMPT: CYBERPSYCH — Living Cyberpunk Skyline System Monitor & Neural Overload HUD

> **EXECUTION DIRECTIVE FOR CLAUDE CODE**
> Build the complete project described here in the current repository. Begin with Wave 0 and use the listed Superpowers skills where installed. Make routine, reversible decisions during the run. Surface a concrete blocker only when progress requires missing authorization, credentials, or an unavailable dependency. Report any verification you could not perform.

### Repository and orchestration rules

- Read the current directory's instructions and inspect Git status first. Initialize Git only for a new project. Work from the current authorized base or an isolated integration branch. Preserve existing work, never switch or commit over unrelated changes, and keep integration local unless the user explicitly requests a push or PR.
- In Wave 0, freeze the shared data types, cross-module API signatures, fixture data, and file ownership together. Register module shells so each worktree compiles and tests independently from the same base. When authors need shared data, publish a minimal synthetic fixture with realistic identities, states, and failure cases before dispatch. The lead may amend a demonstrated contract defect and communicate the exact change to affected agents.
- Dispatch the four independent workstreams concurrently when available. Use the spec and code review steps from subagent-driven development for their results. If a skill or concurrent dispatch is unavailable or the installed workflow requires sequential execution, keep the same module boundaries, apply the workflow directly in supported batches, and record the fallback. Never relaunch a completed workstream because it is waiting for merge.
- Run focused checks before merging, then run the full suite with the real application entry point from a clean checkout. Report commands, actual results, the platform and terminal tested, and remaining checks. Clean up only worktrees created for this job once their work is integrated.

---

## 1. Required Skills & Orchestration Lifecycle

Invoke the following skills explicitly at each phase—do not skip verification or TDD gates:

1. **Wave 0 — Repo Scaffold, `CLAUDE.md`, and Frozen Contracts (Single Context, Integration Branch)**
   - Check local `rustc --version` and `cargo --version`.
   - Initialize the Cargo project, write `CLAUDE.md` (Section 8), save this spec to `docs/superpowers/specs/cyberpsych-spec.md`, implement the shared contracts and module interfaces in Section 5 before feature logic, verify `cargo test` compiles cleanly, and commit to the integration branch (`chore: freeze contracts and scaffold workspace`).
2. **Wave 1A — Planning (`superpowers:writing-plans`)**
   - Invoke `superpowers:writing-plans` to write `docs/superpowers/plans/cyberpsych-plan.md`.
   - Partition implementation into **4 strictly disjoint workstreams** (Agents 1–4 in Section 6) plus **Wave 2: Integration & Polish**. Every task must list exact file paths and exact `cargo test` commands.
3. **Wave 1B — Isolated Worktrees (`superpowers:using-git-worktrees`)**
   - Invoke `superpowers:using-git-worktrees` to create 4 isolated branches/worktrees rooted at the Wave 0 commit:
     - `wt-telemetry` (`feat/telemetry`) → Agent 1
     - `wt-simulation` (`feat/simulation`) → Agent 2
     - `wt-renderer` (`feat/renderer`) → Agent 3
     - `wt-optic` (`feat/optic`) → Agent 4
4. **Wave 1C — Parallel Execution (`superpowers:dispatching-parallel-agents` + `superpowers:subagent-driven-development`)**
   - Dispatch all 4 workstreams concurrently via `superpowers:dispatching-parallel-agents`, with spec and code review for each result.
   - Every subagent MUST strictly enforce `superpowers:test-driven-development` (RED → GREEN → REFACTOR).
   - If a TUI design skill (e.g., `tui-design-skill`) is installed in the environment, Agent 3 MUST invoke it before writing rendering code; otherwise follow Section 7 verbatim.
   - If any compiler, borrow-checker, NVML, or `TestBackend` bug arises, invoke `superpowers:systematic-debugging`.
5. **Wave 1D — Contract Compliance Review (`superpowers:requesting-code-review`)**
   - Invoke `superpowers:requesting-code-review` on each worktree before merging into the integration branch. Reject any worktree that modified `src/contracts/` or touched another agent's directory.
6. **Wave 2 — Integration, End-to-End Verification & Finish**
   - Merge all four branches cleanly into the integration branch. Implement `src/main.rs`, README, and `tests/integration.rs` using `superpowers:test-driven-development`.
   - Invoke `superpowers:verification-before-completion`: run `cargo test --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo fmt --check`, and `cargo build --locked --release`. Check warnings and terminal behavior at the tested sizes (`80x24` and `160x48`), and clean `TestBackend` verification of all 4 Psychosis Tiers.
   - Invoke `superpowers:finishing-a-development-branch` to clean up temporary worktrees and report final build/run commands.

---

## 2. Project Concept & Complete Semantics

`cyberpsych` is a real-time, high-FPS cyberpunk terminal system monitor with user-confirmed process termination. Instead of static tables, your machine's live telemetry drives a procedural neon metropolis—and as your PC comes under heavy thermal, CPU, or memory stress, **the terminal UI itself degrades into Neural Overload**.

### 2.1 Live Telemetry → City World Mapping
Live telemetry controls the intensity of each effect. Animation interpolates the latest sample between polls. The demo source supplies synthetic telemetry through the same pipeline.

| OS Metric | Visual Representation in City Canvas |
| :--- | :--- |
| **RAM Usage (%)** | Lights skyscraper windows from street level upward across all buildings. |
| **Swap / Pagefile Pressure (%)** | Tints upper lit skyscraper windows from theme accent color to warning amber/orange. |
| **Per-Core CPU Load (%)** | Spawns and accelerates horizontal aerial "spinner" light-trails flying through sky lanes between towers. |
| **Top Processes (weighted CPU + RAM; show 6–8 when space permits)** | Claim glowing neon rooftop billboards displaying real process names + load (`RUSTC 44%`, `CHROME 19%`). If a process rises by at least 20 CPU percentage points or sustains at least 65% of one logical core, its sign flickers aggressively in crimson/magenta. |
| **Network Throughput (RX + TX KB/s)** | Drives slanted cyber-rain density and wind-slant angle across the sky. |
| **GPU Temp (NVML) or CPU-Load Thermal Proxy** | Smoothly shifts the vertical true-color sky gradient: deep indigo (`< 55°C`) → bruised violet (`55–75°C`) → furnace crimson smog (`> 75°C`). |
| **Disk I/O (Read + Write MB/s)** | Launches bright horizontal cargo shuttle light-bars along the street canyon floor. |

### 2.2 The 4 Neural Overload Escalation Tiers
A smoothed composite **`PsychosisIndex` (`0.00` to `1.00`)** is updated once for each new telemetry sample:
- Weighted normalized load: `0.30 * cpu_norm + 0.30 * ram_norm + 0.25 * thermal_norm + 0.15 * spike_bonus`
- Exponential Moving Average (`alpha = 0.22`) plus a 0.04 downward hysteresis gap on tier transitions so the UI never rapidly strobes when hovering on a threshold.

| Tier | Entry Threshold | Exit Threshold | Diegetic Visual & HUD Behavior |
| :--- | :--- | :--- | :--- |
| **0: `Baseline`** | Initial state | Rise at `>= 0.35` | Crisp neon skyline, clean double-line borders, calm ambient rain, minimal telemetry footer. |
| **1: `Overclocked`** | `>= 0.35` | `< 0.31` | Borders pulse warning yellow/cyan, denser aerial spinner lanes, single-cell flicker on #1 billboard. |
| **2: `SignalBleed`** | `>= 0.65` | `< 0.61` | Intermittent 1–2 cell horizontal scanline row shear, stray corrupted hex glyphs (`0xFA`, `░`, `▓`, `╳`) bleeding into sky cells, automatic corner-bracket reticle framing the top offending process. |
| **3: `NeuralOverload`** | `>= 0.85` | `< 0.81` | Short deterministic visual glitches in the city, a crimson Braille neural-load waveform, a breach banner naming the strongest valid contribution, and a suggested process to inspect. A suggestion never changes the active selection or initiates termination. |

### 2.3 Interactive "Optic Scan" Mode & Keybindings
- `Space` or `Tab`: Toggle **Optic Scan** overlay—dims background skyline slightly, stamps numbered targeting reticles (`[01]`–`[08]`) onto rooftop billboards, and slides up a compact inspector drawer at the bottom showing PID, process name, CPU%, RAM MB, disk I/O and executable path when available, and a 60-sample Braille CPU sparkline.
- `j` / `k` or `←` / `→`: Move targeting reticle smoothly between rooftop billboards.
- `/`: Open live fuzzy process finder across *all* running processes (not just the top 8 billboards); `Enter` locks target, `Esc` closes.
- `Shift+K`: Request **FLATLINE** for the selected process. Show its name, PID, and the exact action in a `[Y/N]` confirmation. Validate identity and protection under Section 2.5. Show a pending status when the OS accepts a request and apply the 1.5-second rooftop blackout and static burst only after that exact process exits. In demo mode the simulated process exits immediately.
- `t`: Cycle 4 curated true-color palettes (`MidnightGrid`, `RedCircuit`, `AmberRain`, `Ghost`).
- `d`: Toggle **Stress-Demo Mode**—swaps live OS polling for a scripted 45-second telemetry ramp (`Tier 0 → Tier 1 → Tier 2 → Tier 3 → simulated Flatline drop → Tier 0 recovery`) so every visual state can be previewed and tested deterministically without stressing real hardware.
- `p`: Pause or resume animation and the demo clock while keeping the UI responsive. Live sampling can continue. On resume use the freshest live sample and reset interpolation without replaying the backlog.
- `?`: Toggle compact keybind help overlay. `Esc` closes the active overlay or cancels a confirmation. Add `--reduced-motion` for a stable display with the tier and all numeric information still visible.
- `q` or `Ctrl+C`: Clean exit restoring terminal cursor, raw mode, and alternate screen.

### 2.4 Telemetry and Animation Semantics

- Give every sample a monotonic capture time, source generation, and sequence. Seeded demo time, live telemetry sampling, and render frame time are separate. Apply EMA and append history only once per fresh sample. Pause and resume never apply one sample twice. At a mode switch reset prior counters, histories, and EMA. Set the first valid EMA to the raw reading. Cross upper bounds inclusively and lower bounds strictly. Resolve multi-tier jumps in one evaluation.
- Clamp normalized inputs to 0–1. Use host CPU and RAM ratios and compute thermal contribution with `clamp((effective_temperature_c - 45) / 40, 0, 1)`. Label the CPU-derived estimate as a thermal proxy. Use a 0–1 score based on positive process CPU change versus its prior five available samples, scaled so a 40-point increase saturates it. With an insufficient baseline, use a zero spike contribution. Show unavailable metrics as such. Label the breach reason with the strongest supported source.
- Process CPU uses the one-logical-core scale and can exceed 100%. Global and per-core CPU use 0–100%. Use the specified CPU-plus-memory rank with deterministic ties. Keep histories by identity and add at most one point per sample. Warm up CPU and throughput before reporting valid readings. Derive rates from monotonic elapsed time and cumulative-counter deltas. Handle counter reset, device enumeration changes, or missing inputs as a new baseline. Use consistent display units and document conversion factors.
- Label source, warmup, unavailable sensors, and stale readings. After three seconds without a fresh live sample, mark the data stale and disallow live actions against it. NVML failure leaves the rest of the monitor usable. On WSL, label Linux guest readings. Do not attribute guest metrics to the Windows host.
- Keep polling, configurable frame refresh, and the 1.5-second blackout on separate monotonic schedules. Bound particles, frame steps, samples, and queues. Signal cancellation on shutdown. No render or input path waits for polling or a process operation.
- Prove that the fixed 45-second demo reaches all four tiers and cools to Baseline with the production 1 Hz EMA and hysteresis. Include an early simulated Flatline branch. Reset state on the next demo cycle. Keep synthetic identities isolated from OS identities.

### 2.5 Live Process Identity and Action Rules

- Monitoring, suggestion, selection, and termination are separate. Capture one target at request time, with PID, platform-native creation identity, owner, visible name, and source generation. Bind confirmation to that identity even when rankings change. Cancel when switching targets or sources, when pausing or quitting, or when a target becomes stale or disappears. A confirmation or keyboard repeat never retargets a process. Route modal keys only to the topmost overlay.
- Revalidate identity and current-user ownership on an identity-bound OS reference immediately before acting. Block critical OS or service processes, other owners, the app, its ancestors, the terminal, and any case where ownership cannot be established. Use the name denylist as an extra guard. Use current-user OS permissions without privilege escalation. Reject unsupported or ambiguous operations.
- On Linux/WSL, use a verified process descriptor for SIGTERM. On Windows, use a retained handle and verify its creation identity and owner before a forced terminate operation. Disclose the difference in the confirmation. Use an appropriate pinned binding and keep any low-level adapter small and documented. Platforms without a verified identity-bound backend, including macOS in this release, provide live metrics and a read-only inspector. Never fall back to signaling a bare PID.
- Distinguish pending request, confirmed exit, protected, already exited, identity changed, unsupported, permission denied, and other errors. A successful submission is pending until the same target is observed to have exited. Trigger the effect only on confirmed exit or simulated removal. Keep pending observation bounded and never repeat a signal automatically. Carry each request's original mode and generation. A mode switch cannot redirect an already submitted action.
- Tests use a fake backend by default. A live termination smoke test may target only the disposable child created for that test. Verify cancellation, PID reuse, and source switching with a spy that records calls to the OS adapter.

---

## 3. Tech Stack, Dependencies & Cross-Platform Safety

- **Language:** Rust. Check the installed toolchain, choose a compatible edition and dependency set, declare the minimum Rust version, and commit `Cargo.lock`. Resolve and type-check before dispatch.
- **Core Crates (verify compatibility with local `rustc` via `cargo add`):**
  - `ratatui` 0.30.x when compatible, with fallible terminal setup, restoration, and `TestBackend`. If compatibility requires a different supported release, align the API and record the version
  - `crossterm` aligned with the resolved Ratatui backend version and feature set. Use the supported re-export or a matching direct dependency
  - `sysinfo` compatible with the chosen toolchain. Verify refresh, CPU baseline interval, disk, and network APIs against the resolved version
  - `nvml-wrapper` with compatible platform configuration and runtime dynamic loading. Missing driver or sensor yields `gpu: None` and an accurate source indicator
  - `rand = "0.8"` + `rand_chacha = "0.3"` (seeded deterministic PRNG for city layout and glitch bursts)
  - `clap = { version = "4", features = ["derive"] }` (CLI flags: `--demo`, `--theme <name>`, `--fps <15..60>`, `--seed <u64>`, `--reduced-motion`)
  - `unicode-width = "0.2"` (safe display-width truncation for process billboards)
- **CLI Binary Name:** `cyberpsych`
- **Performance Target:** 30 FPS default, selectable up to 60 FPS. Treat under 2% of one core at idle as a target. Measure in a release build and report the OS, terminal size, and sample duration. Poll on a dedicated 1 Hz worker. Publish the latest sample in a bounded slot; a nonblocking reader keeps its previous frame if a publish is in progress. Process actions also run off the UI loop.

---

## 4. Repository Layout & Strict Disjoint File Ownership

```text
cyberpsych/
├── CLAUDE.md
├── Cargo.toml
├── Cargo.lock
├── README.md
├── docs/
│   └── superpowers/
│       ├── specs/cyberpsych-spec.md
│       └── plans/cyberpsych-plan.md
├── src/
│   ├── lib.rs                 # Lead-owned re-exports and Wave 0 module registration
│   ├── main.rs                # WAVE 2: CLI, 1Hz poll thread, 30FPS loop, panic hook
│   ├── contracts/             # WAVE 0 FROZEN — READ-ONLY FOR ALL WAVE 1 AGENTS
│   │   ├── mod.rs
│   │   ├── telemetry.rs
│   │   ├── world.rs
│   │   ├── actions.rs
│   │   └── theme.rs
│   ├── telemetry/             # AGENT 1 ONLY
│   │   ├── mod.rs
│   │   ├── live.rs
│   │   └── demo.rs
│   ├── simulation/            # AGENT 2 ONLY
│   │   ├── mod.rs
│   │   ├── skyline.rs
│   │   ├── particles.rs
│   │   └── psychosis.rs
│   ├── renderer/              # AGENT 3 ONLY
│   │   ├── mod.rs
│   │   ├── canvas.rs
│   │   ├── hud.rs
│   │   └── glitch.rs
│   └── optic/               # AGENT 4 ONLY
│       ├── mod.rs
│       ├── scanner.rs
│       ├── fuzzy.rs
│       └── killer.rs
└── tests/
    └── integration.rs         # WAVE 2: End-to-end TestBackend + demo ramp tests
```

**IRONCLAD RULE:** Wave 1 agents may READ `src/contracts/*` and add module unit tests inside their own folder, but MUST NEVER modify `src/contracts/*`, `Cargo.toml`, `src/lib.rs`, or any other agent's folder.

---

## 5. Frozen Contracts (`src/contracts/`) — Write & Commit in Wave 0

Treat the code below as baseline examples. During Wave 0 publish the corrected compiled types, cross-module API signatures, and fixtures. The rules in Sections 2.4–2.5 govern where this baseline omits fields.

- Add `ProcessIdentity` to samples, billboards, fuzzy results, selection, confirmation, history keys, and termination outcomes. Include PID, OS creation identity and owner as separate fields. Represent unknown identity and metric availability explicitly. Keep live and synthetic identities distinct.
- Include source generation, sample sequence, validity and monotonic capture time in snapshots, with validity for rate warmup and unavailable GPU telemetry. Missing disk metrics and paths are allowed. Document the units and timestamp conventions. Include a typed identity-bound request and outcome. Tracking a PID is display state and cannot be used alone to authorize termination.
- Freeze interfaces for sampling, city update, rendering, scanner state, demo controls, and process actions. Give all worktrees synthetic snapshot and event fixtures. Use elapsed time for visual effects rather than a hard-coded frame count.

### `src/contracts/telemetry.rs`
```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub creation_id: Option<String>,
    pub owner_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessSample {
    pub identity: ProcessIdentity,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub disk_read_bytes_per_sec: u64,
    pub disk_write_bytes_per_sec: u64,
    pub exe_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuMetrics {
    pub name: String,
    pub temp_celsius: f32,
    pub utilization_percent: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SystemSnapshot {
    pub timestamp_ms: u64, // Monotonic milliseconds within source generation.
    pub source_generation: u64,
    pub sample_sequence: u64,
    pub cpu_total_percent: f32,
    pub cpu_per_core: Vec<f32>,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
    pub disk_read_bytes_per_sec: u64,
    pub disk_write_bytes_per_sec: u64,
    pub gpu: Option<GpuMetrics>,
    pub top_processes: Vec<ProcessSample>,
    pub all_processes: Vec<ProcessSample>,
}

impl SystemSnapshot {
    pub fn ram_ratio(&self) -> f32 {
        if self.ram_total_bytes == 0 { 0.0 } else { (self.ram_used_bytes as f32 / self.ram_total_bytes as f32).clamp(0.0, 1.0) }
    }
    pub fn swap_ratio(&self) -> f32 {
        if self.swap_total_bytes == 0 { 0.0 } else { (self.swap_used_bytes as f32 / self.swap_total_bytes as f32).clamp(0.0, 1.0) }
    }
    pub fn effective_temp_celsius(&self) -> f32 {
        if let Some(gpu) = &self.gpu {
            gpu.temp_celsius
        } else {
            // Smooth thermal proxy from CPU load when GPU sensor is unavailable
            38.0 + (self.cpu_total_percent.clamp(0.0, 100.0) * 0.52)
        }
    }
}

pub trait TelemetrySource: Send {
    fn sample(&mut self) -> SystemSnapshot;
    fn source_name(&self) -> &'static str;
}
```

### `src/contracts/world.rs`
```rust
use super::telemetry::ProcessIdentity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PsychosisTier {
    Baseline,
    Overclocked,
    SignalBleed,
    NeuralOverload,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PsychosisState {
    pub index: f32,         // 0.00..=1.00 smoothed
    pub raw_index: f32,     // unsmoothed instant value
    pub tier: PsychosisTier,
    pub breach_reason: Option<String>,
    pub neural_history: Vec<f32>, // ring buffer (max 64 samples) for top Braille waveform
}

#[derive(Debug, Clone, PartialEq)]
pub struct Billboard {
    pub slot_index: usize,
    pub identity: ProcessIdentity,
    pub label: String,
    pub load_percent: f32,
    pub is_spiking: bool,
    pub blackout_remaining_ms: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Building {
    pub id: usize,
    pub x: u16,             // left column in world space
    pub width: u16,         // columns (6..=14)
    pub height_px: u16,     // half-block vertical height (2px per terminal row)
    pub window_cols: u16,
    pub window_rows: u16,
    pub window_seed: u64,
    pub billboard: Option<Billboard>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrafficSpinner {
    pub x: f32,
    pub y_px: u16,
    pub speed: f32,         // cols/sec (signed for direction)
    pub trail_len: u8,
    pub core_index: usize,
    pub hot: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RainDrop {
    pub x: f32,
    pub y: f32,
    pub speed: f32,
    pub slant: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreetShuttle {
    pub x: f32,
    pub speed: f32,
    pub width: u8,
    pub is_write: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CityState {
    pub width: u16,
    pub height: u16,
    pub tick: u64,
    pub buildings: Vec<Building>,
    pub spinners: Vec<TrafficSpinner>,
    pub rain: Vec<RainDrop>,
    pub shuttles: Vec<StreetShuttle>,
    pub psychosis: PsychosisState,
    pub ram_ratio: f32,
    pub swap_ratio: f32,
    pub effective_temp_c: f32,
    pub net_kbps: f32,
    pub disk_mbps: f32,
}
```

### `src/contracts/actions.rs`
```rust
use super::telemetry::ProcessIdentity;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatlineRequest {
    pub identity: ProcessIdentity,
    pub displayed_name: String,
    pub source_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserAction {
    ToggleOptic,
    TargetNext,
    TargetPrev,
    OpenFuzzySearch,
    FuzzyInput(char),
    FuzzyBackspace,
    FuzzyConfirm,
    FuzzyCancel,
    RequestFlatline,
    ConfirmFlatline,
    CancelFlatline,
    CycleTheme,
    ToggleDemoMode,
    TogglePause,
    ToggleHelp,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpticOverlayState {
    pub active: bool,
    pub selected_slot: usize,
    pub selected_identity: Option<ProcessIdentity>,
    pub selected_process_name: Option<String>,
    pub selected_cpu_history: Vec<f32>, // up to 60 samples
    pub selected_memory_bytes: u64,
    pub selected_disk_bps: u64,
    pub selected_exe_path: Option<String>,
    pub fuzzy_open: bool,
    pub fuzzy_query: String,
    pub fuzzy_matches: Vec<(ProcessIdentity, String, f32, u64)>,
    pub fuzzy_cursor: usize,
    pub pending_flatline: Option<FlatlineRequest>,
    pub status_banner: Option<(String, u16)>, // (message, ticks_remaining)
    pub show_help: bool,
    pub paused: bool,
    pub demo_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KillOutcome {
    Pending { identity: ProcessIdentity },
    Flatlined { identity: ProcessIdentity },
    Protected { identity: ProcessIdentity, reason: String },
    AlreadyExited { identity: ProcessIdentity },
    IdentityChanged { identity: ProcessIdentity },
    Unsupported { reason: String },
    PermissionDenied { identity: ProcessIdentity },
    Failed { identity: ProcessIdentity, error: String },
}

pub trait ProcessTerminator: Send {
    fn request_termination(&self, request: &FlatlineRequest) -> KillOutcome;
}
```

### `src/contracts/theme.rs`
```rust
use ratatui::style::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeId {
    MidnightGrid,
    RedCircuit,
    AmberRain,
    Ghost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub id: ThemeId,
    pub name: &'static str,
    pub bg_sky_cool: Color,
    pub bg_sky_warm: Color,
    pub bg_sky_hot: Color,
    pub building_silhouette: Color,
    pub building_edge: Color,
    pub window_lit: Color,
    pub window_swap: Color,
    pub window_off: Color,
    pub accent_primary: Color,
    pub accent_secondary: Color,
    pub warning: Color,
    pub danger: Color,
    pub text_dim: Color,
    pub text_bright: Color,
}

impl ThemeId {
    pub fn next(self) -> Self {
        match self {
            Self::MidnightGrid => Self::RedCircuit,
            Self::RedCircuit => Self::AmberRain,
            Self::AmberRain => Self::Ghost,
            Self::Ghost => Self::MidnightGrid,
        }
    }
    pub fn palette(self) -> Palette {
        match self {
            Self::MidnightGrid => Palette {
                id: self, name: "MIDNIGHT GRID",
                bg_sky_cool: Color::Rgb(10, 10, 22),
                bg_sky_warm: Color::Rgb(32, 12, 42),
                bg_sky_hot: Color::Rgb(64, 10, 24),
                building_silhouette: Color::Rgb(16, 18, 30),
                building_edge: Color::Rgb(36, 46, 72),
                window_lit: Color::Rgb(0, 240, 255),
                window_swap: Color::Rgb(252, 238, 10),
                window_off: Color::Rgb(24, 28, 44),
                accent_primary: Color::Rgb(0, 240, 255),
                accent_secondary: Color::Rgb(255, 0, 85),
                warning: Color::Rgb(252, 238, 10),
                danger: Color::Rgb(255, 24, 68),
                text_dim: Color::Rgb(110, 124, 150),
                text_bright: Color::Rgb(235, 244, 255),
            },
            Self::RedCircuit => Palette {
                id: self, name: "RED CIRCUIT",
                bg_sky_cool: Color::Rgb(10, 8, 10),
                bg_sky_warm: Color::Rgb(34, 8, 12),
                bg_sky_hot: Color::Rgb(78, 8, 16),
                building_silhouette: Color::Rgb(18, 14, 16),
                building_edge: Color::Rgb(72, 24, 30),
                window_lit: Color::Rgb(235, 235, 240),
                window_swap: Color::Rgb(255, 92, 56),
                window_off: Color::Rgb(30, 22, 26),
                accent_primary: Color::Rgb(255, 32, 54),
                accent_secondary: Color::Rgb(245, 245, 250),
                warning: Color::Rgb(255, 168, 36),
                danger: Color::Rgb(255, 0, 34),
                text_dim: Color::Rgb(138, 118, 122),
                text_bright: Color::Rgb(252, 246, 248),
            },
            Self::AmberRain => Palette {
                id: self, name: "AMBER RAIN",
                bg_sky_cool: Color::Rgb(12, 20, 24),
                bg_sky_warm: Color::Rgb(42, 24, 12),
                bg_sky_hot: Color::Rgb(84, 34, 10),
                building_silhouette: Color::Rgb(18, 22, 24),
                building_edge: Color::Rgb(58, 72, 68),
                window_lit: Color::Rgb(255, 168, 48),
                window_swap: Color::Rgb(255, 94, 34),
                window_off: Color::Rgb(26, 32, 34),
                accent_primary: Color::Rgb(255, 158, 44),
                accent_secondary: Color::Rgb(42, 212, 204),
                warning: Color::Rgb(255, 204, 64),
                danger: Color::Rgb(255, 64, 32),
                text_dim: Color::Rgb(128, 144, 138),
                text_bright: Color::Rgb(255, 240, 220),
            },
            Self::Ghost => Palette {
                id: self, name: "GHOST PHOSPHOR",
                bg_sky_cool: Color::Rgb(6, 16, 12),
                bg_sky_warm: Color::Rgb(12, 32, 20),
                bg_sky_hot: Color::Rgb(44, 24, 16),
                building_silhouette: Color::Rgb(10, 22, 16),
                building_edge: Color::Rgb(28, 86, 56),
                window_lit: Color::Rgb(48, 255, 148),
                window_swap: Color::Rgb(198, 255, 64),
                window_off: Color::Rgb(16, 34, 24),
                accent_primary: Color::Rgb(48, 255, 148),
                accent_secondary: Color::Rgb(118, 255, 224),
                warning: Color::Rgb(220, 255, 72),
                danger: Color::Rgb(255, 74, 92),
                text_dim: Color::Rgb(84, 144, 112),
                text_bright: Color::Rgb(220, 255, 236),
            },
        }
    }
}
```

---

## 6. Parallel Agent Workstream Specifications (Wave 1)

### Agent 1 — Telemetry Collector & Stress Demo (`src/telemetry/`)
- **`live.rs` (`LiveTelemetrySource`):**
  - Wraps `sysinfo::System`, `sysinfo::Networks`, and optional `nvml_wrapper::Nvml` (initialized via `Nvml::init().ok()`, never panicking if unavailable).
  - Computes real per-second network deltas and disk read/write rates from elapsed time between samples.
  - Sorts `top_processes` (top 8) by composite score `cpu_percent + (mem_ratio * 100.0 * 0.6)`. Includes all non-idle processes in `all_processes`.
- **`demo.rs` (`DemoStressTelemetrySource`):**
  - Deterministic, self-looping 45-second synthetic telemetry curve with realistic Cyberpunk process names (`RED_CIRCUIT.EXE`, `NEURAL_SYNC`, `RELAY_DAEMON`, `RUSTC`, `CHROME`, `CYBERDECK_NET`, `DOCKERD`, `OBS_ENC`).
  - Smoothly ramps through Tier 0 (0–10s) → Tier 1 (10–20s) → Tier 2 (20–30s) → Tier 3 breach (30–39s) → abrupt culprit drop & cool-down recovery (39–45s). Support a mock termination event keyed to the selected synthetic identity. Feed the changed telemetry through the same smoothing and renderer as live data.
- **Required TDD Tests:** Counter delta, warmup, reset and zero-division behavior, NVML-absent fallback, and deterministic demo snapshots. Wave 2 feeds those snapshots into the production tier evaluator and verifies all four tiers and recovery.

### Agent 2 — Procedural City & Psychosis Physics (`src/simulation/`)
- **`skyline.rs`:** Deterministically generates buildings spanning the viewport width (gracefully regenerating layout on terminal resize while preserving existing billboard assignments). Provide several tall buildings with rooftop clearance at `80x24`. Lower the number of billboard slots or shorten labels as width requires. Full fuzzy search remains available.
- **`particles.rs`:** Steps `TrafficSpinner` entities (density & velocity driven by `cpu_per_core`), `RainDrop` kinematics (density & slant driven by `net_kbps`), and `StreetShuttle` bars (driven by `disk_mbps`) using fixed `dt_secs`.
- **`psychosis.rs`:** Computes smoothed `PsychosisIndex` with EMA (`alpha = 0.22`), spike detection (rolling delta against previous 5 snapshots), hysteresis thresholds (Section 2.2), human-readable `breach_reason` (`"GPU THERMAL 84°C"`, `"RAM SATURATION 94%"`, `"CPU SPIKE: RUSTC 92%"`), and 64-sample `neural_history`.
- **Flatline FX:** Expose a 1.5-second blackout keyed by confirmed process identity and measured by monotonic elapsed time. Hold the matching billboard slot briefly if the target vanishes between samples.
- **Required TDD Tests:** Hysteresis non-oscillation around `0.35`/`0.65`/`0.85`, resize stability from `80x24` to `200x60`, deterministic seeded skyline reproducibility, blackout countdown decay.

### Agent 3 — High-FPS City Canvas, HUD & Post-Process GlitchPass (`src/renderer/`)
- **`canvas.rs`:** Renders the skyline directly using Unicode half-blocks (`▀`, `▄`, `█`) for 2× vertical resolution:
  - Interpolates vertical sky gradient across rows using `effective_temp_c` (`bg_sky_cool` → `bg_sky_warm` → `bg_sky_hot`).
  - Draws building silhouettes, edge highlights, deterministic lit/unlit/swap-amber windows proportional to `ram_ratio` and `swap_ratio`.
  - Draws aerial spinners with fading tails, slanted rain streaks (`╱`, `│`, `╏`), street shuttles, and glowing rooftop billboards (with `unicode-width` safe truncation and `[01]`–`[08]` Optic reticles when Optic Scan is active).
- **`hud.rs`:**
  - Top 2-row status header: theme-styled title, Psychosis Tier badge, live **Unicode Braille (`U+2800..U+28FF`) neural-load waveform**, and a `// BREACH //` status when Tier ≥ 2.
  - Bottom 1-row live telemetry footer (CPU%, RAM GB, GPU °C/VRAM or Proxy °C, NET KB/s, DISK MB/s, key hints).
  - Optic Inspector Drawer (overlays bottom 6 rows when active): targeted process details + 60-sample Braille CPU sparkline + inline `[Y/N]` flatline confirmation bar.
  - Centered modal overlays for Fuzzy Search (`/`) and Keybind Help (`?`).
- **`glitch.rs` (`GlitchPass`):**
  - Pure post-processing pass operating directly on `&mut ratatui::buffer::Buffer` using a seeded `ChaCha8Rng` derived from `city.tick`:
    - `Baseline`: No-op.
    - `Overclocked`: Subtle luminance flicker on #1 spiking billboard cells only.
    - `SignalBleed`: 1–2 random horizontal row shifts (±1–2 cols) every few ticks + scattered corrupted hex/block glyphs in sky cells + warning accent border tint.
    - `NeuralOverload`: Multi-row shear bursts, chromatic foreground swaps toward `palette.danger`, corrupted glitch glyphs, and static noise burst on any billboard with `blackout_remaining_ms > 0`.
- **Required TDD Tests:** Ratatui `TestBackend` tests at `80x24` and `160x48` verifying zero panics, confirming `GlitchPass` leaves `Baseline` buffers untouched and measurably mutates cells at `NeuralOverload`, and verifying Optic/Fuzzy/Help overlays render cleanly.

### Agent 4 — Optic Scanner, Fuzzy Search & Safe Flatliner (`src/optic/`)
- **`scanner.rs`:** Manages `OpticOverlayState`, syncs billboard targets from `CityState`, maintains 60-sample CPU ring buffers keyed by `ProcessIdentity` and pruned when targets exit, and handles all `UserAction` state transitions cleanly.
- **`fuzzy.rs`:** Case-insensitive subsequence fuzzy scorer ranking matching processes by match quality + CPU load, returning top 10 hits.
- **`killer.rs`:** Implements `ProcessTerminator` with a strict cross-platform protected-process denylist (PIDs `0`, `1`, `4`, current `std::process::id()`, plus lowercase names: `system`, `registry`, `smss.exe`, `csrss.exe`, `wininit.exe`, `services.exe`, `lsass.exe`, `winlogon.exe`, `svchost.exe`, `init`, `systemd`, `launchd`, `kernel_task`). The denylist supplements identity, ownership and protection checks in Section 2.5. Implement live and demo behavior through separate, injected adapters returning typed outcomes. Verify the demo path cannot reach the live adapter.
- **Required TDD Tests:** Protected PID/name rejection (must never attempt kill), confirmation state machine (`RequestFlatline` → `ConfirmFlatline` vs `CancelFlatline`), ring-buffer cap at 60 samples, fuzzy match ordering, mock `ProcessTerminator` verification.

---

## 7. TUI Visual & Unicode Guardrails

- Always respect `unicode-width` when placing billboard labels and HUD badges—never slice Rust `&str` at arbitrary byte indices.
- Use the full layout at `80x24` and above and a compact layout from `60x16` to that threshold. Below `60x16`, show a fitted resize message with a working quit key. Resize while search, help, or confirmation is open without clipping its active controls. When an action view cannot fit, cancel the outstanding confirmation.
- Never hardcode raw ANSI escape codes inside strings; use `ratatui::style::{Color, Modifier, Style}` exclusively.
- Use fallible terminal setup and restore terminal state on quit, Ctrl+C, early setup failure, normal errors, and unwinding panics. Coordinate an RAII guard with the Ratatui version's existing panic handler. Restore cursor, raw mode and alternate screen exactly once where possible. Detect a non-interactive terminal and return an actionable error without changing it.
- Clip effects to the city canvas. Keep process details, target identity, confirmations, and key prompts stable. Filter control characters and misleading formatting controls out of OS names and paths before rendering. Respect grapheme and terminal cell widths. Support reduced motion and a legible fallback for limited colors or glyph support.

---

## 8. `CLAUDE.md` Content (Write in Wave 0)

```markdown
# CYBERPSYCH — Agent Operating Rules

## Architecture Invariants
- `src/contracts/` is FROZEN after Wave 0. Parallel agents MUST NOT edit `src/contracts/`, `Cargo.toml`, or any sibling module folder.
- Keep visual glitches in `src/renderer/glitch.rs` on the city buffer region. Keep the inspector, dialogs, and controls stable.
- Telemetry polling runs exclusively on a 1 Hz background thread; the render loop MUST never block on OS calls.
- NVIDIA NVML is optional at runtime. Missing or failed GPU sensing yields `gpu: None` and an explicitly labeled CPU thermal proxy.

## Verification Commands
- Unit & integration tests: `cargo test --locked --all-targets`
- Lints (must pass with zero warnings): `cargo clippy --locked --all-targets -- -D warnings`
- Formatting: `cargo fmt --check`
- Release build: `cargo build --locked --release`
- Visual test run (demo ramp): `cargo run --locked -- --demo`
```

---

## 9. Final Acceptance Criteria

- [ ] `cargo test --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo build --locked --release` all pass with zero warnings.
- [ ] `cyberpsych --demo` visibly ramps through all 4 Psychosis Tiers with smooth skyline windows, aerial traffic, rain, Braille waveform, and buffer glitch effects.
- [ ] Live telemetry targets Windows 11, Linux/WSL, and macOS. Compile/test on available hosts and record exactly which hosts received a live smoke test, including one without NVIDIA NVML. List unexercised hosts as unverified.
- [ ] `Space` toggles Optic Scan, `/` fuzzy-searches processes, and `Shift+K` confirms one protected or eligible identity according to Section 2.5. The blackout plays after confirmed exit. A reused PID, denied request, or demo fixture never triggers live action.
- [ ] Resizing down to `80x24` and below `60x16` never panics; `q` restores terminal cleanly.
- [ ] Confirm the demo reaches all four tiers, recovers, and loops with the real evaluator. Compare at least two render FPS settings. EMA history, process spike detection, and effect duration follow samples or elapsed time, not frame count.
- [ ] Test fast mode switches, stale samples, paused input, NVML absence, zero swap, process churn and PID reuse, counter resets, and repeated confirmation keys. A sample or action result from the old source cannot update the new source.
- [ ] Verify restoration in a real terminal on supported local paths and record what was exercised. Verify a clean release build using the lockfile and deliver a README with install steps, demo and live commands, controls, platform permissions, metric units, and measured or unverified performance.
- [ ] Use original branding and process fixtures. Preserve the four supplied color palettes under the names in Section 5.

## 10. Implementation References

- [Ratatui installation and matching Crossterm versions](https://ratatui.rs/installation/)
- [Ratatui terminal setup and restoration](https://docs.rs/ratatui/latest/ratatui/init/index.html)
- [sysinfo process CPU semantics and refresh](https://docs.rs/sysinfo/latest/sysinfo/struct.Process.html)
- [Linux process descriptor signaling](https://man7.org/linux/man-pages/man2/pidfd_send_signal.2.html)
- [Windows process creation timestamps](https://learn.microsoft.com/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes)
- [Windows termination and completion](https://learn.microsoft.com/windows/win32/api/processthreadsapi/nf-processthreadsapi-terminateprocess)
