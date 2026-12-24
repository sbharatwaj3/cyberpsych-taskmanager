# CYBERPSYCH Implementation Plan

> **For agentic workers:** Tasks 1–4 run in parallel, one worktree each. Task 5 runs after all four merge. Use superpowers:test-driven-development for every step.

**Goal:** A cross-platform terminal system monitor whose live telemetry drives a procedural neon city that visibly degrades under load, with safe, user-confirmed process termination.

**Architecture:** A 1 Hz polling worker publishes snapshots into a latest-value slot. The UI thread feeds each fresh snapshot once to the simulation and scanner, then renders a pure function of `RenderView`. Terminations run on a separate action worker through identity-pinned OS objects.

**Tech Stack:** Rust 2024, ratatui 0.30 (its re-exported crossterm), sysinfo, nvml-wrapper, clap 4, rand 0.8 / rand_chacha 0.3, rustix (Linux), windows-sys (Windows).

**Spec:** `docs/superpowers/specs/cyberpsych-spec.md`. Where this plan or `src/contracts/` differs from the spec, `docs/DEVIATIONS.md` records why and the contracts win.

## Global Constraints

- `src/contracts/`, `src/platform/`, `Cargo.toml`, `Cargo.lock`, `src/lib.rs` are read-only in Tasks 1–4. Edit only your own folder. Report a contract defect; do not work around it silently.
- Public signatures already present in your module shell are frozen. Adding private items is fine.
- `None` means unavailable or warming up. Never render or compute it as a real zero reading.
- Consumers apply each `(source_generation, sample_sequence)` once and drop history when the generation changes. EMA, histories and spike baselines never advance on frames.
- Seed all randomness with `ChaCha8Rng`. Derive visuals from `elapsed_ms`, never a frame count.
- No panics on any terminal size, including 0x0. No `unwrap` on OS data.
- Never index a `&str` by bytes for display; use `contracts::fit_text`.
- Large-area luminance or color flashes change at most 3 times per second (photosensitive safety, WCAG 2.3.1).
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean. No `#[allow(dead_code)]`.
- Comments explain only a why the code cannot show.

## Review Focus

1. A process name with escape sequences, bidi overrides or wide glyphs: rendered inert and aligned (Tasks 1, 3).
2. The confirmed target exits or its PID is recycled between `Shift+K` and `Y`: nothing is signalled, the user is told (Task 4).
3. The terminal shrinks below 60x16 while `[Y/N]` is open: confirmation cancelled, resize message shown, `q` works (Tasks 3, 5).
4. A laptop sleeps for an hour then resumes: rates are computed from real elapsed time or re-baselined, animation does not fast-forward (Tasks 1, 2).
5. Hundreds of short-lived processes per second: per-identity maps are pruned and stay bounded (Tasks 1, 2, 4).

---

### Task 1: Telemetry (`feat/telemetry`)

**Files:** `src/telemetry/{mod,live,demo}.rs` with in-file unit tests.

**Interfaces:** Consumes `contracts::{SystemSnapshot, sort_by_rank, sanitize, …}`, `platform::{probe, is_wsl_guest}`. Produces `LiveTelemetrySource::new(generation)`, `DemoStressTelemetrySource::new(seed, base_generation, kills)`, both `TelemetrySource`.

**Live**
- [ ] Pure `RateCounter` helper with tests first: first reading `None`; `1000 → 3000` over 2 s = `Some(1000)`; counter decrease = `None` and re-baseline; zero elapsed = `None`; a counter that appears later warms up alone.
- [ ] Key network and disk counters per device, so adding or removing a device never creates a spike: test with a device appearing holding a huge cumulative value, and one disappearing. Total is `None` only when no device has a rate.
- [ ] Sampling gap over 5 s (sleep/resume, or a long pause): discard the interval and warm up again; test through an injected elapsed time.
- [ ] `sysinfo` refresh: only CPU usage, memory, networks, disk I/O, and processes with CPU, memory, disk usage, exe (once). No threads-as-processes on Linux. First sample leaves CPU fields `None`/empty.
- [ ] Process identity from `platform::probe`, cached by `(pid, sysinfo start_time)` and pruned to processes alive in the current sample. Exclude the Windows idle process (PID 0) and Linux kernel threads. Sanitize names and paths. Per-process CPU keeps the one-core scale, unnormalized.
- [ ] NVML via `Nvml::init().ok()` on Windows/Linux only; a missing driver, device or temperature gives `gpu: None`. Do not retry init every sample.
- [ ] `source_name`: `LIVE // WSL GUEST` when `is_wsl_guest()`, else `LIVE`.
- [ ] Smoke test: two samples 300 ms apart have sequences 0 and 1, RAM total > 0, CPU `Some` on the second, and contain this test's own PID with a matching `probe` identity (Windows/Linux).

