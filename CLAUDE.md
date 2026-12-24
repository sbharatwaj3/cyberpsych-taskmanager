# CYBERPSYCH — Agent Operating Rules

## Architecture Invariants
- `src/contracts/` and `src/platform/` are FROZEN after Wave 0. Parallel agents MUST NOT edit them, `Cargo.toml`, `src/lib.rs`, or any sibling module folder.
- Keep visual glitches in `src/renderer/glitch.rs` on the city buffer region. Keep the inspector, dialogs, and controls stable.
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
