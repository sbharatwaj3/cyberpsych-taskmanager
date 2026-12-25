//! Termination policy and the thread it runs on.
//!
//! Every check that needs no OS handle comes first; the process is then pinned, and its
//! identity is compared through the pinned object right before the one and only signal.

use crate::contracts::*;
use crate::platform::{PinnedProcess, PlatformError, ProcessBackend};
use std::cell::{Cell, OnceCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

const PROTECTED_PIDS: [u32; 3] = [0, 1, 4];

/// Lowercase, without `.exe`. An extra guard on top of the OS checks: these either keep the
/// machine or session alive, or may be hosting this terminal without being its ancestor.
#[rustfmt::skip]
const PROTECTED_NAMES: &[&str] = &[
    // Windows core
    "system", "system idle process", "secure system", "registry", "memory compression",
    "smss", "csrss", "wininit", "services", "lsass", "lsaiso", "winlogon", "logonui",
    "userinit", "svchost", "fontdrvhost", "dwm", "msmpeng",
    // Windows shell
    "explorer", "sihost", "taskhostw", "ctfmon", "runtimebroker", "shellexperiencehost",
    "startmenuexperiencehost", "searchhost",
    // Windows terminal hosts
    "conhost", "openconsole", "windowsterminal", "wt", "mintty", "conemu", "conemu64",
    "conemuc", "conemuc64", "wsl", "wslhost", "wslrelay", "wslservice", "vmmem", "vmmemwsl",
    // Unix core and login
    "init", "systemd", "(sd-pam)", "launchd", "kernel_task", "login", "sshd", "dbus-daemon",
    "dbus-broker", "dbus-broker-launch",
    // Linux display servers and sessions
    "xorg", "xwayland", "gdm", "gdm-session-worker", "gdm-wayland-session", "gdm-x-session",
    "sddm", "lightdm", "gnome-shell", "gnome-session", "gnome-session-binary", "mutter",
    "kwin_x11", "kwin_wayland", "plasmashell", "ksmserver", "startplasma-x11",
    "startplasma-wayland", "xfce4-session", "xfwm4", "cinnamon", "cinnamon-session",
    "mate-session", "marco", "lxqt-session", "lxsession", "openbox", "i3", "sway", "hyprland",
    // Terminals and multiplexers
    "gnome-terminal", "gnome-terminal-server", "kgx", "ptyxis", "konsole", "xterm", "urxvt",
    "rxvt", "st", "alacritty", "kitty", "wezterm", "wezterm-gui", "ghostty", "foot",
    "footclient", "tilix", "terminator", "xfce4-terminal", "mate-terminal", "lxterminal",
    "qterminal", "tmux", "tmux: server", "screen", "zellij",
];

/// Linux cuts process names to 15 bytes.
const LINUX_NAME_LEN: usize = 15;

/// Longest single wait, so a shutdown is noticed quickly.
const OBSERVE_SLICE: Duration = Duration::from_millis(100);

const DEMO_QUEUE_LEN: usize = 4;

/// An app's later processes are left alone after this long, so that nothing is ended well after
/// the user confirmed it.
const TASK_LIMIT: Duration = Duration::from_secs(15);

thread_local! {
    /// Set on the action worker's threads. `ProcessTerminator` has no cancellation argument,
    /// so this is how a running observation learns that the worker is being dropped.
    static SHUTDOWN: OnceCell<Arc<AtomicBool>> = const { OnceCell::new() };
}

fn shutting_down() -> bool {
    SHUTDOWN.with(|s| s.get().is_some_and(|flag| flag.load(Ordering::Relaxed)))
}

/// Whether a program of this name keeps the machine, the session or this terminal alive.
pub fn is_protected_name(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    name.is_empty()
        || name.starts_with("systemd-")
        || name.starts_with("init-")
        || PROTECTED_NAMES
            .iter()
            .any(|p| *p == name || (name.len() == LINUX_NAME_LEN && p.starts_with(name)))
}

fn protected(reason: &str) -> KillOutcome {
    KillOutcome::Protected {
        reason: reason.into(),
    }
}

impl From<PlatformError> for KillOutcome {
    fn from(e: PlatformError) -> Self {
        match e {
            PlatformError::NotFound => Self::AlreadyExited,
            PlatformError::AccessDenied => Self::PermissionDenied,
            PlatformError::Unsupported => Self::Unsupported {
                reason: "no safe termination on this platform".into(),
            },
            PlatformError::Other(error) => Self::Failed { error },
        }
    }
}

/// Policy in front of a [`ProcessBackend`]: every check from spec section 2.5, then one signal.
pub struct LiveTerminator {
    backend: Box<dyn ProcessBackend>,
    observe_for: Duration,
}

impl LiveTerminator {
    /// `observe_for` bounds how long an accepted request is watched for the exit.
    pub fn new(backend: Box<dyn ProcessBackend>, observe_for: Duration) -> Self {
        Self {
            backend,
            observe_for,
        }
    }

    /// Runs every check and sends the signal. An `Err` means nothing was signalled.
    fn signal(&self, request: &FlatlineRequest) -> Result<Box<dyn PinnedProcess>, KillOutcome> {
        let target = &request.identity;
        if target.source != SourceKind::Live {
            return Err(KillOutcome::Unsupported {
                reason: "not a live process".into(),
            });
        }
        let (Some(creation), Some(owner)) = (target.creation_id, &target.owner_id) else {
            return Err(protected("identity or owner unknown"));
        };
        if PROTECTED_PIDS.contains(&target.pid) || is_protected_name(&request.displayed_name) {
            return Err(protected("system or session process"));
        }
        match self.backend.current_owner() {
            None => return Err(protected("current user unknown")),
            Some(me) if me != *owner => return Err(protected("owned by another user")),
            Some(_) => {}
        }
        // After the owner, because an empty answer here means that nobody could tell.
        let lineage = self.backend.lineage();
        if lineage.is_empty() || lineage.contains(&target.pid) {
            return Err(protected("this monitor runs inside it"));
        }

        let pinned = self.backend.open(target.pid)?;
        let verify = || {
            let now = pinned.identity()?;
            if now.creation != creation || now.owner != *owner {
                return Err(KillOutcome::IdentityChanged);
            }
            match pinned.current_name()? {
                Some(name) if is_protected_name(&name) => {
                    Err(protected("system or session process"))
                }
                Some(name) if name != request.displayed_name => Err(KillOutcome::IdentityChanged),
                _ => Ok(()),
            }
        };
        verify()?;
        match pinned.protection() {
            Ok(None) => {}
            Ok(Some(reason)) => return Err(KillOutcome::Protected { reason }),
            Err(_) => return Err(protected("protection status unreadable")),
        }
        verify()?;
        if shutting_down() {
            return Err(KillOutcome::Failed {
                error: "shutting down, not sent".into(),
            });
        }
        pinned.terminate()?;
        Ok(pinned)
    }

    fn observe(&self, pinned: &dyn PinnedProcess) -> KillOutcome {
        let start = Instant::now();
        loop {
            let left = self.observe_for.saturating_sub(start.elapsed());
            match pinned.wait_exit(left.min(OBSERVE_SLICE)) {
                Ok(true) => return KillOutcome::Flatlined,
                Ok(false) if left.is_zero() || shutting_down() => return KillOutcome::StillRunning,
                Ok(false) => {}
                Err(_) => {
                    return KillOutcome::Failed {
                        error: "signal sent, exit not confirmed".into(),
                    };
                }
            }
        }
    }
}

impl ProcessTerminator for LiveTerminator {
    /// Ending an editor from its own terminal, say, would take the window away and leave the
    /// rest of the editor running, because each ancestor is refused on its own.
    fn refuse(&mut self, task: &EndTask) -> Option<KillOutcome> {
        let lineage = self.backend.lineage();
        let is_ancestor = |t: &FlatlineRequest| lineage.contains(&t.identity.pid);
        (task.targets.len() > 1 && task.targets.iter().any(is_ancestor)).then(|| {
            protected("this monitor runs inside it. Open it with Enter to end single processes")
        })
    }

    fn terminate(&mut self, request: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome)) {
        match self.signal(request) {
            Ok(pinned) => {
                report(KillOutcome::Pending);
                report(self.observe(&*pinned));
            }
            Err(refusal) => report(refusal),
        }
    }
}

