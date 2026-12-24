//! The Psychosis index: smoothing, hysteresis, spike detection and the breach wording.

use super::{Admission, SampleGate};
use crate::contracts::*;
use std::collections::{HashMap, VecDeque};

const EMA_ALPHA: f32 = 0.22;
const ENTER: [f32; 3] = [0.35, 0.65, 0.85];
const LEAVE: [f32; 3] = [0.31, 0.61, 0.81];
const BASELINE_LEN: usize = 5;
/// A rise this large saturates the spike contribution.
const FULL_SPIKE: f32 = 40.0;
const SPIKING_RISE: f32 = 20.0;
const SUSTAINED_CPU: f32 = 65.0;
const SUSTAINED_SAMPLES: u8 = 3;

#[derive(Default)]
struct ProcessHistory {
    /// The newest [`BASELINE_LEN`] readings, oldest first.
    recent: VecDeque<f32>,
    busy_streak: u8,
    /// Points above the mean of the five readings before the latest one.
    rise: f32,
}

impl ProcessHistory {
    fn record(&mut self, cpu: Option<f32>) {
        let Some(cpu) = cpu.filter(|c| c.is_finite()) else {
            self.busy_streak = 0;
            self.rise = 0.0;
            return;
        };
        self.busy_streak = if cpu >= SUSTAINED_CPU {
            self.busy_streak.saturating_add(1)
        } else {
            0
        };
        if self.recent.len() == BASELINE_LEN {
            let mean = self.recent.iter().sum::<f32>() / BASELINE_LEN as f32;
            self.rise = (cpu - mean).max(0.0);
            self.recent.pop_front();
        }
        self.recent.push_back(cpu);
    }

    fn is_spiking(&self) -> bool {
        self.rise >= SPIKING_RISE || self.busy_streak >= SUSTAINED_SAMPLES
    }
}

#[derive(Clone, Copy)]
enum Cause {
    Cpu,
    Ram,
    Thermal,
    Spike,
}

/// Sample-driven evaluator. Depends on samples only, never on frames or wall time.
#[derive(Default)]
pub struct PsychosisEvaluator {
    state: PsychosisState,
    gate: SampleGate,
    /// Exactly the processes of the latest sample.
    processes: HashMap<ProcessIdentity, ProcessHistory>,
}

