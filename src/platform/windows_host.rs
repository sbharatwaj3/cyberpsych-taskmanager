//! The Windows host as seen from WSL. Windows' own PowerShell does the reading and ending, so
//! no program of ours has to run on the Windows side.

use super::{NativeIdentity, PinnedProcess, PlatformError, ProcessBackend};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// Far beyond the few seconds that Windows needs for the first answer on a busy machine, and
/// beyond the longest wait a request can ask for.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// PID, on Windows, of the helper that ends tasks. 0 until it has answered.
static HELPER_PID: AtomicU32 = AtomicU32::new(0);

pub fn helper_pid() -> Option<u32> {
    Some(HELPER_PID.load(Ordering::Relaxed)).filter(|pid| *pid != 0)
}

const POWERSHELL: &str = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";

/// Whether this is a WSL guest that can start Windows programs. Cannot change while we run.
pub fn is_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        super::is_wsl_guest()
            && Path::new(POWERSHELL).exists()
            && ["WSLInterop", "WSLInterop-late"]
                .iter()
                .any(|name| Path::new("/proc/sys/fs/binfmt_misc").join(name).exists())
    })
}

/// A PowerShell process that runs one of our scripts and answers requests line by line. It
/// ends by itself when this value is dropped, because its input closes.
pub struct Helper {
    child: Option<Child>,
    input: Option<ChildStdin>,
    /// Filled by a thread of its own, so that a wait can be given up.
    output: Receiver<String>,
}

impl Helper {
    pub fn start(script: &str) -> io::Result<Self> {
        let mut child = Command::new(POWERSHELL)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
            .arg(script)
            // A Linux folder would make Windows complain about the working directory.
            .current_dir("/mnt/c/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take();
        let output = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let (lines, received) = sync_channel(64);
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            while output.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim_end_matches(['\r', '\n']).to_owned();
                line.clear();
                if lines.send(text).is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            child: Some(child),
            input,
            output: received,
        })
    }

    pub fn send(&mut self, line: &str) -> io::Result<()> {
        let input = self.input.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        input.write_all(format!("{line}\n").as_bytes())?;
        input.flush()
    }

    /// The next line without its ending. A helper that is gone or stuck is an error, after
    /// which it must not be used again.
    pub fn read_line(&mut self) -> io::Result<String> {
        self.output.recv_timeout(ANSWER_WITHIN).map_err(|e| {
            if let Some(child) = &mut self.child {
                let _ = child.kill();
            }
            io::Error::new(io::ErrorKind::TimedOut, e)
        })
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        drop(self.input.take());
        // Reaps it once it has seen the end of its input, without holding anyone up.
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || child.wait());
        }
    }
}

struct Session {
    helper: Helper,
    owner: String,
    lineage: Vec<u32>,
}

#[derive(Default)]
struct Link(Mutex<Option<Session>>);

fn broken(e: io::Error) -> PlatformError {
    PlatformError::Other(format!("Windows PowerShell stopped answering ({e})"))
}

/// `K<TAB>value...` is success, `E<TAB>reason` a refusal.
fn parse(answer: &str) -> Result<Vec<&str>, PlatformError> {
    let mut fields = answer.split('\t');
    match fields.next() {
        Some("K") => Ok(fields.collect()),
        Some("E") => Err(match fields.next().unwrap_or_default() {
            "gone" => PlatformError::NotFound,
            "denied" => PlatformError::AccessDenied,
            other => PlatformError::Other(crate::contracts::sanitize(other)),
        }),
        _ => Err(PlatformError::Other(
            "unexpected answer from Windows".into(),
        )),
    }
}

impl Session {
    fn start() -> Result<Self, PlatformError> {
        let mut helper = Helper::start(include_str!("windows_host.ps1")).map_err(broken)?;
        let mut ask = |request: &str| {
            helper.send(request).map_err(broken)?;
            helper.read_line().map_err(broken)
        };
        let owner = parse(&ask("M")?)?.concat();
        let lineage: Vec<u32> = parse(&ask("A")?)?
            .into_iter()
            .filter_map(|pid| pid.parse().ok())
            .collect();
        // It always has a parent. Without one, we could not tell what we run in.
        let [own, _, ..] = lineage[..] else {
            return Err(PlatformError::Other(
                "Windows did not name our parents".into(),
            ));
        };
        HELPER_PID.store(own, Ordering::Relaxed);
        Ok(Self {
            helper,
            owner,
            lineage,
        })
    }
}

impl Link {
    fn with<T>(
        &self,
        use_session: impl FnOnce(&mut Session) -> Result<T, PlatformError>,
    ) -> Result<T, PlatformError> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let session = match &mut *slot {
            Some(session) => session,
            empty => empty.insert(Session::start()?),
        };
        use_session(session)
    }

    fn ask(&self, request: &str) -> Result<Vec<String>, PlatformError> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Never restarted here: a new helper would not hold the process any more.
        let session = slot.as_mut().ok_or(PlatformError::NotFound)?;
        let answer = session.helper.send(request);
        match answer.and_then(|()| session.helper.read_line()) {
            Ok(line) => parse(&line).map(|f| f.into_iter().map(str::to_owned).collect()),
            Err(e) => {
                *slot = None;
                Err(broken(e))
            }
        }
    }
}

/// Ends processes of the Windows host.
pub struct WindowsHostBackend(Arc<Link>);

