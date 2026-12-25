//! Which app gets which tower, and how tall it stands.

use crate::contracts::*;

/// Columns a tower needs for itself, its sign and the gap to its neighbour.
const COLUMNS_PER_TOWER: u16 = 16;
/// An app keeps its tower until it falls behind this rank, so the skyline does not reshuffle
/// whenever two apps are close.
const KEEP_RANK: usize = 14;
/// An app this high up always gets a tower.
const ENTITLED_RANK: usize = 5;
/// Rows of sky kept free above the tallest tower for its sign.
const SIGN_ROWS: u16 = 3;

pub(super) fn slots(width: u16) -> usize {
    usize::from(width / COLUMNS_PER_TOWER).min(TOWER_COUNT)
}

#[derive(Default)]
pub(super) struct Towers {
    /// Latest share of the machine per app that has a tower, for the height after a resize.
    shares: Vec<(String, f32)>,
}

fn new_tower(slot: usize, app: &AppUsage) -> Tower {
    Tower {
        slot,
        app_key: app.key.clone(),
        name: String::new(),
        reading: String::new(),
        x: 0,
        width: 0,
        sign_width: 0,
        height_px: 0.0,
        target_px: 0.0,
        glow: 0.0,
        // FNV-1a: the look depends on the name alone.
        style: app.key.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
        }),
        is_spiking: false,
        blackout_remaining_ms: 0,
    }
}

impl Towers {
    pub(super) fn observe(
        &mut self,
        city: &mut CityState,
        snapshot: &SystemSnapshot,
        apps: &[AppUsage],
        metric: Metric,
        is_spiking: impl Fn(&AppUsage) -> bool,
    ) {
        let slots = slots(city.width);
        let mut ranked: Vec<&AppUsage> = apps.iter().collect();
        ranked.sort_by(|a, b| {
            let by = |m| b.usage.amount(m).total_cmp(&a.usage.amount(m));
            by(metric)
                .then_with(|| by(Metric::Memory))
                .then_with(|| a.key.cmp(&b.key))
        });
        let rank = |key: &str| ranked.iter().position(|a| a.key == key);

        city.towers.retain(|t| {
            t.blackout_remaining_ms > 0 || rank(&t.app_key).is_some_and(|r| r < KEEP_RANK)
        });
        for (place, app) in ranked.iter().enumerate() {
            if city.towers.iter().any(|t| t.app_key == app.key) {
                continue;
            }
            if city.towers.len() >= slots {
                if place >= ENTITLED_RANK.min(slots) {
                    break;
                }
                let lit = city.towers.iter().enumerate();
                let weakest = lit
                    .filter(|(_, t)| t.blackout_remaining_ms == 0)
                    .max_by_key(|(_, t)| rank(&t.app_key))
                    .filter(|(_, t)| rank(&t.app_key) > Some(place));
                let Some((i, _)) = weakest else { break };
                city.towers.remove(i);
            }
            let free = (0..slots).find(|s| city.towers.iter().all(|t| t.slot != *s));
            let Some(slot) = free else { break };
            city.towers.push(new_tower(slot, app));
        }

        self.shares.clear();
        for tower in &mut city.towers {
            let Some(app) = ranked.iter().find(|a| a.key == tower.app_key) else {
                tower.is_spiking = false;
                continue;
            };
            tower.name.clone_from(&app.name);
            tower.reading = app.usage.reading(metric);
            tower.glow = app.usage.share(Metric::Cpu, snapshot.ram_total_bytes);
            tower.is_spiking = tower.blackout_remaining_ms == 0 && is_spiking(app);
            let share = app.usage.share(metric, snapshot.ram_total_bytes);
            self.shares.push((app.key.clone(), share));
        }
        self.place(city);
    }