impl PsychosisEvaluator {
    /// Applies a fresh sample once; repeats are ignored; a new generation resets first.
    pub fn observe(&mut self, snapshot: &SystemSnapshot) -> &PsychosisState {
        match self.gate.admit(snapshot) {
            Admission::Repeat => return &self.state,
            Admission::NewGeneration => {
                self.state = PsychosisState::default();
                self.processes.clear();
            }
            Admission::Next => {}
        }
        let seeded = !self.state.neural_history.is_empty();
        if !seeded && snapshot.cpu_total_percent.is_none() {
            // Warm-up would seed the average with a reading that lacks its CPU share.
            return &self.state;
        }
        self.record_processes(&snapshot.processes);

        let spiker = first_max(&snapshot.processes, |p| self.processes[&p.identity].rise);
        let thermal = snapshot.thermal();
        let contributions = [
            (
                Cause::Cpu,
                0.30 * unit(snapshot.cpu_total_percent.unwrap_or(0.0) / 100.0),
            ),
            (Cause::Ram, 0.30 * snapshot.ram_ratio()),
            (
                Cause::Thermal,
                0.25 * thermal.map_or(0.0, |t| unit((t.celsius - 45.0) / 40.0)),
            ),
            (
                Cause::Spike,
                0.15 * spiker.map_or(0.0, |p| unit(self.processes[&p.identity].rise / FULL_SPIKE)),
            ),
        ];
        let raw: f32 = contributions.iter().map(|(_, share)| share).sum();

        let state = &mut self.state;
        state.raw_index = raw;
        state.index = if seeded {
            state.index + EMA_ALPHA * (raw - state.index)
        } else {
            raw
        };
        state.tier = next_tier(state.tier, state.index);
        if state.neural_history.len() == NEURAL_HISTORY_LEN {
            state.neural_history.remove(0);
        }
        state.neural_history.push(state.index);

        if state.tier < PsychosisTier::SignalBleed {
            state.breach_reason = None;
            state.suggestion = None;
            return &self.state;
        }
        let (cause, share) = contributions
            .into_iter()
            .fold((Cause::Cpu, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        // With nothing measurable the smoothed index can still be high: keep the last reason.
        if share > 0.0 {
            state.breach_reason = Some(match cause {
                Cause::Cpu => format!("CPU LOAD {:.0}%", snapshot.cpu_total_percent.unwrap_or(0.0)),
                Cause::Ram => format!("RAM SATURATION {:.0}%", snapshot.ram_ratio() * 100.0),
                Cause::Thermal => thermal.map(thermal_reason).unwrap_or_default(),
                Cause::Spike => spiker.map_or_else(String::new, |p| {
                    format!(
                        "CPU SPIKE: {} {:.0}%",
                        p.name.to_uppercase(),
                        p.cpu_percent.unwrap_or(0.0)
                    )
                }),
            });
        }
        let suspect = match cause {
            Cause::Spike => spiker,
            Cause::Ram => first_max(&snapshot.processes, |p| p.memory_bytes as f32),
            Cause::Cpu | Cause::Thermal => {
                first_max(&snapshot.processes, |p| p.cpu_percent.unwrap_or(0.0))
            }
        };
        state.suggestion = suspect.map(|p| (p.identity.clone(), p.name.clone()));
        &self.state
    }

    /// Whether this process currently counts as spiking (drives the billboard flicker).
    pub fn is_spiking(&self, identity: &ProcessIdentity) -> bool {
        self.processes
            .get(identity)
            .is_some_and(ProcessHistory::is_spiking)
    }

    pub fn state(&self) -> &PsychosisState {
        &self.state
    }

    /// Rebuilding the map is what drops exited processes.
    fn record_processes(&mut self, processes: &[ProcessSample]) {
        let mut previous = std::mem::take(&mut self.processes);
        self.processes.reserve(processes.len());
        for p in processes {
            let mut history = previous.remove(&p.identity).unwrap_or_default();
            history.record(p.cpu_percent);
            self.processes.insert(p.identity.clone(), history);
        }
    }
}

/// Clamps to 0..=1 and maps NaN to 0, which would otherwise stick in the average for good.
fn unit(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// The highest-scoring process; ties go to the better-ranked one.
fn first_max(
    processes: &[ProcessSample],
    score: impl Fn(&ProcessSample) -> f32,
) -> Option<&ProcessSample> {
    processes
        .iter()
        .rev()
        .max_by(|a, b| score(a).total_cmp(&score(b)))
}

fn next_tier(current: PsychosisTier, index: f32) -> PsychosisTier {
    use PsychosisTier::*;
    const TIERS: [PsychosisTier; 4] = [Baseline, Overclocked, SignalBleed, NeuralOverload];
    let mut level = current as usize;
    while level < 3 && index >= ENTER[level] {
        level += 1;
    }
    while level > 0 && index < LEAVE[level - 1] {
        level -= 1;
    }
    TIERS[level]
}

fn thermal_reason(thermal: Thermal) -> String {
    let source = if thermal.is_proxy {
        "THERMAL PROXY"
    } else {
        "GPU THERMAL"
    };
    format!("{source} {:.0}°C", thermal.celsius)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PsychosisTier::*;

    /// One process at `cpu`, everything else idle.
    fn quiet(sequence: u64, cpu: Option<f32>) -> SystemSnapshot {
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, sequence);
        s.cpu_total_percent = Some(0.0);
        s.ram_used_bytes = 0;
        s.gpu = None;
        s.processes.retain(|p| p.identity.pid == 4101);
        s.processes[0].cpu_percent = cpu;
        s
    }

    fn overload(sequence: u64) -> SystemSnapshot {
        fixtures::overload_snapshot(SourceKind::Demo, 1, sequence)
    }

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} vs {b}");
    }

    fn rustc() -> ProcessIdentity {
        fixtures::identity(SourceKind::Demo, 4101)
    }

    #[test]
    fn first_reading_is_raw_then_the_average_moves_by_alpha() {
        let mut e = PsychosisEvaluator::default();
        // cpu 0.42, ram 18/32, thermal (61-45)/40, no spike baseline yet
        let raw = 0.30 * 0.42 + 0.30 * 0.5625 + 0.25 * 0.4;
        let first = e.observe(&fixtures::snapshot(SourceKind::Demo, 1, 0));
        close(first.index, raw);
        close(first.raw_index, raw);
        let second = e.observe(&overload(1));
        close(second.raw_index, 0.85);
        close(second.index, raw + 0.22 * (0.85 - raw));
    }

    #[test]
    fn warmup_samples_do_not_seed_the_index() {
        let mut e = PsychosisEvaluator::default();
        let mut warmup = fixtures::warmup_snapshot(1);
        assert_eq!(e.observe(&warmup), &PsychosisState::default());
        warmup.sample_sequence = 1;
        assert_eq!(e.observe(&warmup), &PsychosisState::default());
        let raw = 0.30 * 0.42 + 0.30 * 0.5625 + 0.25 * 0.4;
        let first = e.observe(&fixtures::snapshot(SourceKind::Live, 1, 2));
        close(first.index, raw);
        assert_eq!(first.neural_history, [first.index]);
    }

