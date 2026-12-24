//! Overlay, targeting and confirmation state machine.

use super::fuzzy;
use crate::contracts::*;
use std::collections::HashMap;
use std::time::Duration;

const BANNER_MS: u32 = 4000;
const BANNER_WIDTH: usize = 56;
/// Leaves room for the wording and the PID, which must survive in full.
const BANNER_NAME_WIDTH: usize = 20;
const RETICLE_SLIDE: Duration = Duration::from_millis(180);
const DRAWER_SLIDE: Duration = Duration::from_millis(220);
const QUERY_LEN: usize = 64;

/// Owns every overlay and the confirmation state machine. Performs no I/O.
#[derive(Default)]
pub struct OpticScanner {
    state: OpticOverlayState,
    /// `(source_generation, sample_sequence)` applied last.
    sample: Option<(u64, u64)>,
    /// Survives a reset, so a late sample of the old source cannot bring it back.
    newest_generation: u64,
    processes: Vec<ProcessSample>,
    /// Lit billboards of running processes, left to right.
    slots: Vec<(usize, ProcessIdentity)>,
    /// One entry per process in `processes`, oldest reading first.
    histories: HashMap<ProcessIdentity, Vec<f32>>,
    /// Submitted, no final outcome yet. Outlives a source switch, as the signal does.
    in_flight: Vec<FlatlineRequest>,
    /// Why actions are currently refused.
    blocked: Option<String>,
}

fn label(name: &str, identity: &ProcessIdentity) -> String {
    format!(
        "{} (PID {})",
        fit_text(name, BANNER_NAME_WIDTH),
        identity.pid
    )
}

fn step_wrapping(at: usize, len: usize, forward: bool) -> usize {
    if forward {
        (at + 1) % len
    } else {
        (at + len - 1) % len
    }
}

impl OpticScanner {
    pub fn state(&self) -> &OpticOverlayState {
        &self.state
    }

    /// Feeds one sample plus the city it produced. Repeats of a sample are ignored; a new
    /// generation drops target, confirmation, search results and histories.
    pub fn sync(&mut self, snapshot: &SystemSnapshot, city: &CityState) {
        let key = (snapshot.source_generation, snapshot.sample_sequence);
        if key.0 < self.newest_generation || self.sample.is_some_and(|last| key < last) {
            return;
        }
        self.newest_generation = key.0;
        if self.sample != Some(key) {
            if self.sample.is_some_and(|last| last.0 != key.0) {
                self.reset_source();
            }
            self.sample = Some(key);
            self.ingest(&snapshot.processes);
        }
        // Also for a repeated sample: a resize moves billboards between samples.
        self.map_slots(city);
    }

    /// Applies one intent. Returns a request only when a confirmation was accepted; the caller
    /// submits it to the [`super::ActionWorker`] and, if that declines, feeds a `Failed`
    /// report to [`Self::apply_report`] so the target can be requested again. `CycleTheme`, `ToggleDemoMode`,
    /// `TogglePause` and `Quit` are ignored here.
    pub fn handle(&mut self, action: UserAction) -> Option<FlatlineRequest> {
        use UserAction::*;
        if self.state.pending_flatline.is_some() {
            match action {
                ConfirmFlatline => {
                    let request = self.state.pending_flatline.take()?;
                    if let Some(wait) = self.outstanding(&request.identity) {
                        self.show_banner(wait);
                        return None;
                    }
                    self.in_flight.push(request.clone());
                    return Some(request);
                }
                Dismiss => self.cancel_confirmation("nothing was sent"),
                _ => {}
            }
            return None;
        }
        let (help, finder, optic) = (
            self.state.show_help,
            self.state.fuzzy_open,
            self.state.active,
        );
        match action {
            ToggleHelp => self.state.show_help = !help,
            Dismiss if help => self.state.show_help = false,
            _ if help => {}

            Dismiss if finder => self.close_finder(),
            TargetNext | TargetPrev if finder => {
                let rows = self.state.fuzzy_matches.len();
                if rows > 0 {
                    self.state.fuzzy_cursor =
                        step_wrapping(self.state.fuzzy_cursor, rows, action == TargetNext);
                }
            }
            FuzzyInput(c) if finder => {
                if self.state.fuzzy_query.chars().count() < QUERY_LEN {
                    let clean = sanitize(c.encode_utf8(&mut [0; 4]));
                    self.state.fuzzy_query.push_str(&clean);
                    self.search_from_top();
                }
            }
            FuzzyBackspace if finder => {
                self.state.fuzzy_query.pop();
                self.search_from_top();
            }
            FuzzyConfirm if finder => {
                let row = self.state.fuzzy_matches.get(self.state.fuzzy_cursor);
                if let Some(identity) = row.map(|m| m.identity.clone()) {
                    self.close_finder();
                    self.state.active = true;
                    self.lock(&identity);
                }
            }
            _ if finder => {}

            OpenFuzzySearch => {
                self.state.fuzzy_open = true;
                self.search_from_top();
            }
            Dismiss => self.state.active = false,
            ToggleOptic => {
                self.state.active = !optic;
                if !optic && self.state.target.is_none() {
                    self.step_target(true);
                }
            }
            TargetNext | TargetPrev if optic => self.step_target(action == TargetNext),
            RequestFlatline => self.request_flatline(),
            _ => {}
        }
        None
    }