/// Removes a synthetic process through the kill switch. Has no access to any OS backend.
pub struct DemoTerminator {
    kills: DemoKillSwitch,
}

impl DemoTerminator {
    pub fn new(kills: DemoKillSwitch) -> Self {
        Self { kills }
    }
}

impl ProcessTerminator for DemoTerminator {
    fn terminate(&mut self, request: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome)) {
        if request.identity.source != SourceKind::Demo {
            return report(KillOutcome::Unsupported {
                reason: "not a simulated process".into(),
            });
        }
        let added = self
            .kills
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request.identity.clone());
        if added {
            report(KillOutcome::Pending);
            report(KillOutcome::Flatlined);
        } else {
            report(KillOutcome::AlreadyExited);
        }
    }
}

/// Runs terminators off the UI thread and routes by `task.source`. Each source has
/// its own thread, so the demo stays usable while a live target is being observed.
pub struct ActionWorker {
    live: SyncSender<EndTask>,
    demo: SyncSender<EndTask>,
    reports: Receiver<EndReport>,
    /// From `submit` until `try_report` hands out the final outcome. A second live request is
    /// refused meanwhile: queued, it would fire long after the user confirmed it.
    live_outstanding: Cell<bool>,
    shutdown: Arc<AtomicBool>,
}

