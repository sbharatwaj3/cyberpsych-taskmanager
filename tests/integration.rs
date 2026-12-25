//! End-to-end: telemetry source -> app -> simulation, targeting and renderer, with injected
//! time. No test here can reach a real process: the live terminator is a counting spy.

use cyberpsych::app::{App, Options, STALE_AFTER};
use cyberpsych::contracts::*;
use cyberpsych::optic::{ActionWorker, DemoTerminator};
use cyberpsych::telemetry::{DEMO_CYCLE_SECS, DemoStressTelemetrySource};
use cyberpsych::worker::Published;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const SEED: u64 = 2077;

struct LiveSpy(Arc<AtomicUsize>);

impl ProcessTerminator for LiveSpy {
    fn terminate(&mut self, _: &FlatlineRequest, report: &mut dyn FnMut(KillOutcome)) {
        self.0.fetch_add(1, Ordering::SeqCst);
        report(KillOutcome::Pending);
        report(KillOutcome::Flatlined);
    }
}

struct Rig {
    app: App,
    demo: DemoStressTelemetrySource,
    now: Instant,
    fps: u32,
    size: (u16, u16),
    live_calls: Arc<AtomicUsize>,
}

impl Rig {
    fn new(demo: bool, size: (u16, u16), fps: u32) -> Self {
        let kills = DemoKillSwitch::default();
        let live_calls = Arc::new(AtomicUsize::new(0));
        let actions = ActionWorker::spawn(
            Box::new(LiveSpy(live_calls.clone())),
            Box::new(DemoTerminator::new(kills.clone())),
        );
        let options = Options {
            demo,
            theme: ThemeId::MidnightGrid,
            seed: SEED,
            reduced_motion: false,
            caps: TermCaps {
                truecolor: true,
                unicode: true,
            },
        };
        let mut app = App::new(options, actions);
        app.resize(size.0, size.1);
        let demo = DemoStressTelemetrySource::new(SEED, app.control().generation, kills);
        Self {
            app,
            demo,
            now: Instant::now(),
            fps,
            size,
            live_calls,
        }
    }

    fn feed(&mut self, snapshot: SystemSnapshot) {
        self.app.on_sample(Published {
            snapshot: Arc::new(snapshot),
            label: "TEST",
            captured: self.now,
        });
    }

    fn run_frames(&mut self, seconds: f32) {
        let dt = Duration::from_secs(1) / self.fps;
        for _ in 0..(seconds * self.fps as f32).round() as u32 {
            self.now += dt;
            self.app.frame(self.now, dt);
        }
    }

    fn demo_second(&mut self) {
        let s = self.demo.sample().unwrap();
        self.feed(s);
        self.run_frames(1.0);
    }

    fn live(&mut self, sequence: u64) {
        let generation = self.app.control().generation;
        self.feed(fixtures::snapshot(SourceKind::Live, generation, sequence));
        self.run_frames(0.1);
    }

    /// A deliberate press, well apart from the one before.
    fn press(&mut self, c: char) {
        self.now += Duration::from_millis(200);
        self.key(c);
    }

    fn key(&mut self, c: char) {
        let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        self.app.on_key(key, self.now);
    }

