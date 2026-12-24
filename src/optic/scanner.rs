use crate::contracts::*;
use std::time::Duration;

/// Owns every overlay and the confirmation state machine. Performs no I/O.
#[derive(Default)]
pub struct OpticScanner {
    state: OpticOverlayState,
}

impl OpticScanner {
    pub fn state(&self) -> &OpticOverlayState {
        &self.state
    }

    /// Feeds one sample plus the city it produced. Repeats of a sample are ignored; a new
    /// generation drops target, confirmation, search results and histories.
    pub fn sync(&mut self, _snapshot: &SystemSnapshot, _city: &CityState) {}

    /// Applies one intent. Returns a request only when a confirmation was accepted; the caller
    /// submits it to the [`super::ActionWorker`]. `CycleTheme`, `ToggleDemoMode`,
    /// `TogglePause` and `Quit` are ignored here.
    pub fn handle(&mut self, _action: UserAction) -> Option<FlatlineRequest> {
        None
    }

    /// While false (stale data, warmup, paused, resize-too-small) requests are refused and
    /// an open confirmation is cancelled. `reason` is shown to the user.
    pub fn set_actions_allowed(&mut self, _allowed: bool, _reason: &str) {}

    /// Drops everything tied to the old source. Called at the instant of a mode switch.
    pub fn reset_source(&mut self) {}

    /// Shows the outcome. Reports from another generation are ignored.
    pub fn apply_report(&mut self, _report: &FlatlineReport) {}

    pub fn show_banner(&mut self, _message: impl Into<String>) {}

    /// Advances banner expiry and the reticle/drawer slides. `instant` skips the slides.
    pub fn tick(&mut self, _dt: Duration, _instant: bool) {}
}