impl ActionWorker {
    pub fn spawn(live: Box<dyn ProcessTerminator>, demo: Box<dyn ProcessTerminator>) -> Self {
        // A full channel makes the workers wait for the UI, or fail at once when it is gone.
        let (outbox, reports) = sync_channel(2 * DEMO_QUEUE_LEN);
        let shutdown = Arc::new(AtomicBool::new(false));
        Self {
            live: spawn_lane("flatline-live", 1, live, outbox.clone(), shutdown.clone()),
            demo: spawn_lane(
                "flatline-demo",
                DEMO_QUEUE_LEN,
                demo,
                outbox,
                shutdown.clone(),
            ),
            reports,
            live_outstanding: Cell::new(false),
            shutdown,
        }
    }

    /// Never blocks. False when another live request is outstanding, the bounded queue is full
    /// or the worker is gone; the request was then not and will not be executed.
    pub fn submit(&self, task: EndTask) -> bool {
        match task.source {
            SourceKind::Demo => self.demo.try_send(task).is_ok(),
            SourceKind::Live => {
                let sent = !self.live_outstanding.get() && self.live.try_send(task).is_ok();
                if sent {
                    self.live_outstanding.set(true);
                }
                sent
            }
        }
    }

    /// Never blocks.
    pub fn try_report(&self) -> Option<EndReport> {
        let report = self.reports.try_recv().ok()?;
        if report.task.source == SourceKind::Live && report.outcome != KillOutcome::Pending {
            self.live_outstanding.set(false);
        }
        Some(report)
    }
}

impl Drop for ActionWorker {
    /// Signals and detaches: joining could hold up the exit behind an OS call.
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

fn spawn_lane(
    name: &str,
    queue_len: usize,
    mut terminator: Box<dyn ProcessTerminator>,
    outbox: SyncSender<EndReport>,
    shutdown: Arc<AtomicBool>,
) -> SyncSender<EndTask> {
    let (requests, inbox) = sync_channel(queue_len);
    // If the OS refuses a thread, the closure is dropped with `inbox` and `submit` returns
    // false from then on.
    let _ = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            SHUTDOWN.with(|s| s.set(shutdown)).ok();
            for task in inbox {
                // The channel still hands out queued requests after the sender is dropped.
                if shutting_down() {
                    return;
                }
                run(&mut *terminator, &task, &outbox);
            }
        });
    requests
}