    /// While false (stale data, warmup, paused, resize-too-small) requests are refused and
    /// an open confirmation is cancelled. `reason` is shown to the user.
    pub fn set_actions_allowed(&mut self, allowed: bool, reason: &str) {
        if !allowed {
            self.cancel_confirmation(reason);
        }
        self.blocked = (!allowed).then(|| reason.to_owned());
    }

    /// Drops everything tied to the old source. Called at the instant of a mode switch.
    pub fn reset_source(&mut self) {
        self.cancel_confirmation("data source changed");
        self.sample = None;
        self.processes.clear();
        self.slots.clear();
        self.histories.clear();
        self.state.target = None;
        self.state.reticle_from_slot = None;
        self.state.fuzzy_matches.clear();
        self.state.fuzzy_cursor = 0;
    }

    /// Shows the outcome. Reports from another generation are ignored.
    pub fn apply_report(&mut self, report: &FlatlineReport) {
        let FlatlineReport { request, outcome } = report;
        if *outcome != KillOutcome::Pending {
            self.in_flight.retain(|r| r.identity != request.identity);
        }
        if self.sample.map(|s| s.0) != Some(request.source_generation) {
            return;
        }
        let who = label(&request.displayed_name, &request.identity);
        self.show_banner(match outcome {
            KillOutcome::Pending => format!("AWAITING EXIT: {who}"),
            KillOutcome::Flatlined => format!("FLATLINED: {who}"),
            KillOutcome::StillRunning => format!("STILL RUNNING: {who}"),
            KillOutcome::Protected { reason } => format!("PROTECTED: {reason}"),
            KillOutcome::AlreadyExited => format!("ALREADY EXITED: {who}"),
            KillOutcome::IdentityChanged => format!("NOT SENT, CHANGED: {who}"),
            KillOutcome::Unsupported { reason } => format!("UNSUPPORTED: {reason}"),
            KillOutcome::PermissionDenied => format!("PERMISSION DENIED: {who}"),
            KillOutcome::Failed { error } => format!("FAILED: {error}"),
        });
    }

    pub fn show_banner(&mut self, message: impl Into<String>) {
        self.state.status_banner = Some((fit_text(&message.into(), BANNER_WIDTH), BANNER_MS));
    }

    /// Advances banner expiry and the reticle/drawer slides. `instant` skips the slides.
    pub fn tick(&mut self, dt: Duration, instant: bool) {
        // Rounded up, so frames shorter than a millisecond still make progress.
        let ms = u32::try_from(dt.as_micros().div_ceil(1000)).unwrap_or(u32::MAX);
        self.state.status_banner = self
            .state
            .status_banner
            .take()
            .map(|(text, left)| (text, left.saturating_sub(ms)))
            .filter(|(_, left)| *left > 0);

        let step = |slide: Duration| {
            if instant {
                1.0
            } else {
                dt.div_duration_f32(slide)
            }
        };
        let drawer = step(DRAWER_SLIDE) * if self.state.active { 1.0 } else { -1.0 };
        self.state.drawer_progress = (self.state.drawer_progress + drawer).clamp(0.0, 1.0);
        self.state.reticle_progress = (self.state.reticle_progress + step(RETICLE_SLIDE)).min(1.0);
        if self.state.reticle_progress >= 1.0 {
            self.state.reticle_from_slot = self.target_slot();
        }
    }

    fn target_slot(&self) -> Option<usize> {
        self.state.target.as_ref()?.slot
    }

