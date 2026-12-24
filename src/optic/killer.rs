use crate::contracts::*;
use crate::platform::ProcessBackend;
use std::time::Duration;

/// Policy in front of a [`ProcessBackend`]: every check from spec section 2.5, then one signal.
pub struct LiveTerminator {
    _backend: Box<dyn ProcessBackend>,
    _observe_for: Duration,
}

impl LiveTerminator {
    /// `observe_for` bounds how long an accepted request is watched for the exit.
    pub fn new(backend: Box<dyn ProcessBackend>, observe_for: Duration) -> Self {
        Self {
            _backend: backend,
            _observe_for: observe_for,
        }
    }
}

impl ProcessTerminator for LiveTerminator {
    fn terminate(&mut self, _request: &FlatlineRequest, _report: &mut dyn FnMut(KillOutcome)) {}
}

/// Removes a synthetic process through the kill switch. Has no access to any OS backend.
pub struct DemoTerminator {
    _kills: DemoKillSwitch,
}

impl DemoTerminator {
    pub fn new(kills: DemoKillSwitch) -> Self {
        Self { _kills: kills }
    }
}

impl ProcessTerminator for DemoTerminator {
    fn terminate(&mut self, _request: &FlatlineRequest, _report: &mut dyn FnMut(KillOutcome)) {}
}

/// Runs terminators off the UI thread and routes by `request.identity.source`.
pub struct ActionWorker {}

impl ActionWorker {
    pub fn spawn(_live: Box<dyn ProcessTerminator>, _demo: Box<dyn ProcessTerminator>) -> Self {
        Self {}
    }

    /// Never blocks. False when the bounded queue is full or the worker is gone; the request
    /// was then not and will not be executed.
    pub fn submit(&self, _request: FlatlineRequest) -> bool {
        false
    }

    /// Never blocks.
    pub fn try_report(&self) -> Option<FlatlineReport> {
        None
    }
}
