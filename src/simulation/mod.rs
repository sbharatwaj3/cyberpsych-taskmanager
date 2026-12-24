//! City physics and the Psychosis index. Agent 2.

mod particles;
mod psychosis;
mod skyline;

pub use psychosis::PsychosisEvaluator;

use crate::contracts::*;
use std::time::Duration;

pub struct CitySimulation {
    state: CityState,
}

impl CitySimulation {
    /// Same seed and size, same skyline.
    pub fn new(_seed: u64, width: u16, height: u16) -> Self {
        Self {
            state: CityState {
                width,
                height,
                ..CityState::default()
            },
        }
    }

    /// Rebuilds the skyline for a new canvas, keeping billboard assignments and blackouts.
    pub fn resize(&mut self, _width: u16, _height: u16) {}

    /// No particles and no interpolation; values jump straight to the latest sample.
    pub fn set_reduced_motion(&mut self, _on: bool) {}

    /// Applies a sample. Repeats of the same `(generation, sequence)` are ignored, and a new
    /// generation drops all history first.
    pub fn observe(&mut self, _snapshot: &SystemSnapshot) {}

    /// Steps animation by elapsed time. Never touches the EMA or any history.
    pub fn advance(&mut self, _dt: Duration) {}

    /// Starts the rooftop blackout for a process whose exit was confirmed. Idempotent while
    /// one is already running for that identity.
    pub fn trigger_blackout(&mut self, _identity: &ProcessIdentity) {}

    pub fn state(&self) -> &CityState {
        &self.state
    }
}