**Demo** (one `sample()` call = one demo second; no clocks)
- [ ] Test first: two sources with the same seed emit equal snapshots for 90 samples; `source_generation` is `base` for samples 0–44 and `base + 1` for 45–89, sequences restart at 0.
- [ ] Synthetic names: `RED_CIRCUIT.EXE`, `NEURAL_SYNC`, `RELAY_DAEMON`, `RUSTC`, `CHROME`, `CYBERDECK_NET`, `DOCKERD`, `OBS_ENC`, plus about 12 background names. Identities use `SourceKind::Demo` and the generation as `creation_id`.
- [ ] Ramp so the production formula (spec 2.2, 2.4: EMA alpha 0.22, first value raw, spike = max process rise over its mean of the prior 5 samples / 40) enters Overclocked in seconds 8–13, SignalBleed in 18–23, NeuralOverload in 28–34, and is below 0.31 by sample 44. A test-only reimplementation of the formula asserts these windows. Sustaining tier 3 needs the spike term, so the culprit `RED_CIRCUIT.EXE` keeps climbing on the multi-core scale.
- [ ] At second 39 the culprit is removed and listed once in `simulated_exits`; load falls hard.
- [ ] Early Flatline: an identity in the kill switch disappears from the next sample on. If it is the culprit, load falls and the index recovers to Baseline before the cycle ends when killed at second 30; `simulated_exits` stays empty for user kills, and also at second 39. The next cycle clears the set and restores the full cast. A kill of a non-culprit removes just that process.
- [ ] GPU present in the demo with a temperature that ramps; network, disk and swap also ramp so every visual appears.

### Task 2: Simulation (`feat/simulation`)

**Files:** `src/simulation/{mod,skyline,particles,psychosis}.rs` with in-file unit tests.

**Interfaces:** Consumes `SystemSnapshot`. Produces `CitySimulation` and `PsychosisEvaluator` as declared in the shells.

**Psychosis**
- [ ] Raw = `0.30 cpu + 0.30 ram + 0.25 thermal + 0.15 spike`; thermal = `clamp((t − 45)/40, 0, 1)`; missing input contributes 0. First sample sets the index to raw; afterwards `index += 0.22 (raw − index)`. Same sample twice changes nothing. New generation resets everything.
- [ ] Spike: per identity, current CPU minus the mean of its previous five samples; 0 with fewer than five; max over processes, `/40`, clamped.
- [ ] Tier: enter at `>= 0.35 / 0.65 / 0.85`; leave below `0.31 / 0.61 / 0.81` strictly; multi-tier jumps resolve in one call. Tests cover each exact boundary, oscillation of ±0.03 around each threshold, and a direct 0 → 3 → 0 jump.
- [ ] `is_spiking`: rise of at least 20 points over that same baseline, or at least 65% for 3 consecutive samples.
- [ ] `breach_reason` from the largest weighted contribution, formats `CPU LOAD 97%`, `RAM SATURATION 94%`, `GPU THERMAL 84°C`, `THERMAL PROXY 88°C`, `CPU SPIKE: RUSTC 92%`. `suggestion`: the spiking process if the spike leads, else the top-ranked process by the relevant resource. Both `Some` only at SignalBleed and above.
- [ ] `neural_history` appends `index` once per sample, capped at 64. Per-identity histories pruned when a process leaves.

