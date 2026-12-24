use super::*;
use std::collections::BTreeSet;
use unicode_width::UnicodeWidthStr;

const TIERS: [PsychosisTier; 4] = [
    PsychosisTier::Baseline,
    PsychosisTier::Overclocked,
    PsychosisTier::SignalBleed,
    PsychosisTier::NeuralOverload,
];
const THEMES: [ThemeId; 4] = [
    ThemeId::MidnightGrid,
    ThemeId::RedCircuit,
    ThemeId::AmberRain,
    ThemeId::Ghost,
];
/// The canvas inside the border at 80x24.
const CANVAS: Rect = Rect::new(1, 3, 78, 19);

struct Scene {
    city: CityState,
    snapshot: Option<SystemSnapshot>,
    optic: OpticOverlayState,
    theme: ThemeId,
    status: SourceStatus,
    reduced_motion: bool,
    caps: TermCaps,
}

impl Scene {
    fn new(width: u16, height: u16, tier: PsychosisTier) -> Self {
        let canvas = screen_layout(Rect::new(0, 0, width, height)).city;
        Self {
            city: fixtures::city(canvas.width, canvas.height, tier),
            snapshot: Some(fixtures::snapshot(SourceKind::Live, 1, 10)),
            optic: OpticOverlayState::default(),
            theme: ThemeId::MidnightGrid,
            status: SourceStatus {
                kind: SourceKind::Live,
                label: "LIVE",
                phase: SamplePhase::Fresh,
                paused: false,
            },
            reduced_motion: false,
            caps: TermCaps {
                truecolor: true,
                unicode: true,
            },
        }
    }

    /// No traffic, no rain, no tier effects.
    fn quiet(width: u16, height: u16) -> Self {
        let mut scene = Self::new(width, height, PsychosisTier::Baseline);
        scene.city.spinners.clear();
        scene.city.rain.clear();
        scene.city.shuttles.clear();
        scene
    }

    fn view(&self) -> RenderView<'_> {
        RenderView {
            city: &self.city,
            snapshot: self.snapshot.as_ref(),
            optic: &self.optic,
            palette: self.theme.palette(),
            status: self.status,
            reduced_motion: self.reduced_motion,
            caps: self.caps,
        }
    }

    fn draw(&self, width: u16, height: u16) -> Buffer {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        render(&mut buf, area, &self.view());
        buf
    }

    fn signs(&mut self) -> impl Iterator<Item = &mut Billboard> {
        self.city
            .buildings
            .iter_mut()
            .filter_map(|b| b.billboard.as_mut())
    }

    fn sign_area(&self, slot: usize) -> Rect {
        let mut hosts = self.city.buildings.iter();
        let host = hosts.find(|b| b.billboard.as_ref().is_some_and(|s| s.slot_index == slot));
        signs::sign_rect(CANVAS, host.expect("slot exists")).expect("sign is visible")
    }

    /// Locks fixture process `rank`, which sits on the billboard of the same number.
    fn lock(mut self, rank: usize) -> Self {
        let p = &fixtures::processes(SourceKind::Live)[rank];
        self.optic.active = true;
        self.optic.drawer_progress = 1.0;
        self.optic.reticle_progress = 1.0;
        self.optic.target = Some(TargetDetails {
            identity: p.identity.clone(),
            name: p.name.clone(),
            cpu_percent: p.cpu_percent,
            memory_bytes: p.memory_bytes,
            disk_read_bytes_per_sec: p.disk_read_bytes_per_sec,
            disk_write_bytes_per_sec: p.disk_write_bytes_per_sec,
            exe_path: p.exe_path.clone(),
            cpu_history: (0..60).map(|i| i as f32).collect(),
            slot: Some(rank),
        });
        self
    }

    fn confirm(mut self, name: &str, pid: u32) -> Self {
        self.optic.pending_flatline = Some(FlatlineRequest {
            identity: fixtures::identity(SourceKind::Live, pid),
            displayed_name: name.into(),
            source_generation: 1,
        });
        self
    }

    fn finder(mut self) -> Self {
        self.optic.fuzzy_open = true;
        self.optic.fuzzy_query = "ch".into();
        self.optic.fuzzy_cursor = 1;
        self.optic.fuzzy_matches = fixtures::processes(SourceKind::Live)[..10]
            .iter()
            .map(|p| FuzzyMatch {
                identity: p.identity.clone(),
                name: p.name.clone(),
                cpu_percent: p.cpu_percent,
                memory_bytes: p.memory_bytes,
            })
            .collect();
        self
    }

    fn help(mut self) -> Self {
        self.optic.show_help = true;
        self
    }
}

