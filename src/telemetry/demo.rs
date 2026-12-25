use crate::contracts::*;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::sync::PoisonError;

/// One sample is one demo second, so pausing the demo clock means not calling `sample`.
pub const DEMO_CYCLE_SECS: u64 = 45;
/// The culprit exits by itself here unless the user flatlined it earlier.
const COLLAPSE_SEC: u64 = 39;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
const CORES: u16 = 16;
const RAM_TOTAL: u64 = 32 * GIB;
const SWAP_TOTAL: u64 = 8 * GIB;
const SYSTEM_RAM: u64 = GIB;
const IDLE_TEMP: f32 = 40.0;
const PEAK_TEMP: f32 = 92.0;
/// Culprit CPU at which temperature, network, swap and GPU effects reach their maximum.
const FULL_LOAD_CPU: f32 = 1200.0;

const CULPRIT: &str = "RED_CIRCUIT.EXE";

/// `(second, value)` keyframes for the culprit. The CPU slope must stay above 13.4 points per
/// second: that keeps the spike term (rise over the mean of five samples, saturating at 40)
/// full, and NeuralOverload cannot be sustained without it.
const CULPRIT_CPU: [(f32, f32); 5] = [
    (3.0, 2.0),
    (10.0, 340.0),
    (17.0, 780.0),
    (27.0, 1120.0),
    (38.0, 1420.0),
];
const CULPRIT_MEMORY_MIB: [(f32, f32); 5] = [
    (3.0, 400.0),
    (10.0, 13_000.0),
    (17.0, 20_500.0),
    (27.0, 25_000.0),
    (38.0, 26_500.0),
];

/// `(name, CPU percent, memory MiB, disk KiB/s)` of everything that idles through the cycle.
const BYSTANDERS: [(&str, f32, u64, u64); 19] = [
    ("RUSTC", 38.0, 620, 900),
    ("CHROME", 17.0, 900, 160),
    ("NEURAL_SYNC", 11.0, 340, 40),
    ("OBS_ENC", 8.0, 260, 320),
    ("RELAY_DAEMON", 6.0, 90, 12),
    ("CYBERDECK_NET", 5.0, 110, 8),
    ("DOCKERD", 3.5, 180, 60),
    ("ICE_WALL", 1.5, 48, 4),
    ("GHOST_INDEXER", 1.2, 72, 30),
    ("AUDIO_MESH", 1.0, 36, 0),
    ("NIGHTCLOCK", 0.4, 12, 0),
    ("OPTIC_DRIVER", 0.8, 40, 0),
    ("HOLO_COMPOSITOR", 2.0, 150, 2),
    ("SYNAPSE_CACHE", 0.6, 96, 16),
    ("PATCHWORK_UPD", 0.3, 28, 6),
    ("DREAMFEED_SVC", 0.7, 64, 2),
    ("SUBNET_WATCH", 0.5, 20, 1),
    ("DAEMON_HOST", 0.4, 24, 0),
    ("LOG_SCRIBE", 0.2, 14, 10),
];

/// Linear interpolation, constant outside the keyframes.
fn keyframe(frames: &[(f32, f32)], at: f32) -> f32 {
    let next = frames.partition_point(|f| f.0 <= at);
    let next = next.clamp(1, frames.len() - 1);
    let ((t0, v0), (t1, v1)) = (frames[next - 1], frames[next]);
    v0 + (v1 - v0) * ((at - t0) / (t1 - t0)).clamp(0.0, 1.0)
}

pub struct DemoStressTelemetrySource {
    rng: ChaCha8Rng,
    base_generation: u64,
    kills: DemoKillSwitch,
    /// Samples taken so far, which is also the demo time in seconds.
    tick: u64,
    gpu_temp: f32,
}

impl DemoStressTelemetrySource {
    /// Cycle `n` (from 0) reports `base_generation + n` and restarts its sequence at 0.
    pub fn new(seed: u64, base_generation: u64, kills: DemoKillSwitch) -> Self {
        Self {
            rng: ChaCha8Rng::seed_from_u64(seed),
            base_generation,
            kills,
            tick: 0,
            gpu_temp: IDLE_TEMP,
        }
    }

