//! Shared types and cross-module interfaces. Frozen after Wave 0: Wave 1 agents read, never edit.

pub mod actions;
pub mod fixtures;
pub mod layout;
pub mod telemetry;
pub mod text;
pub mod theme;
pub mod view;
pub mod world;

pub use actions::*;
pub use layout::*;
pub use telemetry::*;
pub use text::*;
pub use theme::*;
pub use view::*;
pub use world::*;
