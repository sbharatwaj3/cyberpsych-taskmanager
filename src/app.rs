//! Wires telemetry, simulation, the task list and drawing together. Time and samples are
//! passed in, so everything here runs in tests without a terminal, a clock or the OS.

use crate::contracts::*;
use crate::optic::ActionWorker;
use crate::simulation::CitySimulation;
use crate::tasks::TaskList;
use crate::worker::{PollControl, Published};
use ratatui::Frame;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Without a fresh live sample for this long, data is stale and live actions are refused.
pub const STALE_AFTER: Duration = Duration::from_secs(4);

/// The same key again this soon counts as held down, not pressed twice.
const KEY_REPEAT_GAP: Duration = Duration::from_millis(150);
const WHEEL_ROWS: i32 = 3;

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
    view: ViewMode,
    control: PollControl,
    simulation: CitySimulation,
    tasks: TaskList,
    trends: Trends,
    actions: ActionWorker,
    /// Last sample applied to the city.
    snapshot: Option<Arc<SystemSnapshot>>,
    /// Newest sample that arrived while paused.
    held: Option<Arc<SystemSnapshot>>,
    label: &'static str,
    last_capture: Option<Instant>,
    phase: SamplePhase,
    screen: Rect,
    layout: ScreenLayout,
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
            view: ViewMode::default(),
            control: PollControl {
                kind,
                generation: GENERATION_STRIDE,
                paused: false,
            },
            simulation: empty_city(&options, 0, 0),
            tasks: TaskList::default(),
            trends: Trends::default(),
            actions,
            snapshot: None,
            held: None,
            label: placeholder_label(kind),
            last_capture: None,
            phase: SamplePhase::Warmup,
            screen: Rect::ZERO,
            layout: screen_layout(Rect::ZERO, ViewMode::default()),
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
        self.control.paused || self.options.reduced_motion || self.layout.city.height == 0
    }

    pub fn city(&self) -> &CityState {
        self.simulation.state()
    }

    pub fn tasks(&self) -> &TaskListState {
        self.tasks.state()
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        let screen = Rect::new(0, 0, width, height);
        if screen != self.screen {
            self.screen = screen;
            self.lay_out();
        }
    }

    fn lay_out(&mut self) {
        self.layout = screen_layout(self.screen, self.view);
        let city = self.layout.city;
        if city.height > 0 {
            self.simulation.resize(city.width, city.height);
            self.arrange_city();
        }
        let rows = self.layout.table.height.saturating_sub(1);
        self.tasks.set_page(rows.into());
        self.refresh_permissions();
    }

    fn arrange_city(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            let metric = self.tasks.state().sort;
            self.simulation.arrange(snapshot, self.tasks.apps(), metric);
        }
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
        let newest = self.snapshot.as_ref();
        if newest.is_some_and(|s| {
            (s.source_generation, s.sample_sequence)
                >= (snapshot.source_generation, snapshot.sample_sequence)
        }) {
            return;
        }
        self.tasks.observe(&snapshot);
        let metric = self.tasks.state().sort;
        self.simulation
            .observe(&snapshot, self.tasks.apps(), metric);
        self.record_trends(&snapshot);
        self.snapshot = Some(snapshot);
    }

    fn record_trends(&mut self, s: &SystemSnapshot) {
        let sum = |a: Option<u64>, b: Option<u64>| Some((a? as f64 + b? as f64) as f32);
        let t = &mut self.trends;
        for (history, value) in [
            (&mut t.cpu, s.cpu_total_percent),
            (&mut t.memory, Some(s.ram_ratio() * 100.0)),
            (
                &mut t.gpu,
                s.gpu.as_ref().and_then(|g| g.utilization_percent),
            ),
            (
                &mut t.disk,
                sum(s.disk_read_bytes_per_sec, s.disk_write_bytes_per_sec),
            ),
            (
                &mut t.network,
                sum(s.net_rx_bytes_per_sec, s.net_tx_bytes_per_sec),
            ),
        ] {
            if history.len() == HISTORY_LEN {
                history.remove(0);
            }
            history.push(value);
        }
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
                && current == Some(report.task.source_generation)
                && self.ended_whole_app(&report.task)
            {
                self.simulation.trigger_blackout(&report.task.app_key);
            }
            self.tasks.apply_report(&report);
        }
        if !self.control.paused {
            self.simulation.advance(dt);
        }
        self.tasks.tick(dt);
    }

    /// Ending one of an app's processes leaves its tower standing.
    fn ended_whole_app(&self, task: &EndTask) -> bool {
        self.snapshot.as_ref().is_some_and(|s| {
            let mut others = s.processes.iter().filter(|p| {
                app_key(p) == task.app_key && !task.targets.iter().any(|t| t.identity == p.identity)
            });
            others.next().is_none()
        })
    }

    fn refresh_permissions(&mut self) {
        let blocked = if self.layout.mode == LayoutMode::TooSmall {
            Some("the window is too small")
        } else if self.control.paused {
            Some("the monitor is paused")
        } else {
            match self.phase {
                SamplePhase::Warmup => Some("still reading the first values"),
                SamplePhase::Stale => Some("the readings are out of date"),
                SamplePhase::Fresh => None,
            }
        };
        self.tasks.set_blocked(blocked);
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
        let page = i32::from(self.layout.table.height).saturating_sub(2).max(1);
        if let Some(action) = map_key(key, self.tasks.state(), self.layout.mode, page) {
            self.perform(action);
        }
    }

    /// Everything on screen that looks like a button is one.
    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        if self.layout.mode == LayoutMode::TooSmall {
            return;
        }
        let at = (mouse.column, mouse.row).into();
        let is_modal = self.tasks.state().confirm.is_some() || self.tasks.state().show_help;
        match mouse.kind {
            MouseEventKind::ScrollUp if !is_modal => self.perform(UserAction::Move(-WHEEL_ROWS)),
            MouseEventKind::ScrollDown if !is_modal => self.perform(UserAction::Move(WHEEL_ROWS)),
            MouseEventKind::Down(MouseButton::Left) => {
                if self.tasks.state().confirm.is_some() {
                    let [_, yes, no] = confirm_layout(self.screen);
                    if yes.contains(at) {
                        self.perform(UserAction::Confirm);
                    } else if no.contains(at) {
                        self.perform(UserAction::Dismiss);
                    }
                } else if self.tasks.state().show_help {
                    self.perform(UserAction::Dismiss);
                } else {
                    self.click(mouse.column, mouse.row);
                }
            }
            _ => {}
        }
    }

    fn click(&mut self, x: u16, y: u16) {
        let at = (x, y).into();
        let l = self.layout;
        if l.footer.contains(at) {
            // A message covers the hints, and a hidden button must not react.
            if self.tasks.state().banner.is_some() {
                return;
            }
            let hint = footer_hints(l.footer)
                .into_iter()
                .find(|h| (h.x..h.x + h.width).contains(&x));
            if let Some(action) = hint.and_then(|h| h.action) {
                self.perform(action);
            }
        } else if l.table.contains(at) {
            if y == l.table.y {
                let columns = table_columns(l.table).into_iter();
                let hit = columns.rev().find(|c| x >= c.1);
                if let Some((metric, ..)) = hit {
                    self.perform(UserAction::SortBy(metric));
                }
            } else {
                let row = self.tasks.state().offset + usize::from(y - l.table.y - 1);
                self.tasks.click_row(row);
            }
        } else if l.city.contains(at) {
            // The sign and the air above a tower belong to it as well.
            let x = x - l.city.x;
            let towers = self.simulation.state().towers.iter();
            let hit = towers.min_by_key(|t| (t.x + t.width / 2).abs_diff(x));
            if let Some(tower) = hit.filter(|t| (t.x + t.width / 2).abs_diff(x) <= t.sign_width / 2)
            {
                let key = tower.app_key.clone();
                self.tasks.select_app(&key);
            }
        }
    }

    fn perform(&mut self, action: UserAction) {
        match action {
            UserAction::Quit => self.quit = true,
            UserAction::NextView => {
                self.view = self.view.next();
                self.lay_out();
            }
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
                let sort = self.tasks.state().sort;
                if let Some(task) = self.tasks.handle(other)
                    && !self.actions.submit(task.clone())
                {
                    let error = "an earlier one is still being ended".into();
                    self.tasks.apply_report(&EndReport {
                        task,
                        outcome: KillOutcome::Failed { error },
                        ended: 0,
                    });
                }
                if self.tasks.state().sort != sort {
                    self.arrange_city();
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
        self.trends = Trends::default();
        self.held = None;
        self.last_capture = None;
        self.phase = SamplePhase::Warmup;
        self.label = placeholder_label(self.control.kind);
        self.tasks.reset_source();
        self.refresh_permissions();
    }

    pub fn draw(&self, frame: &mut Frame) {
        crate::renderer::draw(
            frame,
            &RenderView {
                city: self.simulation.state(),
                snapshot: self.snapshot.as_deref(),
                tasks: self.tasks.state(),
                trends: &self.trends,
                view: self.view,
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
        SourceKind::Live => "Live",
        SourceKind::Demo => "Demo (simulated)",
    }
}

/// Routes a key to the topmost thing only: question, help, search, then the list.
fn map_key(
    key: KeyEvent,
    tasks: &TaskListState,
    mode: LayoutMode,
    page: i32,
) -> Option<UserAction> {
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
    // Holding a key may move or type, but must never confirm, ask or toggle anything.
    let held = key.kind == KeyEventKind::Repeat;
    if tasks.confirm.is_some() {
        return match key.code {
            _ if held => None,
            KeyCode::Char('y' | 'Y') => Some(Confirm),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(Dismiss),
            _ => None,
        };
    }
    if tasks.show_help {
        return match key.code {
            _ if held => None,
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Enter => Some(Dismiss),
            KeyCode::Char('q') => Some(Quit),
            _ => None,
        };
    }
    match key.code {
        KeyCode::Up => return Some(Move(-1)),
        KeyCode::Down => return Some(Move(1)),
        KeyCode::PageUp => return Some(Move(-page)),
        KeyCode::PageDown => return Some(Move(page)),
        KeyCode::Home => return Some(First),
        KeyCode::End => return Some(Last),
        KeyCode::Delete if !held => return Some(AskEndTask),
        KeyCode::Esc if !held => return Some(Dismiss),
        _ => {}
    }
    if tasks.typing {
        return match key.code {
            KeyCode::Backspace => Some(FilterBackspace),
            KeyCode::Char(c) => Some(FilterInput(c)),
            KeyCode::Enter if !held => Some(FilterDone),
            _ => None,
        };
    }
    match key.code {
        KeyCode::Char('j') => Some(Move(1)),
        KeyCode::Char('k') => Some(Move(-1)),
        _ if held => None,
        KeyCode::Enter | KeyCode::Char(' ') => Some(ToggleExpand),
        KeyCode::Right => Some(Expand(true)),
        KeyCode::Left => Some(Expand(false)),
        KeyCode::Char('/') => Some(OpenFilter),
        KeyCode::Char('s') | KeyCode::Tab => Some(NextSort),
        KeyCode::Char('v') => Some(NextView),
        KeyCode::Char('t') => Some(CycleTheme),
        KeyCode::Char('d') => Some(ToggleDemoMode),
        KeyCode::Char('p') => Some(TogglePause),
        KeyCode::Char('?') => Some(ToggleHelp),
        KeyCode::Char('q') => Some(Quit),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use UserAction::*;

    const NORMAL: LayoutMode = LayoutMode::Normal;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn map(key: KeyEvent, tasks: &TaskListState) -> Option<UserAction> {
        map_key(key, tasks, NORMAL, 10)
    }

    fn typed(c: char, tasks: &TaskListState) -> Option<UserAction> {
        map(press(KeyCode::Char(c)), tasks)
    }

    fn held(code: KeyCode) -> KeyEvent {
        KeyEvent {
            kind: KeyEventKind::Repeat,
            ..press(code)
        }
    }

    fn asking() -> TaskListState {
        TaskListState {
            confirm: Some(EndTask {
                app_key: "x".into(),
                title: "x".into(),
                source: SourceKind::Demo,
                source_generation: 1,
                app_size: 1,
                targets: Vec::new(),
            }),
            typing: true,
            show_help: true,
            ..Default::default()
        }
    }

    #[test]
    fn keys_reach_only_the_topmost_thing() {
        let ask = asking();
        assert_eq!(typed('y', &ask), Some(Confirm));
        assert_eq!(typed('n', &ask), Some(Dismiss));
        for other in ['q', 'd', 't', '/', 'a', ' '] {
            assert_eq!(typed(other, &ask), None, "{other}");
        }
        for other in [KeyCode::Enter, KeyCode::Delete, KeyCode::Down] {
            assert_eq!(map(press(other), &ask), None, "{other}");
        }
        let help = TaskListState {
            show_help: true,
            typing: true,
            ..Default::default()
        };
        assert_eq!(typed('d', &help), None);
        assert_eq!(typed('?', &help), Some(Dismiss));
        let search = TaskListState {
            typing: true,
            ..Default::default()
        };
        for c in ['q', 'y', ' ', '?', 'j'] {
            assert_eq!(typed(c, &search), Some(FilterInput(c)));
        }
        assert_eq!(map(press(KeyCode::Down), &search), Some(Move(1)));
    }

    #[test]
    fn a_held_or_released_key_cannot_confirm_or_ask() {
        let idle = TaskListState::default();
        assert_eq!(map(held(KeyCode::Char('y')), &asking()), None);
        assert_eq!(map(held(KeyCode::Delete), &idle), None);
        assert_eq!(map(held(KeyCode::Char('d')), &idle), None);
        assert_eq!(map(held(KeyCode::Down), &idle), Some(Move(1)));
        let released = KeyEvent {
            kind: KeyEventKind::Release,
            ..press(KeyCode::Char('y'))
        };
        assert_eq!(map(released, &asking()), None);
    }

    #[test]
    fn ctrl_c_always_quits_and_q_quits_a_tiny_terminal() {
        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        assert_eq!(map(ctrl('c'), &asking()), Some(Quit));
        assert_eq!(map(ctrl('d'), &TaskListState::default()), None);
        let tiny = |c| {
            let key = press(KeyCode::Char(c));
            map_key(key, &asking(), LayoutMode::TooSmall, 1)
        };
        assert_eq!((tiny('q'), tiny('y')), (Some(Quit), None));
    }
}
