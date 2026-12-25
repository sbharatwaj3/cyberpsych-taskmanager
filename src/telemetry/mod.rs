//! Telemetry sources.

mod demo;
mod live;
#[cfg(target_os = "linux")]
mod windows_host;

pub use demo::{DEMO_CYCLE_SECS, DemoStressTelemetrySource};
pub use live::LiveTelemetrySource;
#[cfg(target_os = "linux")]
pub use windows_host::WindowsHostSource;
