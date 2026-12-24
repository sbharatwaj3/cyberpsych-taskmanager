//! Wires telemetry, simulation, targeting and drawing together. Time and samples are passed
//! in, so everything here runs in tests without a terminal, a clock or the OS.

use crate::contracts::*;
use crate::optic::{ActionWorker, OpticScanner};
use crate::simulation::CitySimulation;
use crate::worker::{PollControl, Published};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Without a fresh live sample for this long, data is stale and live actions are refused.
pub const STALE_AFTER: Duration = Duration::from_secs(3);

/// The same key again this soon counts as held down, not pressed twice.
const KEY_REPEAT_GAP: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub demo: bool,
    pub theme: ThemeId,
    pub seed: u64,
    pub reduced_motion: bool,
    pub caps: TermCaps,
}

pub struct App {
    options: Options,
    theme: ThemeId,
    control: PollControl,
    simulation: CitySimulation,
    scanner: OpticScanner,
    actions: ActionWorker,
    /// Last sample applied to the city.
    snapshot: Option<Arc<SystemSnapshot>>,
    /// Newest sample that arrived while paused.
    held: Option<Arc<SystemSnapshot>>,
    label: &'static str,
    last_capture: Option<Instant>,
    phase: SamplePhase,
    mode: LayoutMode,
    last_press: Option<(KeyCode, Instant)>,
    quit: bool,
}

impl App {
    pub fn new(options: Options, actions: ActionWorker) -> Self {
        let kind = if options.demo {
            SourceKind::Demo
        } else {
            SourceKind::Live
        };
        Self {
            options,
            theme: options.theme,
            control: PollControl {
                kind,
                generation: GENERATION_STRIDE,
                paused: false,
            },
            simulation: empty_city(&options, 0, 0),
            scanner: OpticScanner::default(),
            actions,
            snapshot: None,
            held: None,
            label: placeholder_label(kind),
            last_capture: None,
            phase: SamplePhase::Warmup,
            mode: LayoutMode::TooSmall,
            last_press: None,
            quit: false,
        }
    }