    /// Draws jitter for every cast member, dead or alive, so that a kill never changes the
    /// readings of the others.
    fn cast(&mut self, generation: u64, second: u64) -> Vec<ProcessSample> {
        let t = second as f32;
        let culprit = (
            CULPRIT,
            keyframe(&CULPRIT_CPU, t),
            keyframe(&CULPRIT_MEMORY_MIB, t) as u64,
            (keyframe(&CULPRIT_CPU, t) * 160.0) as u64,
        );
        std::iter::once(culprit)
            .chain(BYSTANDERS)
            .zip(4200..)
            .map(|((name, cpu, memory_mib, disk_kib), pid)| ProcessSample {
                gpu_percent: Some(match name {
                    CULPRIT => (cpu / FULL_LOAD_CPU * 88.0).min(88.0),
                    "HOLO_COMPOSITOR" => 2.5,
                    "OBS_ENC" => 1.8,
                    _ => 0.0,
                }),
                identity: ProcessIdentity {
                    source: SourceKind::Demo,
                    pid,
                    creation_id: Some(generation),
                    owner_id: Some("demo".into()),
                },
                name: name.into(),
                title: None,
                cpu_percent: Some(cpu + self.rng.gen_range(-1.0..=1.0) * (cpu * 0.08).min(3.0)),
                memory_bytes: memory_mib * MIB,
                disk_read_bytes_per_sec: Some(disk_kib * 1024),
                disk_write_bytes_per_sec: Some(disk_kib * 1024 * 2 / 5),
                exe_path: Some(format!("/demo/bin/{name}")),
            })
            .collect()
    }
}

impl TelemetrySource for DemoStressTelemetrySource {
    fn sample(&mut self) -> Option<SystemSnapshot> {
        let second = self.tick % DEMO_CYCLE_SECS;
        let generation = self.base_generation + self.tick / DEMO_CYCLE_SECS;
        let timestamp_ms = self.tick * 1000;
        self.tick += 1;

        let mut processes = self.cast(generation, second);
        {
            let mut kills = self.kills.lock().unwrap_or_else(PoisonError::into_inner);
            if second == 0 {
                kills.clear();
                self.gpu_temp = IDLE_TEMP;
            }
            processes.retain(|p| !kills.contains(&p.identity));
        }
        let mut simulated_exits = Vec::new();
        if second >= COLLAPSE_SEC
            && let Some(i) = processes.iter().position(|p| p.name == CULPRIT)
        {
            let culprit = processes.remove(i);
            if second == COLLAPSE_SEC {
                simulated_exits.push(app_key(&culprit));
            }
        }

        let sum =
            |field: fn(&ProcessSample) -> Option<u64>| processes.iter().filter_map(field).sum();
        let ram_used_bytes = SYSTEM_RAM + sum(|p| Some(p.memory_bytes));
        let disk_read = sum(|p| p.disk_read_bytes_per_sec);
        let disk_write = sum(|p| p.disk_write_bytes_per_sec);
        let cpu_sum: f32 = processes.iter().filter_map(|p| p.cpu_percent).sum();
        let culprit_cpu = processes.iter().find(|p| p.name == CULPRIT);
        let culprit_cpu = culprit_cpu.and_then(|p| p.cpu_percent).unwrap_or(0.0);

        let load = (culprit_cpu / FULL_LOAD_CPU).clamp(0.0, 1.0);
        let target_temp = IDLE_TEMP + load * (PEAK_TEMP - IDLE_TEMP);
        self.gpu_temp += (target_temp - self.gpu_temp) * 0.5;
        let scaled = |max: u64, by: f32| (max as f64 * f64::from(by)) as u64;

        sort_by_rank(&mut processes, RAM_TOTAL);
        Some(SystemSnapshot {
            source: SourceKind::Demo,
            timestamp_ms,
            source_generation: generation,
            sample_sequence: second,
            cpu_total_percent: Some((cpu_sum / f32::from(CORES)).clamp(0.0, 100.0)),
            // Load fills one core after another, so hot cores appear gradually.
            cpu_per_core: (0..CORES)
                .map(|core| {
                    let share = (cpu_sum - f32::from(core) * 100.0).clamp(2.0, 97.0);
                    share + self.rng.gen_range(-2.0..=2.0)
                })
                .collect(),
            ram_used_bytes,
            ram_total_bytes: RAM_TOTAL,
            swap_used_bytes: 200 * MIB + scaled(5 * GIB, load * load),
            swap_total_bytes: SWAP_TOTAL,
            net_rx_bytes_per_sec: Some(90_000 + scaled(14_000_000, load)),
            net_tx_bytes_per_sec: Some(24_000 + scaled(3_000_000, load)),
            disk_read_bytes_per_sec: Some(disk_read),
            disk_write_bytes_per_sec: Some(disk_write),
            gpu: Some(GpuMetrics {
                name: "NEON GT (SIM)".into(),
                temp_celsius: Some(self.gpu_temp),
                utilization_percent: Some(4.0 + load * 94.0),
                vram_bytes: Some((GIB + scaled(10 * GIB, load), 12 * GIB)),
            }),
            sensor_celsius: None,
            processes,
            simulated_exits,
        })
    }