/// Ends the targets one after the other. Always gives a final outcome, even if the terminator
/// panics or gives none.
fn run(terminator: &mut dyn ProcessTerminator, task: &EndTask, outbox: &SyncSender<EndReport>) {
    let report = |outcome, ended| {
        // Fails only when the UI is gone and nobody is left to tell.
        let _ = outbox.send(EndReport {
            task: task.clone(),
            outcome,
            ended,
        });
    };
    let refusal = catch_unwind(AssertUnwindSafe(|| terminator.refuse(task)));
    if let Ok(Some(outcome)) = refusal {
        return report(outcome, 0);
    }
    let started = Instant::now();
    let (mut accepted, mut ended, mut problem) = (false, 0, None);
    for request in &task.targets {
        if shutting_down() || started.elapsed() > TASK_LIMIT {
            let error = "stopped before all of it was ended".into();
            problem.get_or_insert(KillOutcome::Failed { error });
            break;
        }
        let mut last = None;
        let _ = catch_unwind(AssertUnwindSafe(|| {
            terminator.terminate(request, &mut |outcome| {
                if outcome != KillOutcome::Pending {
                    last = Some(outcome);
                } else if !std::mem::replace(&mut accepted, true) {
                    report(KillOutcome::Pending, 0);
                }
            });
        }));
        match last {
            Some(KillOutcome::Flatlined) => ended += 1,
            // Usual for the helpers of an app whose main process has just ended.
            Some(KillOutcome::AlreadyExited) => {}
            Some(other) => {
                problem.get_or_insert(other);
            }
            None => {
                let error = "termination worker crashed".into();
                problem.get_or_insert(KillOutcome::Failed { error });
            }
        }
    }
    let outcome = problem.unwrap_or(if ended > 0 {
        KillOutcome::Flatlined
    } else {
        KillOutcome::AlreadyExited
    });
    report(outcome, ended);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{NativeIdentity, PinnedProcess, PlatformError};
    use std::sync::Mutex;
    use std::sync::mpsc::{RecvTimeoutError, Sender, channel};

    const PID: u32 = 4101;
    const LONG: Duration = Duration::from_secs(3600);

    type Log = Arc<Mutex<Vec<&'static str>>>;

    /// Records every OS call and never touches a real process.
    #[derive(Clone)]
    struct Fake {
        log: Log,
        owner: Option<String>,
        lineage: Vec<u32>,
        open: Result<(), PlatformError>,
        /// Answers for the first and the second read.
        identity: [Result<NativeIdentity, PlatformError>; 2],
        name: [Result<Option<String>, PlatformError>; 2],
        /// Raised during the second name read, after the last check has started.
        shutdown: Option<Arc<AtomicBool>>,
        protection: Result<Option<String>, PlatformError>,
        terminate: Result<(), PlatformError>,
        exit: Result<bool, PlatformError>,
        /// Told when the pinned object is released.
        released: Option<Sender<()>>,
    }

    fn native() -> NativeIdentity {
        let id = fixtures::identity(SourceKind::Live, PID);
        NativeIdentity {
            creation: id.creation_id.unwrap(),
            owner: id.owner_id.unwrap(),
        }
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                log: Log::default(),
                owner: Some(native().owner),
                lineage: vec![10, 20],
                open: Ok(()),
                identity: [Ok(native()), Ok(native())],
                name: [Ok(Some("rustc".into())), Ok(Some("rustc".into()))],
                shutdown: None,
                protection: Ok(None),
                terminate: Ok(()),
                exit: Ok(true),
                released: None,
            }
        }
    }

    impl Fake {
        /// Returns how often the same call was made before.
        fn call(&self, name: &'static str) -> usize {
            let mut log = self.log.lock().unwrap();
            log.push(name);
            log.iter().filter(|c| **c == name).count() - 1
        }
    }

    impl ProcessBackend for Fake {
        fn open(&self, pid: u32) -> Result<Box<dyn PinnedProcess>, PlatformError> {
            assert_eq!(pid, PID);
            self.call("open");
            self.open.clone()?;
            Ok(Box::new(FakePinned(self.clone())))
        }
        fn current_owner(&self) -> Option<String> {
            self.owner.clone()
        }
        fn lineage(&self) -> Vec<u32> {
            self.lineage.clone()
        }
    }

    struct FakePinned(Fake);

    impl PinnedProcess for FakePinned {
        fn identity(&self) -> Result<NativeIdentity, PlatformError> {
            self.0.identity[self.0.call("identity")].clone()
        }
        fn current_name(&self) -> Result<Option<String>, PlatformError> {
            let earlier = self.0.call("name");
            if let (1, Some(flag)) = (earlier, &self.0.shutdown) {
                flag.store(true, Ordering::Relaxed);
            }
            self.0.name[earlier].clone()
        }
        fn protection(&self) -> Result<Option<String>, PlatformError> {
            self.0.call("protection");
            self.0.protection.clone()
        }
        fn terminate(&self) -> Result<(), PlatformError> {
            self.0.call("terminate");
            self.0.terminate.clone()
        }
        fn wait_exit(&self, timeout: Duration) -> Result<bool, PlatformError> {
            assert!(timeout <= Duration::from_millis(100), "{timeout:?}");
            if self.0.exit == Ok(false) {
                std::thread::sleep(timeout);
            }
            self.0.exit.clone()
        }
    }

    impl Drop for FakePinned {
        fn drop(&mut self) {
            if let Some(released) = &self.0.released {
                let _ = released.send(());
            }
        }
    }

    fn request(source: SourceKind) -> FlatlineRequest {
        FlatlineRequest {
            identity: fixtures::identity(source, PID),
            displayed_name: "rustc".into(),
            source_generation: 1,
        }
    }

    fn task(requests: Vec<FlatlineRequest>) -> EndTask {
        EndTask {
            app_key: "rustc".into(),
            title: "rustc".into(),
            source: requests[0].identity.source,
            source_generation: 1,
            app_size: requests.len(),
            targets: requests,
        }
    }

    fn one(source: SourceKind) -> EndTask {
        task(vec![request(source)])
    }

    fn named(name: &str) -> FlatlineRequest {
        FlatlineRequest {
            displayed_name: name.into(),
            ..request(SourceKind::Live)
        }
    }

    fn run(fake: &Fake, request: &FlatlineRequest) -> (Vec<KillOutcome>, Vec<&'static str>) {
        let mut outcomes = Vec::new();
        LiveTerminator::new(Box::new(fake.clone()), Duration::from_millis(5))
            .terminate(request, &mut |o| outcomes.push(o));
        let calls = fake.log.lock().unwrap().clone();
        (outcomes, calls)
    }

    fn is_protected(outcomes: &[KillOutcome]) -> bool {
        matches!(outcomes, [KillOutcome::Protected { reason }] if !reason.is_empty())
    }

    #[test]
    fn a_verified_target_is_signalled_once_and_seen_to_exit() {
        let (outcomes, calls) = run(&Fake::default(), &request(SourceKind::Live));
        assert_eq!(outcomes, [KillOutcome::Pending, KillOutcome::Flatlined]);
        assert_eq!(
            calls,
            [
                "open",
                "identity",
                "name",
                "protection",
                "identity",
                "name",
                "terminate"
            ]
        );
    }

    #[test]
    fn a_target_that_never_exits_is_signalled_once() {
        let fake = Fake {
            exit: Ok(false),
            ..Fake::default()
        };
        let (outcomes, calls) = run(&fake, &request(SourceKind::Live));
        assert_eq!(outcomes, [KillOutcome::Pending, KillOutcome::StillRunning]);
        assert_eq!(calls.iter().filter(|c| **c == "terminate").count(), 1);
    }

    #[test]
    fn losing_sight_of_a_signalled_target_is_not_reported_as_an_exit() {
        let fake = Fake {
            exit: Err(PlatformError::Other("boom".into())),
            ..Fake::default()
        };
        let (outcomes, calls) = run(&fake, &request(SourceKind::Live));
        assert!(
            matches!(
                outcomes[..],
                [KillOutcome::Pending, KillOutcome::Failed { .. }]
            ),
            "{outcomes:?}"
        );
        assert_eq!(calls.iter().filter(|c| **c == "terminate").count(), 1);
    }

    #[test]
    fn cheap_checks_refuse_before_the_process_is_even_opened() {
        let live = || request(SourceKind::Live);
        let with = |edit: fn(&mut ProcessIdentity)| {
            let mut r = live();
            edit(&mut r.identity);
            r
        };
        let cases = [
            (
                "no creation",
                Fake::default(),
                with(|i| i.creation_id = None),
            ),
            ("no owner", Fake::default(), with(|i| i.owner_id = None)),
            ("pid 0", Fake::default(), with(|i| i.pid = 0)),
            ("pid 1", Fake::default(), with(|i| i.pid = 1)),
            ("pid 4", Fake::default(), with(|i| i.pid = 4)),
            (
                "ancestor",
                Fake {
                    lineage: vec![10, PID, 20],
                    ..Fake::default()
                },
                live(),
            ),
            (
                "ancestry unknown",
                Fake {
                    lineage: vec![],
                    ..Fake::default()
                },
                live(),
            ),
            (
                "other owner",
                Fake {
                    owner: Some("someone-else".into()),
                    ..Fake::default()
                },
                live(),
            ),
            (
                "own owner unknown",
                Fake {
                    owner: None,
                    ..Fake::default()
                },
                live(),
            ),
        ];
        for (case, fake, request) in cases {
            let (outcomes, calls) = run(&fake, &request);
            assert!(is_protected(&outcomes), "{case}: {outcomes:?}");
            assert!(calls.is_empty(), "{case}: {calls:?}");
        }
        let (outcomes, calls) = run(&Fake::default(), &request(SourceKind::Demo));
        assert!(matches!(outcomes[..], [KillOutcome::Unsupported { .. }]));
        assert!(calls.is_empty());
    }

    #[test]
    fn denylisted_names_are_refused_in_any_case_and_when_truncated() {
        for name in [
            "System",
            "registry",
            "SMSS.exe",
            "csrss.EXE",
            "csrss",
            "wininit.exe",
            "services.exe",
            "LSASS.EXE",
            "winlogon.exe",
            "SvcHost.exe",
            "init",
            "systemd",
            "launchd",
            "kernel_task",
            "explorer.exe",
            "WindowsTerminal.exe",
            "conhost.exe",
            "systemd-logind",
            "init-systemd(Ub",
            "gnome-terminal-server",
            "gnome-terminal-",
            "tmux: server",
            "(sd-pam)",
            " csrss.exe ",
            "",
        ] {
            let (outcomes, calls) = run(&Fake::default(), &named(name));
            assert!(is_protected(&outcomes), "{name:?}: {outcomes:?}");
            assert!(calls.is_empty(), "{name:?}");
        }
        for name in [
            "rustc",
            "systemctl",
            "initiative",
            "my-explorer.exe",
            "gnome",
        ] {
            // Windows has no `exec`, so there is no live name to compare.
            let fake = Fake {
                name: [Ok(None), Ok(None)],
                ..Fake::default()
            };
            let (outcomes, _) = run(&fake, &named(name));
            assert_eq!(outcomes.last(), Some(&KillOutcome::Flatlined), "{name}");
        }
    }

    #[test]
    fn checks_through_the_pinned_object_refuse_without_a_signal() {
        use PlatformError::*;
        let reused = NativeIdentity {
            creation: native().creation + 1,
            ..native()
        };
        let other_owner = NativeIdentity {
            owner: "root".into(),
            ..native()
        };
        let open = |e| Fake {
            open: Err(e),
            ..Fake::default()
        };
        let identity = |first, second| Fake {
            identity: [first, second],
            ..Fake::default()
        };
        let protection = |p| Fake {
            protection: p,
            ..Fake::default()
        };
        let changed = KillOutcome::IdentityChanged;
        let cases = [
            (open(NotFound), KillOutcome::AlreadyExited),
            (open(AccessDenied), KillOutcome::PermissionDenied),
            (identity(Ok(reused.clone()), Ok(native())), changed.clone()),
            (identity(Ok(other_owner), Ok(native())), changed.clone()),
            (identity(Ok(native()), Ok(reused)), changed),
            (
                identity(Err(NotFound), Ok(native())),
                KillOutcome::AlreadyExited,
            ),
            (
                identity(Ok(native()), Err(NotFound)),
                KillOutcome::AlreadyExited,
            ),
            (
                identity(Err(AccessDenied), Ok(native())),
                KillOutcome::PermissionDenied,
            ),
            (
                protection(Ok(Some("systemd service".into()))),
                KillOutcome::Protected {
                    reason: "systemd service".into(),
                },
            ),
        ];
        for (fake, expected) in cases {
            let (outcomes, calls) = run(&fake, &request(SourceKind::Live));
            assert_eq!(outcomes, [expected]);
            assert!(!calls.contains(&"terminate"), "{calls:?}");
        }
        let (outcomes, calls) = run(&protection(Err(AccessDenied)), &request(SourceKind::Live));
        assert!(is_protected(&outcomes) && !calls.contains(&"terminate"));
        let (outcomes, calls) = run(&open(Unsupported), &request(SourceKind::Live));
        assert!(matches!(outcomes[..], [KillOutcome::Unsupported { .. }]));
        assert_eq!(calls, ["open"]);
    }

    /// `exec` keeps PID, creation stamp and owner.
    #[test]
    fn a_program_replaced_by_exec_is_never_signalled() {
        let same = || Ok(Some("rustc".to_owned()));
        let now = |name: &str| Ok(Some(name.to_owned()));
        let denied = || Err(PlatformError::AccessDenied);
        let changed = |o: &[KillOutcome]| matches!(o, [KillOutcome::IdentityChanged]);
        let refused = |o: &[KillOutcome]| matches!(o, [KillOutcome::PermissionDenied]);
        type Check<'a> = &'a dyn Fn(&[KillOutcome]) -> bool;
        let cases: [(_, Check); 6] = [
            ([now("sleep"), same()], &changed),
            ([same(), now("sleep")], &changed),
            ([now("GNOME-Shell"), same()], &is_protected),
            ([same(), now("systemd")], &is_protected),
            ([denied(), same()], &refused),
            ([same(), denied()], &refused),
        ];
        for (name, expected) in cases {
            let fake = Fake {
                name,
                ..Fake::default()
            };
            let (outcomes, calls) = run(&fake, &request(SourceKind::Live));
            assert!(expected(&outcomes), "{:?}: {outcomes:?}", fake.name);
            assert!(!calls.contains(&"terminate"), "{:?}", fake.name);
        }
    }

    #[test]
    fn a_shutdown_during_the_checks_stops_the_signal() {
        let flag = Arc::new(AtomicBool::new(false));
        let fake = Fake {
            shutdown: Some(flag.clone()),
            ..Fake::default()
        };
        // Its own thread, because the flag stays installed for the life of the thread.
        let (outcomes, calls) = std::thread::spawn(move || {
            SHUTDOWN.with(|s| s.set(flag)).unwrap();
            run(&fake, &request(SourceKind::Live))
        })
        .join()
        .unwrap();
        assert!(
            matches!(outcomes[..], [KillOutcome::Failed { .. }]),
            "{outcomes:?}"
        );
        assert_eq!(calls.last(), Some(&"name"), "{calls:?}");
    }

    #[test]
    fn a_rejected_signal_is_never_pending_and_never_retried() {
        use PlatformError::*;
        for (error, expected) in [
            (AccessDenied, KillOutcome::PermissionDenied),
            (NotFound, KillOutcome::AlreadyExited),
            (
                Other("boom".into()),
                KillOutcome::Failed {
                    error: "boom".into(),
                },
            ),
        ] {
            let fake = Fake {
                terminate: Err(error),
                ..Fake::default()
            };
            let (outcomes, calls) = run(&fake, &request(SourceKind::Live));
            assert_eq!(outcomes, [expected]);
            assert_eq!(calls.iter().filter(|c| **c == "terminate").count(), 1);
        }
    }

    #[test]
    fn the_demo_terminator_only_flips_the_kill_switch() {
        let kills = DemoKillSwitch::default();
        let mut demo = DemoTerminator::new(kills.clone());
        let mut outcomes = Vec::new();
        demo.terminate(&request(SourceKind::Demo), &mut |o| outcomes.push(o));
        assert_eq!(outcomes, [KillOutcome::Pending, KillOutcome::Flatlined]);
        assert!(
            kills
                .lock()
                .unwrap()
                .contains(&fixtures::identity(SourceKind::Demo, PID))
        );

        outcomes.clear();
        demo.terminate(&request(SourceKind::Demo), &mut |o| outcomes.push(o));
        assert_eq!(outcomes, [KillOutcome::AlreadyExited]);

        outcomes.clear();
        demo.terminate(&request(SourceKind::Live), &mut |o| outcomes.push(o));
        assert!(matches!(outcomes[..], [KillOutcome::Unsupported { .. }]));
        assert_eq!(kills.lock().unwrap().len(), 1);
    }

    /// Waits for a report without sleeping a fixed time.
    fn next_report(worker: &ActionWorker) -> EndReport {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(report) = worker.try_report() {
                return report;
            }
            std::thread::yield_now();
        }
        panic!("no report within 5 s");
    }

    fn worker(fake: &Fake, observe_for: Duration, kills: &DemoKillSwitch) -> ActionWorker {
        ActionWorker::spawn(
            Box::new(LiveTerminator::new(Box::new(fake.clone()), observe_for)),
            Box::new(DemoTerminator::new(kills.clone())),
        )
    }

    #[test]
    fn requests_are_routed_by_their_own_source() {
        let (fake, kills) = (Fake::default(), DemoKillSwitch::default());
        let worker = worker(&fake, LONG, &kills);

        assert!(worker.submit(one(SourceKind::Demo)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);
        let last = next_report(&worker);
        assert_eq!(last.outcome, KillOutcome::Flatlined);
        assert_eq!(last.task, one(SourceKind::Demo));
        assert!(fake.log.lock().unwrap().is_empty(), "demo reached the OS");

        kills.lock().unwrap().clear();
        assert!(worker.submit(one(SourceKind::Live)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);
        assert_eq!(next_report(&worker).outcome, KillOutcome::Flatlined);
        assert!(kills.lock().unwrap().is_empty(), "live reached the demo");
        assert!(fake.log.lock().unwrap().contains(&"terminate"));
    }

    #[test]
    fn dropping_the_worker_is_prompt_and_ends_the_observation() {
        let (released, on_release) = channel();
        let fake = Fake {
            exit: Ok(false),
            released: Some(released),
            ..Fake::default()
        };
        let worker = worker(&fake, LONG, &DemoKillSwitch::default());
        assert!(worker.submit(one(SourceKind::Live)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);

        let start = Instant::now();
        drop(worker);
        assert!(start.elapsed() < Duration::from_secs(1));
        on_release
            .recv_timeout(Duration::from_secs(2))
            .expect("observation outlived the worker");
        // The channel closes once the worker thread is gone with everything it owned.
        drop(fake.released);
        assert_eq!(
            on_release.recv_timeout(Duration::from_secs(2)),
            Err(RecvTimeoutError::Disconnected)
        );
        let calls = fake.log.lock().unwrap();
        let signals = calls.iter().filter(|c| **c == "terminate").count();
        assert_eq!(signals, 1);
    }

    /// Announces each request, then holds the worker until told to go on.
    struct Gate(Sender<()>, Receiver<()>);

    impl ProcessTerminator for Gate {
        fn terminate(&mut self, _: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome)) {
            self.0.send(()).unwrap();
            let _ = self.1.recv();
            report(KillOutcome::Flatlined);
        }
    }

    #[test]
    fn a_live_request_never_waits_behind_another_and_demo_stays_usable() {
        let ((started, on_start), (go, gate)) = (channel(), channel());
        let worker = ActionWorker::spawn(
            Box::new(Gate(started, gate)),
            Box::new(DemoTerminator::new(DemoKillSwitch::default())),
        );
        assert!(worker.submit(one(SourceKind::Live)));
        assert!(!worker.submit(one(SourceKind::Live)), "not started yet");
        on_start.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!worker.submit(one(SourceKind::Live)), "being observed");

        assert!(worker.submit(one(SourceKind::Demo)));
        assert_eq!(next_report(&worker).task, one(SourceKind::Demo));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Flatlined);
        assert!(!worker.submit(one(SourceKind::Live)), "demo freed it");

        drop(go);
        assert_eq!(next_report(&worker).task, one(SourceKind::Live));
        assert_eq!(on_start.try_iter().count(), 0, "a refused request ran");
        assert!(worker.submit(one(SourceKind::Live)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Flatlined);
    }

    #[test]
    fn a_full_queue_refuses_and_a_dropped_worker_runs_nothing_more() {
        let ((started, on_start), (go, gate)) = (channel(), channel());
        let worker = ActionWorker::spawn(Box::new(Panics), Box::new(Gate(started, gate)));
        assert!(worker.submit(one(SourceKind::Demo)));
        on_start.recv_timeout(Duration::from_secs(5)).unwrap();
        for _ in 0..4 {
            assert!(worker.submit(one(SourceKind::Demo)));
        }
        assert!(!worker.submit(one(SourceKind::Demo)));
        drop(worker);
        drop(go);
        assert_eq!(
            on_start.recv_timeout(Duration::from_secs(2)),
            Err(RecvTimeoutError::Disconnected),
            "a queued request ran after shutdown"
        );
    }

    /// Breaks the contract by never giving a final outcome.
    struct Silent;

    impl ProcessTerminator for Silent {
        fn terminate(&mut self, _: &FlatlineRequest, _: &mut dyn FnMut(KillOutcome)) {}
    }

    #[test]
    fn a_missing_outcome_does_not_lock_out_later_requests() {
        let worker = ActionWorker::spawn(Box::new(Silent), Box::new(Silent));
        for _ in 0..2 {
            assert!(worker.submit(one(SourceKind::Live)));
            assert!(matches!(
                next_report(&worker).outcome,
                KillOutcome::Failed { .. }
            ));
        }
    }

    struct Panics;

    impl ProcessTerminator for Panics {
        fn terminate(&mut self, _: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome)) {
            report(KillOutcome::Pending);
            // Not `panic!`: this skips the panic hook, so test output stays clean.
            std::panic::resume_unwind(Box::new("boom"));
        }
    }

    #[test]
    fn a_panicking_terminator_reports_failure_and_the_worker_lives_on() {
        let worker = ActionWorker::spawn(
            Box::new(Panics),
            Box::new(DemoTerminator::new(DemoKillSwitch::default())),
        );
        assert!(worker.submit(one(SourceKind::Live)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);
        assert!(matches!(
            next_report(&worker).outcome,
            KillOutcome::Failed { .. }
        ));
        assert!(worker.submit(one(SourceKind::Demo)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);
        assert_eq!(next_report(&worker).outcome, KillOutcome::Flatlined);
    }

    /// The only test here that ends a real process, and only the child it spawned itself.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_disposable_child_is_ended_through_the_os_backend() {
        use crate::platform::OsBackend;
        let (name, mut command) = if cfg!(windows) {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            ("PING.EXE", c)
        } else {
            let mut c = std::process::Command::new("sleep");
            c.arg("60");
            ("sleep", c)
        };
        let mut child = command
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn disposable child");
        let id = crate::platform::probe(child.id()).expect("probe child");
        // The parent may resume just before `exec` has renamed the child.
        let deadline = Instant::now() + Duration::from_secs(5);
        while crate::platform::current_name(child.id()).is_some_and(|now| now != name)
            && Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        let request = FlatlineRequest {
            identity: ProcessIdentity {
                source: SourceKind::Live,
                pid: child.id(),
                creation_id: Some(id.creation),
                owner_id: Some(id.owner),
            },
            displayed_name: name.into(),
            source_generation: 1,
        };
        let mut outcomes = Vec::new();
        LiveTerminator::new(Box::new(OsBackend), Duration::from_secs(5))
            .terminate(&request, &mut |o| outcomes.push(o));
        let survived = child.try_wait().expect("poll child").is_none();
        // Never leaves the child behind, whatever happened above.
        let _ = child.kill();
        child.wait().expect("reap child");
        assert_eq!(outcomes, [KillOutcome::Pending, KillOutcome::Flatlined]);
        assert!(!survived);
    }

    /// Answers per PID, in the order asked.
    struct Scripted(Vec<(u32, KillOutcome)>);

    impl ProcessTerminator for Scripted {
        fn terminate(&mut self, r: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome)) {
            let (pid, outcome) = self.0.remove(0);
            assert_eq!(pid, r.identity.pid);
            if matches!(outcome, KillOutcome::Flatlined | KillOutcome::StillRunning) {
                report(KillOutcome::Pending);
            }
            report(outcome);
        }
    }

    #[test]
    fn an_app_is_ended_as_one_task_with_one_answer() {
        use KillOutcome::*;
        for (script, outcome, ended) in [
            (vec![Flatlined, AlreadyExited, Flatlined], Flatlined, 2),
            (
                vec![Flatlined, PermissionDenied, Flatlined],
                PermissionDenied,
                2,
            ),
            (
                vec![AlreadyExited, AlreadyExited, AlreadyExited],
                AlreadyExited,
                0,
            ),
        ] {
            let was_accepted = script.contains(&Flatlined);
            let script = (1..).zip(script).collect();
            let worker = ActionWorker::spawn(Box::new(Scripted(script)), Box::new(Silent));
            let requests = (1..=3).map(|pid| FlatlineRequest {
                identity: fixtures::identity(SourceKind::Live, pid),
                ..request(SourceKind::Live)
            });
            assert!(worker.submit(task(requests.collect())));
            if was_accepted {
                assert_eq!(next_report(&worker).outcome, Pending);
            }
            let last = next_report(&worker);
            assert_eq!((last.outcome, last.ended), (outcome, ended));
        }
    }

    /// Such as an editor, asked for from its own terminal.
    #[test]
    fn an_app_that_hosts_this_monitor_is_left_alone_as_a_whole() {
        let fake = Fake {
            lineage: vec![10, 20, 30],
            ..Fake::default()
        };
        let worker = worker(&fake, LONG, &DemoKillSwitch::default());
        let requests = [PID, 20].map(|pid| FlatlineRequest {
            identity: fixtures::identity(SourceKind::Live, pid),
            ..request(SourceKind::Live)
        });
        assert!(worker.submit(task(requests.to_vec())));
        let report = next_report(&worker);
        assert!(is_protected(&[report.outcome]));
        assert_eq!(report.ended, 0);
        assert!(
            fake.log.lock().unwrap().is_empty(),
            "nothing was even opened"
        );
    }
}