    /// What the polling worker should be doing. The caller forwards changes.
    pub fn control(&self) -> PollControl {
        self.control
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// Nothing moves by itself, so the caller can redraw at a low rate.
    pub fn is_still(&self) -> bool {
        self.control.paused || self.options.reduced_motion || self.mode == LayoutMode::TooSmall
    }

    pub fn city(&self) -> &CityState {
        self.simulation.state()
    }

    pub fn optic(&self) -> &OpticOverlayState {
        self.scanner.state()
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        let layout = screen_layout(Rect::new(0, 0, width, height));
        self.mode = layout.mode;
        let city = self.simulation.state();
        if layout.mode != LayoutMode::TooSmall
            && (city.width, city.height) != (layout.city.width, layout.city.height)
        {
            self.simulation
                .resize(layout.city.width, layout.city.height);
            // Billboard slots may have moved; repeating a sample changes no history.
            if let Some(snapshot) = &self.snapshot {
                self.scanner.sync(snapshot, self.simulation.state());
            }
        }
        self.refresh_permissions();
    }

    /// Accepts a published sample. Leftovers of a source that is no longer active are dropped.
    pub fn on_sample(&mut self, sample: Published) {
        let s = &sample.snapshot;
        if s.source != self.control.kind
            || s.source_generation / GENERATION_STRIDE
                != self.control.generation / GENERATION_STRIDE
        {
            return;
        }
        self.label = sample.label;
        self.last_capture = Some(sample.captured);
        if self.control.paused {
            self.held = Some(sample.snapshot);
        } else {
            self.apply(sample.snapshot);
        }
    }

    fn apply(&mut self, snapshot: Arc<SystemSnapshot>) {
        self.simulation.observe(&snapshot);
        self.scanner.sync(&snapshot, self.simulation.state());
        self.snapshot = Some(snapshot);
    }

    /// Advances one frame.
    pub fn frame(&mut self, now: Instant, dt: Duration) {
        self.phase = match (&self.snapshot, self.last_capture) {
            (Some(_), Some(at))
                if self.control.kind == SourceKind::Live
                    && now.saturating_duration_since(at) > STALE_AFTER =>
            {
                SamplePhase::Stale
            }
            (Some(s), _) if s.cpu_total_percent.is_some() => SamplePhase::Fresh,
            _ => SamplePhase::Warmup,
        };
        self.refresh_permissions();
        while let Some(report) = self.actions.try_report() {
            // A result from before a mode switch belongs to a city that no longer exists.
            let current = self.snapshot.as_ref().map(|s| s.source_generation);
            if report.outcome == KillOutcome::Flatlined
                && current == Some(report.request.source_generation)
            {
                self.simulation.trigger_blackout(&report.request.identity);
            }
            self.scanner.apply_report(&report);
        }
        if !self.control.paused {
            self.simulation.advance(dt);
        }
        self.scanner.tick(dt, self.is_still());
    }

    fn refresh_permissions(&mut self) {
        let blocked = if self.mode == LayoutMode::TooSmall {
            Some("TERMINAL TOO SMALL")
        } else if self.control.paused {
            Some("PAUSED")
        } else {
            match self.phase {
                SamplePhase::Warmup => Some("WARMING UP"),
                SamplePhase::Stale => Some("DATA IS STALE"),
                SamplePhase::Fresh => None,
            }
        };
        self.scanner
            .set_actions_allowed(blocked.is_none(), blocked.unwrap_or_default());
    }

    pub fn on_key(&mut self, mut key: KeyEvent, now: Instant) {
        // Most terminals report a held key as rapid presses, never as `Repeat`.
        if key.kind == KeyEventKind::Press {
            let previous = self.last_press.replace((key.code, now));
            if previous.is_some_and(|(code, at)| {
                code == key.code && now.saturating_duration_since(at) < KEY_REPEAT_GAP
            }) {
                key.kind = KeyEventKind::Repeat;
            }
        }
        if let Some(action) = map_key(key, self.scanner.state(), self.mode) {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: UserAction) {
        match action {
            UserAction::Quit => self.quit = true,
            UserAction::CycleTheme => self.theme = self.theme.next(),
            UserAction::TogglePause => {
                self.control.paused = !self.control.paused;
                self.refresh_permissions();
                if let Some(freshest) = self.held.take() {
                    self.apply(freshest);
                }
            }
            UserAction::ToggleDemoMode => self.switch_source(),
            other => {
                if let Some(request) = self.scanner.handle(other)
                    && !self.actions.submit(request.clone())
                {
                    let error = "not sent, earlier requests are still running".into();
                    let outcome = KillOutcome::Failed { error };
                    self.scanner
                        .apply_report(&FlatlineReport { request, outcome });
                }
            }
        }
    }

    fn switch_source(&mut self) {
        self.control.kind = match self.control.kind {
            SourceKind::Live => SourceKind::Demo,
            SourceKind::Demo => SourceKind::Live,
        };
        self.control.generation =
            (self.control.generation / GENERATION_STRIDE + 1) * GENERATION_STRIDE;
        self.control.paused = false;
        self.snapshot = None;
        // The old readings must not stand under the new label while the source starts.
        let (width, height) = (self.city().width, self.city().height);
        self.simulation = empty_city(&self.options, width, height);
        self.held = None;
        self.last_capture = None;
        self.phase = SamplePhase::Warmup;
        self.label = placeholder_label(self.control.kind);
        self.scanner.reset_source();
        self.refresh_permissions();
    }

    pub fn draw(&self, frame: &mut Frame) {
        crate::renderer::draw(
            frame,
            &RenderView {
                city: self.simulation.state(),
                snapshot: self.snapshot.as_deref(),
                optic: self.scanner.state(),
                palette: self.theme.palette(),
                status: SourceStatus {
                    kind: self.control.kind,
                    label: self.label,
                    phase: self.phase,
                    paused: self.control.paused,
                },
                reduced_motion: self.options.reduced_motion,
                caps: self.options.caps,
            },
        );
    }
}

fn empty_city(options: &Options, width: u16, height: u16) -> CitySimulation {
    let mut city = CitySimulation::new(options.seed, width, height);
    city.set_reduced_motion(options.reduced_motion);
    city
}

/// Shown until the first sample brings the source's own label.
fn placeholder_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Live => "LIVE",
        SourceKind::Demo => "DEMO",
    }
}