    fn ingest(&mut self, processes: &[ProcessSample]) {
        self.processes = processes.to_vec();
        // Whatever stays behind in `old` belongs to processes that are gone.
        let mut old = std::mem::take(&mut self.histories);
        for p in processes {
            let mut history = old.remove(&p.identity).unwrap_or_default();
            if let Some(cpu) = p.cpu_percent {
                if history.len() == CPU_HISTORY_LEN {
                    history.remove(0);
                }
                history.push(cpu);
            }
            self.histories.insert(p.identity.clone(), history);
        }
        if let Some(old) = self.state.target.take() {
            self.state.target = self.details(&old.identity, old.slot);
            if self.state.target.is_none() {
                self.state.reticle_from_slot = None;
                let who = label(&old.name, &old.identity);
                if self.state.pending_flatline.is_some() {
                    self.cancel_confirmation(&format!("{who} exited"));
                } else if self.state.status_banner.is_none() {
                    // An outcome such as FLATLINED already explains the exit.
                    self.show_banner(format!("EXITED: {who}"));
                }
            }
        }
        if self.state.fuzzy_open {
            // Results reorder with CPU load; Enter must still mean the row being looked at.
            let row = self.state.fuzzy_matches.get(self.state.fuzzy_cursor);
            let chosen = row.map(|m| m.identity.clone());
            let cursor = self.state.fuzzy_cursor;
            self.search_from_top();
            let matches = &self.state.fuzzy_matches;
            self.state.fuzzy_cursor = matches
                .iter()
                .position(|m| Some(&m.identity) == chosen.as_ref())
                .unwrap_or(cursor.min(matches.len().saturating_sub(1)));
        }
    }

    fn map_slots(&mut self, city: &CityState) {
        self.slots = city
            .buildings
            .iter()
            .filter_map(|b| b.billboard.as_ref())
            .filter(|b| b.blackout_remaining_ms == 0 && self.histories.contains_key(&b.identity))
            .map(|b| (b.slot_index, b.identity.clone()))
            .collect();
        self.slots.sort_by_key(|(slot, _)| *slot);
        let from = self.target_slot();
        if let Some(target) = &mut self.state.target {
            target.slot = slot_of(&self.slots, &target.identity);
            self.slide_reticle(from);
        }
    }

    /// Starts a slide from slot `from` to the target, or rests when there is no path.
    fn slide_reticle(&mut self, from: Option<usize>) {
        let to = self.target_slot();
        if from != to {
            let slides = from.is_some() && to.is_some();
            self.state.reticle_from_slot = if slides { from } else { to };
            self.state.reticle_progress = if slides { 0.0 } else { 1.0 };
        }
    }

    fn details(&self, identity: &ProcessIdentity, slot: Option<usize>) -> Option<TargetDetails> {
        let p = self.processes.iter().find(|p| p.identity == *identity)?;
        Some(TargetDetails {
            identity: p.identity.clone(),
            name: p.name.clone(),
            cpu_percent: p.cpu_percent,
            memory_bytes: p.memory_bytes,
            disk_read_bytes_per_sec: p.disk_read_bytes_per_sec,
            disk_write_bytes_per_sec: p.disk_write_bytes_per_sec,
            exe_path: p.exe_path.clone(),
            cpu_history: self.histories.get(identity).cloned().unwrap_or_default(),
            slot,
        })
    }

    fn lock(&mut self, identity: &ProcessIdentity) {
        if let Some(details) = self.details(identity, slot_of(&self.slots, identity)) {
            let from = self.target_slot();
            self.state.target = Some(details);
            self.slide_reticle(from);
        }
    }

    /// Next or previous billboard; from off the skyline, the first or last one.
    fn step_target(&mut self, forward: bool) {
        if self.slots.is_empty() {
            return;
        }
        let at = self
            .target_slot()
            .and_then(|slot| self.slots.iter().position(|(s, _)| *s == slot));
        let next = match at {
            Some(i) => step_wrapping(i, self.slots.len(), forward),
            None if forward => 0,
            None => self.slots.len() - 1,
        };
        let identity = self.slots[next].1.clone();
        self.lock(&identity);
    }

    fn request_flatline(&mut self) {
        // A closed optic has no drawer to show the prompt in.
        let target = self.state.target.as_ref().filter(|_| self.state.active);
        let (Some(target), Some((source_generation, _))) = (target, self.sample) else {
            return self.show_banner("NO TARGET LOCKED");
        };
        let identity = target.identity.clone();
        let who = label(&target.name, &identity);
        if let Some(reason) = &self.blocked {
            self.show_banner(format!("REFUSED: {reason}"));
        } else if identity.creation_id.is_none() || identity.owner_id.is_none() {
            self.show_banner(format!("READ-ONLY: {who}"));
        } else if let Some(wait) = self.outstanding(&identity) {
            self.show_banner(wait);
        } else {
            self.state.pending_flatline = Some(FlatlineRequest {
                identity,
                displayed_name: target.name.clone(),
                source_generation,
            });
        }
    }

    /// The banner explaining why `identity` has to wait. Live requests go one at a time, so
    /// that none is carried out long after it was confirmed.
    fn outstanding(&self, identity: &ProcessIdentity) -> Option<String> {
        let live = identity.source == SourceKind::Live;
        let earlier = self
            .in_flight
            .iter()
            .find(|r| r.identity == *identity || (live && r.identity.source == SourceKind::Live))?;
        let name = fit_text(&earlier.displayed_name, BANNER_NAME_WIDTH);
        Some(format!("WAITING FOR {name} TO EXIT"))
    }