fn text(buf: &Buffer, area: Rect) -> String {
    let mut out = String::new();
    for y in area.top()..area.bottom() {
        let mut x = area.left();
        while x < area.right() {
            out += buf[(x, y)].symbol();
            x += buf[(x, y)].symbol().width().max(1) as u16;
        }
        out.push('\n');
    }
    out
}

fn all(buf: &Buffer) -> String {
    text(buf, buf.area)
}

#[track_caller]
fn assert_has(shown: &str, parts: &[&str]) {
    for part in parts {
        assert!(shown.contains(part), "{part:?} missing in\n{shown}");
    }
}

fn changed(a: &Buffer, b: &Buffer) -> Vec<(u16, u16)> {
    let cells = a.content.iter().zip(&b.content).enumerate();
    cells
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| a.pos_of(i))
        .collect()
}

fn light(color: Color) -> u32 {
    channels(color).iter().map(|&v| u32::from(v)).sum()
}

fn contrast(a: Color, b: Color) -> f32 {
    let luminance = |c: Color| {
        let [r, g, b] = channels(c).map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

// ---- robustness ----

fn no_size_or_overlay_panics(tier: PsychosisTier) {
    let base = || Scene::new(100, 40, tier);
    let mut sliding = base().lock(1);
    sliding.optic.drawer_progress = 0.4;
    sliding.optic.reticle_progress = 0.5;
    sliding.optic.reticle_from_slot = Some(4);
    let mut help = base().help();
    help.optic.status_banner = Some(("banner ".repeat(30), 900));
    let mut dead = base();
    dead.signs().for_each(|s| s.blackout_remaining_ms = 700);
    let confirm = base().lock(1).finder().confirm("rustc", 4101);
    let scenes = [sliding, help, dead, base().finder(), confirm];
    for height in 0..=40u16 {
        for width in 0..=100u16 {
            // Every overlay at the mode edges, one of them at each size in between.
            let edge = [60, 61, 79, 80, 100].contains(&width) && height % 8 < 2;
            for (i, scene) in scenes.iter().enumerate() {
                if edge || usize::from(width + height) % scenes.len() == i {
                    scene.draw(width, height);
                }
            }
        }
    }
}

#[test]
fn no_size_panics_at_baseline() {
    no_size_or_overlay_panics(PsychosisTier::Baseline);
}

#[test]
fn no_size_panics_when_overclocked() {
    no_size_or_overlay_panics(PsychosisTier::Overclocked);
}

#[test]
fn no_size_panics_in_signal_bleed() {
    no_size_or_overlay_panics(PsychosisTier::SignalBleed);
}

#[test]
fn no_size_panics_in_neural_overload() {
    no_size_or_overlay_panics(PsychosisTier::NeuralOverload);
}

#[test]
fn hostile_simulation_values_do_not_panic() {
    let mut scene = Scene::new(80, 24, PsychosisTier::NeuralOverload).lock(0);
    scene.optic.reticle_progress = f32::NAN;
    scene.optic.reticle_from_slot = Some(99);
    let city = &mut scene.city;
    for s in &mut city.spinners {
        (s.x, s.y_px, s.trail_len) = (f32::INFINITY, u16::MAX, 255);
    }
    let places = [f32::NAN, -1e30, 1e30, 79.9];
    for (drop, x) in city.rain.iter_mut().zip(places.into_iter().cycle()) {
        drop.x = x;
    }
    (city.shuttles[0].x, city.shuttles[0].width) = (1e30, 0);
    let shapes = [
        (77, 14, 500),
        (0, 0, 0),
        (5, 1, 1),
        (u16::MAX, 14, u16::MAX),
    ];
    for (b, shape) in city.buildings.iter_mut().zip(shapes) {
        (b.x, b.width, b.height_px) = shape;
    }
    (city.ram_ratio, city.effective_temp_c) = (f32::NAN, f32::NAN);
    scene.draw(80, 24);
}

#[test]
fn too_small_shows_the_way_out() {
    let scene = Scene::new(100, 40, PsychosisTier::NeuralOverload).confirm("rustc", 1);
    let shown = all(&scene.draw(50, 12));
    assert_has(&shown, &["50x12, needs 60x16", "q quits"]);
    assert!(!shown.contains("[Y/N]"));
    assert_has(&all(&scene.draw(8, 1)), &["q quits"]);
}

#[test]
fn untrusted_names_stay_inert_and_aligned() {
    let evil = "ev\u{1b}[31mil\u{202E}日本\n";
    let mut scene = Scene::new(80, 24, PsychosisTier::NeuralOverload)
        .lock(1)
        .finder();
    if let Some(t) = &mut scene.optic.target {
        t.name = evil.into();
        t.exe_path = Some(evil.into());
    }
    for m in &mut scene.optic.fuzzy_matches {
        m.name = evil.into();
    }
    scene.optic.fuzzy_query = evil.into();
    scene
        .signs()
        .for_each(|s| s.label = "日本語プロセス\u{1b}[2J".into());
    scene.city.psychosis.breach_reason = Some(evil.into());
    for tick in 0..40 {
        scene.city.elapsed_ms = tick * TICK_MS;
        let buf = scene.draw(80, 24);
        for line in all(&buf).lines() {
            assert_eq!(line.width(), 80, "{line:?}");
            assert!(!line.contains(['\u{1b}', '\u{202E}']), "{line:?}");
        }
        for y in 3..17 {
            assert_eq!(buf[(79, y)].symbol(), "║");
        }
    }
}

// ---- canvas ----

/// Rows holding a window of any of the brightnesses a lit window can have.
fn window_rows(scene: &Scene, color: impl Fn(&Palette) -> Color) -> Vec<u16> {
    let palette = scene.theme.palette();
    let tones = [0.38, 0.6, 0.9].map(|t| mix(palette.building_silhouette, color(&palette), t));
    let buf = scene.draw(80, 24);
    let lit = buf
        .content
        .iter()
        .enumerate()
        .filter(|(_, c)| c.symbol() == "▀" && (tones.contains(&c.fg) || tones.contains(&c.bg)));
    lit.map(|(i, _)| buf.pos_of(i).1).collect()
}

#[test]
fn windows_fill_from_the_street_with_memory_use() {
    let mut scene = Scene::quiet(80, 24);
    scene.city.swap_ratio = 0.0;
    let mut lit = |ram| {
        scene.city.ram_ratio = ram;
        window_rows(&scene, |p| p.window_lit)
    };
    assert!(lit(0.0).is_empty());
    let (quarter, half, full) = (lit(0.25), lit(0.5), lit(1.0));
    assert!(quarter.iter().all(|&y| y >= 15), "{quarter:?}");
    assert!(!quarter.is_empty());
    assert!(quarter.len() < half.len() && half.len() < full.len());
}

#[test]
fn swap_tints_the_topmost_lit_windows() {
    let mut scene = Scene::quiet(80, 24);
    // One building, so every window shares the same gauge.
    scene.city.buildings.truncate(1);
    scene.city.ram_ratio = 1.0;
    scene.city.swap_ratio = 0.0;
    assert!(window_rows(&scene, |p| p.window_swap).is_empty());
    scene.city.swap_ratio = 0.5;
    let swap = window_rows(&scene, |p| p.window_swap);
    let lit = window_rows(&scene, |p| p.window_lit);
    assert!(!swap.is_empty() && !lit.is_empty());
    assert!(swap.iter().max() <= lit.iter().min(), "{swap:?} {lit:?}");
}

#[test]
fn sky_follows_temperature_without_shimmer() {
    let palette = ThemeId::MidnightGrid.palette();
    let mut scene = Scene::quiet(80, 24);
    let mut sky = |celsius| {
        scene.city.effective_temp_c = celsius;
        scene.draw(80, 24)
    };
    let top = |buf: &Buffer| buf[(40, 3)].fg;
    let warm = top(&sky(65.0));
    assert_eq!(top(&sky(40.0)), scale(palette.bg_sky_cool, 0.8));
    assert_eq!(warm, scale(palette.bg_sky_warm, 0.8));
    assert_eq!(top(&sky(90.0)), scale(palette.bg_sky_hot, 0.8));
    assert_ne!(top(&sky(74.0)), warm);
    assert_eq!(sky(55.2), sky(56.8));
}

#[test]
fn a_still_city_changes_nothing_between_frames() {
    let mut scene = Scene::quiet(80, 24);
    scene.signs().for_each(|s| s.is_spiking = false);
    let before = scene.draw(80, 24);
    scene.city.elapsed_ms += 12_345;
    assert_eq!(before, scene.draw(80, 24));
}

#[test]
fn rain_leans_with_its_slant() {
    for (slant, glyph) in [(-0.8, "╱"), (0.8, "╲"), (0.0, "│"), (0.25, "╏")] {
        let mut scene = Scene::quiet(80, 24);
        scene.city.rain = vec![RainDrop {
            x: 40.0,
            y: 1.0,
            speed: 10.0,
            slant,
        }];
        assert_eq!(scene.draw(80, 24)[(41, 4)].symbol(), glyph);
    }
}

#[test]
fn traffic_trails_fade_behind_the_head() {
    let mut scene = Scene::quiet(80, 24);
    let empty = scene.draw(80, 24);
    scene.city.spinners = vec![TrafficSpinner {
        x: 40.0,
        y_px: 2,
        speed: 14.0,
        trail_len: 4,
        core_index: 0,
        hot: false,
    }];
    let buf = scene.draw(80, 24);
    let glow = |x: u16| light(buf[(x, 4)].fg);
    assert!(glow(41) > glow(40) && glow(40) > glow(39) && glow(39) > glow(38));
    assert_eq!(buf[(42, 4)], empty[(42, 4)]);

    // Rain falls behind the lights instead of smearing them over the whole cell.
    scene.city.rain = vec![RainDrop {
        x: 40.0,
        y: 1.0,
        speed: 10.0,
        slant: 0.8,
    }];
    assert_eq!(scene.draw(80, 24)[(41, 4)], buf[(41, 4)]);

    scene.city.rain.clear();
    scene.city.spinners.clear();
    scene.city.shuttles = vec![StreetShuttle {
        x: 10.0,
        speed: 20.0,
        width: 6,
        is_write: false,
    }];
    let moved = changed(&empty, &scene.draw(80, 24));
    assert_eq!(moved, (11..17).map(|x| (x, 21)).collect::<Vec<_>>());
}

// ---- billboards and reticle ----

#[test]
fn billboards_show_name_and_load() {
    let mut scene = Scene::new(80, 24, PsychosisTier::Baseline);
    let shown = all(&scene.draw(80, 24));
    assert_has(&shown, &["RUSTC 244%", "CHROME 38%", "NEURAL_… 28%"]);
    assert!(!shown.contains("[01]"));

    scene.city.buildings[1]
        .billboard
        .as_mut()
        .unwrap()
        .load_percent = None;
    let sign = text(&scene.draw(80, 24), scene.sign_area(1));
    assert!(sign.contains("CHROME --") && !sign.contains('%'), "{sign}");
}

#[test]
fn spiking_signs_alternate_at_most_three_times_a_second() {
    let mut scene = Scene::quiet(80, 24);
    scene.city.elapsed_ms = 0;
    let mut previous = scene.draw(80, 24);
    let mut changes = 0;
    for ms in (20..=9_990).step_by(20) {
        scene.city.elapsed_ms = ms;
        let next = scene.draw(80, 24);
        changes += u32::from(next != previous);
        previous = next;
    }
    assert!((25..=30).contains(&changes), "{changes} in ten seconds");

    scene.reduced_motion = true;
    let still = scene.draw(80, 24);
    scene.city.elapsed_ms += TICK_MS;
    assert_eq!(still, scene.draw(80, 24));
}

#[test]
fn optic_numbers_every_sign_and_dims_the_scenery() {
    let plain = Scene::quiet(160, 48).draw(160, 48);
    let buf = Scene::quiet(160, 48).lock(1).draw(160, 48);
    let tags = [
        "[01]", "[02]", "[03]", "[04]", "[05]", "[06]", "[07]", "[08]",
    ];
    assert_has(&all(&buf), &tags);
    let ground = (80, 30);
    assert!(light(buf[ground].bg) < light(plain[ground].bg));
}

fn corner(buf: &Buffer) -> Option<(u16, u16)> {
    let i = buf.content.iter().position(|c| c.symbol() == "┏")?;
    Some(buf.pos_of(i))
}

#[test]
fn reticle_slides_from_the_old_sign_to_the_target() {
    let mut scene = Scene::quiet(80, 24).lock(3);
    scene.optic.reticle_from_slot = Some(1);
    let (from, to) = (scene.sign_area(1), scene.sign_area(3));
    let mut at = |progress| {
        scene.optic.reticle_progress = progress;
        corner(&scene.draw(80, 24)).expect("reticle is drawn")
    };
    assert_eq!(at(0.0), (from.x - 1, from.y - 1));
    assert_eq!(at(1.0), (to.x - 1, to.y - 1));
    let middle = at(0.4).0;
    assert!(middle > from.x && middle < to.x);

    scene.reduced_motion = true;
    scene.optic.reticle_progress = 0.0;
    assert_eq!(corner(&scene.draw(80, 24)), Some((to.x - 1, to.y - 1)));
}

#[test]
fn a_suspect_is_framed_only_without_a_selection() {
    let mut scene = Scene::new(80, 24, PsychosisTier::SignalBleed);
    // The fixture suggests a demo identity, matching its own billboards.
    scene.reduced_motion = true;
    let sign = scene.sign_area(0);
    // The leftmost sign touches the canvas edge, so its frame is pulled in.
    assert_eq!(corner(&scene.draw(80, 24)), Some((sign.x, sign.y - 1)));

    let scene = scene.lock(2);
    let target = scene.sign_area(2);
    let framed = scene.draw(80, 24);
    assert_eq!(corner(&framed), Some((target.x - 1, target.y - 1)));
    assert_eq!(all(&framed).matches('┏').count(), 1);

    let mut calm = Scene::new(80, 24, PsychosisTier::Overclocked);
    let suspect = calm.signs().next().map(|s| s.identity.clone());
    calm.city.psychosis.suggestion = suspect.map(|id| (id, "rustc".into()));
    assert_eq!(corner(&calm.draw(80, 24)), None);
}

#[test]
fn reticle_never_covers_the_sign_it_frames() {
    let mut scene = Scene::quiet(80, 24).lock(3);
    // Top right corner of the canvas: no room for a frame above or beside.
    let host = &mut scene.city.buildings[3];
    (host.x, host.width, host.height_px) = (67, 11, 38);
    let sign = host.billboard.as_mut().unwrap();
    (sign.label, sign.load_percent) = ("RED_CIRCUIT".into(), Some(952.0));
    assert_has(&all(&scene.draw(80, 24)), &["RED_C… 952%"]);
}

#[test]
fn blackout_is_static_or_a_plain_offline_sign() {
    for tier in TIERS {
        let mut scene = Scene::new(80, 24, tier);
        scene.signs().nth(1).unwrap().blackout_remaining_ms = 900;
        let sign = scene.sign_area(1);
        let noise = text(&scene.draw(80, 24), sign);
        assert!(noise.contains(['░', '▒', '▓']), "{tier:?} {noise}");
        assert!(!noise.contains("CHROME"));
        scene.city.elapsed_ms += TICK_MS;
        let later = text(&scene.draw(80, 24), sign);
        assert_ne!(noise, later, "static should move");

        scene.reduced_motion = true;
        assert_has(&text(&scene.draw(80, 24), sign), &["OFFLINE"]);
    }
}

// ---- glitch ----

/// The bare canvas before and after the glitch pass.
fn glitched(tier: PsychosisTier, elapsed_ms: u64) -> (Buffer, Buffer) {
    let mut scene = Scene::new(80, 24, tier);
    scene.city.elapsed_ms = elapsed_ms;
    let mut before = Buffer::empty(Rect::new(0, 0, 80, 24));
    canvas::draw(&mut before, CANVAS, &scene.view());
    signs::draw(&mut before, CANVAS, &scene.view());
    let mut after = before.clone();
    glitch::apply(&mut after, CANVAS, &scene.view());
    (before, after)
}

#[test]
fn glitch_severity_follows_the_tier() {
    let sign = Scene::new(80, 24, PsychosisTier::Baseline).sign_area(0);
    let mut totals = [0; 4];
    for tick in 0..30 {
        for (tier, total) in TIERS.into_iter().zip(&mut totals) {
            let (before, after) = glitched(tier, tick * TICK_MS);
            let cells = changed(&before, &after);
            *total += cells.len();
            if tier == PsychosisTier::Overclocked {
                let inside = |&(x, y): &(u16, u16)| sign.contains((x, y).into());
                assert!(cells.iter().all(inside), "{cells:?}");
                assert!((1..=2).contains(&cells.len()), "{cells:?}");
            }
            // The picture holds for the whole tick.
            assert_eq!(after, glitched(tier, tick * TICK_MS + TICK_MS - 1).1);
        }
    }
    assert_eq!(totals[0], 0);
    assert!(totals[1] < totals[2] && totals[2] < totals[3], "{totals:?}");
}

#[test]
fn signal_bleed_shears_one_or_two_rows_and_corrupts_the_sky() {
    let mut glyphs = BTreeSet::new();
    let mut sheared_ever = false;
    for tick in 0..60 {
        let (before, after) = glitched(PsychosisTier::SignalBleed, tick * TICK_MS);
        let cells = changed(&before, &after);
        // Scattered glyphs alone never change this many cells of one row.
        let sheared = (3..22u16)
            .filter(|row| cells.iter().filter(|c| c.1 == *row).count() > 14)
            .count();
        assert!(sheared <= 2, "{sheared}");
        sheared_ever |= sheared > 0;
        glyphs.extend(after.content.iter().map(|c| c.symbol().to_owned()));
        glyphs.extend(all(&after).contains("0xFA").then(|| "0xFA".to_owned()));
    }
    assert!(sheared_ever);
    for glyph in ["0xFA", "░", "▓", "╳"] {
        assert!(glyphs.contains(glyph), "{glyph}");
    }
}

#[test]
fn glitches_never_leave_the_canvas() {
    for (width, height) in [(80, 24), (60, 16), (160, 48)] {
        let layout = screen_layout(Rect::new(0, 0, width, height));
        for tier in TIERS {
            let mut scene = Scene::new(width, height, tier)
                .lock(1)
                .confirm("chrome", 4102);
            scene.signs().next().unwrap().blackout_remaining_ms = 900;
            for tick in 0..12 {
                scene.city.elapsed_ms = tick * TICK_MS;
                scene.reduced_motion = false;
                let on = scene.draw(width, height);
                scene.reduced_motion = true;
                let off = scene.draw(width, height);
                for (x, y) in changed(&on, &off) {
                    let p = (x, y).into();
                    let allowed = layout.city.contains(p) && !layout.drawer.contains(p);
                    assert!(allowed, "{tier:?} {x},{y}");
                }
            }
        }
    }
}

// ---- header and footer ----

#[test]
fn header_names_source_tier_and_state() {
    let mut scene = Scene::new(60, 16, PsychosisTier::NeuralOverload);
    scene.status.label = "LIVE // WSL GUEST";
    for (phase, word) in [
        (SamplePhase::Warmup, "WARMUP"),
        (SamplePhase::Stale, "STALE"),
    ] {
        scene.status.phase = phase;
        scene.status.paused = true;
        let first = text(&scene.draw(60, 16), Rect::new(0, 0, 60, 1));
        assert_has(
            &first,
            &[
                "CYBERPSYCH",
                "LIVE",
                word,
                "PAUSED",
                "T3 NEURAL OVERLOAD 0.93",
            ],
        );
    }
    scene.status.phase = SamplePhase::Fresh;
    scene.status.paused = false;
    assert_has(&all(&scene.draw(60, 16)), &["LIVE // WSL GUEST"]);
}

#[test]
fn header_reports_the_breach_by_tier() {
    for (width, height) in [(60, 16), (80, 24)] {
        for tier in TIERS {
            let breached = tier >= PsychosisTier::SignalBleed;
            let mut scene = Scene::new(width, height, tier);
            scene.city.psychosis.breach_reason = breached.then(|| "RAM SATURATION 94%".into());
            let line = text(&scene.draw(width, height), Rect::new(0, 1, width, 1));
            let banner = line.contains("// BREACH // RAM SATURATION 94%");
            assert_eq!(banner, breached, "{line}");
            let named = line.contains("INSPECT: rustc");
            assert_eq!(named, tier == PsychosisTier::NeuralOverload, "{line}");
            let dots = line.matches(|c| ('\u{2801}'..='\u{28FF}').contains(&c));
            assert!(dots.count() >= 6, "{line}");
        }
    }
}

#[test]
fn braille_plots_newest_at_the_right() {
    assert_eq!(hud::braille(&[], 2), "\u{2800}\u{2800}");
    assert_eq!(hud::braille(&[1.0], 2), "\u{2800}\u{28B8}");
    assert_eq!(hud::braille(&[0.0, 1.0], 1), "\u{28F8}");
    assert_eq!(hud::braille(&[1.0, 1.0, 0.5, 0.5], 1), "\u{28E4}");
}

#[test]
fn border_is_calm_only_at_baseline() {
    let warning = ThemeId::MidnightGrid.palette().warning;
    for tier in TIERS {
        let cell = Scene::new(80, 24, tier).draw(80, 24)[(0, 10)].clone();
        assert_eq!(cell.symbol(), "║");
        assert_eq!(cell.fg == warning, tier != PsychosisTier::Baseline);
    }
}

fn footer(scene: &Scene, width: u16, height: u16) -> String {
    let row = Rect::new(0, height - 1, width, 1);
    text(&scene.draw(width, height), row)
}

#[test]
fn footer_prints_units_and_dashes() {
    let mut scene = Scene::new(160, 48, PsychosisTier::Baseline);
    assert_has(
        &footer(&scene, 160, 48),
        &[
            "CPU 42%",
            "RAM 18.0/32.0 GiB",
            "GPU 61°C",
            "VRAM 3.0/8.0 GiB",
            "NET 970 KB/s",
            "DISK 16.0 MB/s",
            "? HELP",
            "q QUIT",
        ],
    );

    scene.snapshot.as_mut().unwrap().gpu = None;
    let line = footer(&scene, 160, 48);
    assert!(
        line.contains("PROXY 60°C") && !line.contains("VRAM"),
        "{line}"
    );

    scene.snapshot = Some(fixtures::warmup_snapshot(1));
    assert_has(
        &footer(&scene, 160, 48),
        &["CPU --", "RAM 18.0", "TEMP --", "NET --", "DISK --"],
    );

    scene.snapshot = None;
    let line = footer(&scene, 160, 48);
    assert_has(&line, &["CPU --", "RAM --"]);
    assert!(!line.contains(|c: char| c.is_ascii_digit()), "{line}");
}

#[test]
fn a_half_missing_rate_is_not_a_smaller_number() {
    let mut scene = Scene::new(80, 24, PsychosisTier::Baseline);
    scene.snapshot.as_mut().unwrap().net_tx_bytes_per_sec = None;
    assert_has(&footer(&scene, 80, 24), &["NET --"]);
}

#[test]
fn footer_drops_whole_fields_when_narrow() {
    let mut scene = Scene::new(60, 16, PsychosisTier::Baseline);
    let snap = scene.snapshot.as_mut().unwrap();
    snap.net_rx_bytes_per_sec = Some(1_234_567_000);
    snap.disk_read_bytes_per_sec = Some(6_543_200_000);
    let mut dropped = false;
    for width in 60..=140 {
        let line = footer(&scene, width, 30);
        let count = |s| line.matches(s).count();
        assert_eq!(count("DISK"), count("MB/s"), "{line}");
        assert_eq!(count("NET"), count("KB/s"), "{line}");
        assert_has(&line, &["CPU 42%", "GiB", "GPU 61°C"]);
        dropped |= count("DISK") == 0;
    }
    assert!(dropped);
    assert_has(&footer(&scene, 140, 30), &["DISK 6547.2 MB/s"]);
}

// ---- drawer and dialogs ----

#[test]
fn drawer_lists_the_target() {
    let scene = Scene::new(60, 16, PsychosisTier::Baseline).lock(1);
    let shown = all(&scene.draw(60, 16));
    assert_has(
        &shown,
        &[
            "[02] chrome",
            "PID 4102",
            "OWNER KNOWN",
            "CPU 38%",
            "RAM 5120 MiB",
            "R 120 KB/s",
            "W 48 KB/s",
            "PATH /opt/fixture/chrome",
            "PEAK 59%",
            "Shift+K",
        ],
    );
    assert!(!shown.contains("READ-ONLY"));
}

#[test]
fn drawer_marks_read_only_and_missing_readings() {
    let mut scene = Scene::new(60, 16, PsychosisTier::Baseline).lock(0);
    let samples = fixtures::processes(SourceKind::Live);
    let unreadable = samples.iter().find(|p| p.name == "unreadable").unwrap();
    let target = scene.optic.target.as_mut().unwrap();
    target.identity = unreadable.identity.clone();
    target.name = "n".repeat(90);
    (target.slot, target.cpu_percent, target.exe_path) = (None, None, None);
    (
        target.disk_read_bytes_per_sec,
        target.disk_write_bytes_per_sec,
    ) = (None, None);
    target.cpu_history.clear();
    assert_has(
        &all(&scene.draw(60, 16)),
        &[
            "[OFF GRID]",
            "PID 4112",
            "OWNER UNKNOWN",
            "READ-ONLY",
            "CPU --",
            "R --",
            "W --",
            "PATH --",
        ],
    );
}

#[test]
fn drawer_slides_up_from_the_footer() {
    let mut scene = Scene::new(80, 24, PsychosisTier::Baseline).lock(1);
    let mut top = |progress| {
        scene.optic.drawer_progress = progress;
        let shown = all(&scene.draw(80, 24));
        shown.lines().position(|l| l.contains("OPTIC SCAN"))
    };
    assert_eq!((top(0.0), top(0.5), top(1.0)), (None, Some(20), Some(17)));
}

#[test]
fn confirmation_is_whole_at_the_smallest_size() {
    let long = "an_extremely_long_process_name_that_never_fits.exe";
    let mut scene = Scene::new(60, 16, PsychosisTier::NeuralOverload)
        .lock(1)
        .finder()
        .help()
        .confirm(long, u32::MAX);
    scene.optic.drawer_progress = 0.0;
    for source in [SourceKind::Live, SourceKind::Demo] {
        scene
            .optic
            .pending_flatline
            .as_mut()
            .unwrap()
            .identity
            .source = source;
        assert_has(
            &all(&scene.draw(60, 16)),
            &[
                "FLATLINE an_extremely_long_process",
                "(PID 4294967295)?",
                termination_notice(source),
                "[Y/N]",
            ],
        );
    }
}

#[test]
fn status_banner_shows_with_and_without_the_drawer() {
    let closed = Scene::new(60, 16, PsychosisTier::Baseline);
    let open = Scene::new(60, 16, PsychosisTier::Baseline).lock(1);
    for mut scene in [closed, open] {
        scene.optic.status_banner = Some(("CHROME FLATLINED".into(), 2000));
        assert_has(&all(&scene.draw(60, 16)), &["CHROME FLATLINED"]);
    }
}

#[test]
fn finder_and_help_fit_the_smallest_size() {
    let scene = Scene::new(60, 16, PsychosisTier::NeuralOverload).finder();
    let buf = scene.draw(60, 16);
    let shown = all(&buf);
    assert_has(
        &shown,
        &[
            "/ ch█",
            "▶ chrome",
            "日本語プロセス",
            "5120 MiB ",
            "244%",
            "4110",
        ],
    );
    let cursor = shown.lines().position(|l| l.contains('▶')).unwrap() as u16;
    let accent = scene.theme.palette().accent_primary;
    assert_eq!(buf[(10, cursor)].bg, accent);

    let shown = all(&Scene::new(60, 16, PsychosisTier::Baseline)
        .help()
        .draw(60, 16));
    assert_has(
        &shown,
        &[
            "Space / Tab",
            "← → / k j",
            "find any",
            "Enter",
            "Shift+K",
            "Y / N",
            "Esc",
            "theme",
            "demo",
            "pause",
            "this help",
            "q / Ctrl+C",
        ],
    );
}

#[test]
fn finder_keeps_the_end_of_a_long_query() {
    let mut scene = Scene::new(60, 16, PsychosisTier::Baseline);
    scene.optic.fuzzy_open = true;
    scene.optic.fuzzy_query = format!("{}END", "日x".repeat(60));
    assert_has(&all(&scene.draw(60, 16)), &["END█", "NO MATCH"]);
}

// ---- legibility ----

#[test]
fn text_has_strong_contrast_in_every_theme() {
    for theme in THEMES {
        let dim = theme.palette().text_dim;
        for tier in TIERS {
            let base = || Scene::new(80, 24, tier);
            let mut dead = base();
            dead.signs().nth(1).unwrap().blackout_remaining_ms = 9;
            let confirm = base().lock(1).confirm("chrome", 4102);
            for mut scene in [
                dead,
                base().help(),
                base().finder(),
                base().lock(1),
                confirm,
            ] {
                scene.theme = theme;
                scene.city.effective_temp_c = 90.0;
                // Glitches may dim a letter for one tick; the resting frame must not.
                scene.reduced_motion = true;
                let buf = scene.draw(80, 24);
                let letters =
                    |c: &&ratatui::buffer::Cell| c.symbol().chars().all(char::is_alphanumeric);
                for cell in buf.content.iter().filter(letters) {
                    let needed = if cell.fg == dim { 3.0 } else { 4.5 };
                    let ratio = contrast(cell.fg, cell.bg);
                    assert!(ratio >= needed, "{theme:?} {tier:?} {cell:?} {ratio}");
                }
            }
        }
        // The other half of a spiking sign's flicker.
        let mut scene = Scene::quiet(80, 24);
        scene.theme = theme;
        scene.city.elapsed_ms = TICK_MS;
        let sign = scene.sign_area(0);
        let cell = &scene.draw(80, 24)[(sign.x + 2, sign.y)];
        assert!(contrast(cell.fg, cell.bg) >= 4.5, "{theme:?} {cell:?}");
    }
}

#[test]
fn limited_terminals_get_no_rgb_and_no_unicode() {
    for (width, height) in [(80, 24), (60, 16), (30, 5)] {
        for tier in TIERS {
            let base = || Scene::new(width, height, tier);
            for mut scene in [base().lock(1), base().finder(), base().help()] {
                scene.caps = TermCaps {
                    truecolor: false,
                    unicode: false,
                };
                for cell in &scene.draw(width, height).content {
                    assert!(cell.symbol().is_ascii(), "{cell:?}");
                    assert!(!matches!(cell.fg, Color::Rgb(..)), "{cell:?}");
                    assert!(!matches!(cell.bg, Color::Rgb(..)), "{cell:?}");
                }
            }
        }
    }
    let mut scene = Scene::new(80, 24, PsychosisTier::Baseline);
    scene.caps.unicode = false;
    let shown = all(&scene.draw(80, 24));
    assert_has(&shown, &["CHROME 38%", "GPU 61 C"]);
    // Only the help hint: no glyph fell through to the unknown mark.
    let wide_name = "日本語プロセス";
    assert!(!shown.contains(wide_name));
    let header_and_border = shown.lines().take(4).collect::<String>();
    assert!(!header_and_border.contains('?'), "{shown}");
}