    /// Lays the towers out for the current canvas. Those without a slot any more are dropped.
    pub(super) fn place(&self, city: &mut CityState) {
        let slots = slots(city.width);
        city.towers.retain(|t| t.slot < slots);
        let base = waterline(city.height);
        let tallest = f32::from(base.saturating_sub(SIGN_ROWS * 2));
        for tower in &mut city.towers {
            let pitch = city.width / slots as u16;
            let left = tower.slot as u16 * pitch + (city.width - pitch * slots as u16) / 2;
            tower.sign_width = pitch - 2;
            tower.width = (8 + (tower.style >> 8) as u16 % 4 + pitch / 14).min(pitch - 2) | 1;
            // A little off the grid, or the skyline would look like a fence.
            let play = pitch.saturating_sub(tower.width + 1);
            let sway = (tower.style >> 16) as u16 % (play / 3 + 1);
            tower.x = left + (play / 3 + sway).min(play);
            let share = self.shares.iter().find(|(key, _)| *key == tower.app_key);
            if let Some((_, share)) = share {
                // Most apps use a percent or two. The curve spreads those out and still keeps
                // the order; the exact value is on the sign.
                tower.target_px = tallest * (0.3 + 0.7 * share.powf(0.36));
            }
            tower.target_px = tower.target_px.min(tallest);
        }
    }

    pub(super) fn trigger_blackout(&mut self, city: &mut CityState, app_key: &str) {
        let tower = city.towers.iter_mut().find(|t| t.app_key == app_key);
        if let Some(tower) = tower.filter(|t| t.blackout_remaining_ms == 0) {
            tower.is_spiking = false;
            tower.blackout_remaining_ms = BLACKOUT_MS;
        }
    }
}

/// Jumps to the final heights.
pub(super) fn settle(towers: &mut [Tower]) {
    for tower in towers {
        tower.height_px = tower.target_px;
    }
}

/// Counts running blackouts down and clears the plots of finished ones.
pub(super) fn advance_blackouts(towers: &mut Vec<Tower>, elapsed_ms: u16) {
    towers.retain_mut(|t| {
        let was_dark = t.blackout_remaining_ms > 0;
        t.blackout_remaining_ms = t.blackout_remaining_ms.saturating_sub(elapsed_ms);
        !was_dark || t.blackout_remaining_ms > 0
    });
}

#[cfg(test)]
mod tests {
    use crate::contracts::*;
    use crate::simulation::CitySimulation;
    use std::time::Duration;

    /// Apps `a`, `b`... with these CPU percentages of a 16-core machine.
    fn sample(sequence: u64, apps: &[(&str, f32)]) -> SystemSnapshot {
        let mut s = fixtures::snapshot(SourceKind::Demo, 1, sequence);
        let template = s.processes[0].clone();
        let process = |(i, (name, cpu)): (usize, &(&str, f32))| ProcessSample {
            identity: fixtures::identity(SourceKind::Demo, i as u32 + 1),
            name: (*name).into(),
            cpu_percent: Some(cpu * 16.0),
            memory_bytes: 1 << 20,
            ..template.clone()
        };
        s.processes = apps.iter().enumerate().map(process).collect();
        s
    }

    fn feed(sim: &mut CitySimulation, s: &SystemSnapshot) {
        sim.observe(s, &group_apps(s), Metric::Cpu);
    }

    fn slot_of(sim: &CitySimulation, key: &str) -> Option<usize> {
        let mut towers = sim.state().towers.iter();
        towers.find(|t| t.app_key == key).map(|t| t.slot)
    }

