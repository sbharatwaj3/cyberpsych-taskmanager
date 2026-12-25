//! City physics and the load index.

mod particles;
mod psychosis;
mod towers;

pub use psychosis::PsychosisEvaluator;

use crate::contracts::*;
use particles::Particles;
use std::time::Duration;
use towers::Towers;

/// Longer frames are skipped, not replayed, so a resumed laptop does not fast-forward.
const MAX_STEP: Duration = Duration::from_millis(100);
/// Displayed values cover 96% of the way to a new sample in one second.
const EASE_SECS: f32 = 0.3;

enum Admission {
    /// Already applied, or older than one already applied.
    Repeat,
    Next,
    NewGeneration,
}

/// Lets each `(generation, sequence)` through once.
#[derive(Default)]
struct SampleGate(Option<(u64, u64)>);

impl SampleGate {
    fn admit(&mut self, snapshot: &SystemSnapshot) -> Admission {
        let (generation, sequence) = (snapshot.source_generation, snapshot.sample_sequence);
        let admission = match self.0 {
            Some((g, s)) if g == generation && sequence <= s => return Admission::Repeat,
            Some((g, _)) if g == generation => Admission::Next,
            _ => Admission::NewGeneration,
        };
        self.0 = Some((generation, sequence));
        admission
    }
}

pub struct CitySimulation {
    state: CityState,
    gate: SampleGate,
    evaluator: PsychosisEvaluator,
    towers: Towers,
    particles: Particles,
    /// What [`displayed`] eases towards.
    targets: [f32; 5],
    clock: Duration,
    /// Like `clock`, but counts long steps in full.
    unclamped: Duration,
    reduced_motion: bool,
}

impl CitySimulation {
    pub fn new(seed: u64, width: u16, height: u16) -> Self {
        let mut state = CityState {
            width,
            height,
            ..CityState::default()
        };
        Particles::reserve(&mut state);
        Self {
            state,
            gate: SampleGate::default(),
            evaluator: PsychosisEvaluator::default(),
            towers: Towers::default(),
            particles: Particles::new(seed),
            targets: [0.0; 5],
            clock: Duration::ZERO,
            unclamped: Duration::ZERO,
            reduced_motion: false,
        }
    }

    /// Every app keeps its slot, as far as there still is one.
    pub fn resize(&mut self, width: u16, height: u16) {
        if (width, height) == (self.state.width, self.state.height) {
            return;
        }
        self.state.width = width;
        self.state.height = height;
        self.towers.place(&mut self.state);
        self.repopulate();
    }

    /// No particles and no interpolation; values jump straight to the latest sample.
    pub fn set_reduced_motion(&mut self, on: bool) {
        if on != self.reduced_motion {
            self.reduced_motion = on;
            self.jump_to_targets();
            towers::settle(&mut self.state.towers);
            self.repopulate();
        }
    }

    /// Applies a sample. Repeats of the same `(generation, sequence)` are ignored, and a new
    /// generation drops all history first.
    pub fn observe(&mut self, snapshot: &SystemSnapshot, apps: &[AppUsage], metric: Metric) {
        let new_generation = match self.gate.admit(snapshot) {
            Admission::Repeat => return,
            Admission::Next => false,
            Admission::NewGeneration => true,
        };
        if new_generation {
            self.towers = Towers::default();
            self.state.towers.clear();
            self.targets = [0.0; 5];
        }
        self.state
            .psychosis
            .clone_from(self.evaluator.observe(snapshot));

        // Before the towers are rearranged, so the one that exits is still there.
        let running: std::collections::HashSet<_> = apps.iter().map(|a| a.key.as_str()).collect();
        for key in &snapshot.simulated_exits {
            if !running.contains(key.as_str()) {
                self.trigger_blackout(key);
            }
        }
        self.arrange(snapshot, apps, metric);

        let [ram, swap, temp, net, disk] = &mut self.targets;
        *ram = snapshot.ram_ratio();
        *swap = snapshot.swap_ratio();
        // An unavailable reading keeps the previous visual instead of dropping to zero.
        if let Some(t) = snapshot.thermal().filter(|t| t.celsius.is_finite()) {
            *temp = t.celsius;
        }
        if let Some(bytes) = total(snapshot.net_rx_bytes_per_sec, snapshot.net_tx_bytes_per_sec) {
            *net = bytes / 1e3;
        }
        if let Some(bytes) = total(
            snapshot.disk_read_bytes_per_sec,
            snapshot.disk_write_bytes_per_sec,
        ) {
            *disk = bytes / 1e6;
        }
        if new_generation || self.reduced_motion {
            self.jump_to_targets();
        }
        if new_generation && !self.reduced_motion {
            // The city switches its lights on when the first reading arrives.
            self.state.ram_ratio = 0.0;
        }

        self.particles.observe(snapshot);
        if !self.reduced_motion {
            self.particles.retune_spinners(&mut self.state);
        }
    }