impl WindowsHostBackend {
    /// Starts the helper in the background, because Windows takes seconds to get it ready.
    pub fn new() -> Self {
        let link = Arc::new(Link::default());
        let warming = link.clone();
        std::thread::spawn(move || {
            // A failure shows up again, with its reason, when a task is ended.
            let _ = warming.with(|_| Ok(()));
        });
        Self(link)
    }
}

impl Default for WindowsHostBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessBackend for WindowsHostBackend {
    fn open(&self, pid: u32) -> Result<Box<dyn PinnedProcess>, PlatformError> {
        self.0.with(|_| Ok(()))?;
        self.0.ask(&format!("O {pid}"))?;
        Ok(Box::new(HostProcess {
            pid,
            link: self.0.clone(),
        }))
    }

    fn current_owner(&self) -> Option<String> {
        let owner = self.0.with(|s| Ok(s.owner.clone())).ok()?;
        (!owner.is_empty()).then_some(owner)
    }

    /// The helper's own ancestors on Windows: `wsl.exe`, the shell and the terminal.
    fn lineage(&self) -> Vec<u32> {
        self.0.with(|s| Ok(s.lineage.clone())).unwrap_or_default()
    }
}

/// A process object that the helper opened and holds. Every request names the PID, but the
/// helper looks it up among the objects it holds, never in Windows.
struct HostProcess {
    pid: u32,
    link: Arc<Link>,
}

impl HostProcess {
    fn ask(&self, verb: char) -> Result<Vec<String>, PlatformError> {
        self.link.ask(&format!("{verb} {}", self.pid))
    }
}

impl PinnedProcess for HostProcess {
    fn identity(&self) -> Result<NativeIdentity, PlatformError> {
        let answer = self.ask('I')?;
        match answer.as_slice() {
            [creation, owner] if !owner.is_empty() => Ok(NativeIdentity {
                creation: creation
                    .parse()
                    .map_err(|_| PlatformError::Other("unreadable start time".into()))?,
                owner: owner.clone(),
            }),
            _ => Err(PlatformError::AccessDenied),
        }
    }

    fn current_name(&self) -> Result<Option<String>, PlatformError> {
        Ok(None)
    }

    /// Critical processes run as the system, so the owner check has already refused them.
    fn protection(&self) -> Result<Option<String>, PlatformError> {
        let answer = self.ask('S')?;
        match answer.first().and_then(|s| s.parse::<u32>().ok()) {
            Some(0) => Ok(Some("it is a Windows service".into())),
            Some(_) => Ok(None),
            None => Err(PlatformError::Other("unknown session".into())),
        }
    }

    fn terminate(&self) -> Result<(), PlatformError> {
        self.ask('T').map(|_| ())
    }

    fn wait_exit(&self, timeout: Duration) -> Result<bool, PlatformError> {
        let request = format!("W {} {}", self.pid, timeout.as_millis().min(20_000));
        Ok(self.link.ask(&request)?.first().is_some_and(|f| f == "1"))
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        let _ = self.ask('C');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_refusals_are_told_apart() {
        assert_eq!(parse("K"), Ok(vec![]));
        assert_eq!(parse("K\t12\tS-1"), Ok(vec!["12", "S-1"]));
        assert_eq!(parse("E\tgone"), Err(PlatformError::NotFound));
        assert_eq!(parse("E\tdenied"), Err(PlatformError::AccessDenied));
        for odd in ["", "x", "E", "E\todd\u{1b}[2J"] {
            assert!(
                matches!(parse(odd), Err(PlatformError::Other(why)) if !why.contains('\u{1b}')),
                "{odd:?}"
            );
        }
    }

    /// PowerShell gets the scripts as one argument, where a double quote would end it.
    #[test]
    fn scripts_survive_the_command_line() {
        for script in [
            include_str!("windows_host.ps1"),
            include_str!("../telemetry/windows_host.ps1"),
        ] {
            assert!(!script.contains('"') && script.is_ascii());
            assert!(script.len() < 30_000);
        }
    }

    /// Ends one real Windows process, and only the one it started itself. Needs WSL.
    #[test]
    fn ends_only_the_disposable_windows_process_it_opened() {
        if !is_available() {
            return;
        }
        let start = || {
            let script = "$p = Start-Process ping -ArgumentList '-n 60 127.0.0.1' -WindowStyle \
                          Hidden -PassThru; [string]$p.Id";
            let mut helper = Helper::start(script).expect("start PowerShell");
            helper
                .read_line()
                .expect("pid")
                .parse::<u32>()
                .expect("pid")
        };
        let (victim, bystander) = (start(), start());
        let backend = WindowsHostBackend::new();
        assert!(backend.lineage().len() > 1);
        let pinned = backend.open(victim).expect("open");
        let other = backend.open(bystander).expect("open");
        let id = pinned.identity().expect("identity");
        assert_eq!(Some(id.owner), backend.current_owner());
        assert_eq!(pinned.protection(), Ok(None));
        assert_eq!(pinned.wait_exit(Duration::from_millis(20)), Ok(false));
        pinned.terminate().expect("terminate");
        assert_eq!(pinned.wait_exit(Duration::from_secs(5)), Ok(true));
        assert_eq!(pinned.identity(), Err(PlatformError::NotFound));
        assert_eq!(other.wait_exit(Duration::from_millis(20)), Ok(false));
        other.terminate().expect("clean up");
        // The System process belongs to Windows.
        assert_eq!(backend.open(4).err(), Some(PlatformError::AccessDenied));
        assert_eq!(
            backend.open(0x7FFF_FFF0).err(),
            Some(PlatformError::NotFound)
        );
    }
}
