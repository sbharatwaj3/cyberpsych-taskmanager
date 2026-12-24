//! Linux/WSL: a pidfd pins the process; `/proc` supplies its identity. `/proc/<pid>` is
//! addressed by number, so every read is followed by a check that the pidfd is still alive:
//! if the pinned process has not exited, its PID cannot have been reused and the read was
//! about the right process.

use super::{NativeIdentity, PinnedProcess, PlatformError};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::OwnedFd;
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use std::time::Duration;

pub struct Pinned {
    pid: u32,
    fd: OwnedFd,
}

impl From<Errno> for PlatformError {
    fn from(e: Errno) -> Self {
        match e {
            Errno::SRCH | Errno::INVAL => Self::NotFound,
            Errno::PERM | Errno::ACCESS => Self::AccessDenied,
            Errno::NOSYS => Self::Unsupported,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Fields after the command name, which is parenthesized and may itself contain `)` or
/// spaces. Index 0 is the state, 1 the parent PID, 6 the flags, 19 the start time.
fn stat_fields(pid: u32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    Some(rest.split_whitespace().map(String::from).collect())
}

pub fn probe(pid: u32) -> Option<NativeIdentity> {
    let creation = stat_fields(pid)?.get(19)?.parse().ok()?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    // "Uid: real effective saved filesystem"
    let uids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    let owner = uids.split_whitespace().nth(1)?.to_owned();
    Some(NativeIdentity { creation, owner })
}

pub fn parent_pid(pid: u32) -> Option<u32> {
    stat_fields(pid)?.get(1)?.parse().ok()
}

impl Pinned {
    pub fn open(pid: u32) -> Result<Self, PlatformError> {
        let raw = i32::try_from(pid)
            .ok()
            .and_then(Pid::from_raw)
            .ok_or(PlatformError::NotFound)?;
        let pinned = Self {
            pid,
            fd: pidfd_open(raw, PidfdFlags::empty())?,
        };
        pinned.ensure_alive()?;
        Ok(pinned)
    }

    fn ensure_alive(&self) -> Result<(), PlatformError> {
        if self.wait_exit(Duration::ZERO)? {
            Err(PlatformError::NotFound)
        } else {
            Ok(())
        }
    }
}

impl PinnedProcess for Pinned {
    fn identity(&self) -> Result<NativeIdentity, PlatformError> {
        let id = probe(self.pid);
        self.ensure_alive()?;
        id.ok_or(PlatformError::AccessDenied)
    }

    fn protection(&self) -> Result<Option<String>, PlatformError> {
        const PF_KTHREAD: u64 = 0x0020_0000;
        let flags = stat_fields(self.pid).and_then(|f| f.get(6)?.parse::<u64>().ok());
        let cgroup = std::fs::read_to_string(format!("/proc/{}/cgroup", self.pid));
        self.ensure_alive()?;
        let (Some(flags), Ok(cgroup)) = (flags, cgroup) else {
            return Err(PlatformError::AccessDenied);
        };
        Ok(if self.pid == 1 {
            Some("init process".into())
        } else if flags & PF_KTHREAD != 0 {
            Some("kernel thread".into())
        } else if cgroup.lines().any(|l| l.ends_with(".service")) {
            Some("systemd service".into())
        } else {
            None
        })
    }

    fn terminate(&self) -> Result<(), PlatformError> {
        Ok(pidfd_send_signal(&self.fd, Signal::TERM)?)
    }

    fn wait_exit(&self, timeout: Duration) -> Result<bool, PlatformError> {
        let deadline = Timespec {
            tv_sec: timeout.as_secs() as _,
            tv_nsec: timeout.subsec_nanos() as _,
        };
        // A pidfd becomes readable when its process exits.
        match poll(&mut [PollFd::new(&self.fd, PollFlags::IN)], Some(&deadline)) {
            Ok(ready) => Ok(ready > 0),
            Err(Errno::INTR) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}