**Skyline**
- [ ] Deterministic for (seed, width, height). Buildings 6–14 wide, spanning the width with small gaps, never past the right edge. Billboard slots: 6–8 when width allows, at least 4 at 78x19, never overlapping; hosts are wide enough for a readable label and keep at least 2 rows clear above the roof for the sign.
- [ ] Sticky assignment: a process keeps its slot while it stays in the top set; newcomers fill vacated slots. `resize` keeps assignments where slots remain. `slot_index` runs left to right.
- [ ] Blackout: `trigger_blackout` starts 1500 ms, decays by `advance(dt)`, is unaffected by repeats, and holds the slot even though the process is gone from later samples; then the slot is released. Works when the process already left the skyline in the sample that arrived first (remember the last assignment for one sample).

**Particles**
- [ ] Spinners in sky lanes: count and speed rise with per-core load (cap 48); `hot` at ≥ 80%. Rain: density and slant rise with `net_kbps` on a log scale, with a light ambient minimum (cap 400, scaled by area). Shuttles: rise with `disk_mbps` (cap 12), read/write in proportion.
- [ ] `advance` clamps one step to 100 ms (longer gaps are skipped, not replayed). Test: 1 s as 15 steps and as 60 steps gives the same rain displacement within 1%. Everything stays bounded and in range from 1x1 to 300x100.
- [ ] Displayed `ram_ratio`, `swap_ratio`, `effective_temp_c`, `net_kbps`, `disk_mbps` ease toward the newest sample over about 1 s of elapsed time. Reduced motion: no particles, values jump.

### Task 3: Renderer (`feat/renderer`)

**Files:** `src/renderer/{mod,canvas,hud,glitch}.rs` with in-file unit tests, plus `examples/gallery.rs` (prints fixture scenes as ANSI for eyeballing).

**Interfaces:** Consumes `RenderView`, `screen_layout`, `fixtures`. Produces `renderer::draw(&mut Frame, &RenderView)`.

- [ ] Order: canvas → glitch (clipped to `layout.city`) → border, header, footer → drawer → modals → capability pass. Header, drawer, dialogs and footer are therefore never distorted; test that all cells outside `layout.city` are identical with glitches on and off.
- [ ] Canvas: vertical sky gradient by `effective_temp_c` (cool below 55, warm 55–75, hot above 75, smooth); half-block silhouettes; windows lit from street level upward by `ram_ratio` across all buildings, topmost lit rows tinted `window_swap` by `swap_ratio`; spinners with fading tails; rain `╱ │ ╏` by slant; shuttles on the street row; billboards on rooftops as `NAME 44%`, spiking ones in danger/secondary flicker at no more than 3 Hz.
- [ ] Optic active: sky and buildings dim, billboards stay bright, each shows `[01]`…`[08]`, the target gets a bracket reticle interpolated by `reticle_progress`. From SignalBleed up without a selection, corner brackets frame the `suggestion` billboard.
- [ ] Glitch, seeded from `elapsed_ms / 333`: Baseline no-op; Overclocked flickers the first spiking billboard; SignalBleed shears 1–2 rows by 1–2 cells and scatters `0xFA ░ ▓ ╳` in sky cells; NeuralOverload multi-row bursts, foreground swaps toward `danger`. A billboard with `blackout_remaining_ms > 0` goes dark with static noise in every tier. Reduced motion: no glitch; blackout is a static dark sign reading `OFFLINE`.
- [ ] Header: title, source label, tier badge with index, Braille waveform of `neural_history`, state words `WARMUP` / `STALE` / `PAUSED`; from SignalBleed `// BREACH // <reason>` and at NeuralOverload `INSPECT: <name>`. Border double-line, calm at Baseline, warning-tinted above.
- [ ] Footer: CPU, RAM GiB, temperature (`GPU 61°C` or `PROXY 60°C`), VRAM when known, NET KB/s, DISK MB/s, key hints as space allows. `None` prints `--`, never 0. Priority-drop fields at narrow widths rather than cutting mid-value.
- [ ] Drawer (6 rows, slides by `drawer_progress`): PID, name, CPU, RAM MB, disk I/O, path, owner state, 60-sample Braille sparkline; confirmation as `FLATLINE <name> (PID n)? <termination_notice> [Y/N]`, always fully visible at 60x16. Status banner row. Read-only targets say `READ-ONLY`.
- [ ] Modals: finder (query, up to 10 rows with name, PID, CPU, RAM, cursor row) and help (every key). Both fit 60x16.
- [ ] TooSmall: centered size message with `q quits`. No panic for any size 0..=100 x 0..=40, tested in every tier with every overlay.
- [ ] Capability pass: `truecolor: false` leaves no `Color::Rgb`; `unicode: false` leaves only ASCII symbols.

