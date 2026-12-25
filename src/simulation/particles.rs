//! Traffic, rain and shuttles.

use crate::contracts::*;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

const MAX_SPINNERS: usize = 48;
const MAX_RAIN: usize = 400;
const MAX_SHUTTLES: usize = 12;
/// Core loads at which another spinner joins, hottest first so the cap drops idle cores.
const SPINNER_LOADS: [f32; 3] = [HOT_LOAD, 40.0, 5.0];
const HOT_LOAD: f32 = 80.0;
/// Throughput at which rain and shuttles stop growing.
const FULL_NET_KBPS: f32 = 50_000.0;
const FULL_DISK_MBPS: f32 = 2_000.0;

pub(super) struct Particles {
    rng: ChaCha8Rng,
    cores: Vec<f32>,
    write_share: f32,
}

impl Particles {
    pub(super) fn new(seed: u64) -> Self {
        Self {
            rng: ChaCha8Rng::seed_from_u64(seed),
            cores: Vec::new(),
            write_share: 0.5,
        }
    }

    /// Reserves the caps up front so frames never allocate.
    pub(super) fn reserve(city: &mut CityState) {
        city.spinners.reserve_exact(MAX_SPINNERS);
        city.rain.reserve_exact(MAX_RAIN);
        city.shuttles.reserve_exact(MAX_SHUTTLES);
    }

    pub(super) fn clear(city: &mut CityState) {
        city.spinners.clear();
        city.rain.clear();
        city.shuttles.clear();
    }

    pub(super) fn observe(&mut self, snapshot: &SystemSnapshot) {
        self.cores.clone_from(&snapshot.cpu_per_core);
        if let (Some(read), Some(write)) = (
            snapshot.disk_read_bytes_per_sec,
            snapshot.disk_write_bytes_per_sec,
        ) {
            let total = read as f64 + write as f64;
            if total > 0.0 {
                self.write_share = (write as f64 / total) as f32;
            }
        }
    }

    /// Matches the spinners to the core loads, leaving those that still belong where they are.
    pub(super) fn retune_spinners(&mut self, city: &mut CityState) {
        let area = usize::from(city.width) * usize::from(city.height);
        let mut room = MAX_SPINNERS.min(area.div_ceil(40));
        let mut wanted = vec![0_u8; self.cores.len()];
        for threshold in SPINNER_LOADS {
            for (count, load) in wanted.iter_mut().zip(&self.cores) {
                if *load >= threshold && room > 0 {
                    *count += 1;
                    room -= 1;
                }
            }
        }
        city.spinners.retain(|s| {
            let count = wanted.get_mut(s.core_index).filter(|c| **c > 0);
            count.map(|c| *c -= 1).is_some()
        });
        let lanes = (city.height * 3 / 5).max(1);
        for (core_index, count) in wanted.into_iter().enumerate() {
            for _ in 0..count {
                city.spinners.push(TrafficSpinner {
                    x: self.rng.gen_range(0.0..f32::from(city.width)),
                    y_px: self.rng.gen_range(0..lanes) * 2 + 1,
                    speed: 0.0,
                    trail_len: 0,
                    core_index,
                    hot: false,
                });
            }
        }
        for s in &mut city.spinners {
            let load = self.cores[s.core_index].min(100.0);
            let lane = s.y_px / 2;
            // One direction per lane, and lanes differ a little in pace.
            let direction = if lane % 2 == 0 { 1.0 } else { -1.0 };
            s.speed = direction * (8.0 + 0.26 * load) * (1.0 + 0.1 * f32::from(lane % 4));
            s.trail_len = 3 + (load / 20.0) as u8;
            s.hot = load >= HOT_LOAD;
        }
    }