    #[test]
    fn missing_and_non_finite_inputs_contribute_nothing() {
        let mut e = PsychosisEvaluator::default();
        e.observe(&quiet(0, None));
        let mut s = fixtures::warmup_snapshot(1);
        s.sample_sequence = 1;
        close(e.observe(&s).raw_index, 0.30 * 0.5625);
        s.sample_sequence = 2;
        s.cpu_total_percent = Some(f32::NAN);
        s.processes[0].cpu_percent = Some(f32::NAN);
        close(e.observe(&s).raw_index, 0.30 * 0.5625);
    }

    #[test]
    fn a_repeated_sample_changes_nothing() {
        let mut e = PsychosisEvaluator::default();
        e.observe(&quiet(0, Some(1.0)));
        let before = e.observe(&overload(1)).clone();
        assert_eq!(e.observe(&overload(1)), &before);
        assert_eq!(e.observe(&quiet(0, Some(1.0))), &before, "older sample");
        assert_eq!(before.neural_history.len(), 2);
    }

    #[test]
    fn a_new_generation_resets_everything() {
        let mut e = PsychosisEvaluator::default();
        for i in 0..10 {
            e.observe(&overload(i));
        }
        assert!(e.is_spiking(&rustc()));
        let mut s = quiet(0, Some(200.0));
        s.source_generation = 2;
        let state = e.observe(&s);
        assert_eq!((state.index, state.tier), (0.0, Baseline));
        assert_eq!(state.neural_history, [0.0]);
        assert!(!e.is_spiking(&rustc()));
    }

    #[test]
    fn spike_compares_with_the_previous_five_samples() {
        let mut e = PsychosisEvaluator::default();
        for i in 0..4 {
            e.observe(&quiet(i, Some(10.0)));
        }
        // Only four earlier samples: no baseline.
        assert_eq!(e.observe(&quiet(4, Some(50.0))).raw_index, 0.0);
        assert!(!e.is_spiking(&rustc()));
        // Previous five are 10, 10, 10, 10, 50: mean 18, rise 20 of 40.
        close(e.observe(&quiet(5, Some(38.0))).raw_index, 0.15 * 0.5);
        assert!(e.is_spiking(&rustc()));
        // Previous five are 10, 10, 10, 50, 38: mean 23.6, rise under 20.
        e.observe(&quiet(6, Some(43.0)));
        assert!(!e.is_spiking(&rustc()));
        // Far beyond saturation, and a fall never counts.
        close(e.observe(&quiet(7, Some(900.0))).raw_index, 0.15);
        assert_eq!(e.observe(&quiet(8, Some(0.0))).raw_index, 0.0);
    }

    #[test]
    fn sustained_load_is_spiking_on_the_third_consecutive_sample() {
        let mut e = PsychosisEvaluator::default();
        let mut seen = Vec::new();
        for (i, cpu) in [65.0, 65.0, 64.9, 65.0, 65.0, 65.0, 65.0, 10.0]
            .into_iter()
            .enumerate()
        {
            e.observe(&quiet(i as u64, Some(cpu)));
            seen.push(e.is_spiking(&rustc()));
        }
        assert_eq!(seen, [false, false, false, false, false, true, true, false]);
    }

    #[test]
    fn unavailable_process_cpu_is_not_a_zero_in_the_baseline() {
        let mut e = PsychosisEvaluator::default();
        for i in 0..5 {
            e.observe(&quiet(i, None));
        }
        assert_eq!(e.observe(&quiet(5, Some(60.0))).raw_index, 0.0);
    }

    #[test]
    fn tiers_enter_inclusively_and_leave_strictly() {
        for (below, above, enter, exit) in [
            (Baseline, Overclocked, 0.35, 0.31),
            (Overclocked, SignalBleed, 0.65, 0.61),
            (SignalBleed, NeuralOverload, 0.85, 0.81),
        ] {
            assert_eq!(next_tier(below, enter), above);
            assert_eq!(next_tier(below, enter - 1e-4), below);
            assert_eq!(next_tier(above, exit), above);
            assert_eq!(next_tier(above, exit - 1e-4), below);
        }
    }

    #[test]
    fn hovering_on_a_threshold_changes_tier_once() {
        for threshold in [0.35, 0.65, 0.85] {
            let mut tier = next_tier(Baseline, threshold - 0.05);
            let mut changes = 0;
            for i in 0..100 {
                let offset = if i % 2 == 0 { -0.03 } else { 0.03 };
                let next = next_tier(tier, threshold + offset);
                changes += usize::from(next != tier);
                tier = next;
            }
            assert_eq!(changes, 1, "{threshold}");
        }
    }

