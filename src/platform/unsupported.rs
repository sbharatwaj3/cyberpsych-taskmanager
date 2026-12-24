//! No verified identity-bound backend here (macOS included): metrics stay live, the
//! inspector is read-only, and termination always reports `Unsupported`.

use super::{NativeIdentity, PinnedProcess, PlatformError};
use std::time::Duration;

/// Uninhabited: `open` never succeeds on this platform.
pub enum Pinned {}

impl Pinned {
    pub fn open(_pid: u32) -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported)
    }
}

impl PinnedProcess for Pinned {
    fn identity(&self) -> Result<NativeIdentity, PlatformError> {
        match *self {}
    }
    fn current_name(&self) -> Result<Option<String>, PlatformError> {
        match *self {}
    }
    fn protection(&self) -> Result<Option<String>, PlatformError> {
        match *self {}
    }
    fn terminate(&self) -> Result<(), PlatformError> {
        match *self {}
    }
    fn wait_exit(&self, _timeout: Duration) -> Result<bool, PlatformError> {
        match *self {}
    }
}

pub fn probe(_pid: u32) -> Option<NativeIdentity> {
    None
}

pub fn current_name(_pid: u32) -> Option<String> {
    None
}

pub fn parent_pid(_pid: u32) -> Option<u32> {
    None
}
