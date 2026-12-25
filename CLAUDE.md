# CYBERPSYCH — Agent Operating Rules

## Architecture Invariants
- When several agents work in parallel, `src/contracts/`, `src/platform/`, `Cargo.toml` and `src/lib.rs` are frozen for them, and so is every module but their own.
- Keep visual glitches in `src/renderer/glitch.rs` on the city buffer region. The list, totals, signs and dialogs stay stable.
- From WSL the target is the Windows host, through `windows_host.ps1` in `telemetry` and `platform`. In those scripts, read whatever a decision depends on through `get_X()`: PowerShell turns a failing property into `$null`. Time every counter by `TimeStamp100nSec`. No double quotes.
- Smart App Control blocks unsigned programs on the owner's PC. Build and run in WSL; never turn it off or work around it.
- Telemetry polling runs exclusively on a 1 Hz background thread; the render loop MUST never block on OS calls.
- NVIDIA NVML is optional at runtime. Missing or failed GPU sensing yields `gpu: None` and an explicitly labeled CPU thermal proxy.
- Termination goes only through `platform::PinnedProcess`. Never signal a bare PID.
- Unavailable readings are `None`, never `0`.

## Verification Commands
- Unit & integration tests: `cargo test --locked --all-targets`
- Lints (must pass with zero warnings): `cargo clippy --locked --all-targets -- -D warnings`
- Formatting: `cargo fmt --check`
- Release build: `cargo build --locked --release`
- Visual test run (demo ramp): `cargo run --locked -- --demo`
