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

/// The kernel cuts names at 15 bytes, possibly inside a character, so these files need not be
/// valid UTF-8.
fn read_lossy(pid: u32, file: &str) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/{file}")).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Fields after the command name, which is parenthesized and may itself contain `)` or
/// spaces. Index 0 is the state, 1 the parent PID, 6 the flags, 19 the start time.
fn stat_fields(pid: u32) -> Option<Vec<String>> {
    let stat = read_lossy(pid, "stat")?;
    let (_, rest) = stat.rsplit_once(')')?;
    Some(rest.split_whitespace().map(String::from).collect())
}

pub fn probe(pid: u32) -> Option<NativeIdentity> {
    let creation = stat_fields(pid)?.get(19)?.parse().ok()?;
    let status = read_lossy(pid, "status")?;
    // "Uid: real effective saved filesystem"
    let uids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    let owner = uids.split_whitespace().nth(1)?.to_owned();
    Some(NativeIdentity { creation, owner })
}

pub fn current_name(pid: u32) -> Option<String> {
    Some(crate::contracts::sanitize(&read_lossy(pid, "comm")?))
}

/// The systemd unit that marks this process as a service, if any. Desktops start ordinary
/// applications as `.service` units too, under the user manager's `app.slice`; those are not
/// services in the sense that matters here.
fn service_unit(cgroup: &str) -> Option<&str> {
    let path = cgroup
        .lines()
        .find_map(|l| l.strip_prefix("0::").filter(|p| *p != "/"))
        .or_else(|| {
            cgroup
                .lines()
                .find_map(|l| l.split_once(":name=systemd:").map(|p| p.1))
        })?;
    let unit = path.rsplit('/').next()?;
    (unit.ends_with(".service") && !path.contains("/app.slice/")).then_some(unit)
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

    fn current_name(&self) -> Result<Option<String>, PlatformError> {
        let name = current_name(self.pid);
        self.ensure_alive()?;
        name.map(Some).ok_or(PlatformError::AccessDenied)
    }

    fn protection(&self) -> Result<Option<String>, PlatformError> {
        const PF_KTHREAD: u64 = 0x0020_0000;
        let flags = stat_fields(self.pid).and_then(|f| f.get(6)?.parse::<u64>().ok());
        let cgroup = read_lossy(self.pid, "cgroup");
        self.ensure_alive()?;
        let (Some(flags), Some(cgroup)) = (flags, cgroup) else {
            return Err(PlatformError::AccessDenied);
        };
        Ok(if self.pid == 1 {
            Some("init process".into())
        } else if flags & PF_KTHREAD != 0 {
            Some("kernel thread".into())
        } else {
            service_unit(&cgroup).map(|_| "systemd service".into())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_are_protected_but_desktop_applications_are_not() {
        let user = "/user.slice/user-1000.slice/user@1000.service";
        let service = |path: &str| service_unit(&format!("0::{path}\n")).is_some();
        assert!(service("/system.slice/cron.service"));
        assert!(service(
            "/system.slice/system-getty.slice/getty@tty1.service"
        ));
        assert!(service(&format!("{user}/session.slice/pipewire.service")));
        assert!(!service(&format!(
            "{user}/app.slice/app-org.kde.kate@1f.service"
        )));
        assert!(!service(&format!(
            "{user}/app.slice/app-gnome-firefox-42.scope"
        )));
        assert!(!service("/user.slice/user-1000.slice/session-2.scope"));
        assert!(!service("/"));
    }

    #[test]
    fn only_the_systemd_hierarchy_counts_on_hybrid_hosts() {
        let app = "5:memory:/user.slice/user-1000.slice/user@1000.service\n\
                   1:name=systemd:/user.slice/user-1000.slice/session-2.scope\n0::/\n";
        assert_eq!(service_unit(app), None);
        let daemon = "5:memory:/\n1:name=systemd:/system.slice/ssh.service\n";
        assert_eq!(service_unit(daemon), Some("ssh.service"));
    }

    /// `exec` keeps PID, start time and owner; only the name gives it away.
    #[test]
    fn exec_changes_the_name_but_not_the_identity() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "read _; exec sleep 60"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn disposable child");
        let pinned = Pinned::open(child.id()).expect("open child");
        let before = (
            pinned.identity().unwrap(),
            pinned.current_name().unwrap().unwrap(),
        );
        drop(child.stdin.take());
        let renamed = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(2));
            pinned.current_name().unwrap().as_deref() == Some("sleep")
        });
        let after = pinned.identity().unwrap();
        child.kill().expect("end child");
        child.wait().expect("reap child");
        assert!(renamed);
        assert_ne!(before.1, "sleep");
        assert_eq!(before.0, after);
    }
}