    /// Moves everything by `dt` seconds and matches rain and shuttles to the displayed rates.
    pub(super) fn step(&mut self, city: &mut CityState, dt: f32) {
        if city.width == 0 || city.height == 0 {
            return;
        }
        let (width, height) = (f32::from(city.width), f32::from(city.height));
        for s in &mut city.spinners {
            s.x = wrap(s.x + s.speed * dt, width);
        }

        let net = log_scale(city.net_kbps, FULL_NET_KBPS);
        let drops = (width * height * (0.008 + 0.05 * net)).ceil() as usize;
        let drops = drops.min(MAX_RAIN);
        let slant = 0.1 + 0.8 * net;
        for r in &mut city.rain {
            r.slant = slant;
            r.x += r.speed * slant * dt;
            r.y += r.speed * dt;
            if r.y >= height {
                // A golden-ratio hop hides the loop without a random draw per frame.
                r.x += width * 0.618;
            }
            r.x = wrap(r.x, width);
            r.y = wrap(r.y, height);
        }
        city.rain.truncate(drops);
        while city.rain.len() < drops {
            city.rain.push(RainDrop {
                x: self.rng.gen_range(0.0..width),
                y: self.rng.gen_range(0.0..height),
                speed: self.rng.gen_range(12.0..24.0),
                slant,
            });
        }

        for s in &mut city.shuttles {
            s.x = wrap(s.x + s.speed * dt, width);
        }
        let disk = log_scale(city.disk_mbps, FULL_DISK_MBPS);
        let shuttles = (MAX_SHUTTLES as f32 * disk).round() as usize;
        let shuttles = shuttles.min(usize::from(city.width).div_ceil(8));
        let writes = (shuttles as f32 * self.write_share).round() as usize;
        for (is_write, wanted) in [(false, shuttles - writes), (true, writes)] {
            let present = city.shuttles.iter().filter(|s| s.is_write == is_write);
            let present = present.count();
            let mut surplus = present.saturating_sub(wanted);
            city.shuttles.retain(|s| {
                let drop = s.is_write == is_write && surplus > 0;
                surplus -= usize::from(drop);
                !drop
            });
            for _ in present..wanted {
                city.shuttles.push(StreetShuttle {
                    x: self.rng.gen_range(0.0..width),
                    speed: self.rng.gen_range(16.0..34.0),
                    width: self.rng.gen_range(4..=8).min(city.width.min(8) as u8),
                    is_write,
                });
            }
        }
    }
}

/// 0..=1, logarithmic, reaching 1 at `full`.
fn log_scale(value: f32, full: f32) -> f32 {
    (value.ln_1p() / full.ln_1p()).clamp(0.0, 1.0)
}

