use crate::contracts::*;

/// One sample is one demo second, so pausing the demo clock means not calling `sample`.
pub const DEMO_CYCLE_SECS: u64 = 45;

pub struct DemoStressTelemetrySource {}

impl DemoStressTelemetrySource {
    /// Cycle `n` (from 0) reports `base_generation + n` and restarts its sequence at 0.
    pub fn new(_seed: u64, _base_generation: u64, _kills: DemoKillSwitch) -> Self {
        Self {}
    }
}

impl TelemetrySource for DemoStressTelemetrySource {
    fn sample(&mut self) -> SystemSnapshot {
        todo!("agent 1")
    }

    fn source_name(&self) -> &'static str {
        "DEMO"
    }
}