/// Routes a key to the topmost overlay only: confirmation, help, finder, then the city.
fn map_key(key: KeyEvent, optic: &OpticOverlayState, mode: LayoutMode) -> Option<UserAction> {
    use UserAction::*;
    if key.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && matches!(key.code, KeyCode::Char('c' | 'C')) {
        return Some(Quit);
    }
    // AltGr arrives as Ctrl+Alt on Windows and is part of ordinary typing.
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    if ctrl != alt {
        return None;
    }
    if mode == LayoutMode::TooSmall {
        return matches!(key.code, KeyCode::Char('q')).then_some(Quit);
    }
    // Holding a key may move or type, but must never confirm, request or toggle anything.
    let held = key.kind == KeyEventKind::Repeat;
    if optic.pending_flatline.is_some() {
        return match key.code {
            _ if held => None,
            KeyCode::Char('y' | 'Y') => Some(ConfirmFlatline),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(Dismiss),
            _ => None,
        };
    }
    if optic.show_help {
        return match key.code {
            _ if held => None,
            KeyCode::Char('?') | KeyCode::Esc => Some(Dismiss),
            KeyCode::Char('q') => Some(Quit),
            _ => None,
        };
    }
    if optic.fuzzy_open {
        return match key.code {
            KeyCode::Up => Some(TargetPrev),
            KeyCode::Down => Some(TargetNext),
            KeyCode::Backspace => Some(FuzzyBackspace),
            KeyCode::Char(c) => Some(FuzzyInput(c)),
            _ if held => None,
            KeyCode::Enter => Some(FuzzyConfirm),
            KeyCode::Esc => Some(Dismiss),
            _ => None,
        };
    }
    match key.code {
        KeyCode::Char('j') | KeyCode::Right => Some(TargetNext),
        KeyCode::Char('k') | KeyCode::Left => Some(TargetPrev),
        _ if held => None,
        KeyCode::Char(' ') | KeyCode::Tab => Some(ToggleOptic),
        KeyCode::Char('/') => Some(OpenFuzzySearch),
        KeyCode::Char('K') => Some(RequestFlatline),
        KeyCode::Char('t') => Some(CycleTheme),
        KeyCode::Char('d') => Some(ToggleDemoMode),
        KeyCode::Char('p') => Some(TogglePause),
        KeyCode::Char('?') => Some(ToggleHelp),
        KeyCode::Char('q') => Some(Quit),
        KeyCode::Esc => Some(Dismiss),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use UserAction::*;

    const FULL: LayoutMode = LayoutMode::Full;

    fn press(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn held(c: char) -> KeyEvent {
        KeyEvent {
            kind: KeyEventKind::Repeat,
            ..press(c)
        }
    }

    fn confirming() -> OpticOverlayState {
        OpticOverlayState {
            pending_flatline: Some(FlatlineRequest {
                identity: fixtures::identity(SourceKind::Demo, 1),
                displayed_name: "x".into(),
                source_generation: 1,
            }),
            fuzzy_open: true,
            show_help: true,
            ..Default::default()
        }
    }

    #[test]
    fn keys_reach_only_the_topmost_overlay() {
        let c = confirming();
        assert_eq!(map_key(press('y'), &c, FULL), Some(ConfirmFlatline));
        for other in ['q', 'd', 't', 'K', '/', 'a', ' '] {
            assert_eq!(map_key(press(other), &c, FULL), None, "{other}");
        }
        let finder = OpticOverlayState {
            fuzzy_open: true,
            ..Default::default()
        };
        for typed in ['q', 'K', 'y', ' ', '?'] {
            assert_eq!(
                map_key(press(typed), &finder, FULL),
                Some(FuzzyInput(typed))
            );
        }
        let help = OpticOverlayState {
            show_help: true,
            fuzzy_open: true,
            ..Default::default()
        };
        assert_eq!(map_key(press('d'), &help, FULL), None);
        assert_eq!(map_key(press('?'), &help, FULL), Some(Dismiss));
    }

    #[test]
    fn a_held_or_released_key_cannot_confirm_or_request() {
        let idle = OpticOverlayState::default();
        assert_eq!(map_key(held('y'), &confirming(), FULL), None);
        assert_eq!(map_key(held('K'), &idle, FULL), None);
        assert_eq!(map_key(held('d'), &idle, FULL), None);
        assert_eq!(map_key(held('j'), &idle, FULL), Some(TargetNext));
        let released = KeyEvent {
            kind: KeyEventKind::Release,
            ..press('y')
        };
        assert_eq!(map_key(released, &confirming(), FULL), None);
    }

    #[test]
    fn ctrl_c_always_quits_and_q_quits_a_tiny_terminal() {
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(map_key(ctrl_c, &confirming(), FULL), Some(Quit));
        assert_eq!(
            map_key(press('q'), &confirming(), LayoutMode::TooSmall),
            Some(Quit)
        );
        assert_eq!(
            map_key(press('y'), &confirming(), LayoutMode::TooSmall),
            None
        );
        let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert_eq!(map_key(ctrl_d, &OpticOverlayState::default(), FULL), None);
    }

    #[test]
    fn lowercase_k_moves_and_uppercase_k_requests() {
        let idle = OpticOverlayState::default();
        assert_eq!(map_key(press('k'), &idle, FULL), Some(TargetPrev));
        let shift_k = KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT);
        assert_eq!(map_key(shift_k, &idle, FULL), Some(RequestFlatline));
    }
}
