//! Procedural skyline and billboard placement.

use crate::contracts::*;
use rand::seq::SliceRandom;
use rand::{Rng, RngCore, SeedableRng};
use rand_chacha::ChaCha8Rng;

const HOST_WIDTH: (u16, u16) = (10, 14);
const INFILL_WIDTH: (u16, u16) = (6, 14);
const GAP: (u16, u16) = (1, 2);
const COLUMNS_PER_SLOT: u16 = 15;
/// Two rows above every host roof, for the sign.
const SIGN_CLEARANCE_PX: u32 = 4;
/// Seven rows: the roof shows above the six-row optic drawer.
const DRAWER_CLEAR_PX: u32 = 14;

/// Places billboards on the host buildings. The buildings hold the current assignments.
pub(super) struct Skyline {
    seed: u64,
    /// Building index of each slot, left to right.
    hosts: Vec<usize>,
    /// Signs of the latest sample's top processes, best rank first. `slot_index` is unused.
    ranked: Vec<Billboard>,
    /// Signs that lost their slot since the latest sample, in case their exit is confirmed.
    departed: Vec<Billboard>,
}

impl Skyline {
    pub(super) fn new(seed: u64) -> Self {
        Self {
            seed,
            hosts: Vec::new(),
            ranked: Vec::new(),
            departed: Vec::new(),
        }
    }

    pub(super) fn rebuild(&mut self, buildings: &mut Vec<Building>, width: u16, height: u16) {
        let old = take_signs(buildings);
        (*buildings, self.hosts) = generate(self.seed, width, height);
        self.arrange(buildings, old);
    }

    pub(super) fn clear(&mut self, buildings: &mut [Building]) {
        take_signs(buildings);
        self.ranked.clear();
        self.departed.clear();
    }

    pub(super) fn observe(
        &mut self,
        buildings: &mut [Building],
        top: &[ProcessSample],
        is_spiking: impl Fn(&ProcessIdentity) -> bool,
    ) {
        self.ranked.clear();
        self.ranked.extend(top.iter().map(|p| Billboard {
            slot_index: 0,
            identity: p.identity.clone(),
            label: p.name.to_uppercase(),
            load_percent: p.cpu_percent,
            is_spiking: is_spiking(&p.identity),
            blackout_remaining_ms: 0,
        }));
        self.departed.clear();
        let old = take_signs(buildings);
        self.arrange(buildings, old);
    }

    /// Goes dark in place. If the sample without the process came first, its sign returns to
    /// the slot it had, displacing any newcomer.
    pub(super) fn trigger_blackout(
        &mut self,
        buildings: &mut [Building],
        identity: &ProcessIdentity,
    ) {
        self.ranked.retain(|r| r.identity != *identity);
        let dark = |sign: &mut Billboard| {
            sign.is_spiking = false;
            sign.blackout_remaining_ms = BLACKOUT_MS;
        };
        let mut signs = buildings.iter_mut().filter_map(|b| b.billboard.as_mut());
        if let Some(sign) = signs.find(|s| s.identity == *identity) {
            if sign.blackout_remaining_ms == 0 {
                dark(sign);
            }
            return;
        }
        let Some(i) = self.departed.iter().position(|s| s.identity == *identity) else {
            return;
        };
        let mut sign = self.departed.swap_remove(i);
        sign.slot_index = sign.slot_index.min(self.hosts.len().saturating_sub(1));
        dark(&mut sign);
        if let Some(&host) = self.hosts.get(sign.slot_index) {
            let place = &mut buildings[host].billboard;
            if place.as_ref().is_none_or(|s| s.blackout_remaining_ms == 0) {
                *place = Some(sign);
            }
        }
    }