### Task 4: Optic (`feat/optic`)

**Files:** `src/optic/{mod,scanner,fuzzy,killer}.rs` with in-file unit tests.

**Interfaces:** Consumes `CityState`, `SystemSnapshot`, `platform::{ProcessBackend, PinnedProcess, PlatformError}`. Produces `OpticScanner`, `LiveTerminator`, `DemoTerminator`, `ActionWorker`.

- [ ] Fuzzy: `search(query, &[ProcessSample]) -> Vec<FuzzyMatch>`; case-insensitive subsequence; exact > prefix > contiguous > word-start > scattered; ties by CPU then PID; at most 10; empty query lists by rank.
- [ ] Scanner: opening the optic locks the leftmost billboard if nothing is locked; next/prev move by slot and wrap; the finder can lock any process (`slot: None` if off the skyline) and opens the optic. The target follows identity, not slot. CPU histories for every process seen, one point per fresh sample, capped at 60, pruned on exit. When the target exits, its details are cleared and any confirmation is cancelled with a banner.
- [ ] Overlay precedence: confirmation > help > finder > optic; `Dismiss` closes the topmost only. While a confirmation is open every action except `ConfirmFlatline` and `Dismiss` is ignored.
- [ ] Confirmation: captures the request once; a rank change never alters it; a second `ConfirmFlatline` returns `None`; opening the finder, changing target, source reset, disallowed actions or target exit cancels it. Refused up front with a banner when identity or owner is `None` or actions are disallowed. A request already submitted and still `Pending` for that identity is not submitted again.
- [ ] `apply_report`: wrong generation ignored; each outcome has distinct wording.
- [ ] `LiveTerminator`, in this order, each failure ending with no signal: source is `Live`; identity complete; PID/name denylist (spec list plus Windows shell/terminal hosts and common Linux terminal/session names); not in `lineage()`; `current_owner()` known and equal to the request's owner; open pinned; pinned identity equals the request (`IdentityChanged` otherwise); `protection()` is `Ok(None)` (an error counts as protected); re-read identity; terminate once; `Pending`; watch in ≤ 100 ms slices until exit, `observe_for`, or worker shutdown → `Flatlined` / `StillRunning`.
- [ ] Spy tests over a recording fake backend assert the exact number of `terminate` calls (0 for every refusal: PID reuse, wrong owner, unknown owner, denylisted name in any case, lineage, protection error, demo identity, unsupported platform; 1 for success and for a target that never exits).
- [ ] `ActionWorker`: one thread, bounded queue of 4, routes by source; a demo request with a live spy records zero live calls and vice versa; dropping the worker returns promptly even mid-observation; a panicking terminator yields a `Failed` report, not a dead worker.
- [ ] One live test: spawn a disposable `sleep 60` / `ping -n 60 127.0.0.1` child and end it through `LiveTerminator<OsBackend>`; assert `Pending` then `Flatlined`. Skip only on unsupported platforms.

### Task 5: Integration (lead)

**Files:** `src/{main,app,terminal,worker}.rs`, `tests/integration.rs`, `README.md`, `docs/DEVIATIONS.md`, `.github/workflows/ci.yml`.

- [ ] `terminal.rs`: refuse non-interactive stdio; RAII guard and panic hook sharing one restore-once flag; a worker-thread panic must not tear down the screen under a running UI.
- [ ] `worker.rs`: owns the source, 1 Hz on a monotonic schedule without catch-up bursts, latest-value slot, commands for mode/pause/shutdown, survives a panicking source by reporting it.
- [ ] `app.rs`: key routing by topmost overlay, fresh-sample application once, staleness after 3 s, mode switch isolation, pause/resume, resize. Fully testable with injected time and fake terminators.
- [ ] `tests/integration.rs`: demo through the real evaluator reaches all tiers, recovers and loops, identically at 15 and 60 FPS; rapid mode switching; stale samples; PID churn; TestBackend at 80x24 and 160x48 in all four tiers.
- [ ] CI on Windows, Linux and macOS: fmt, clippy, test, release build.