/// Into `0.0..limit`. `rem_euclid` alone can round up to `limit` itself.
fn wrap(value: f32, limit: f32) -> f32 {
    let wrapped = value.rem_euclid(limit);
    if wrapped < limit { wrapped } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use crate::contracts::*;
    use crate::simulation::CitySimulation;
    use std::time::Duration;

    fn feed(sim: &mut CitySimulation, s: &SystemSnapshot) {
        sim.observe(s, &group_apps(s), Metric::Cpu);
    }

    fn frame() -> Duration {
        Duration::from_millis(50)
    }

    /// A settled city after one edited sample.
    fn city(w: u16, h: u16, edit: impl Fn(&mut SystemSnapshot)) -> CityState {
        let mut sim = CitySimulation::new(5, w, h);
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, 0);
        edit(&mut s);
        feed(&mut sim, &s);
        sim.advance(frame());
        sim.state().clone()
    }

    fn cores(load: f32, count: usize) -> CityState {
        city(158, 43, |s| s.cpu_per_core = vec![load; count])
    }

    fn mean_speed(c: &CityState) -> f32 {
        c.spinners.iter().map(|s| s.speed.abs()).sum::<f32>() / c.spinners.len() as f32
    }

    #[test]
    fn spinners_follow_the_core_load() {
        let (idle, mid, high) = (cores(0.0, 8), cores(30.0, 8), cores(90.0, 8));
        assert!(idle.spinners.is_empty());
        assert!(!mid.spinners.is_empty() && mid.spinners.len() < high.spinners.len());
        assert!(mean_speed(&mid) < mean_speed(&high));
        assert!(mid.spinners.iter().all(|s| !s.hot));
        assert!(cores(80.0, 1).spinners.iter().all(|s| s.hot));
        assert!(cores(79.9, 1).spinners.iter().all(|s| !s.hot));
        assert!(cores(100.0, 0).spinners.is_empty(), "warm-up has no cores");
    }

    #[test]
    fn many_cores_stay_within_the_cap_and_hot_ones_come_first() {
        let c = city(158, 43, |s| {
            s.cpu_per_core = vec![20.0; 128];
            s.cpu_per_core[127] = 100.0;
        });
        assert_eq!(c.spinners.len(), 48);
        assert!(c.spinners.iter().any(|s| s.core_index == 127 && s.hot));
    }

    #[test]
    fn a_core_change_keeps_the_other_spinners() {
        let mut sim = CitySimulation::new(5, 158, 43);
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, 0);
        s.cpu_per_core = vec![30.0; 4];
        feed(&mut sim, &s);
        let before = sim.state().spinners.clone();
        s.sample_sequence = 1;
        s.cpu_per_core[0] = 90.0;
        feed(&mut sim, &s);
        let kept = &sim.state().spinners;
        assert!(kept.len() > before.len());
        for old in &before {
            assert!(kept.iter().any(|k| (k.x, k.y_px) == (old.x, old.y_px)));
        }
    }

    fn net(w: u16, h: u16, kb: Option<u64>) -> CityState {
        city(w, h, |s| {
            s.net_rx_bytes_per_sec = kb.map(|k| k * 1000);
            s.net_tx_bytes_per_sec = None;
        })
    }

    #[test]
    fn rain_follows_the_network_on_a_log_scale() {
        let steps = [0, 10, 1_000, 100_000].map(|kb| net(98, 30, Some(kb)));
        for pair in steps.windows(2) {
            assert!(pair[0].rain.len() < pair[1].rain.len());
            assert!(pair[0].rain[0].slant < pair[1].rain[0].slant);
        }
        assert!(!steps[0].rain.is_empty(), "ambient rain");
        assert_eq!(net(98, 30, None).rain.len(), steps[0].rain.len());
        assert!(net(60, 13, Some(1_000)).rain.len() < steps[2].rain.len());
        assert_eq!(net(300, 100, Some(1_000_000)).rain.len(), 400);
    }

    #[test]
    fn shuttles_follow_the_disk_and_split_by_direction() {
        let disk = |read_mb: u64, write_mb: u64| {
            let c = city(158, 43, |s| {
                s.disk_read_bytes_per_sec = Some(read_mb * 1_000_000);
                s.disk_write_bytes_per_sec = Some(write_mb * 1_000_000);
            });
            let writes = c.shuttles.iter().filter(|s| s.is_write).count();
            (c.shuttles.len() - writes, writes)
        };
        assert_eq!(disk(0, 0), (0, 0));
        assert_eq!(disk(50, 0).1, 0);
        assert_eq!(disk(0, 50).0, 0);
        let (reads, writes) = disk(300, 100);
        assert!(reads > writes && writes > 0, "{reads} {writes}");
        assert!(disk(4, 0).0 < disk(100, 0).0);
        assert_eq!(disk(50_000, 0), (12, 0));
    }

    /// Distance each drop falls during one second of `steps` equal frames.
    fn fall(steps: u32) -> Vec<f32> {
        let mut sim = CitySimulation::new(9, 98, 30);
        feed(&mut sim, &fixtures::snapshot(SourceKind::Demo, 1, 0));
        sim.advance(Duration::ZERO);
        let ys = |sim: &CitySimulation| sim.state().rain.iter().map(|r| r.y).collect::<Vec<_>>();
        let mut last = ys(&sim);
        let mut total = vec![0.0; last.len()];
        for _ in 0..steps {
            sim.advance(Duration::from_secs(1) / steps);
            let now = ys(&sim);
            for ((t, a), b) in total.iter_mut().zip(&last).zip(&now) {
                *t += (b - a).rem_euclid(30.0);
            }
            last = now;
        }
        total
    }

    #[test]
    fn rain_falls_the_same_distance_at_15_and_60_fps() {
        let (slow, fast) = (fall(15), fall(60));
        assert!(!slow.is_empty() && slow.len() == fast.len());
        for (a, b) in slow.iter().zip(&fast) {
            assert!(*a > 5.0 && (a - b).abs() / a < 0.01, "{a} vs {b}");
        }
    }

    #[test]
    fn a_long_gap_is_skipped_not_replayed() {
        let build = || {
            let mut sim = CitySimulation::new(9, 98, 30);
            feed(&mut sim, &fixtures::snapshot(SourceKind::Demo, 1, 0));
            sim
        };
        let (mut slept, mut normal) = (build(), build());
        slept.advance(Duration::from_secs(3600));
        normal.advance(Duration::from_millis(100));
        assert_eq!(slept.state(), normal.state());
        assert_eq!(slept.state().elapsed_ms, 100);
    }

    #[test]
    fn the_clock_does_not_lose_fractions_of_a_millisecond() {
        let mut sim = CitySimulation::new(9, 98, 30);
        for _ in 0..600 {
            sim.advance(Duration::from_micros(16_667));
        }
        assert_eq!(sim.state().elapsed_ms, 10_000);
    }

    #[test]
    fn everything_stays_in_range_at_every_size() {
        let mut storm = fixtures::overload_snapshot(SourceKind::Demo, 1, 0);
        storm.net_rx_bytes_per_sec = Some(u64::MAX);
        storm.net_tx_bytes_per_sec = Some(u64::MAX);
        storm.disk_read_bytes_per_sec = Some(u64::MAX);
        storm.disk_write_bytes_per_sec = Some(u64::MAX);
        let mut sim = CitySimulation::new(2, 300, 100);
        for (w, h) in [
            (300, 100),
            (1, 1),
            (0, 0),
            (5, 0),
            (0, 5),
            (2, 3),
            (78, 19),
            (300, 100),
            (60, 13),
        ] {
            storm.sample_sequence += 1;
            feed(&mut sim, &storm);
            sim.resize(w, h);
            for i in 0..60 {
                let c = sim.state();
                let (fw, fh) = (f32::from(w), f32::from(h));
                assert_eq!((c.width, c.height), (w, h));
                assert!(c.rain.len() <= 400 && c.spinners.len() <= 48);
                assert!(c.shuttles.len() <= 12);
                let xs = c.rain.iter().map(|r| r.x);
                let xs = xs.chain(c.spinners.iter().map(|s| s.x));
                for x in xs.chain(c.shuttles.iter().map(|s| s.x)) {
                    assert!((0.0..fw).contains(&x), "{w}x{h} frame {i}: x {x}");
                }
                assert!(c.rain.iter().all(|r| (0.0..fh).contains(&r.y)));
                assert!(c.spinners.iter().all(|s| s.y_px < 2 * h));
                assert!(c.shuttles.iter().all(|s| u16::from(s.width) <= w));
                sim.advance(Duration::from_millis(66));
            }
        }
    }

    #[test]
    fn frames_do_not_reallocate() {
        let mut sim = CitySimulation::new(2, 300, 100);
        let buffers = |c: &CityState| (c.rain.as_ptr(), c.spinners.as_ptr(), c.shuttles.as_ptr());
        let before = buffers(sim.state());
        for i in 0..20 {
            let s = if i % 2 == 0 {
                fixtures::overload_snapshot(SourceKind::Demo, 1, i)
            } else {
                fixtures::snapshot(SourceKind::Demo, 1, i)
            };
            feed(&mut sim, &s);
            for _ in 0..20 {
                sim.advance(frame());
            }
        }
        assert_eq!(buffers(sim.state()), before);
        let c = sim.state();
        assert!(!c.rain.is_empty() && !c.spinners.is_empty() && !c.shuttles.is_empty());
    }

    fn values(c: &CityState) -> [f32; 5] {
        [
            c.ram_ratio,
            c.swap_ratio,
            c.effective_temp_c,
            c.net_kbps,
            c.disk_mbps,
        ]
    }

    #[test]
    fn displayed_values_ease_towards_the_newest_sample() {
        let mut sim = CitySimulation::new(5, 98, 30);
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, 0);
        feed(&mut sim, &s);
        assert_eq!(values(sim.state()), [0.0, 0.125, 61.0, 970.0, 16.0]);
        for _ in 0..200 {
            sim.advance(frame());
        }
        assert!(
            (sim.state().ram_ratio - 0.5625).abs() < 1e-4,
            "lights came on"
        );
        s.sample_sequence = 1;
        s.ram_used_bytes = s.ram_total_bytes;
        s.gpu.as_mut().unwrap().temp_celsius = Some(91.0);
        feed(&mut sim, &s);
        assert!(sim.state().ram_ratio < 0.57, "no jump on a sample");
        let mut last = sim.state().ram_ratio;
        for _ in 0..20 {
            sim.advance(frame());
            let now = sim.state().ram_ratio;
            assert!(now > last && now <= 1.0);
            last = now;
        }
        assert!(last > 0.97, "{last}");
        assert!((sim.state().effective_temp_c - 91.0).abs() < 1.5);
    }

    #[test]
    fn an_unavailable_reading_holds_the_last_visual_value() {
        let mut sim = CitySimulation::new(5, 98, 30);
        feed(&mut sim, &fixtures::snapshot(SourceKind::Demo, 1, 0));
        let mut gap = fixtures::warmup_snapshot(1);
        gap.sample_sequence = 1;
        feed(&mut sim, &gap);
        for _ in 0..40 {
            sim.advance(frame());
        }
        let v = values(sim.state());
        assert_eq!(v[2..], [61.0, 970.0, 16.0]);
    }

    #[test]
    fn reduced_motion_has_no_particles_and_no_easing() {
        let mut sim = CitySimulation::new(5, 98, 30);
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, 0);
        feed(&mut sim, &s);
        sim.advance(frame());
        assert!(!sim.state().rain.is_empty());
        sim.set_reduced_motion(true);
        s.sample_sequence = 1;
        s.ram_used_bytes = s.ram_total_bytes;
        feed(&mut sim, &s);
        assert_eq!(sim.state().ram_ratio, 1.0);
        sim.advance(frame());
        sim.resize(120, 40);
        let c = sim.state();
        assert!(c.rain.is_empty() && c.spinners.is_empty() && c.shuttles.is_empty());
        assert_eq!(c.elapsed_ms, 100, "the clock still runs");
        sim.set_reduced_motion(false);
        let c = sim.state();
        assert!(!c.rain.is_empty() && !c.spinners.is_empty() && !c.shuttles.is_empty());
    }
}