    /// Fills the slots with running blackouts and then the best-ranked processes. Signs that
    /// were already up keep their slot if it still exists.
    fn arrange(&mut self, buildings: &mut [Building], old: Vec<Billboard>) {
        let slots = self.hosts.len();
        let (mut next, live): (Vec<_>, Vec<_>) =
            old.into_iter().partition(|s| s.blackout_remaining_ms > 0);
        next.truncate(slots);
        for sign in &self.ranked {
            if next.len() == slots {
                break;
            }
            if next.iter().any(|s| s.identity == sign.identity) {
                continue;
            }
            let previous = live.iter().find(|s| s.identity == sign.identity);
            next.push(Billboard {
                slot_index: previous.map_or(usize::MAX, |s| s.slot_index),
                ..sign.clone()
            });
        }
        let shown = |s: &Billboard| next.iter().any(|n| n.identity == s.identity);
        self.departed.retain(|s| !shown(s));
        self.departed.extend(live.into_iter().filter(|s| !shown(s)));

        let mut homeless = Vec::new();
        for sign in next {
            match self.hosts.get(sign.slot_index) {
                Some(&host) => buildings[host].billboard = Some(sign),
                None => homeless.push(sign),
            }
        }
        let mut homeless = homeless.into_iter();
        for (slot, &host) in self.hosts.iter().enumerate() {
            let place = &mut buildings[host].billboard;
            if place.is_none() {
                *place = homeless.next().map(|sign| Billboard {
                    slot_index: slot,
                    ..sign
                });
            }
        }
    }
}

/// Counts running blackouts down and frees the slots of finished ones.
pub(super) fn advance_blackouts(buildings: &mut [Building], elapsed_ms: u16) {
    for building in buildings {
        if let Some(sign) = &mut building.billboard
            && sign.blackout_remaining_ms > 0
        {
            sign.blackout_remaining_ms = sign.blackout_remaining_ms.saturating_sub(elapsed_ms);
            if sign.blackout_remaining_ms == 0 {
                building.billboard = None;
            }
        }
    }
}

fn take_signs(buildings: &mut [Building]) -> Vec<Billboard> {
    buildings
        .iter_mut()
        .filter_map(|b| b.billboard.take())
        .collect()
}

/// The buildings, and which of them carry billboards.
fn generate(seed: u64, width: u16, height: u16) -> (Vec<Building>, Vec<usize>) {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    if width < INFILL_WIDTH.0 || height == 0 {
        return (Vec::new(), Vec::new());
    }
    let canvas_px = u32::from(height) * 2;
    let slots = if width < HOST_WIDTH.0 || canvas_px <= SIGN_CLEARANCE_PX {
        0
    } else {
        usize::from(width / COLUMNS_PER_SLOT).clamp(1, TOP_PROCESS_COUNT)
    };
    let is_host = arrange_kinds(&mut rng, usize::from(width), slots);
    let (margin, columns) = share_columns(&mut rng, width, &is_host);

    let highest = (canvas_px.saturating_sub(SIGN_CLEARANCE_PX))
        .min((canvas_px * 17 / 20).max(DRAWER_CLEAR_PX));
    let lowest = (canvas_px * 9 / 20).max(DRAWER_CLEAR_PX).min(highest);
    // One height per host, evenly spread, so neighbours never form a flat line.
    let steps = (slots as u32).saturating_sub(1).max(1);
    let mut landmark_px: Vec<u32> = (0..slots as u32)
        .map(|i| highest - (highest - lowest) * i / steps)
        .collect();
    landmark_px.shuffle(&mut rng);
    let infill_top = (canvas_px * 2 / 5).min(lowest.saturating_sub(1)).max(1);
    let infill_px = (canvas_px * 3 / 20).clamp(1, infill_top)..=infill_top;

    let mut x = margin;
    let mut hosts = Vec::with_capacity(slots);
    let buildings = is_host
        .iter()
        .zip(columns)
        .enumerate()
        .map(|(id, (&host, (width, gap)))| {
            let height_px = if host {
                hosts.push(id);
                landmark_px[hosts.len() - 1]
            } else {
                rng.gen_range(infill_px.clone())
            };
            let height_px = u16::try_from(height_px).unwrap_or(u16::MAX);
            let building = Building {
                id,
                x,
                width,
                height_px,
                window_cols: (width - 2) / 2,
                window_rows: height_px.saturating_sub(4) / 2,
                window_seed: rng.next_u64(),
                billboard: None,
            };
            x += width + gap;
            building
        })
        .collect();
    (buildings, hosts)
}

