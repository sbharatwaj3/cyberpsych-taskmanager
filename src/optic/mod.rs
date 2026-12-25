//! Termination policy.

mod killer;

pub use killer::{ActionWorker, DemoTerminator, LiveTerminator, is_protected_name};