    /// Gives the biggest `apps` by `metric` a tower. `apps` must belong to `snapshot`. Separate
    /// from [`Self::observe`], because the user can sort by another column between samples.
    pub fn arrange(&mut self, snapshot: &SystemSnapshot, apps: &[AppUsage], metric: Metric) {
        let is_spiking = |app: &AppUsage| {
            let mut members = app.members.iter();
            members.any(|&i| self.evaluator.is_spiking(&snapshot.processes[i].identity))
        };
        self.towers
            .observe(&mut self.state, snapshot, apps, metric, is_spiking);
        if self.reduced_motion {
            towers::settle(&mut self.state.towers);
        }
    }

    /// Steps animation by elapsed time. Never touches the EMA or any history.
    pub fn advance(&mut self, dt: Duration) {
        // Blackouts last a fixed real time, so they see the whole step.
        let before = self.unclamped.as_millis();
        self.unclamped += dt;
        let whole_ms = u16::try_from(self.unclamped.as_millis() - before).unwrap_or(u16::MAX);
        towers::advance_blackouts(&mut self.state.towers, whole_ms);
        let dt = dt.min(MAX_STEP);
        self.clock += dt;
        self.state.elapsed_ms = self.clock.as_millis() as u64;
        if self.reduced_motion {
            return;
        }
        let dt = dt.as_secs_f32();
        let remaining = (-dt / EASE_SECS).exp();
        for (value, target) in displayed(&mut self.state).into_iter().zip(self.targets) {
            *value = target + (*value - target) * remaining;
        }
        for tower in &mut self.state.towers {
            tower.height_px = tower.target_px + (tower.height_px - tower.target_px) * remaining;
        }
        self.particles.step(&mut self.state, dt);
    }

    /// The lights of a tower go out, once it is confirmed that its app has ended.
    pub fn trigger_blackout(&mut self, app_key: &str) {
        self.towers.trigger_blackout(&mut self.state, app_key);
    }

    pub fn state(&self) -> &CityState {
        &self.state
    }

    fn jump_to_targets(&mut self) {
        for (value, target) in displayed(&mut self.state).into_iter().zip(self.targets) {
            *value = target;
        }
    }

    fn repopulate(&mut self) {
        Particles::clear(&mut self.state);
        if !self.reduced_motion {
            self.particles.retune_spinners(&mut self.state);
            self.particles.step(&mut self.state, 0.0);
        }
    }
}

fn displayed(state: &mut CityState) -> [&mut f32; 5] {
    [
        &mut state.ram_ratio,
        &mut state.swap_ratio,
        &mut state.effective_temp_c,
        &mut state.net_kbps,
        &mut state.disk_mbps,
    ]
}

/// The sum of the readings that exist.
fn total(a: Option<u64>, b: Option<u64>) -> Option<f32> {
    (a.is_some() || b.is_some()).then(|| a.unwrap_or(0).saturating_add(b.unwrap_or(0)) as f32)
}