/// Left-to-right building kinds, `true` for hosts, with infill spread between the hosts.
fn arrange_kinds(rng: &mut ChaCha8Rng, width: usize, slots: usize) -> Vec<bool> {
    // Typical footprints with their gap: 13 columns for a host, 9 for infill, rounded.
    let infill = (width + 5).saturating_sub(13 * slots) / 9;
    // Positions before, between and after the hosts. Spare infill goes between first.
    let mut inner: Vec<usize> = (1..slots).collect();
    inner.shuffle(rng);
    let mut order = inner;
    order.extend([0, slots]);
    let mut kinds = Vec::with_capacity(slots + infill);
    for position in 0..=slots {
        let rank = order.iter().position(|&p| p == position).unwrap_or(0);
        let here = infill / (slots + 1) + usize::from(rank < infill % (slots + 1));
        kinds.extend(std::iter::repeat_n(false, here));
        if position < slots {
            kinds.push(true);
        }
    }
    kinds
}

/// The left margin, then each building's width and the gap after it, filling `width`.
fn share_columns(rng: &mut ChaCha8Rng, width: u16, is_host: &[bool]) -> (u16, Vec<(u16, u16)>) {
    let last = is_host.len().saturating_sub(1);
    let mut columns: Vec<(u16, u16)> = is_host
        .iter()
        .enumerate()
        .map(|(i, &host)| {
            let width = if host { HOST_WIDTH.0 } else { INFILL_WIDTH.0 };
            (width, if i == last { 0 } else { GAP.0 })
        })
        .collect();
    let used: u16 = columns.iter().map(|(w, gap)| w + gap).sum();
    let mut spare = width.saturating_sub(used);

    // Hosts get three tickets each, so signs win most of the spare room.
    let mut tickets: Vec<(usize, bool)> = Vec::new();
    for (i, &host) in is_host.iter().enumerate() {
        tickets.extend(std::iter::repeat_n((i, true), if host { 3 } else { 1 }));
        if i != last {
            tickets.push((i, false));
        }
    }
    while spare > 0 && !tickets.is_empty() {
        let ticket = rng.gen_range(0..tickets.len());
        let (i, widen) = tickets[ticket];
        let limit = match (widen, is_host[i]) {
            (true, true) => HOST_WIDTH.1,
            (true, false) => INFILL_WIDTH.1,
            (false, _) => GAP.1,
        };
        let size = if widen {
            &mut columns[i].0
        } else {
            &mut columns[i].1
        };
        if *size < limit {
            *size += 1;
            spare -= 1;
        } else {
            tickets.swap_remove(ticket);
        }
    }
    (spare / 2, columns)
}

#[cfg(test)]
mod tests {
    use crate::contracts::*;
    use crate::simulation::CitySimulation;
    use std::time::Duration;

    const DRAWER_ROWS: u16 = 6;

    fn pid(n: u32) -> ProcessIdentity {
        fixtures::identity(SourceKind::Demo, n)
    }

