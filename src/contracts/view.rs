//! Everything the renderer needs for one frame. Drawing is a pure function of this value.

use super::{
    CityState, EndTask, Metric, Palette, ProcessIdentity, SourceKind, SystemSnapshot, Usage,
    ViewMode,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplePhase {
    /// No rate-based reading yet.
    Warmup,
    Fresh,
    /// No live sample for three seconds. Live actions are refused.
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceStatus {
    pub kind: SourceKind,
    /// From `TelemetrySource::source_name`.
    pub label: &'static str,
    pub phase: SamplePhase,
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermCaps {
    /// False: quantize every RGB color to the xterm 256-color palette.
    pub truecolor: bool,
    /// False: replace every non-ASCII cell with an ASCII stand-in.
    pub unicode: bool,
}

pub const HISTORY_LEN: usize = 60;

/// The last minute of the machine's totals, oldest first. `None` where nothing was measured.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Trends {
    pub cpu: Vec<Option<f32>>,
    pub memory: Vec<Option<f32>>,
    pub gpu: Vec<Option<f32>>,
    /// Bytes per second.
    pub disk: Vec<Option<f32>>,
    pub network: Vec<Option<f32>>,
}

/// Identifies a row across samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKey {
    App(String),
    Process(ProcessIdentity),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: RowKey,
    /// The app it belongs to, or is.
    pub app_key: String,
    pub name: String,
    /// Processes in the app; 1 for a process row.
    pub count: usize,
    pub expanded: bool,
    pub usage: Usage,
    /// Belongs to the system or to someone else, so it cannot be ended here.
    pub is_locked: bool,
}

/// More about the selected app.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Detail {
    pub app_key: String,
    pub name: String,
    pub count: usize,
    pub usage: Usage,
    pub path: Option<String>,
    /// How many of its processes can be ended here.
    pub endable: usize,
    /// Percent of the machine, oldest first, at most [`HISTORY_LEN`].
    pub cpu_history: Vec<f32>,
    /// Bytes.
    pub memory_history: Vec<f32>,
    /// Its processes, biggest first.
    pub processes: Vec<(u32, Usage)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaskListState {
    pub rows: Vec<Row>,
    /// Index into `rows`. `None` only when there are none.
    pub selected: Option<usize>,
    /// First visible row.
    pub offset: usize,
    pub sort: Metric,
    pub filter: String,
    /// The filter is being typed.
    pub typing: bool,
    pub detail: Option<Detail>,
    pub app_count: usize,
    pub process_count: usize,
    pub summary: String,
    /// Set while the question is up. Topmost whenever present.
    pub confirm: Option<EndTask>,
    /// `(message, milliseconds remaining)`.
    pub banner: Option<(String, u32)>,
    pub show_help: bool,
}

pub struct RenderView<'a> {
    pub city: &'a CityState,
    /// `None` until the first sample of the current source arrives.
    pub snapshot: Option<&'a SystemSnapshot>,
    pub tasks: &'a TaskListState,
    pub trends: &'a Trends,
    pub view: ViewMode,
    pub palette: Palette,
    pub status: SourceStatus,
    pub reduced_motion: bool,
    pub caps: TermCaps,
}
