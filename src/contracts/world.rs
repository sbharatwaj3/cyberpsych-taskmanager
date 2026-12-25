//! Simulation output consumed by the renderer. Horizontal units are terminal columns;
//! `_px` vertical units are half-blocks (two per terminal row). The origin is the top-left
//! cell of the city canvas, not of the screen.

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
    /// Oldest first, one entry per fresh sample, at most [`NEURAL_HISTORY_LEN`].
    pub neural_history: Vec<f32>,
}

impl Default for PsychosisState {
    fn default() -> Self {
        Self {
            index: 0.0,
            raw_index: 0.0,
            tier: PsychosisTier::Baseline,
            neural_history: Vec::new(),
        }
    }
}

pub const BLACKOUT_MS: u16 = 1500;
/// Most apps that get a tower, and so the number of tower colors.
pub const TOWER_COUNT: usize = 8;

/// The tower of one app. Its color is that of its slot, in the list as well.
#[derive(Debug, Clone, PartialEq)]
pub struct Tower {
    /// 0-based, left to right. An app keeps its slot, and color, while it stays near the top.
    pub slot: usize,
    pub app_key: String,
    pub name: String,
    /// The value that sets the height, ready to print.
    pub reading: String,
    pub x: u16,
    pub width: u16,
    /// Columns the sign may use, centered on the tower.
    pub sign_width: u16,
    /// Current height; eases towards the target.
    pub height_px: f32,
    pub target_px: f32,
    /// Share of the machine's CPU, 0..=1. Lights the windows.
    pub glow: f32,
    /// Picks the architecture. The same app always looks the same.
    pub style: u64,
    pub is_spiking: bool,
    /// Non-zero only after a confirmed exit. Counts down from [`BLACKOUT_MS`].
    pub blackout_remaining_ms: u16,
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

/// Share of the canvas below the waterline.
const WATER: f32 = 0.2;

/// First pixel row of the water, on a canvas of `height` cells.
pub fn waterline(height: u16) -> u16 {
    let px = height * 2;
    px - ((f32::from(px) * WATER) as u16 & !1)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CityState {
    /// Canvas size in cells.
    pub width: u16,
    pub height: u16,
    /// Animation clock. Frozen while paused. All time-based visuals derive from this, not
    /// from a frame count, so they look the same at 15 and 60 FPS.
    pub elapsed_ms: u64,
    /// At most one per slot.
    pub towers: Vec<Tower>,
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