    const NAMES: [&str; 20] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t",
    ];

    fn ladder(top: f32) -> Vec<(&'static str, f32)> {
        let step = |(i, name)| (name, top - i as f32);
        NAMES.into_iter().enumerate().map(step).collect()
    }

    #[test]
    fn the_biggest_app_has_the_tallest_tower() {
        let mut sim = CitySimulation::new(1, 160, 40);
        feed(&mut sim, &sample(0, &ladder(40.0)));
        assert_eq!(sim.state().towers.len(), 8);
        let height = |key| {
            let slot = slot_of(&sim, key).unwrap();
            let tower = sim.state().towers.iter().find(|t| t.slot == slot);
            tower.unwrap().target_px
        };
        for pair in NAMES[..8].windows(2) {
            assert!(height(pair[0]) > height(pair[1]));
        }
    }

    #[test]
    fn close_races_do_not_move_towers_but_a_newcomer_gets_in() {
        let mut sim = CitySimulation::new(1, 160, 40);
        let mut apps = ladder(20.0);
        feed(&mut sim, &sample(0, &apps));
        let before: Vec<_> = NAMES[..8].iter().map(|n| slot_of(&sim, n)).collect();
        apps[7].1 = 10.5; // now behind `i` and `j`
        feed(&mut sim, &sample(1, &apps));
        let after: Vec<_> = NAMES[..8].iter().map(|n| slot_of(&sim, n)).collect();
        assert_eq!(before, after);
        apps[19].1 = 90.0;
        feed(&mut sim, &sample(2, &apps));
        assert_eq!(slot_of(&sim, "t"), before[7], "takes the weakest place");
        assert_eq!(slot_of(&sim, "a"), before[0]);
    }

    #[test]
    fn towers_and_signs_stay_on_the_canvas_and_apart() {
        for (w, h) in [
            (0, 0),
            (1, 1),
            (15, 4),
            (60, 4),
            (80, 8),
            (158, 28),
            (280, 40),
        ] {
            let mut sim = CitySimulation::new(1, 280, 40);
            feed(&mut sim, &sample(0, &ladder(100.0)));
            sim.resize(w, h);
            feed(&mut sim, &sample(1, &ladder(100.0)));
            sim.advance(Duration::from_secs(1));
            let mut towers = sim.state().towers.clone();
            towers.sort_by_key(|t| t.slot);
            assert_eq!(towers.len(), usize::from(w / 16).min(8), "{w}x{h}");
            for t in &towers {
                assert!(
                    t.x + t.width <= w && t.height_px <= f32::from(h * 2),
                    "{w}x{h}"
                );
                assert!(t.height_px >= 0.0 && t.width <= t.sign_width + 1);
            }
            for pair in towers.windows(2) {
                assert!(pair[0].x + pair[0].width < pair[1].x, "{w}x{h}: {towers:?}");
            }
        }
    }

    #[test]
    fn a_blackout_runs_its_time_and_then_frees_the_plot() {
        let mut sim = CitySimulation::new(1, 160, 40);
        feed(&mut sim, &sample(0, &ladder(40.0)));
        let slot = slot_of(&sim, "a");
        sim.trigger_blackout("a");
        // The next sample no longer has it.
        feed(&mut sim, &sample(1, &ladder(40.0)[1..]));
        sim.advance(Duration::from_millis(1499));
        assert_eq!(slot_of(&sim, "a"), slot);
        sim.trigger_blackout("a");
        sim.advance(Duration::from_millis(1));
        assert_eq!(slot_of(&sim, "a"), None, "asking again does not prolong it");
        feed(&mut sim, &sample(2, &ladder(40.0)[1..]));
        assert!(sim.state().towers.iter().any(|t| Some(t.slot) == slot));
    }

    #[test]
    fn heights_ease_and_reduced_motion_jumps() {
        let mut sim = CitySimulation::new(1, 160, 40);
        feed(&mut sim, &sample(0, &ladder(40.0)));
        assert_eq!(
            sim.state().towers[0].height_px,
            0.0,
            "grows from the ground"
        );
        sim.advance(Duration::from_millis(50));
        let t = &sim.state().towers[0];
        assert!(t.height_px > 0.0 && t.height_px < t.target_px);
        sim.set_reduced_motion(true);
        let t = &sim.state().towers[0];
        assert_eq!(t.height_px, t.target_px);
    }

    #[test]
    fn sorting_by_another_column_changes_heights_at_once() {
        let mut sim = CitySimulation::new(1, 160, 40);
        let mut s = sample(0, &ladder(40.0));
        s.processes[12].memory_bytes = s.ram_total_bytes / 2;
        let apps = group_apps(&s);
        sim.observe(&s, &apps, Metric::Cpu);
        assert_eq!(slot_of(&sim, "m"), None);
        sim.arrange(&s, &apps, Metric::Memory);
        let towers = &sim.state().towers;
        let m = towers.iter().find(|t| t.app_key == "m").unwrap();
        assert_eq!(m.reading, "16.0 GB");
        assert!(towers.iter().all(|t| t.target_px <= m.target_px));
    }
}
