use crate::contracts::*;

/// Sample-driven evaluator. Depends on samples only, never on frames or wall time.
#[derive(Default)]
pub struct PsychosisEvaluator {
    state: PsychosisState,
}

impl PsychosisEvaluator {
    /// Applies a fresh sample once; repeats are ignored; a new generation resets first.
    pub fn observe(&mut self, _snapshot: &SystemSnapshot) -> &PsychosisState {
        &self.state
    }

    /// Whether this process currently counts as spiking (drives the billboard flicker).
    pub fn is_spiking(&self, _identity: &ProcessIdentity) -> bool {
        false
    }

    pub fn state(&self) -> &PsychosisState {
        &self.state
    }
}
