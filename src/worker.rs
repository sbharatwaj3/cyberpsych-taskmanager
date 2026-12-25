//! The 1 Hz polling worker. The UI hands it the state it wants and picks up the latest sample;
//! neither side ever waits for the other, and nothing queues up.

use crate::contracts::{DemoKillSwitch, SourceKind, SystemSnapshot, TelemetrySource};
use crate::telemetry::{DemoStressTelemetrySource, LiveTelemetrySource};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_secs(1);

/// What the UI wants polled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollControl {
    pub kind: SourceKind,
    /// Changing this rebuilds the source, which drops all counters and histories.
    pub generation: u64,
    /// Freezes the demo clock. Live sampling continues so that resuming has fresh data.
    pub paused: bool,
}

/// One published sample.
#[derive(Debug, Clone)]
pub struct Published {
    pub snapshot: Arc<SystemSnapshot>,
    pub label: &'static str,
    pub captured: Instant,
}

struct Shared {
    /// `None` asks the worker to stop.
    control: Mutex<Option<PollControl>>,
    changed: Condvar,
    latest: Mutex<Option<Published>>,
}

pub struct TelemetryWorker {
    shared: Arc<Shared>,
    thread: JoinHandle<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TelemetryWorker {
    /// `windows_host`: from inside WSL, watch Windows instead of the Linux guest.
    pub fn spawn(
        control: PollControl,
        seed: u64,
        kills: DemoKillSwitch,
        windows_host: bool,
    ) -> std::io::Result<Self> {
        #[cfg(not(target_os = "linux"))]
        let _ = windows_host;
        Self::spawn_with(control, move |c| -> Box<dyn TelemetrySource> {
            match c.kind {
                #[cfg(target_os = "linux")]
                SourceKind::Live if windows_host => {
                    Box::new(crate::telemetry::WindowsHostSource::new(c.generation))
                }
                SourceKind::Live => Box::new(LiveTelemetrySource::new(c.generation)),
                SourceKind::Demo => {
                    lock(&kills).clear();
                    Box::new(DemoStressTelemetrySource::new(
                        seed,
                        c.generation,
                        kills.clone(),
                    ))
                }
            }
        })
    }

    fn spawn_with(
        control: PollControl,
        build: impl Fn(PollControl) -> Box<dyn TelemetrySource> + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            control: Mutex::new(Some(control)),
            changed: Condvar::new(),
            latest: Mutex::new(None),
        });
        let worker = shared.clone();
        let thread = std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(move || poll_loop(&worker, control, build))?;
        Ok(Self { shared, thread })
    }

    pub fn set_control(&self, control: PollControl) {
        *lock(&self.shared.control) = Some(control);
        self.shared.changed.notify_one();
    }

    /// Takes the newest sample if there is one. Returns `None` instead of waiting when the
    /// worker is publishing at this very moment; the next frame picks it up.
    pub fn try_take(&self) -> Option<Published> {
        self.shared.latest.try_lock().ok()?.take()
    }

    /// False after the worker thread died, which only a panic in a source can cause.
    pub fn is_alive(&self) -> bool {
        !self.thread.is_finished()
    }
}

impl Drop for TelemetryWorker {
    /// Signals and detaches: a poll stuck in the OS must not delay quitting.
    fn drop(&mut self) {
        *lock(&self.shared.control) = None;
        self.shared.changed.notify_one();
    }
}

fn poll_loop(
    shared: &Shared,
    mut active: PollControl,
    build: impl Fn(PollControl) -> Box<dyn TelemetrySource>,
) {
    let mut source = build(active);
    let mut due = Instant::now();
    loop {
        let wait = due.saturating_duration_since(Instant::now());
        let (guard, _) = shared
            .changed
            .wait_timeout_while(lock(&shared.control), wait, |c| *c == Some(active))
            .unwrap_or_else(PoisonError::into_inner);
        let wanted = *guard;
        drop(guard);
        let Some(wanted) = wanted else { return };
        if (wanted.kind, wanted.generation) != (active.kind, active.generation) {
            source = build(wanted);
            due = Instant::now();
        } else if active.paused && !wanted.paused && wanted.kind == SourceKind::Demo {
            // Rapid pause toggling must not push the demo clock forward.
            due = Instant::now() + INTERVAL;
        }
        active = wanted;
        let now = Instant::now();
        if now < due {
            continue;
        }
        if !(active.paused && active.kind == SourceKind::Demo)
            && let Some(snapshot) = source.sample()
        {
            *lock(&shared.latest) = Some(Published {
                snapshot: Arc::new(snapshot),
                label: source.source_name(),
                captured: Instant::now(),
            });
        }
        // Keep the cadence, but after a stall start over instead of bursting to catch up. Half an
        // interval also stays above the shortest gap over which CPU can be measured.
        due = (due + INTERVAL).max(Instant::now() + INTERVAL / 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::fixtures;

    struct Fake {
        control: PollControl,
        sequence: u64,
    }

    impl TelemetrySource for Fake {
        fn sample(&mut self) -> Option<SystemSnapshot> {
            assert!(self.control.generation != 666, "simulated source failure");
            self.sequence += 1;
            Some(fixtures::snapshot(
                self.control.kind,
                self.control.generation,
                self.sequence - 1,
            ))
        }
        fn source_name(&self) -> &'static str {
            "FAKE"
        }
    }

    const DEMO: PollControl = PollControl {
        kind: SourceKind::Demo,
        generation: 1,
        paused: false,
    };

    fn spawn(control: PollControl) -> TelemetryWorker {
        TelemetryWorker::spawn_with(control, |control| {
            Box::new(Fake {
                control,
                sequence: 0,
            })
        })
        .expect("spawn")
    }

    fn wait_for<T>(mut poll: impl FnMut() -> Option<T>) -> T {
        let give_up = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(v) = poll() {
                return v;
            }
            assert!(Instant::now() < give_up, "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn switching_mode_rebuilds_the_source_without_waiting_for_the_next_tick() {
        let w = spawn(DEMO);
        assert_eq!(wait_for(|| w.try_take()).snapshot.source_generation, 1);
        let start = Instant::now();
        w.set_control(PollControl {
            kind: SourceKind::Live,
            generation: 2,
            paused: false,
        });
        let s = wait_for(|| w.try_take()).snapshot;
        assert_eq!(
            (s.source, s.source_generation, s.sample_sequence),
            (SourceKind::Live, 2, 0)
        );
        assert!(start.elapsed() < Duration::from_millis(700));
    }

    #[test]
    fn toggling_pause_never_advances_the_demo_clock() {
        let w = spawn(DEMO);
        wait_for(|| w.try_take());
        for i in 0..20 {
            w.set_control(PollControl {
                paused: i % 2 == 0,
                ..DEMO
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(w.try_take().is_none());
    }

    #[test]
    fn a_failing_source_is_reported_as_a_dead_worker() {
        let w = spawn(PollControl {
            generation: 666,
            ..DEMO
        });
        wait_for(|| (!w.is_alive()).then_some(()));
    }

    #[test]
    fn dropping_stops_the_thread() {
        let w = spawn(DEMO);
        wait_for(|| w.try_take());
        let shared = Arc::downgrade(&w.shared);
        drop(w);
        wait_for(|| shared.upgrade().is_none().then_some(()));
    }
}
