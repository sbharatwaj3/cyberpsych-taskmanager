//! User intents and the identity-bound termination contract.

use super::apps::Metric;
use super::telemetry::{ProcessIdentity, SourceKind};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// One process to end, captured when the user asked for it and never rewritten afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatlineRequest {
    pub identity: ProcessIdentity,
    pub displayed_name: String,
    pub source_generation: u64,
}

/// Everything one confirmation covers: a single process, or all processes of an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndTask {
    /// Key of the app, for its tower.
    pub app_key: String,
    /// As shown in the question.
    pub title: String,
    pub source: SourceKind,
    pub source_generation: u64,
    /// Processes the app has, including those that are not ours to end.
    pub app_size: usize,
    /// Oldest first, so an app's main process goes before the ones it would restart.
    pub targets: Vec<FlatlineRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAction {
    /// Rows to move by; negative is up.
    Move(i32),
    First,
    Last,
    /// Show or hide the processes of the selected app.
    Expand(bool),
    ToggleExpand,
    SortBy(Metric),
    NextSort,
    OpenFilter,
    FilterInput(char),
    FilterBackspace,
    /// Keep the filter and go back to the list.
    FilterDone,
    AskEndTask,
    Confirm,
    /// `Esc` / `N`: closes only the topmost thing.
    Dismiss,
    ToggleHelp,
    // Handled by the application.
    NextView,
    CycleTheme,
    ToggleDemoMode,
    TogglePause,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KillOutcome {
    /// The OS accepted the request; the target has not been seen to exit yet.
    Pending,
    /// The same identity was observed to have exited. The only outcome that starts a blackout.
    Flatlined,
    /// Accepted, but still running when bounded observation ended. Never retried automatically.
    StillRunning,
    Protected {
        reason: String,
    },
    AlreadyExited,
    IdentityChanged,
    Unsupported {
        reason: String,
    },
    PermissionDenied,
    Failed {
        error: String,
    },
}

/// An outcome together with the task it answers, so a late result from an old source can be
/// recognized and dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndReport {
    pub task: EndTask,
    /// `Flatlined` only if every target is gone; otherwise the first thing that went wrong.
    pub outcome: KillOutcome,
    /// How many targets this ended.
    pub ended: usize,
}

/// Runs on the action worker, never on the UI thread.
pub trait ProcessTerminator: Send {
    /// A reason to leave the whole task alone, checked before anything is signalled: ending
    /// half of an app is worse than ending none of it.
    fn refuse(&mut self, _task: &EndTask) -> Option<KillOutcome> {
        None
    }

    /// Calls `report` with `Pending` once if the request was accepted, then exactly once
    /// with a final outcome. Signals the target at most once.
    fn terminate(&mut self, request: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome));
}

/// Demo-only kill channel: the demo terminator inserts, the demo source stops emitting the
/// process and clears the set on the next cycle. Nothing here can reach the OS.
pub type DemoKillSwitch = Arc<Mutex<HashSet<ProcessIdentity>>>;