    fn source_name(&self) -> &'static str {
        "Demo (simulated)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};

    const CYCLE: usize = DEMO_CYCLE_SECS as usize;

    fn demo(seed: u64) -> (DemoStressTelemetrySource, DemoKillSwitch) {
        let kills = DemoKillSwitch::default();
        (
            DemoStressTelemetrySource::new(seed, 100, kills.clone()),
            kills,
        )
    }

    fn named(s: &SystemSnapshot, name: &str) -> Option<ProcessIdentity> {
        let p = s.processes.iter().find(|p| p.name == name)?;
        Some(p.identity.clone())
    }

    /// Runs one cycle, killing `target` right after second `at` was sampled.
    fn cycle_with_kill(
        source: &mut DemoStressTelemetrySource,
        kills: &DemoKillSwitch,
        target: &str,
        at: usize,
    ) -> Vec<SystemSnapshot> {
        (0..CYCLE)
            .map(|second| {
                let s = source.sample().unwrap();
                if second == at {
                    let id = named(&s, target).expect("target is running");
                    kills.lock().unwrap().insert(id);
                }
                s
            })
            .collect()
    }

    /// Independent restatement of spec 2.2 and 2.4: `(index, tier)` per sample.
    fn evaluate(samples: &[SystemSnapshot]) -> Vec<(f32, usize)> {
        let mut histories: HashMap<ProcessIdentity, VecDeque<f32>> = HashMap::new();
        let mut index = None;
        let mut tier = 0;
        let mut out = Vec::new();
        for s in samples {
            let mut spike = 0.0f32;
            for p in &s.processes {
                let cpu = p.cpu_percent.unwrap_or(0.0);
                let history = histories.entry(p.identity.clone()).or_default();
                if history.len() == 5 {
                    spike = spike.max(cpu - history.iter().sum::<f32>() / 5.0);
                    history.pop_front();
                }
                history.push_back(cpu);
            }
            let cpu = s.cpu_total_percent.unwrap_or(0.0) / 100.0;
            let thermal = s.thermal().map_or(0.0, |t| (t.celsius - 45.0) / 40.0);
            let raw = 0.30 * cpu.clamp(0.0, 1.0)
                + 0.30 * s.ram_ratio()
                + 0.25 * thermal.clamp(0.0, 1.0)
                + 0.15 * (spike / 40.0).clamp(0.0, 1.0);
            let now = index.map_or(raw, |i: f32| i + 0.22 * (raw - i));
            index = Some(now);
            while tier < 3 && now >= [0.35, 0.65, 0.85][tier] {
                tier += 1;
            }
            while tier > 0 && now < [0.31, 0.61, 0.81][tier - 1] {
                tier -= 1;
            }
            out.push((now, tier));
        }
        out
    }

    #[test]
    fn same_seed_repeats_exactly_across_two_cycles() {
        let (mut a, _) = demo(7);
        let (mut b, _) = demo(7);
        for i in 0..90 {
            let s = a.sample().unwrap();
            assert_eq!(s, b.sample().unwrap(), "sample {i}");
            assert_eq!(s.source_generation, 100 + i / DEMO_CYCLE_SECS);
            assert_eq!(s.sample_sequence, i % DEMO_CYCLE_SECS);
            assert_eq!(s.timestamp_ms, i * 1000);
        }
        assert_ne!(demo(1).0.sample().unwrap(), demo(2).0.sample().unwrap());
    }

    #[test]
    fn ramp_enters_each_tier_in_its_window_and_recovers() {
        for seed in 0..64 {
            let (mut source, _) = demo(seed);
            for cycle in 0..2 {
                let samples: Vec<_> = (0..CYCLE).map(|_| source.sample().unwrap()).collect();
                let track = evaluate(&samples);
                let entry = |tier| track.iter().position(|t| t.1 >= tier);
                let context = format!("seed {seed} cycle {cycle}: {track:?}");
                for (tier, window) in [(1, 8..=13), (2, 18..=23), (3, 28..=34)] {
                    let second = entry(tier).expect(&context);
                    assert!(
                        window.contains(&second),
                        "tier {tier} at {second}, {context}"
                    );
                }
                let monotonic = track[..39].windows(2).all(|w| w[0].1 <= w[1].1);
                assert!(monotonic, "{context}");
                assert_eq!(track[38].1, 3, "{context}");
                assert!(track[44].0 < 0.31 && track[44].1 == 0, "{context}");
            }
        }
    }

