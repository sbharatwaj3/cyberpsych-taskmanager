//! City physics and the Psychosis index. Agent 2.

mod particles;
mod psychosis;
mod skyline;

pub use psychosis::PsychosisEvaluator;

use crate::contracts::*;
use particles::Particles;
use skyline::Skyline;
use std::time::Duration;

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
    skyline: Skyline,
    particles: Particles,
    /// What [`displayed`] eases towards.
    targets: [f32; 5],
    clock: Duration,
    /// Like `clock`, but counts long steps in full.
    unclamped: Duration,
    reduced_motion: bool,
}

impl CitySimulation {
    /// Same seed and size, same skyline.
    pub fn new(seed: u64, width: u16, height: u16) -> Self {
        let mut state = CityState {
            width,
            height,
            ..CityState::default()
        };
        let mut skyline = Skyline::new(seed);
        skyline.rebuild(&mut state.buildings, width, height);
        Particles::reserve(&mut state);
        Self {
            state,
            gate: SampleGate::default(),
            evaluator: PsychosisEvaluator::default(),
            skyline,
            particles: Particles::new(seed),
            targets: [0.0; 5],
            clock: Duration::ZERO,
            unclamped: Duration::ZERO,
            reduced_motion: false,
        }
    }

    /// Rebuilds the skyline for a new canvas, keeping billboard assignments and blackouts.
    pub fn resize(&mut self, width: u16, height: u16) {
        if (width, height) == (self.state.width, self.state.height) {
            return;
        }
        self.state.width = width;
        self.state.height = height;
        self.skyline
            .rebuild(&mut self.state.buildings, width, height);
        self.repopulate();
    }

    /// No particles and no interpolation; values jump straight to the latest sample.
    pub fn set_reduced_motion(&mut self, on: bool) {
        if on != self.reduced_motion {
            self.reduced_motion = on;
            self.jump_to_targets();
            self.repopulate();
        }
    }

    /// Applies a sample. Repeats of the same `(generation, sequence)` are ignored, and a new
    /// generation drops all history first.
    pub fn observe(&mut self, snapshot: &SystemSnapshot) {
        let new_generation = match self.gate.admit(snapshot) {
            Admission::Repeat => return,
            Admission::Next => false,
            Admission::NewGeneration => true,
        };
        if new_generation {
            self.skyline.clear(&mut self.state.buildings);
            self.targets = [0.0; 5];
        }
        self.state
            .psychosis
            .clone_from(self.evaluator.observe(snapshot));

        // Before the signs are rearranged, so the exiting one is still on its slot.
        for identity in &snapshot.simulated_exits {
            self.trigger_blackout(identity);
        }
        self.skyline.observe(
            &mut self.state.buildings,
            snapshot.top_processes(),
            |identity| self.evaluator.is_spiking(identity),
        );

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

        self.particles.observe(snapshot);
        if !self.reduced_motion {
            self.particles.retune_spinners(&mut self.state);
        }
    }

    /// Steps animation by elapsed time. Never touches the EMA or any history.
    pub fn advance(&mut self, dt: Duration) {
        // Blackouts last a fixed real time, so they see the whole step.
        let before = self.unclamped.as_millis();
        self.unclamped += dt;
        let whole_ms = u16::try_from(self.unclamped.as_millis() - before).unwrap_or(u16::MAX);
        skyline::advance_blackouts(&mut self.state.buildings, whole_ms);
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
        self.particles.step(&mut self.state, dt);
    }

    /// Starts the rooftop blackout for a process whose exit was confirmed. Idempotent while
    /// one is already running for that identity.
    pub fn trigger_blackout(&mut self, identity: &ProcessIdentity) {
        self.skyline
            .trigger_blackout(&mut self.state.buildings, identity);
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