    /// A sample whose processes are exactly `pids`, best rank first.
    fn sample(sequence: u64, pids: &[u32]) -> SystemSnapshot {
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, sequence);
        let template = s.processes[0].clone();
        s.processes = pids
            .iter()
            .enumerate()
            .map(|(rank, &n)| ProcessSample {
                identity: pid(n),
                name: format!("proc_{n}"),
                cpu_percent: Some(60.0 - rank as f32),
                memory_bytes: 0,
                ..template.clone()
            })
            .collect();
        s
    }

    fn signs(sim: &CitySimulation) -> Vec<&Billboard> {
        sim.state()
            .buildings
            .iter()
            .filter_map(|b| b.billboard.as_ref())
            .collect()
    }

    /// `(slot, pid)` pairs, left to right.
    fn slots(sim: &CitySimulation) -> Vec<(usize, u32)> {
        signs(sim)
            .iter()
            .map(|b| (b.slot_index, b.identity.pid))
            .collect()
    }

    fn sign(sim: &CitySimulation, n: u32) -> Option<&Billboard> {
        signs(sim).into_iter().find(|b| b.identity.pid == n)
    }

    fn run(sim: &mut CitySimulation, ms: u64) {
        for _ in 0..ms / 50 {
            sim.advance(Duration::from_millis(50));
        }
    }

    const EIGHT: [u32; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    /// 160 columns, so all eight slots exist.
    fn full_city() -> CitySimulation {
        let mut sim = CitySimulation::new(7, 160, 45);
        sim.observe(&sample(0, &EIGHT));
        assert_eq!(signs(&sim).len(), 8);
        sim
    }

    #[test]
    fn same_seed_and_size_give_the_same_skyline() {
        for (w, h) in [(78, 19), (198, 55)] {
            let city = |seed| CitySimulation::new(seed, w, h).state().buildings.clone();
            assert_eq!(city(3), city(3));
            assert_ne!(city(3), city(4));
            let mut resized = CitySimulation::new(3, 60, 13);
            resized.resize(w, h);
            assert_eq!(resized.state().buildings, city(3));
        }
    }

    #[test]
    fn buildings_span_the_canvas_at_every_size() {
        for seed in 0..4 {
            for w in 0..=300 {
                for h in [0, 1, 2, 3, 5, 13, 19, 45, 100] {
                    let sim = CitySimulation::new(seed, w, h);
                    let b = &sim.state().buildings;
                    let at = format!("{w}x{h} seed {seed}");
                    assert!(b.iter().all(|b| (6..=14).contains(&b.width)), "{at}");
                    assert!(b.iter().all(|b| b.height_px <= h * 2), "{at}");
                    assert!(b.iter().enumerate().all(|(i, b)| b.id == i), "{at}");
                    for pair in b.windows(2) {
                        let end = pair[0].x + pair[0].width;
                        assert!((end + 1..=end + 3).contains(&pair[1].x), "{at}");
                    }
                    if w >= 6 && h >= 1 {
                        assert!(b[0].x <= 3, "{at}");
                        let end = b.last().map_or(0, |b| b.x + b.width);
                        assert!(end <= w && w - end <= 3, "{at}: ends at {end}");
                    } else {
                        assert!(b.is_empty(), "{at}");
                    }
                }
            }
        }
    }

    #[test]
    fn hosts_are_readable_and_clear_of_the_drawer() {
        for seed in 0..50 {
            for (w, h, least) in [(60, 13, 3), (78, 19, 4), (98, 30, 6), (158, 43, 8)] {
                let mut sim = CitySimulation::new(seed, w, h);
                sim.observe(&sample(0, &EIGHT));
                let order: Vec<_> = signs(&sim).iter().map(|b| b.slot_index).collect();
                assert_eq!(order, (0..order.len()).collect::<Vec<_>>());
                assert!((least..=TOP_PROCESS_COUNT).contains(&order.len()));
                let tallest_infill = sim.state().buildings.iter();
                let tallest_infill = tallest_infill
                    .filter(|b| b.billboard.is_none())
                    .map(|b| b.height_px)
                    .max();
                for b in &sim.state().buildings {
                    if b.billboard.is_none() {
                        continue;
                    }
                    assert!((10..=14).contains(&b.width));
                    assert!(b.height_px <= 2 * (h - 2), "two clear rows above the roof");
                    assert!(
                        b.height_px >= 2 * (DRAWER_ROWS + 1),
                        "roof above the drawer"
                    );
                    assert!(tallest_infill.is_none_or(|i| i < b.height_px));
                }
            }
        }
    }

    #[test]
    fn landmark_heights_vary() {
        for seed in 0..20 {
            let mut sim = CitySimulation::new(seed, 78, 19);
            sim.observe(&sample(0, &EIGHT));
            let mut heights: Vec<_> = sim.state().buildings.iter().collect();
            heights.retain(|b| b.billboard.is_some());
            let mut heights: Vec<_> = heights.iter().map(|b| b.height_px).collect();
            heights.sort_unstable();
            heights.dedup();
            assert!(heights.len() >= 4, "{heights:?}");
        }
    }

    #[test]
    fn windows_fit_inside_their_building() {
        let sim = CitySimulation::new(1, 198, 55);
        assert!(sim.state().buildings.len() > 8);
        for b in &sim.state().buildings {
            assert!(b.window_cols > 0 && b.window_cols * 2 < b.width);
            assert!(b.window_rows * 2 < b.height_px);
        }
    }

    #[test]
    fn a_sign_shows_the_uppercase_name_and_load() {
        let sim = full_city();
        let b = sign(&sim, 3).unwrap();
        assert_eq!((b.label.as_str(), b.load_percent), ("PROC_3", Some(58.0)));
        assert_eq!((b.is_spiking, b.blackout_remaining_ms), (false, 0));
    }

    #[test]
    fn spiking_processes_get_spiking_signs() {
        let mut sim = CitySimulation::new(7, 160, 45);
        for i in 0..3 {
            let mut s = sample(i, &EIGHT);
            s.processes[1].cpu_percent = Some(66.0);
            sim.observe(&s);
        }
        assert!(sign(&sim, 2).unwrap().is_spiking);
        assert!(!sign(&sim, 1).unwrap().is_spiking);
    }

    #[test]
    fn processes_keep_their_slot_and_newcomers_fill_the_gaps() {
        let mut sim = full_city();
        let before = slots(&sim);
        sim.observe(&sample(1, &[8, 7, 6, 5, 4, 3, 2, 1]));
        assert_eq!(slots(&sim), before, "a reshuffle moves nothing");
        sim.observe(&sample(2, &[9, 8, 7, 6, 4, 3, 2, 1, 5]));
        let expected: Vec<_> = before
            .iter()
            .map(|&(slot, n)| (slot, if n == 5 { 9 } else { n }))
            .collect();
        assert_eq!(slots(&sim), expected);
    }

    #[test]
    fn a_repeated_sample_is_ignored() {
        let mut sim = full_city();
        let before = sim.state().clone();
        sim.observe(&sample(0, &[20, 21]));
        assert_eq!(sim.state(), &before);
    }

    #[test]
    fn resizing_keeps_assignments_where_slots_remain() {
        let mut sim = CitySimulation::new(7, 78, 19);
        sim.observe(&sample(0, &EIGHT));
        let small = slots(&sim);
        sim.trigger_blackout(&pid(2));
        run(&mut sim, 500);
        sim.resize(198, 55);
        let large = slots(&sim);
        assert_eq!(
            large.len(),
            8,
            "waiting processes take the new slots at once"
        );
        assert_eq!(large[..small.len()], small);
        assert_eq!(sign(&sim, 2).unwrap().blackout_remaining_ms, 1000);
        sim.resize(78, 19);
        assert_eq!(slots(&sim), small);
        assert_eq!(sign(&sim, 2).unwrap().blackout_remaining_ms, 1000);
    }

    #[test]
    fn a_blackout_survives_losing_its_slot() {
        let mut sim = full_city();
        let last = slots(&sim)[7].1;
        sim.trigger_blackout(&pid(last));
        sim.resize(60, 13);
        assert_eq!(sign(&sim, last).unwrap().blackout_remaining_ms, BLACKOUT_MS);
    }

    #[test]
    fn blackout_counts_down_with_elapsed_time_and_ignores_repeats() {
        let mut sim = full_city();
        sim.trigger_blackout(&pid(4));
        assert_eq!(sign(&sim, 4).unwrap().blackout_remaining_ms, BLACKOUT_MS);
        run(&mut sim, 1000);
        sim.trigger_blackout(&pid(4));
        assert_eq!(sign(&sim, 4).unwrap().blackout_remaining_ms, 500);
        run(&mut sim, 450);
        assert_eq!(sign(&sim, 4).unwrap().blackout_remaining_ms, 50);
        run(&mut sim, 50);
        assert!(sign(&sim, 4).is_none(), "released");
        sim.trigger_blackout(&pid(4));
        assert!(sign(&sim, 4).is_none(), "a late repeat starts nothing");
    }

    #[test]
    fn blackout_length_is_the_same_at_four_frames_per_second() {
        let mut sim = full_city();
        sim.trigger_blackout(&pid(4));
        for _ in 0..5 {
            sim.advance(Duration::from_millis(250));
        }
        assert_eq!(sign(&sim, 4).unwrap().blackout_remaining_ms, 250);
        sim.advance(Duration::from_millis(250));
        assert!(sign(&sim, 4).is_none());
    }

    #[test]
    fn blackout_length_is_exact_at_uneven_frame_times() {
        let mut sim = full_city();
        sim.trigger_blackout(&pid(4));
        let frame = Duration::from_micros(16_667);
        let mut elapsed = Duration::ZERO;
        while sign(&sim, 4).is_some() {
            sim.advance(frame);
            elapsed += frame;
        }
        assert!(elapsed.as_millis().abs_diff(1500) <= 17, "{elapsed:?}");
    }

    /// Report first, then the sample without the process.
    #[test]
    fn blackout_holds_its_slot_when_the_report_arrives_first() {
        let mut sim = full_city();
        let slot = sign(&sim, 3).unwrap().slot_index;
        sim.trigger_blackout(&pid(3));
        sim.observe(&sample(1, &[1, 2, 4, 5, 6, 7, 8, 9]));
        let dark = sign(&sim, 3).unwrap();
        assert_eq!((dark.slot_index, dark.blackout_remaining_ms), (slot, 1500));
        assert!(sign(&sim, 9).is_none(), "no free slot yet");
        run(&mut sim, 1000);
        sim.observe(&sample(2, &[1, 2, 4, 5, 6, 7, 8, 9]));
        assert_eq!(sign(&sim, 3).unwrap().blackout_remaining_ms, 500);
        run(&mut sim, 500);
        sim.observe(&sample(3, &[1, 2, 4, 5, 6, 7, 8, 9]));
        assert_eq!(sign(&sim, 9).unwrap().slot_index, slot);
    }

    /// The sample without the process first, then the report.
    #[test]
    fn blackout_returns_to_its_slot_when_the_sample_arrives_first() {
        let mut sim = full_city();
        let slot = sign(&sim, 3).unwrap().slot_index;
        sim.observe(&sample(1, &[1, 2, 4, 5, 6, 7, 8, 9]));
        assert_eq!(sign(&sim, 9).unwrap().slot_index, slot);
        sim.trigger_blackout(&pid(3));
        let dark = sign(&sim, 3).unwrap();
        assert_eq!((dark.slot_index, dark.blackout_remaining_ms), (slot, 1500));
        assert_eq!(signs(&sim).len(), 8);
        sim.observe(&sample(2, &[1, 2, 4, 5, 6, 7, 8, 9]));
        assert_eq!(sign(&sim, 3).unwrap().slot_index, slot);
        run(&mut sim, 1500);
        assert!(sign(&sim, 3).is_none());
    }

    #[test]
    fn a_departed_sign_is_forgotten_after_one_sample() {
        let mut sim = full_city();
        sim.observe(&sample(1, &[1, 2, 4, 5, 6, 7, 8, 9]));
        sim.observe(&sample(2, &[1, 2, 4, 5, 6, 7, 8, 9]));
        let before = slots(&sim);
        sim.trigger_blackout(&pid(3));
        sim.trigger_blackout(&pid(999));
        assert_eq!(slots(&sim), before);
    }

    #[test]
    fn simulated_exits_go_dark_by_themselves() {
        let mut sim = full_city();
        let slot = sign(&sim, 1).unwrap().slot_index;
        let mut s = sample(1, &[2, 3, 4, 5, 6, 7, 8, 9]);
        s.simulated_exits = vec![pid(1)];
        sim.observe(&s);
        let dark = sign(&sim, 1).unwrap();
        assert_eq!((dark.slot_index, dark.blackout_remaining_ms), (slot, 1500));
    }

    #[test]
    fn a_new_generation_clears_the_signs() {
        let mut sim = full_city();
        sim.trigger_blackout(&pid(1));
        let mut s = sample(0, &[31, 32]);
        s.source_generation = 2;
        sim.observe(&s);
        assert_eq!(slots(&sim), [(0, 31), (1, 32)]);
    }
}