    #[test]
    fn culprit_exits_once_at_second_39() {
        let (mut source, _) = demo(3);
        let samples: Vec<_> = (0..CYCLE).map(|_| source.sample().unwrap()).collect();
        let culprit = CULPRIT.to_lowercase().replace(".exe", "");
        for (second, s) in samples.iter().enumerate() {
            assert_eq!(named(s, CULPRIT).is_some(), second < 39, "second {second}");
            let expected: &[_] = if second == 39 {
                std::slice::from_ref(&culprit)
            } else {
                &[]
            };
            assert_eq!(s.simulated_exits, expected, "second {second}");
        }
        let cpu = |i: usize| samples[i].cpu_total_percent.unwrap();
        assert!(cpu(38) > 80.0 && cpu(39) < 15.0);
    }

    #[test]
    fn early_flatline_recovers_and_the_next_cycle_restores_everyone() {
        for seed in 0..16 {
            let (mut source, kills) = demo(seed);
            let samples = cycle_with_kill(&mut source, &kills, CULPRIT, 30);
            assert!(named(&samples[30], CULPRIT).is_some());
            assert!(samples[31..].iter().all(|s| named(s, CULPRIT).is_none()));
            assert!(samples.iter().all(|s| s.simulated_exits.is_empty()));
            assert_eq!(evaluate(&samples)[44].1, 0);

            let next = source.sample().unwrap();
            assert!(kills.lock().unwrap().is_empty());
            assert_eq!(next.processes.len(), samples[0].processes.len());
            assert_ne!(named(&next, CULPRIT), named(&samples[0], CULPRIT));
        }
    }

    #[test]
    fn killing_a_bystander_removes_only_that_process() {
        let (mut plain, _) = demo(5);
        let (mut source, kills) = demo(5);
        let samples = cycle_with_kill(&mut source, &kills, "DOCKERD", 12);
        for (second, s) in samples.iter().enumerate() {
            let mut expected = plain.sample().unwrap().processes;
            if second > 12 {
                expected.retain(|p| p.name != "DOCKERD");
            }
            assert_eq!(s.processes, expected, "second {second}");
            assert_eq!(s.simulated_exits.len(), usize::from(second == 39));
        }
    }

    #[test]
    fn cast_is_synthetic_and_sensors_ramp() {
        let (mut source, _) = demo(9);
        let samples: Vec<_> = (0..CYCLE).map(|_| source.sample().unwrap()).collect();
        for name in [
            "RED_CIRCUIT.EXE",
            "NEURAL_SYNC",
            "RELAY_DAEMON",
            "RUSTC",
            "CHROME",
            "CYBERDECK_NET",
            "DOCKERD",
            "OBS_ENC",
        ] {
            assert!(named(&samples[0], name).is_some(), "{name}");
        }
        assert_eq!(samples[0].processes.len(), 20);
        for s in &samples {
            let mut ranked = s.processes.clone();
            sort_by_rank(&mut ranked, s.ram_total_bytes);
            assert_eq!(ranked, s.processes);
            assert!(s.processes.iter().all(|p| {
                p.identity.source == SourceKind::Demo
                    && p.identity.creation_id == Some(s.source_generation)
            }));
            assert!(s.cpu_per_core.iter().all(|c| (0.0..=100.0).contains(c)));
            assert!((0.0..=100.0).contains(&s.cpu_total_percent.unwrap()));
            assert!(s.ram_used_bytes <= s.ram_total_bytes);
        }
        let grows = |what: &str, value: &dyn Fn(&SystemSnapshot) -> f64| {
            assert!(
                value(&samples[38]) > value(&samples[2]) * 1.5,
                "{what} does not ramp"
            );
        };
        grows("temperature", &|s| {
            s.gpu.as_ref().unwrap().temp_celsius.unwrap().into()
        });
        grows("network", &|s| s.net_rx_bytes_per_sec.unwrap() as f64);
        grows("disk", &|s| s.disk_write_bytes_per_sec.unwrap() as f64);
        grows("swap", &|s| s.swap_ratio().into());
    }
}
