//! Telemetry sources. Agent 1.

mod demo;
mod live;

pub use demo::{DEMO_CYCLE_SECS, DemoStressTelemetrySource};
pub use live::LiveTelemetrySource;
