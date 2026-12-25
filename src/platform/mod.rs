//! Small OS adapter for process identity and identity-bound termination. Lead-owned.
//!
//! A [`PinnedProcess`] holds a kernel object (Windows handle, Linux pidfd) that keeps
//! referring to one process instance even if its PID is recycled. Identity is read *through
//! or while holding* that object, so "check, then act" cannot be raced. There is
//! deliberately no function anywhere that signals a bare PID.

use std::time::Duration;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod imp;
#[cfg(windows)]
#[path = "windows.rs"]
mod imp;
#[cfg(not(any(windows, target_os = "linux")))]
#[path = "unsupported.rs"]
mod imp;

#[cfg(target_os = "linux")]
pub mod windows_host;

/// See `ProcessIdentity` for the meaning of the fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeIdentity {
    pub creation: u64,
    pub owner: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    /// No such process, or the pinned process has already exited.
    NotFound,
    AccessDenied,
    Unsupported,
    Other(String),
}

pub trait PinnedProcess {
    fn identity(&self) -> Result<NativeIdentity, PlatformError>;
    /// The program it runs right now, sanitized. On Linux `exec` replaces the program while
    /// keeping PID, creation stamp and owner, so the name has to be compared as well.
    /// `None` where that cannot happen (Windows).
    fn current_name(&self) -> Result<Option<String>, PlatformError>;
    /// Why the OS considers this process critical or a service, if it does.
    /// An error means "could not establish", which callers must treat as protected.
    fn protection(&self) -> Result<Option<String>, PlatformError>;
    /// Windows: `TerminateProcess`. Linux: `SIGTERM`. Success means accepted, not exited.
    fn terminate(&self) -> Result<(), PlatformError>;
    /// True once this exact instance has exited.
    fn wait_exit(&self, timeout: Duration) -> Result<bool, PlatformError>;
}

/// Seam between termination policy and the OS, so tests can substitute a recording fake.
pub trait ProcessBackend: Send {
    fn open(&self, pid: u32) -> Result<Box<dyn PinnedProcess>, PlatformError>;
    fn current_owner(&self) -> Option<String>;
    /// This process followed by its ancestors, nearest first.
    fn lineage(&self) -> Vec<u32>;
}

pub struct OsBackend;

impl ProcessBackend for OsBackend {
    fn open(&self, pid: u32) -> Result<Box<dyn PinnedProcess>, PlatformError> {
        Ok(Box::new(imp::Pinned::open(pid)?))
    }

    fn current_owner(&self) -> Option<String> {
        probe(std::process::id()).map(|id| id.owner)
    }

    fn lineage(&self) -> Vec<u32> {
        lineage_from(std::process::id(), imp::parent_pid, |pid| {
            probe(pid).map(|i| i.creation)
        })
    }
}

/// Reads a process's identity for display and later comparison. Read-only access.
pub fn probe(pid: u32) -> Option<NativeIdentity> {
    imp::probe(pid)
}

/// See [`PinnedProcess::current_name`]. For display; read-only.
pub fn current_name(pid: u32) -> Option<String> {
    imp::current_name(pid)
}

/// True inside WSL, where readings describe the Linux guest and not the Windows host.
pub fn is_wsl_guest() -> bool {
    cfg!(target_os = "linux")
        && std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|r| r.to_ascii_lowercase().contains("microsoft"))
}

/// Walks parents. A recorded parent created after its child is a recycled PID, not an
/// ancestor, so the walk stops there. An unreadable parent (commonly another owner) is kept
/// but ends the walk, which errs toward protecting it.
fn lineage_from(
    start: u32,
    parent: impl Fn(u32) -> Option<u32>,
    creation: impl Fn(u32) -> Option<u64>,
) -> Vec<u32> {
    let mut chain = vec![start];
    let mut pid = start;
    let mut born = creation(start);
    while let (Some(up), Some(child_born)) = (parent(pid), born) {
        let up_born = creation(up);
        if up == 0 || chain.contains(&up) || up_born.is_some_and(|b| b > child_born) {
            break;
        }
        chain.push(up);
        pid = up;
        born = up_born;
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lineage_stops_at_a_recycled_parent_pid() {
        let parent = |p| {
            [(30, 20), (20, 10), (10, 0)]
                .into_iter()
                .find(|e| e.0 == p)
                .map(|e| e.1)
        };
        assert_eq!(lineage_from(30, parent, |p| Some(p.into())), [30, 20, 10]);
        assert_eq!(
            lineage_from(30, parent, |p| Some(if p == 10 { 99 } else { p.into() })),
            [30, 20]
        );
        assert_eq!(
            lineage_from(30, parent, |p| (p != 20).then_some(p.into())),
            [30, 20]
        );
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn own_lineage_starts_here_and_includes_the_parent() {
        let chain = OsBackend.lineage();
        assert_eq!(chain[0], std::process::id());
        assert!(chain.len() > 1, "{chain:?}");
        assert!(OsBackend.current_owner().is_some());
    }

    /// The only test that ends a real process, and only the child it spawned itself.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn terminates_only_the_disposable_child_through_its_pinned_handle() {
        let mut child = if cfg!(windows) {
            std::process::Command::new("ping")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
        } else {
            std::process::Command::new("sleep").arg("60").spawn()
        }
        .expect("spawn disposable child");
        let pinned = OsBackend.open(child.id()).expect("open child");
        let id = pinned.identity().expect("identity");
        assert_eq!(probe(child.id()), Some(id.clone()));
        assert_eq!(Some(id.owner), OsBackend.current_owner());
        assert_eq!(pinned.wait_exit(Duration::from_millis(20)), Ok(false));
        pinned.terminate().expect("terminate child");
        assert_eq!(pinned.wait_exit(Duration::from_secs(5)), Ok(true));
        assert_eq!(pinned.identity(), Err(PlatformError::NotFound));
        child.wait().expect("reap child");
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_missing_pid_is_not_found() {
        assert_eq!(
            OsBackend.open(0x7FFF_FFF0).err(),
            Some(PlatformError::NotFound)
        );
        assert_eq!(probe(0x7FFF_FFF0), None);
    }
}
