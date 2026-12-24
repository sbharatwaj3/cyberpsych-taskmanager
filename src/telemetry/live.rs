use crate::contracts::*;

pub struct LiveTelemetrySource {}

impl LiveTelemetrySource {
    /// Never fails: missing sensors become `None` in the snapshots.
    pub fn new(_generation: u64) -> Self {
        Self {}
    }
}

impl TelemetrySource for LiveTelemetrySource {
    fn sample(&mut self) -> SystemSnapshot {
        todo!("agent 1")
    }

    fn source_name(&self) -> &'static str {
        "LIVE"
    }
}
