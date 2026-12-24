//! Termination policy and the thread it runs on.
//!
//! Every check that needs no OS handle comes first; the process is then pinned, and its
//! identity is compared through the pinned object right before the one and only signal.

use crate::contracts::*;
use crate::platform::{PinnedProcess, PlatformError, ProcessBackend};
use std::cell::OnceCell;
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

const QUEUE_LEN: usize = 4;

thread_local! {
    /// Set on the action worker's thread. `ProcessTerminator` has no cancellation argument,
    /// so this is how a running observation learns that the worker is being dropped.
    static SHUTDOWN: OnceCell<Arc<AtomicBool>> = const { OnceCell::new() };
}

fn shutting_down() -> bool {
    SHUTDOWN.with(|s| s.get().is_some_and(|flag| flag.load(Ordering::Relaxed)))
}

fn is_protected_name(name: &str) -> bool {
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
        if target.pid == std::process::id() || self.backend.lineage().contains(&target.pid) {
            return Err(protected("CYBERPSYCH runs inside it"));
        }
        match self.backend.current_owner() {
            None => return Err(protected("current user unknown")),
            Some(me) if me != *owner => return Err(protected("owned by another user")),
            Some(_) => {}
        }

        let pinned = self.backend.open(target.pid)?;
        let verify = || {
            let now = pinned.identity()?;
            if now.creation == creation && now.owner == *owner {
                Ok(())
            } else {
                Err(KillOutcome::IdentityChanged)
            }
        };
        verify()?;
        match pinned.protection() {
            Ok(None) => {}
            Ok(Some(reason)) => return Err(KillOutcome::Protected { reason }),
            Err(_) => return Err(protected("protection status unreadable")),
        }
        verify()?;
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

/// Runs terminators off the UI thread and routes by `request.identity.source`.
pub struct ActionWorker {
    requests: SyncSender<FlatlineRequest>,
    reports: Receiver<FlatlineReport>,
    shutdown: Arc<AtomicBool>,
}

impl ActionWorker {
    pub fn spawn(live: Box<dyn ProcessTerminator>, demo: Box<dyn ProcessTerminator>) -> Self {
        let (requests, inbox) = sync_channel(QUEUE_LEN);
        // Two reports per request. A full channel makes the worker wait for the UI, or fail
        // at once when the UI is gone.
        let (outbox, reports) = sync_channel(2 * QUEUE_LEN);
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = shutdown.clone();
        // If the OS refuses a thread, the closure is dropped with `inbox` and `submit`
        // returns false from then on.
        let _ = std::thread::Builder::new()
            .name("flatline".into())
            .spawn(move || {
                SHUTDOWN.with(|s| s.set(flag)).ok();
                run(&inbox, &outbox, live, demo);
            });
        Self {
            requests,
            reports,
            shutdown,
        }
    }

    /// Never blocks. False when the bounded queue is full or the worker is gone; the request
    /// was then not and will not be executed.
    pub fn submit(&self, request: FlatlineRequest) -> bool {
        self.requests.try_send(request).is_ok()
    }

    /// Never blocks.
    pub fn try_report(&self) -> Option<FlatlineReport> {
        self.reports.try_recv().ok()
    }
}

impl Drop for ActionWorker {
    /// Signals and detaches: joining could hold up the exit behind an OS call.
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

fn run(
    inbox: &Receiver<FlatlineRequest>,
    outbox: &SyncSender<FlatlineReport>,
    mut live: Box<dyn ProcessTerminator>,
    mut demo: Box<dyn ProcessTerminator>,
) {
    for request in inbox {
        // The channel still hands out queued requests after the sender is dropped.
        if shutting_down() {
            return;
        }
        let terminator = match request.identity.source {
            SourceKind::Live => &mut live,
            SourceKind::Demo => &mut demo,
        };
        let report = |outcome| {
            // Fails only when the UI is gone and nobody is left to tell.
            let _ = outbox.send(FlatlineReport {
                request: request.clone(),
                outcome,
            });
        };
        let mut finished = false;
        let result = catch_unwind(AssertUnwindSafe(|| {
            terminator.terminate(&request, &mut |outcome| {
                finished |= outcome != KillOutcome::Pending;
                report(outcome);
            });
        }));
        if result.is_err() && !finished {
            report(KillOutcome::Failed {
                error: "termination worker crashed".into(),
            });
        }
    }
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
                protection: Ok(None),
                terminate: Ok(()),
                exit: Ok(true),
                released: None,
            }
        }
    }

    impl Fake {
        fn call(&self, name: &'static str) {
            self.log.lock().unwrap().push(name);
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
            let reads = self.0.log.lock().unwrap();
            let earlier = reads.iter().filter(|c| **c == "identity").count();
            drop(reads);
            self.0.call("identity");
            self.0.identity[earlier].clone()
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
            ["open", "identity", "protection", "identity", "terminate"]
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
                "this process, even if lineage omits it",
                Fake::default(),
                with(|i| i.pid = std::process::id()),
            ),
            (
                "ancestor",
                Fake {
                    lineage: vec![10, PID, 20],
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
            let (outcomes, _) = run(&Fake::default(), &named(name));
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
    fn next_report(worker: &ActionWorker) -> FlatlineReport {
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

        assert!(worker.submit(request(SourceKind::Demo)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);
        let last = next_report(&worker);
        assert_eq!(last.outcome, KillOutcome::Flatlined);
        assert_eq!(last.request, request(SourceKind::Demo));
        assert!(fake.log.lock().unwrap().is_empty(), "demo reached the OS");

        kills.lock().unwrap().clear();
        assert!(worker.submit(request(SourceKind::Live)));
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
        assert!(worker.submit(request(SourceKind::Live)));
        assert!(worker.submit(request(SourceKind::Live)));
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
        assert_eq!(signals, 1, "a queued request ran after shutdown");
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
    fn the_queue_holds_four_and_refuses_the_fifth_without_blocking() {
        let ((started, on_start), (go, gate)) = (channel(), channel());
        let worker = ActionWorker::spawn(
            Box::new(Gate(started, gate)),
            Box::new(DemoTerminator::new(DemoKillSwitch::default())),
        );
        assert!(worker.submit(request(SourceKind::Live)));
        on_start.recv_timeout(Duration::from_secs(5)).unwrap();
        for _ in 0..4 {
            assert!(worker.submit(request(SourceKind::Live)));
        }
        assert!(!worker.submit(request(SourceKind::Live)));
        drop(go);
        for _ in 0..5 {
            assert_eq!(next_report(&worker).outcome, KillOutcome::Flatlined);
        }
        assert_eq!(on_start.try_iter().count(), 4, "the refused request ran");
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
        assert!(worker.submit(request(SourceKind::Live)));
        assert_eq!(next_report(&worker).outcome, KillOutcome::Pending);
        assert!(matches!(
            next_report(&worker).outcome,
            KillOutcome::Failed { .. }
        ));
        assert!(worker.submit(request(SourceKind::Demo)));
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
        // CI runners may themselves run as a service, and so does everything they start.
        let service = OsBackend
            .open(child.id())
            .and_then(|p| p.protection())
            .expect("protection of own child");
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
        let expected = match &service {
            Some(reason) => vec![KillOutcome::Protected {
                reason: reason.clone(),
            }],
            None => vec![KillOutcome::Pending, KillOutcome::Flatlined],
        };
        assert_eq!(outcomes, expected);
        assert_eq!(survived, service.is_some());
    }
}
