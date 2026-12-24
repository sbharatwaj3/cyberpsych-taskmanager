//! Simulation output consumed by the renderer. Horizontal units are terminal columns;
//! `_px` vertical units are half-blocks (two per terminal row). The origin is the top-left
//! cell of the city canvas, not of the screen.

use super::telemetry::ProcessIdentity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PsychosisTier {
    Baseline,
    Overclocked,
    SignalBleed,
    NeuralOverload,
}

pub const NEURAL_HISTORY_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct PsychosisState {
    /// Smoothed, 0..=1.
    pub index: f32,
    /// Unsmoothed value of the latest sample, 0..=1.
    pub raw_index: f32,
    pub tier: PsychosisTier,
    /// Strongest valid contribution, e.g. `RAM SATURATION 94%`. `Some` from SignalBleed up.
    pub breach_reason: Option<String>,
    /// Process worth inspecting: identity and name. `Some` from SignalBleed up.
    /// Informational only: it never changes the selection.
    pub suggestion: Option<(ProcessIdentity, String)>,
    /// Oldest first, one entry per fresh sample, at most [`NEURAL_HISTORY_LEN`].
    pub neural_history: Vec<f32>,
}

impl Default for PsychosisState {
    fn default() -> Self {
        Self {
            index: 0.0,
            raw_index: 0.0,
            tier: PsychosisTier::Baseline,
            breach_reason: None,
            suggestion: None,
            neural_history: Vec::new(),
        }
    }
}

pub const BLACKOUT_MS: u16 = 1500;

#[derive(Debug, Clone, PartialEq)]
pub struct Billboard {
    /// 0-based, left to right. The reticle shows `slot_index + 1`.
    pub slot_index: usize,
    pub identity: ProcessIdentity,
    /// Uppercase process name without the load figure. The renderer appends and truncates.
    pub label: String,
    /// One-logical-core scale, so it can exceed 100. `None` until measured.
    pub load_percent: Option<f32>,
    pub is_spiking: bool,
    /// Non-zero only after a confirmed exit. Counts down from [`BLACKOUT_MS`].
    pub blackout_remaining_ms: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Building {
    pub id: usize,
    pub x: u16,
    /// 6..=14 columns.
    pub width: u16,
    pub height_px: u16,
    pub window_cols: u16,
    pub window_rows: u16,
    pub window_seed: u64,
    pub billboard: Option<Billboard>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrafficSpinner {
    pub x: f32,
    pub y_px: u16,
    /// Columns per second; the sign is the direction.
    pub speed: f32,
    pub trail_len: u8,
    pub core_index: usize,
    pub hot: bool,
}

/// Position in cells. `slant` is columns moved per row fallen.
#[derive(Debug, Clone, PartialEq)]
pub struct RainDrop {
    pub x: f32,
    pub y: f32,
    pub speed: f32,
    pub slant: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreetShuttle {
    pub x: f32,
    pub speed: f32,
    pub width: u8,
    pub is_write: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CityState {
    /// Canvas size in cells.
    pub width: u16,
    pub height: u16,
    /// Animation clock. Frozen while paused. All time-based visuals derive from this, not
    /// from a frame count, so they look the same at 15 and 60 FPS.
    pub elapsed_ms: u64,
    pub buildings: Vec<Building>,
    pub spinners: Vec<TrafficSpinner>,
    pub rain: Vec<RainDrop>,
    pub shuttles: Vec<StreetShuttle>,
    pub psychosis: PsychosisState,
    // Interpolated between samples; visual intensity only. The HUD prints snapshot values.
    pub ram_ratio: f32,
    pub swap_ratio: f32,
    pub effective_temp_c: f32,
    pub net_kbps: f32,
    pub disk_mbps: f32,
}