    fn cancel_confirmation(&mut self, reason: &str) {
        if self.state.pending_flatline.take().is_some() {
            self.show_banner(format!("CANCELLED: {reason}"));
        }
    }

    fn close_finder(&mut self) {
        self.state.fuzzy_open = false;
        self.state.fuzzy_query.clear();
        self.state.fuzzy_matches.clear();
        self.state.fuzzy_cursor = 0;
    }

    fn search_from_top(&mut self) {
        self.state.fuzzy_matches = fuzzy::search(&self.state.fuzzy_query, &self.processes);
        self.state.fuzzy_cursor = 0;
    }
}

fn slot_of(slots: &[(usize, ProcessIdentity)], identity: &ProcessIdentity) -> Option<usize> {
    slots.iter().find(|(_, i)| i == identity).map(|(s, _)| *s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use UserAction::*;

    const GEN: u64 = 1;

    /// The fixture city carries demo identities, so its processes must too.
    fn sample(sequence: u64) -> SystemSnapshot {
        fixtures::snapshot(SourceKind::Demo, GEN, sequence)
    }

    /// Eight billboards; slots 0.. show PIDs 4101.. in order.
    fn city() -> CityState {
        fixtures::city(160, 40, PsychosisTier::Baseline)
    }

    fn scanner() -> OpticScanner {
        let mut s = OpticScanner::default();
        s.sync(&sample(0), &city());
        s
    }

    /// Optic open and settled on slot 0 (`rustc`, PID 4101).
    fn scanning() -> OpticScanner {
        let mut s = scanner();
        s.handle(ToggleOptic);
        s.tick(Duration::from_secs(1), false);
        s
    }

    fn confirming() -> OpticScanner {
        let mut s = scanning();
        assert_eq!(s.handle(RequestFlatline), None);
        assert_eq!(s.state().pending_flatline, Some(rustc_request()));
        s
    }

    fn rustc_request() -> FlatlineRequest {
        FlatlineRequest {
            identity: fixtures::identity(SourceKind::Demo, 4101),
            displayed_name: "rustc".into(),
            source_generation: GEN,
        }
    }

    fn report(outcome: KillOutcome) -> FlatlineReport {
        FlatlineReport {
            request: rustc_request(),
            outcome,
        }
    }

    fn target(s: &OpticScanner) -> Option<(u32, Option<usize>)> {
        let t = s.state().target.as_ref()?;
        Some((t.identity.pid, t.slot))
    }

    fn banner(s: &OpticScanner) -> &str {
        s.state().status_banner.as_ref().map_or("", |b| &b.0)
    }

    fn type_text(s: &mut OpticScanner, text: &str) {
        for c in text.chars() {
            s.handle(FuzzyInput(c));
        }
    }

    /// Everything the scanner may do with PID 4101 gone, in both the sample and the city.
    fn without_rustc(sequence: u64) -> (SystemSnapshot, CityState) {
        let (mut snap, mut city) = (sample(sequence), city());
        snap.processes.retain(|p| p.identity.pid != 4101);
        city.buildings[0].billboard = None;
        (snap, city)
    }

    #[test]
    fn opening_locks_the_leftmost_billboard_and_stepping_wraps() {
        let mut s = scanner();
        assert_eq!(target(&s), None);
        s.handle(ToggleOptic);
        assert!(s.state().active);
        assert_eq!(target(&s), Some((4101, Some(0))));
        s.handle(TargetPrev);
        assert_eq!(target(&s), Some((4108, Some(7))));
        s.handle(TargetNext);
        s.handle(TargetNext);
        assert_eq!(target(&s), Some((4102, Some(1))));
        s.handle(ToggleOptic);
        s.handle(TargetNext);
        assert_eq!(target(&s), Some((4102, Some(1))), "moved while closed");
        s.handle(ToggleOptic);
        assert_eq!(target(&s), Some((4102, Some(1))), "lock was not kept");
    }

    #[test]
    fn an_empty_city_locks_nothing_and_does_not_panic() {
        let mut s = OpticScanner::default();
        for action in [ToggleOptic, TargetNext, TargetPrev, RequestFlatline] {
            assert_eq!(s.handle(action), None);
        }
        assert_eq!(target(&s), None);
        s.sync(&sample(0), &CityState::default());
        s.handle(TargetNext);
        assert_eq!(target(&s), None);
    }

    #[test]
    fn the_target_follows_its_identity_not_its_slot() {
        let mut s = scanning();
        let mut moved = city();
        let first = moved.buildings[0].billboard.clone().unwrap();
        let third = moved.buildings[2].billboard.clone().unwrap();
        moved.buildings[0].billboard = Some(Billboard {
            slot_index: 0,
            ..third
        });
        moved.buildings[2].billboard = Some(Billboard {
            slot_index: 2,
            ..first
        });
        let mut snap = sample(1);
        let rustc = &mut snap.processes[0];
        assert_eq!(rustc.identity.pid, 4101);
        rustc.memory_bytes = 7;
        rustc.exe_path = None;
        s.sync(&snap, &moved);
        assert_eq!(target(&s), Some((4101, Some(2))));
        let details = s.state().target.as_ref().unwrap();
        assert_eq!((details.memory_bytes, &details.exe_path), (7, &None));
        assert_eq!(s.state().reticle_from_slot, Some(0));
        assert_eq!(s.state().reticle_progress, 0.0);
    }

    #[test]
    fn a_resized_city_updates_slots_without_counting_the_sample_twice() {
        let mut s = scanning();
        s.handle(TargetPrev);
        assert_eq!(target(&s), Some((4108, Some(7))));
        s.sync(&sample(0), &fixtures::city(78, 20, PsychosisTier::Baseline));
        assert_eq!(target(&s), Some((4108, None)));
        s.handle(TargetPrev);
        assert_eq!(target(&s), Some((4106, Some(5))));
        assert_eq!(s.state().target.as_ref().unwrap().cpu_history, [7.0]);
    }

    #[test]
    fn a_dark_billboard_cannot_be_targeted() {
        let mut s = OpticScanner::default();
        let mut c = city();
        c.buildings[0]
            .billboard
            .as_mut()
            .unwrap()
            .blackout_remaining_ms = 900;
        s.sync(&sample(0), &c);
        s.handle(ToggleOptic);
        assert_eq!(target(&s), Some((4102, Some(1))));
    }

    #[test]
    fn the_reticle_and_drawer_slide_and_settle() {
        let mut s = scanner();
        s.handle(ToggleOptic);
        assert_eq!(
            s.state().reticle_from_slot,
            Some(0),
            "nothing to slide from"
        );
        assert_eq!(s.state().reticle_progress, 1.0);
        assert_eq!(s.state().drawer_progress, 0.0);
        s.handle(TargetNext);
        assert_eq!(s.state().reticle_from_slot, Some(0));
        assert_eq!(s.state().reticle_progress, 0.0);
        s.tick(Duration::from_millis(30), false);
        for p in [s.state().reticle_progress, s.state().drawer_progress] {
            assert!(p > 0.0 && p < 1.0, "{p}");
        }
        s.tick(Duration::from_secs(1), false);
        assert_eq!(s.state().reticle_from_slot, Some(1));
        assert_eq!(s.state().reticle_progress, 1.0);
        assert_eq!(s.state().drawer_progress, 1.0);

        s.handle(TargetNext);
        s.handle(ToggleOptic);
        s.tick(Duration::ZERO, true);
        assert_eq!(s.state().reticle_progress, 1.0);
        assert_eq!(s.state().drawer_progress, 0.0);
    }

    #[test]
    fn histories_grow_once_per_sample_cap_at_sixty_and_are_pruned() {
        let mut s = scanning();
        s.sync(&sample(0), &city());
        let history = |s: &OpticScanner| s.state().target.as_ref().unwrap().cpu_history.clone();
        assert_eq!(history(&s), [244.0]);
        for i in 1..=70 {
            let mut snap = sample(i);
            snap.processes[0].cpu_percent = Some(i as f32);
            s.sync(&snap, &city());
        }
        assert_eq!(history(&s), (11..=70).map(|i| i as f32).collect::<Vec<_>>());
        s.sync(&sample(3), &city());
        assert_eq!(history(&s).len(), 60, "an older sample was applied");

        let mut warming = sample(71);
        warming.processes[0].cpu_percent = None;
        s.sync(&warming, &city());
        assert_eq!(history(&s).last(), Some(&70.0), "None is not a reading");

        // Processes never targeted have histories too.
        s.handle(TargetNext);
        assert_eq!(history(&s).len(), 60);

        for i in 72..200 {
            let mut snap = sample(i);
            snap.processes.truncate(2);
            snap.processes[1].identity = fixtures::identity(SourceKind::Demo, i as u32);
            s.sync(&snap, &city());
            assert_eq!(s.histories.len(), 2);
        }
    }

    #[test]
    fn the_finder_locks_a_process_that_is_not_on_the_skyline() {
        let mut s = scanner();
        s.handle(OpenFuzzySearch);
        assert!(s.state().fuzzy_open);
        assert_eq!(s.state().fuzzy_matches.len(), FUZZY_RESULT_LIMIT);
        type_text(&mut s, "shelq\u{1b}\u{202E}");
        assert_eq!(s.state().fuzzy_query, "shelq");
        assert!(s.state().fuzzy_matches.is_empty());
        s.handle(FuzzyConfirm);
        s.handle(TargetNext);
        assert!(s.state().fuzzy_open, "nothing to lock");
        s.handle(FuzzyBackspace);
        s.handle(FuzzyConfirm);
        assert!(!s.state().fuzzy_open && s.state().fuzzy_query.is_empty());
        assert!(s.state().active);
        assert_eq!(target(&s), Some((4109, None)));
        s.handle(TargetNext);
        assert_eq!(target(&s), Some((4101, Some(0))));
    }

    #[test]
    fn the_finder_cursor_stays_on_its_process_when_results_reorder() {
        let mut s = scanning();
        s.handle(OpenFuzzySearch);
        type_text(&mut s, "chrome");
        let pids = |s: &OpticScanner| -> Vec<u32> {
            let m = &s.state().fuzzy_matches;
            m.iter().map(|m| m.identity.pid).collect()
        };
        assert_eq!(pids(&s), [4102, 4110]);
        s.handle(TargetNext);
        assert_eq!(s.state().fuzzy_cursor, 1);
        assert_eq!(target(&s), Some((4101, Some(0))), "moves rows, not target");

        let mut snap = sample(1);
        for p in &mut snap.processes {
            if p.identity.pid == 4110 {
                p.cpu_percent = Some(300.0);
            }
        }
        s.sync(&snap, &city());
        assert_eq!(pids(&s), [4110, 4102]);
        assert_eq!(s.state().fuzzy_cursor, 0);
        s.handle(TargetNext);
        s.handle(TargetNext);
        assert_eq!(s.state().fuzzy_cursor, 0, "rows wrap");

        snap.sample_sequence = 2;
        snap.processes.retain(|p| p.identity.pid != 4110);
        s.sync(&snap, &city());
        s.handle(FuzzyConfirm);
        assert_eq!(target(&s), Some((4102, Some(1))));
    }

    #[test]
    fn dismiss_closes_only_the_topmost_overlay() {
        let mut s = scanning();
        s.handle(OpenFuzzySearch);
        s.handle(ToggleHelp);
        let open = |s: &OpticScanner| {
            let o = s.state();
            (o.show_help, o.fuzzy_open, o.active)
        };
        assert_eq!(open(&s), (true, true, true));
        for ignored in [FuzzyInput('x'), TargetNext, ToggleOptic, RequestFlatline] {
            s.handle(ignored);
        }
        assert_eq!(s.state().fuzzy_query, "");
        assert_eq!(s.state().fuzzy_cursor, 0);
        s.handle(Dismiss);
        assert_eq!(open(&s), (false, true, true));
        for ignored in [ToggleOptic, RequestFlatline] {
            s.handle(ignored);
        }
        assert_eq!(s.state().pending_flatline, None);
        s.handle(Dismiss);
        assert_eq!(open(&s), (false, false, true));
        s.handle(Dismiss);
        assert_eq!(open(&s), (false, false, false));

        let mut s = confirming();
        s.handle(Dismiss);
        assert_eq!(s.state().pending_flatline, None);
        assert!(s.state().active);
        assert_eq!(s.handle(ConfirmFlatline), None);
    }

    #[test]
    fn a_confirmation_yields_its_request_exactly_once() {
        let mut s = scanning();
        assert_eq!(s.handle(ConfirmFlatline), None, "nothing to confirm yet");
        let mut s = confirming();
        assert_eq!(s.handle(ConfirmFlatline), Some(rustc_request()));
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(s.handle(ConfirmFlatline), None);
    }

    #[test]
    fn nothing_retargets_an_open_confirmation() {
        let mut s = confirming();
        for action in [
            ToggleOptic,
            TargetNext,
            TargetPrev,
            OpenFuzzySearch,
            FuzzyInput('x'),
            FuzzyBackspace,
            FuzzyConfirm,
            RequestFlatline,
            ToggleHelp,
            CycleTheme,
            ToggleDemoMode,
            TogglePause,
            Quit,
        ] {
            assert_eq!(s.handle(action), None);
        }
        let mut reordered = sample(1);
        reordered.processes.reverse();
        let mut swapped = city();
        swapped.buildings[0].billboard.as_mut().unwrap().identity =
            fixtures::identity(SourceKind::Demo, 4102);
        swapped.buildings[1].billboard = None;
        s.sync(&reordered, &swapped);
        assert!(!s.state().fuzzy_open && !s.state().show_help && s.state().active);
        assert_eq!(s.handle(ConfirmFlatline), Some(rustc_request()));
    }

    #[test]
    fn losing_the_target_or_the_source_cancels_the_confirmation() {
        let exit: fn(&mut OpticScanner) = |s| {
            let (snap, city) = without_rustc(1);
            s.sync(&snap, &city);
            assert_eq!(target(s), None);
        };
        // Same PID, new process.
        let recycled: fn(&mut OpticScanner) = |s| {
            let mut snap = sample(1);
            snap.processes[0].identity.creation_id = Some(5);
            s.sync(&snap, &city());
            assert_eq!(target(s), None);
        };
        let generation: fn(&mut OpticScanner) = |s| {
            let mut snap = sample(0);
            snap.source_generation = GEN + 1;
            s.sync(&snap, &city());
            assert_eq!(target(s), None);
            s.handle(TargetNext);
            let history = &s.state().target.as_ref().unwrap().cpu_history;
            assert_eq!(history.len(), 1, "history crossed a generation");
        };
        let reset: fn(&mut OpticScanner) = |s| {
            s.reset_source();
            assert_eq!(target(s), None);
        };
        let disallowed: fn(&mut OpticScanner) = |s| s.set_actions_allowed(false, "DATA STALE");
        for cancel in [exit, recycled, generation, reset, disallowed] {
            let mut s = confirming();
            cancel(&mut s);
            assert_eq!(s.state().pending_flatline, None);
            assert!(banner(&s).starts_with("CANCELLED: "), "{}", banner(&s));
            assert_eq!(s.handle(ConfirmFlatline), None);
        }
    }

    #[test]
    fn requests_are_refused_up_front_with_a_reason() {
        let mut s = scanning();
        s.set_actions_allowed(false, "DATA STALE");
        assert_eq!(banner(&s), "", "nothing was cancelled");
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(banner(&s), "REFUSED: DATA STALE");
        s.set_actions_allowed(true, "");
        s.handle(RequestFlatline);
        assert!(s.state().pending_flatline.is_some());

        for edit in [(|i| i.owner_id = None) as fn(&mut ProcessIdentity), |i| {
            i.creation_id = None
        }] {
            let (mut snap, mut c) = (sample(0), city());
            edit(&mut snap.processes[0].identity);
            c.buildings[0].billboard.as_mut().unwrap().identity =
                snap.processes[0].identity.clone();
            let mut s = OpticScanner::default();
            s.sync(&snap, &c);
            s.handle(ToggleOptic);
            s.handle(RequestFlatline);
            assert_eq!(target(&s), Some((4101, Some(0))), "still inspectable");
            assert_eq!(s.state().pending_flatline, None);
            assert_eq!(banner(&s), "READ-ONLY: rustc (PID 4101)");
        }

        // With the optic closed the prompt would have no drawer to appear in.
        let mut s = scanning();
        s.handle(ToggleOptic);
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(banner(&s), "NO TARGET LOCKED");
    }

    #[test]
    fn a_submitted_request_is_not_repeated_until_it_has_an_outcome() {
        let mut s = confirming();
        s.handle(ConfirmFlatline);
        s.apply_report(&report(KillOutcome::Pending));
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(banner(&s), "WAITING FOR rustc TO EXIT");

        // Switching away and back does not make the old signal unsent.
        s.reset_source();
        s.sync(&sample(0), &city());
        s.handle(TargetNext);
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, None);

        s.apply_report(&report(KillOutcome::StillRunning));
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, Some(rustc_request()));
    }

    /// Optic open on a live process, found through the finder.
    fn sync_live(s: &mut OpticScanner, generation: u64, name: &str) {
        s.sync(
            &fixtures::snapshot(SourceKind::Live, generation, 0),
            &CityState::default(),
        );
        s.handle(OpenFuzzySearch);
        type_text(s, name);
        s.handle(FuzzyConfirm);
        assert_eq!(s.state().target.as_ref().unwrap().name, name);
    }

    #[test]
    fn only_one_live_request_is_outstanding_even_across_a_trip_through_demo() {
        let waiting = "WAITING FOR rustc TO EXIT";
        let mut s = OpticScanner::default();
        sync_live(&mut s, 1, "rustc");
        s.handle(RequestFlatline);
        let sent = s.handle(ConfirmFlatline).expect("first request");

        sync_live(&mut s, 1, "dockerd");
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(banner(&s), waiting);

        // The demo is not held up.
        s.reset_source();
        let mut demo = sample(0);
        demo.source_generation = 2;
        s.sync(&demo, &city());
        s.handle(TargetNext);
        s.handle(RequestFlatline);
        assert!(s.handle(ConfirmFlatline).is_some());

        s.reset_source();
        sync_live(&mut s, 3, "dockerd");
        s.handle(RequestFlatline);
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(banner(&s), waiting);

        s.apply_report(&FlatlineReport {
            request: sent,
            outcome: KillOutcome::StillRunning,
        });
        s.handle(RequestFlatline);
        assert!(s.handle(ConfirmFlatline).is_some());
    }

    #[test]
    fn confirming_checks_again_for_an_outstanding_live_request() {
        let mut s = OpticScanner::default();
        sync_live(&mut s, 1, "dockerd");
        s.handle(RequestFlatline);
        assert!(s.state().pending_flatline.is_some());
        s.in_flight.push(FlatlineRequest {
            identity: fixtures::identity(SourceKind::Live, 4101),
            ..rustc_request()
        });
        assert_eq!(s.handle(ConfirmFlatline), None);
        assert_eq!(s.state().pending_flatline, None);
        assert_eq!(banner(&s), "WAITING FOR rustc TO EXIT");
    }

    #[test]
    fn a_sample_from_an_older_generation_is_ignored() {
        let mut s = scanning();
        let mut newer = sample(0);
        newer.source_generation = GEN + 1;
        s.sync(&newer, &city());
        s.handle(TargetNext);
        s.handle(RequestFlatline);
        let before = s.state().clone();
        s.sync(&sample(9), &CityState::default());
        assert_eq!(*s.state(), before);
        s.reset_source();
        s.sync(&sample(10), &city());
        s.handle(TargetNext);
        assert_eq!(target(&s), None, "accepted after a reset");
    }

    #[test]
    fn a_late_outcome_from_another_generation_is_silent_but_settles_the_request() {
        let mut s = confirming();
        s.handle(ConfirmFlatline);
        let mut snap = sample(0);
        snap.source_generation = GEN + 1;
        s.sync(&snap, &city());
        s.state.status_banner = None;
        s.apply_report(&report(KillOutcome::StillRunning));
        assert_eq!(banner(&s), "");
        s.handle(TargetNext);
        s.handle(RequestFlatline);
        let pending = s.state().pending_flatline.as_ref().unwrap();
        assert_eq!(pending.source_generation, GEN + 1);
    }

    #[test]
    fn every_outcome_has_its_own_short_wording() {
        use KillOutcome::*;
        let text = String::from;
        let outcomes = [
            (Pending, "AWAITING EXIT: rustc (PID 4101)"),
            (Flatlined, "FLATLINED: rustc (PID 4101)"),
            (StillRunning, "STILL RUNNING: rustc (PID 4101)"),
            (
                Protected {
                    reason: text("systemd service"),
                },
                "PROTECTED: systemd service",
            ),
            (AlreadyExited, "ALREADY EXITED: rustc (PID 4101)"),
            (IdentityChanged, "NOT SENT, CHANGED: rustc (PID 4101)"),
            (
                Unsupported {
                    reason: text("not here"),
                },
                "UNSUPPORTED: not here",
            ),
            (PermissionDenied, "PERMISSION DENIED: rustc (PID 4101)"),
            (
                Failed {
                    error: text("bo\u{1b}om"),
                },
                "FAILED: boom",
            ),
        ];
        let mut s = scanner();
        for (outcome, expected) in outcomes {
            s.apply_report(&report(outcome.clone()));
            assert_eq!(banner(&s), expected);
            let mut long = report(outcome);
            long.request.displayed_name = "日本語プロセス_very_long_name.exe".into();
            s.apply_report(&long);
            assert_eq!(fit_text(banner(&s), 56), banner(&s));
            if expected.contains("PID 4101") {
                assert!(banner(&s).ends_with("(PID 4101)"), "{}", banner(&s));
            }
        }
        s.show_banner("x".repeat(500));
        assert_eq!(fit_text(banner(&s), 56), banner(&s));
    }

    #[test]
    fn an_exit_is_announced_but_never_hides_the_outcome() {
        let (gone, dark) = without_rustc(1);
        let mut s = scanning();
        s.sync(&gone, &dark);
        assert_eq!(banner(&s), "EXITED: rustc (PID 4101)");

        let mut s = scanning();
        s.apply_report(&report(KillOutcome::Flatlined));
        s.sync(&gone, &dark);
        assert_eq!(target(&s), None);
        assert_eq!(banner(&s), "FLATLINED: rustc (PID 4101)");
    }

    #[test]
    fn banners_expire_on_elapsed_time() {
        let mut s = scanner();
        s.show_banner("HELLO");
        s.tick(Duration::from_millis(500), false);
        assert_eq!(banner(&s), "HELLO");
        for _ in 0..100 {
            s.tick(Duration::from_millis(50), true);
        }
        assert_eq!(s.state().status_banner, None);
    }
}
