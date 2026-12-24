//! Everything the renderer needs for one frame. Drawing is a pure function of this value.

use super::{CityState, OpticOverlayState, Palette, SourceKind, SystemSnapshot};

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

pub struct RenderView<'a> {
    pub city: &'a CityState,
    /// `None` until the first sample of the current source arrives.
    pub snapshot: Option<&'a SystemSnapshot>,
    pub optic: &'a OpticOverlayState,
    pub palette: Palette,
    pub status: SourceStatus,
    pub reduced_motion: bool,
    pub caps: TermCaps,
}
