//! Targeting, search and termination policy. Agent 4.

mod fuzzy;
mod killer;
mod scanner;

pub use killer::{ActionWorker, DemoTerminator, LiveTerminator};
pub use scanner::OpticScanner;