    /// Asks to end the selected app.
    fn delete(&mut self) {
        self.now += Duration::from_millis(200);
        let key = KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE);
        self.app.on_key(key, self.now);
    }

    fn click(&mut self, x: u16, y: u16) {
        self.app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        });
    }

    fn layout(&self) -> ScreenLayout {
        screen_layout(Rect::new(0, 0, self.size.0, self.size.1), ViewMode::Split)
    }

    fn tier(&self) -> PsychosisTier {
        self.app.city().psychosis.tier
    }

    fn screen(&self) -> String {
        let mut t = Terminal::new(TestBackend::new(self.size.0, self.size.1)).unwrap();
        t.draw(|f| self.app.draw(f)).unwrap();
        t.backend().to_string()
    }

    /// The action worker is a real thread, so give it real time to answer.
    fn await_blackout(&mut self) -> Option<String> {
        for _ in 0..400 {
            self.app.frame(self.now, Duration::ZERO);
            let mut towers = self.app.city().towers.iter();
            if let Some(t) = towers.find(|t| t.blackout_remaining_ms > 0) {
                return Some(t.app_key.clone());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

fn demo_run(fps: u32, seconds: u64) -> Vec<(PsychosisTier, f32)> {
    let mut rig = Rig::new(true, (100, 30), fps);
    (0..seconds)
        .map(|_| {
            rig.demo_second();
            (rig.tier(), rig.app.city().psychosis.index)
        })
        .collect()
}

#[test]
fn the_demo_reaches_every_tier_recovers_and_loops() {
    let tiers: Vec<_> = demo_run(15, 2 * DEMO_CYCLE_SECS)
        .into_iter()
        .map(|t| t.0)
        .collect();
    use PsychosisTier::*;
    for cycle in tiers.chunks(DEMO_CYCLE_SECS as usize) {
        assert_eq!(cycle[0], Baseline);
        let first = |tier| cycle.iter().position(|t| *t == tier).expect("tier reached");
        assert!(first(Overclocked) < first(SignalBleed));
        assert!(first(SignalBleed) < first(NeuralOverload));
        assert_eq!(cycle.last(), Some(&Baseline), "recovered");
    }
}

#[test]
fn frame_rate_does_not_change_the_index() {
    assert_eq!(demo_run(15, DEMO_CYCLE_SECS), demo_run(60, DEMO_CYCLE_SECS));
}

#[test]
fn every_tier_draws_at_both_reference_sizes() {
    for size in [(80, 24), (160, 48)] {
        let mut rig = Rig::new(true, size, 15);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..DEMO_CYCLE_SECS {
            rig.demo_second();
            let screen = rig.screen();
            assert!(
                screen.contains("CPU"),
                "totals missing at {size:?}\n{screen}"
            );
            if rig.tier() == PsychosisTier::NeuralOverload {
                assert!(
                    screen.contains("RED_CIRCUIT"),
                    "culprit not named\n{screen}"
                );
                assert!(screen.contains("Overloaded"), "{screen}");
            }
            seen.insert(rig.tier());
        }
        assert_eq!(seen.len(), 4);
    }
}

#[test]
fn the_scripted_exit_blacks_out_a_sign_for_a_second_and_a_half() {
    let mut rig = Rig::new(true, (100, 30), 30);
    let dark = |rig: &Rig| {
        let mut towers = rig.app.city().towers.iter();
        towers.any(|t| t.blackout_remaining_ms > 0)
    };
    for _ in 0..DEMO_CYCLE_SECS {
        let s = rig.demo.sample().unwrap();
        let scripted = !s.simulated_exits.is_empty();
        rig.feed(s);
        if scripted {
            rig.run_frames(1.4);
            assert!(dark(&rig));
            rig.run_frames(0.2);
            assert!(!dark(&rig));
            return;
        }
        rig.run_frames(1.0);
        assert!(!dark(&rig));
    }
    panic!("the script never removed its culprit");
}

#[test]
fn ending_a_demo_app_removes_it_and_never_goes_live() {
    let mut rig = Rig::new(true, (100, 30), 15);
    for _ in 0..12 {
        rig.demo_second();
    }
    rig.delete();
    let task = rig.app.tasks().confirm.clone().expect("question open");
    assert!(rig.screen().contains("No real program is touched"));
    rig.press('y');
    assert_eq!(rig.await_blackout(), Some(task.app_key.clone()));
    let next = rig.demo.sample().unwrap();
    assert!(next.processes.iter().all(|p| app_key(p) != task.app_key));
    assert_eq!(rig.live_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_live_confirmation_ends_each_process_once_whatever_is_pressed() {
    let mut rig = Rig::new(false, (100, 30), 15);
    rig.live(0);
    rig.press('j');
    rig.delete();
    let task = rig.app.tasks().confirm.clone().expect("question open");
    assert_eq!((task.app_key.as_str(), task.targets.len()), ("chrome", 2));
    // Terminals that do report repeats; the others are covered by the next test.
    let held = KeyEvent {
        kind: KeyEventKind::Repeat,
        ..KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE)
    };
    rig.app.on_key(held, rig.now);
    assert!(
        rig.app.tasks().confirm.is_some(),
        "a held key must not confirm"
    );
    for _ in 0..5 {
        rig.press('y');
    }
    assert_eq!(rig.await_blackout().as_deref(), Some("chrome"));
    assert_eq!(rig.live_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn anything_that_invalidates_the_target_withdraws_the_question() {
    let open = || {
        let mut rig = Rig::new(false, (100, 30), 15);
        rig.live(0);
        rig.delete();
        assert!(rig.app.tasks().confirm.is_some());
        rig
    };
    let cancelled = |rig: &mut Rig, why: &str| {
        assert!(rig.app.tasks().confirm.is_none(), "{why}");
        rig.press('y');
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(rig.live_calls.load(Ordering::SeqCst), 0, "{why}");
    };

    let mut rig = open();
    rig.app.resize(50, 12);
    cancelled(&mut rig, "window too small");

    let mut rig = open();
    rig.run_frames(STALE_AFTER.as_secs_f32() + 0.5);
    cancelled(&mut rig, "stale data");
    assert!(rig.screen().contains("Not updating"));

    let mut rig = open();
    let task = rig.app.tasks().confirm.clone().unwrap();
    let mut s = fixtures::snapshot(SourceKind::Live, rig.app.control().generation, 1);
    for p in &mut s.processes {
        if p.identity == task.targets[0].identity {
            // Same PID, different process.
            p.identity.creation_id = Some(5);
        }
    }
    rig.feed(s);
    cancelled(&mut rig, "PID reused");
}

#[test]
fn everything_that_looks_clickable_is() {
    let mut rig = Rig::new(false, (160, 48), 15);
    rig.live(0);
    let l = rig.layout();
    let selected = |rig: &Rig| {
        let tasks = rig.app.tasks();
        tasks.rows[tasks.selected.unwrap()].app_key.clone()
    };
    // A row, and again to open it.
    rig.click(10, l.table.y + 2);
    assert_eq!(selected(&rig), "chrome");
    let rows = rig.app.tasks().rows.len();
    rig.click(10, l.table.y + 2);
    assert_eq!(rig.app.tasks().rows.len(), rows + 2);
    // Below the last row there is nothing to select.
    rig.click(10, l.table.bottom() - 1);
    assert_eq!(selected(&rig), "chrome");
    // A tower.
    let tower = rig.app.city().towers[3].clone();
    rig.click(tower.x + tower.width / 2, l.city.bottom() - 6);
    assert_eq!(selected(&rig), tower.app_key);
    // A column title.
    let memory = table_columns(l.table)[1];
    rig.click(memory.1 + 4, l.table.y);
    assert_eq!(rig.app.tasks().sort, Metric::Memory);
    // The question: outside does nothing, then Cancel, then End task.
    let hint = |key| {
        let hints = footer_hints(l.footer);
        hints.into_iter().find(|h| h.key == key).unwrap().x + 1
    };
    let [_, yes, no] = confirm_layout(Rect::new(0, 0, 160, 48));
    rig.click(hint("Del"), l.footer.y);
    assert!(rig.app.tasks().confirm.is_some());
    rig.click(1, 1);
    rig.click(hint("q"), l.footer.y);
    assert!(rig.app.tasks().confirm.is_some() && !rig.app.should_quit());
    rig.click(no.x + 1, no.y);
    assert!(rig.app.tasks().confirm.is_none());
    // The message about it covers the hints, which must not react then.
    rig.click(hint("q"), l.footer.y);
    assert!(rig.app.tasks().banner.is_some() && !rig.app.should_quit());
    rig.run_frames(3.5);
    rig.live(1);
    rig.run_frames(2.0);
    assert_eq!(rig.live_calls.load(Ordering::SeqCst), 0);
    rig.click(hint("Del"), l.footer.y);
    rig.click(yes.x + 1, yes.y);
    assert!(rig.await_blackout().is_some());
    assert_eq!(rig.live_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_mode_switch_isolates_both_sources() {
    let mut rig = Rig::new(false, (100, 30), 15);
    let old = rig.app.control().generation;
    for i in 0..5 {
        rig.live(i);
    }
    for _ in 0..7 {
        rig.press('d');
    }
    assert_eq!(rig.app.control().kind, SourceKind::Demo);
    assert!(rig.app.control().generation > old);
    assert!(rig.app.tasks().rows.is_empty(), "old rows remain");
    assert!(rig.app.city().towers.is_empty(), "old towers remain");
    let before = rig.app.city().psychosis.clone();
    rig.feed(fixtures::overload_snapshot(SourceKind::Live, old, 6));
    rig.run_frames(0.2);
    assert_eq!(
        rig.app.city().psychosis,
        before,
        "a leftover live sample was applied"
    );

    let mut fresh = fixtures::overload_snapshot(SourceKind::Demo, rig.app.control().generation, 0);
    fresh.processes.truncate(3);
    rig.feed(fresh);
    let p = &rig.app.city().psychosis;
    assert_eq!(
        (p.neural_history.len(), p.index),
        (1, p.raw_index),
        "history restarted"
    );
}

#[test]
fn resuming_applies_only_the_freshest_sample() {
    let mut rig = Rig::new(false, (100, 30), 15);
    rig.live(0);
    rig.press('p');
    let frozen = rig.app.city().clone();
    for i in 1..6 {
        rig.live(i);
    }
    assert_eq!(*rig.app.city(), frozen, "paused city must not move");
    assert!(rig.screen().contains("Paused"));
    rig.press('p');
    assert_eq!(rig.app.city().psychosis.neural_history.len(), 2);
}

#[test]
fn process_churn_stays_bounded_and_keeps_drawing() {
    let mut rig = Rig::new(false, (80, 24), 15);
    let generation = rig.app.control().generation;
    for sequence in 0..120 {
        let mut s = fixtures::snapshot(SourceKind::Live, generation, sequence);
        for (i, p) in s.processes.iter_mut().enumerate() {
            p.identity.pid = 1000 + (sequence as u32 * 7 + i as u32) % 50;
            p.identity.creation_id = Some(sequence);
        }
        rig.feed(s);
        rig.run_frames(0.2);
        rig.screen();
    }
    assert!(rig.app.city().towers.len() <= TOWER_COUNT);
    assert!(rig.app.city().rain.len() <= 400);
}

#[test]
fn resizing_through_every_layout_never_panics() {
    let mut rig = Rig::new(true, (160, 48), 15);
    for _ in 0..32 {
        rig.demo_second();
    }
    rig.press('/');
    for size in [
        (80, 24),
        (60, 16),
        (59, 16),
        (60, 15),
        (10, 3),
        (1, 1),
        (0, 0),
        (200, 60),
    ] {
        rig.size = size;
        rig.app.resize(size.0, size.1);
        rig.run_frames(0.2);
        if size.0 > 0 {
            rig.screen();
        }
    }
    let quit = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    rig.app.on_key(quit, rig.now);
    assert!(rig.app.should_quit());
}

#[test]
fn warmup_and_missing_sensors_are_labelled_not_zeroed() {
    let mut rig = Rig::new(false, (120, 30), 15);
    let generation = rig.app.control().generation;
    rig.feed(fixtures::warmup_snapshot(generation));
    rig.run_frames(0.1);
    let screen = rig.screen();
    assert!(
        screen.contains("first readings") && screen.contains("CPU --"),
        "{screen}"
    );
    let mut s = fixtures::snapshot(SourceKind::Live, generation, 1);
    s.gpu = None;
    rig.feed(s);
    rig.run_frames(0.1);
    assert!(rig.screen().contains("about "), "{}", rig.screen());
}

/// Without the kitty protocol a held key arrives as a stream of ordinary presses.
#[test]
fn holding_a_key_toggles_once_and_cannot_confirm() {
    let mut rig = Rig::new(false, (100, 30), 15);
    rig.live(0);
    let hold = |rig: &mut Rig, c| {
        rig.press(c);
        for _ in 0..30 {
            rig.now += Duration::from_millis(33);
            rig.key(c);
        }
    };
    hold(&mut rig, 'p');
    assert!(rig.app.control().paused);
    rig.press('p');
    rig.live(1);
    rig.delete();
    for _ in 0..30 {
        rig.now += Duration::from_millis(33);
        let key = KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE);
        rig.app.on_key(key, rig.now);
    }
    assert!(rig.app.tasks().confirm.is_some());
    assert_eq!(rig.live_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn an_unmeasured_process_shows_dashes_instead_of_zero() {
    let mut rig = Rig::new(false, (160, 48), 15);
    let mut s = fixtures::snapshot(SourceKind::Live, rig.app.control().generation, 0);
    s.processes[1].cpu_percent = None;
    s.processes[1].name = "newcomer".into();
    rig.feed(s);
    rig.run_frames(0.1);
    let screen = rig.screen();
    let row = screen.lines().rfind(|l| l.contains("newcomer")).unwrap();
    assert!(row.contains("--"), "{row}");
}

#[test]
fn the_view_key_gives_the_whole_screen_to_the_list_or_the_city() {
    let mut rig = Rig::new(false, (100, 30), 15);
    rig.live(0);
    rig.press('v');
    assert!(rig.screen().contains("warming_up"), "every app fits now");
    rig.press('v');
    let screen = rig.screen();
    assert!(
        !screen.contains("warming_up") && screen.contains("rustc"),
        "{screen}"
    );
    rig.press('v');
    assert!(rig.screen().contains("I/O"));
}