    #[test]
    fn multi_tier_jumps_resolve_at_once() {
        assert_eq!(next_tier(Baseline, 1.0), NeuralOverload);
        assert_eq!(next_tier(NeuralOverload, 0.0), Baseline);
        assert_eq!(next_tier(NeuralOverload, 0.4), Overclocked);
        let mut e = PsychosisEvaluator::default();
        assert_eq!(e.observe(&overload(0)).tier, NeuralOverload);
    }

    /// Observes `s` from a state already in the breach tiers.
    fn breached(mut s: SystemSnapshot) -> PsychosisState {
        let mut e = PsychosisEvaluator::default();
        for i in 0..6 {
            let mut o = overload(i);
            for p in &mut o.processes {
                p.cpu_percent = Some(1.0);
            }
            e.observe(&o);
        }
        s.sample_sequence = 6;
        let state = e.observe(&s).clone();
        assert!(state.tier >= SignalBleed, "{state:?}");
        state
    }

    #[test]
    fn the_strongest_contribution_names_the_breach() {
        let base = || {
            let mut s = overload(0);
            for p in &mut s.processes {
                p.cpu_percent = Some(2.0);
            }
            s
        };
        let reason = |s: SystemSnapshot| {
            let state = breached(s);
            (state.breach_reason.unwrap(), state.suggestion.unwrap().1)
        };

        let mut s = base();
        s.cpu_total_percent = Some(97.0);
        s.ram_used_bytes = 0;
        s.processes[2].cpu_percent = Some(9.0);
        let busiest = s.processes[2].name.clone();
        assert_eq!(reason(s), ("CPU LOAD 97%".into(), busiest));

        let mut s = base();
        s.cpu_total_percent = Some(50.0);
        s.ram_total_bytes = 1000;
        s.ram_used_bytes = 940;
        assert_eq!(reason(s), ("RAM SATURATION 94%".into(), "chrome".into()));

        let mut s = base();
        s.cpu_total_percent = Some(10.0);
        s.ram_used_bytes = 0;
        s.gpu.as_mut().unwrap().temp_celsius = 84.0;
        assert_eq!(reason(s).0, "GPU THERMAL 84°C");

        let mut s = base();
        s.cpu_total_percent = Some(20.0);
        s.ram_used_bytes = 0;
        s.gpu = None;
        let i = s.processes.iter().position(|p| p.name == "rustc").unwrap();
        s.processes[i].cpu_percent = Some(92.0);
        assert_eq!(reason(s), ("CPU SPIKE: RUSTC 92%".into(), "rustc".into()));
    }

    #[test]
    fn a_thermal_proxy_is_labelled_as_one() {
        let proxy = Thermal {
            celsius: 88.0,
            is_proxy: true,
        };
        assert_eq!(thermal_reason(proxy), "THERMAL PROXY 88°C");
    }

    #[test]
    fn breach_details_exist_exactly_from_signal_bleed_up() {
        let mut e = PsychosisEvaluator::default();
        let blind = |i| {
            let mut s = quiet(i, None);
            s.cpu_total_percent = None;
            s
        };
        let mut blind_breaches = 0;
        for i in 0..40 {
            let s = if i < 5 { overload(i) } else { blind(i) };
            let state = e.observe(&s);
            let expected = state.tier >= SignalBleed;
            assert_eq!(state.breach_reason.is_some(), expected, "{i}");
            assert_eq!(state.suggestion.is_some(), expected, "{i}");
            if i >= 5 && expected {
                // Nothing is measurable any more, so the last real reason stands.
                assert_eq!(state.breach_reason.as_deref(), Some("CPU LOAD 100%"));
                blind_breaches += 1;
            }
        }
        assert!(blind_breaches > 0);
        assert_eq!(e.state().tier, Baseline);
    }

    #[test]
    fn histories_stay_bounded_under_process_churn() {
        let mut e = PsychosisEvaluator::default();
        for i in 0..200_u64 {
            let mut s = quiet(i, Some(1.0));
            s.cpu_total_percent = Some((i % 100) as f32);
            s.processes[0].identity.creation_id = Some(i);
            e.observe(&s);
            assert_eq!(e.processes.len(), 1);
        }
        let state = e.state();
        assert_eq!(state.neural_history.len(), NEURAL_HISTORY_LEN);
        assert_eq!(state.neural_history.last(), Some(&state.index));
    }
}
