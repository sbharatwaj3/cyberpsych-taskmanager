//! User intents, overlay state, and the identity-bound termination contract.

use super::telemetry::{ProcessIdentity, SourceKind};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// One target, captured when the user pressed `Shift+K` and never rewritten afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatlineRequest {
    pub identity: ProcessIdentity,
    pub displayed_name: String,
    pub source_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserAction {
    ToggleOptic,
    /// Next billboard, or next row while the finder is open.
    TargetNext,
    TargetPrev,
    OpenFuzzySearch,
    FuzzyInput(char),
    FuzzyBackspace,
    FuzzyConfirm,
    RequestFlatline,
    ConfirmFlatline,
    /// `Esc` / `N`: closes only the topmost overlay.
    Dismiss,
    ToggleHelp,
    // Handled by the application, not the scanner.
    CycleTheme,
    ToggleDemoMode,
    TogglePause,
    Quit,
}

pub const CPU_HISTORY_LEN: usize = 60;
pub const FUZZY_RESULT_LIMIT: usize = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct FuzzyMatch {
    pub identity: ProcessIdentity,
    pub name: String,
    pub cpu_percent: Option<f32>,
    pub memory_bytes: u64,
}

/// Details of the locked target, refreshed from each sample.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetDetails {
    pub identity: ProcessIdentity,
    pub name: String,
    pub cpu_percent: Option<f32>,
    pub memory_bytes: u64,
    pub disk_read_bytes_per_sec: Option<u64>,
    pub disk_write_bytes_per_sec: Option<u64>,
    pub exe_path: Option<String>,
    /// Oldest first, at most [`CPU_HISTORY_LEN`], one entry per fresh sample.
    pub cpu_history: Vec<f32>,
    /// Billboard slot, or `None` when the process was locked through the finder and is not
    /// on the skyline.
    pub slot: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OpticOverlayState {
    pub active: bool,
    pub target: Option<TargetDetails>,
    /// Slot the reticle is sliding from; equal to the target slot when at rest.
    pub reticle_from_slot: Option<usize>,
    /// 0..=1 progress of the slide.
    pub reticle_progress: f32,
    /// 0..=1 progress of the drawer sliding up.
    pub drawer_progress: f32,
    pub fuzzy_open: bool,
    pub fuzzy_query: String,
    pub fuzzy_matches: Vec<FuzzyMatch>,
    pub fuzzy_cursor: usize,
    /// Set while the `[Y/N]` confirmation is up. Topmost overlay whenever present.
    pub pending_flatline: Option<FlatlineRequest>,
    /// `(message, milliseconds remaining)`.
    pub status_banner: Option<(String, u32)>,
    pub show_help: bool,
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

/// An outcome together with the request it answers, so a late result from an old source can
/// be recognized and dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatlineReport {
    pub request: FlatlineRequest,
    pub outcome: KillOutcome,
}

/// Runs on the action worker, never on the UI thread.
pub trait ProcessTerminator: Send {
    /// Calls `report` with `Pending` once if the request was accepted, then exactly once
    /// with a final outcome. Signals the target at most once.
    fn terminate(&mut self, request: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome));
}

/// Demo-only kill channel: the demo terminator inserts, the demo source stops emitting the
/// process and clears the set on the next cycle. Nothing here can reach the OS.
pub type DemoKillSwitch = Arc<Mutex<HashSet<ProcessIdentity>>>;

/// What confirming will actually do, shown inside the `[Y/N]` prompt.
pub fn termination_notice(source: SourceKind) -> &'static str {
    match source {
        SourceKind::Demo => "SIMULATED: no real process is touched",
        SourceKind::Live if cfg!(windows) => "FORCED: ends at once, unsaved work is lost",
        SourceKind::Live => "SIGTERM: asks the process to exit",
    }
}
