use super::*;
use crate::simulation::CitySimulation;
use crate::tasks::TaskList;
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

/// A screen's worth of state, built the way the application does it.
struct Scene {
    city: CitySimulation,
    tasks: TaskList,
    trends: Trends,
    snapshot: SystemSnapshot,
    view: ViewMode,
    theme: ThemeId,
    status: SourceStatus,
    reduced_motion: bool,
    caps: TermCaps,
}

impl Scene {
    fn new(width: u16, height: u16, snapshot: SystemSnapshot) -> Self {
        let mut scene = Self {
            city: CitySimulation::new(7, 0, 0),
            tasks: TaskList::default(),
            trends: Trends {
                cpu: vec![Some(40.0); 30],
                ..Default::default()
            },
            snapshot,
            view: ViewMode::Split,
            theme: ThemeId::MidnightGrid,
            status: SourceStatus {
                kind: SourceKind::Live,
                label: "Windows",
                phase: SamplePhase::Fresh,
                paused: false,
            },
            reduced_motion: false,
            caps: TermCaps {
                truecolor: true,
                unicode: true,
            },
        };
        scene.fit(width, height);
        scene.tasks.observe(&scene.snapshot);
        let apps = scene.tasks.apps().to_vec();
        scene.city.observe(&scene.snapshot, &apps, Metric::Cpu);
        scene.pass(3_000);
        scene
    }

    fn quiet(width: u16, height: u16) -> Self {
        Self::new(width, height, fixtures::snapshot(SourceKind::Live, 1, 0))
    }

    fn overloaded(width: u16, height: u16) -> Self {
        let mut scene = Self::quiet(width, height);
        for i in 1..30 {
            scene.snapshot = fixtures::overload_snapshot(SourceKind::Live, 1, i);
            scene.snapshot.processes[0].cpu_percent = Some(i as f32 * 40.0);
            let apps = scene.tasks.apps().to_vec();
            scene.city.observe(&scene.snapshot, &apps, Metric::Cpu);
        }
        assert_eq!(
            scene.city.state().psychosis.tier,
            PsychosisTier::NeuralOverload
        );
        scene
    }

    fn fit(&mut self, width: u16, height: u16) {
        let l = screen_layout(Rect::new(0, 0, width, height), self.view);
        self.city.resize(l.city.width, l.city.height);
        self.tasks.set_page(l.table.height.saturating_sub(1).into());
    }

    fn pass(&mut self, ms: u64) {
        for _ in 0..ms / 50 {
            self.city.advance(Duration::from_millis(50));
        }
    }

    fn draw(&self, width: u16, height: u16) -> Buffer {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        let view = RenderView {
            city: self.city.state(),
            snapshot: Some(&self.snapshot),
            tasks: self.tasks.state(),
            trends: &self.trends,
            view: self.view,
            palette: self.theme.palette(),
            status: self.status,
            reduced_motion: self.reduced_motion,
            caps: self.caps,
        };
        render(&mut buf, area, &view);
        buf
    }
}

fn text(buf: &Buffer, area: Rect) -> String {
    let mut out = String::new();
    for y in area.top()..area.bottom() {
        let mut x = area.left();
        while x < area.right() {
            let symbol = buf[(x, y)].symbol();
            out += symbol;
            x += symbol.width().max(1) as u16;
        }
        out.push('\n');
    }
    out
}

fn all(buf: &Buffer) -> String {
    text(buf, buf.area)
}

fn assert_has(shown: &str, parts: &[&str]) {
    for part in parts {
        assert!(shown.contains(part), "{part:?} missing in\n{shown}");
    }
}

fn contrast(a: Color, b: Color) -> f32 {
    let luminance = |c: Color| {
        let linear = channels(c).map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

const SIZES: [(u16, u16); 9] = [
    (0, 0),
    (1, 1),
    (20, 3),
    (60, 16),
    (79, 23),
    (80, 24),
    (124, 30),
    (160, 48),
    (280, 73),
];
const VIEWS: [ViewMode; 3] = [ViewMode::Split, ViewMode::List, ViewMode::City];

fn no_size_or_overlay_panics(mut scene: Scene) {
    let actions = [
        UserAction::Dismiss,
        UserAction::ToggleExpand,
        UserAction::ToggleHelp,
        UserAction::ToggleHelp,
        UserAction::AskEndTask,
    ];
    for action in actions {
        scene.tasks.handle(action);
        for view in VIEWS {
            for (w, h) in SIZES {
                scene.view = view;
                scene.fit(w, h);
                scene.draw(w, h);
            }
        }
    }
}

#[test]
fn no_size_panics_when_calm() {
    no_size_or_overlay_panics(Scene::quiet(160, 48));
}

#[test]
fn no_size_panics_when_overloaded() {
    no_size_or_overlay_panics(Scene::overloaded(160, 48));
}

#[test]
fn a_city_that_does_not_fit_the_screen_does_not_panic() {
    // For one frame after a resize the city may still have the old size.
    let scene = Scene::overloaded(280, 73);
    for (w, h) in SIZES {
        scene.draw(w, h);
    }
}

#[test]
fn too_small_shows_the_way_out() {
    let shown = all(&Scene::quiet(80, 24).draw(40, 10));
    assert_has(&shown, &["Window too small", "40x10", "60x16", "q quits"]);
    assert_has(&all(&Scene::quiet(80, 24).draw(9, 1)), &["q quits"]);
}

#[test]
fn every_app_shows_its_name_count_and_readings() {
    let shown = all(&Scene::quiet(160, 48).draw(160, 48));
    assert_has(
        &shown,
        &[
            "Windows",
            "11 apps, 12 processes",
            "▼ CPU",
            "Memory",
            "GPU",
            "Disk I/O",
            "rustc",
            "15.2%",
            "chrome (2)",
            "5.1 GB",
            "Del End task",
        ],
    );
}

#[test]
fn numbers_line_up_under_their_titles() {
    let scene = Scene::quiet(100, 40);
    let buf = scene.draw(100, 40);
    let l = screen_layout(buf.area, ViewMode::Split);
    for (_, x, width) in table_columns(l.table) {
        for y in l.table.top()..l.table.top() + 11 {
            let last = x + width - 1;
            assert_eq!(buf[(last, y)].symbol(), " ", "row {y}");
            assert_ne!(buf[(last - 1, y)].symbol(), " ", "row {y}");
        }
    }
}

#[test]
fn the_list_and_the_towers_share_their_colors() {
    let scene = Scene::quiet(160, 48);
    let buf = scene.draw(160, 48);
    let l = screen_layout(buf.area, ViewMode::Split);
    let rows = &scene.tasks.state().rows;
    for tower in &scene.city.state().towers {
        let at = rows
            .iter()
            .position(|r| r.app_key == tower.app_key)
            .unwrap();
        let swatch = &buf[(l.table.x + 1, l.table.y + 1 + at as u16)];
        assert_eq!(swatch.symbol(), "█");
        assert_eq!(swatch.fg, APP_COLORS[tower.slot]);
    }
}

#[test]
fn unknown_values_are_dashes_and_estimates_say_so() {
    let mut scene = Scene::new(160, 48, fixtures::warmup_snapshot(1));
    let shown = all(&scene.draw(160, 48));
    assert_has(&shown, &["CPU --", "GPU --", "Disk --", "Network --"]);
    assert!(!shown.contains("0.0%"), "{shown}");
    scene.snapshot = fixtures::snapshot(SourceKind::Live, 1, 1);
    scene.snapshot.gpu = None;
    assert_has(&all(&scene.draw(160, 48)), &["about 60°C"]);
    scene.snapshot.sensor_celsius = Some(51.0);
    let shown = all(&scene.draw(160, 48));
    assert!(
        shown.contains("51°C") && !shown.contains("about"),
        "{shown}"
    );
}

#[test]
fn header_states_the_load_and_what_is_wrong() {
    let mut scene = Scene::quiet(80, 24);
    assert_has(&all(&scene.draw(80, 24)), &["Busy", "Net 970 KB/s"]);
    scene.status.phase = SamplePhase::Stale;
    scene.status.paused = true;
    let shown = all(&scene.draw(80, 24));
    assert_has(
        &shown,
        &["Not updating", "Paused", "No answer from the system"],
    );
    let scene = Scene::overloaded(80, 24);
    assert_has(&all(&scene.draw(80, 24)), &["Overloaded"]);
}

#[test]
fn the_question_is_whole_and_on_top_at_the_smallest_size() {
    for (w, h) in [(60, 16), (80, 24), (160, 48)] {
        let mut scene = Scene::overloaded(w, h);
        scene.tasks.handle(UserAction::Move(1));
        scene.tasks.handle(UserAction::AskEndTask);
        let buf = scene.draw(w, h);
        let [dialog, yes, no] = confirm_layout(buf.area);
        let shown = text(&buf, dialog);
        assert_has(
            &shown,
            &["End chrome?", "All 2 of its", "Unsaved work", "Cancel"],
        );
        assert_has(&text(&buf, yes), &["Y  End task"]);
        assert_has(&text(&buf, no), &["N  Cancel"]);
        scene.status.label = "Linux";
        assert_has(&all(&scene.draw(w, h)), &["asked to close"]);
    }
}

#[test]
fn untrusted_names_stay_inert_and_aligned() {
    let mut s = fixtures::snapshot(SourceKind::Live, 1, 0);
    let hostile = [
        "\u{1b}[31mred\u{202e}evil",
        "日本語日本語日本語日本語日本語日本語日本語日本語",
        "👩‍🚀👩‍🚀👩‍🚀 astronaut",
        "لا لا لا لا لا لا لا لا لا لا لا لا لا",
    ];
    for (p, name) in s.processes.iter_mut().zip(hostile) {
        p.name = sanitize(name);
        p.title = Some(sanitize(name));
    }
    for (w, h) in [(60, 16), (80, 24), (160, 48)] {
        let mut scene = Scene::new(w, h, s.clone());
        for i in 0..4 {
            scene.tasks.handle(UserAction::Move(i32::from(i > 0)));
            scene.tasks.handle(UserAction::AskEndTask);
            let buf = scene.draw(w, h);
            scene.tasks.handle(UserAction::Dismiss);
            for cell in &buf.content {
                assert!(!cell.symbol().chars().any(char::is_control));
            }
            let l = screen_layout(buf.area, ViewMode::Split);
            let [dialog, ..] = confirm_layout(buf.area);
            for y in dialog.top() + 1..dialog.bottom() {
                assert_eq!(buf[(dialog.x, y)].symbol(), "▌");
            }
            let (_, x, width) = table_columns(l.table)[0];
            let head = buf[(x + width - 2, l.table.y)].symbol();
            assert!(
                head == "U" || dialog.contains((x, l.table.y).into()),
                "{head}"
            );
        }
    }
}

#[test]
fn search_text_and_an_empty_result_are_explained() {
    let mut scene = Scene::quiet(80, 24);
    scene.tasks.handle(UserAction::OpenFilter);
    for c in "zzz".chars() {
        scene.tasks.handle(UserAction::FilterInput(c));
    }
    let shown = all(&scene.draw(80, 24));
    assert_has(&shown, &["Search: zzz█", "Nothing matches", "Esc clears"]);
}

#[test]
fn a_message_takes_over_the_footer() {
    let mut scene = Scene::quiet(60, 16);
    scene.tasks.show_banner("Ended chrome (2 processes)");
    let shown = all(&scene.draw(60, 16));
    assert_has(&shown, &["Ended chrome (2 processes)"]);
}

#[test]
fn help_explains_the_city_as_well() {
    let mut scene = Scene::quiet(80, 24);
    scene.tasks.handle(UserAction::ToggleHelp);
    let shown = all(&scene.draw(80, 24));
    assert_has(
        &shown,
        &["Del", "search", "Towers", "Horizon", "Moon", "Rain, quay"],
    );
}

#[test]
fn signs_are_legible_whatever_is_behind_them() {
    for mut scene in [Scene::quiet(160, 48), Scene::overloaded(160, 48)] {
        for theme in [ThemeId::MidnightGrid, ThemeId::Ghost] {
            scene.theme = theme;
            for _ in 0..10 {
                scene.pass(350);
                let buf = scene.draw(160, 48);
                let area = screen_layout(buf.area, ViewMode::Split).city;
                for t in &scene.city.state().towers {
                    let rect = signs::sign_rect(area, t).unwrap();
                    let shown = text(&buf, rect);
                    let name: String = t.name.chars().take(5).collect();
                    assert_has(&shown, &[&name, &t.reading]);
                    for pos in rect.positions().filter(|p| buf[*p].symbol() != " ") {
                        let cell = &buf[pos];
                        assert!(contrast(cell.fg, cell.bg) >= 4.5, "{shown} {cell:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn background_windows_light_up_with_memory_use() {
    let lit = |used: u64| {
        let mut s = fixtures::snapshot(SourceKind::Live, 1, 0);
        s.ram_used_bytes = s.ram_total_bytes / 100 * used;
        s.processes.clear();
        let buf = Scene::new(160, 48, s).draw(160, 48);
        let area = screen_layout(buf.area, ViewMode::Split).city;
        let warm = |c: Color| channels(c)[0] > 100 && channels(c)[2] < 120;
        area.positions()
            .filter(|p| p.y > area.height / 2 && (warm(buf[*p].fg) || warm(buf[*p].bg)))
            .count()
    };
    let (low, mid, high) = (lit(10), lit(50), lit(95));
    assert!(low < mid && mid < high, "{low} {mid} {high}");
}

#[test]
fn effects_never_leave_the_city() {
    let mut scene = Scene::overloaded(120, 40);
    let l = screen_layout(Rect::new(0, 0, 120, 40), ViewMode::Split);
    let outside = |buf: &Buffer| -> Vec<_> {
        let all = buf.area.positions();
        let steady = all.filter(|p| !l.city.contains(*p));
        steady.map(|p| buf[p].clone()).collect()
    };
    let before = scene.draw(120, 40);
    scene.pass(1_000);
    let after = scene.draw(120, 40);
    assert_eq!(outside(&before), outside(&after));
    assert_ne!(before, after);
}

#[test]
fn reduced_motion_holds_the_picture() {
    let mut scene = Scene::overloaded(120, 40);
    scene.reduced_motion = true;
    scene.city.set_reduced_motion(true);
    let before = scene.draw(120, 40);
    scene.pass(5_000);
    assert_eq!(before, scene.draw(120, 40));
}

#[test]
fn nothing_flashes_more_than_three_times_a_second() {
    let mut scene = Scene::overloaded(120, 40);
    let area = screen_layout(Rect::new(0, 0, 120, 40), ViewMode::Split).city;
    let tower = scene.city.state().towers.iter().find(|t| t.is_spiking);
    let tower = tower.expect("a spiking tower").clone();
    let roof = waterline(area.height) - tower.height_px.round() as u16;
    let at = (area.x + tower.x + tower.width / 2, area.y + roof / 2);
    let mut last = scene.draw(120, 40)[at].clone();
    let mut changes = 0;
    for _ in 0..100 {
        scene.pass(50);
        let now = scene.draw(120, 40)[at].clone();
        changes += usize::from(now.fg != last.fg);
        last = now;
    }
    assert!(changes <= 15, "{changes} changes in 5 s");
}

#[test]
fn text_has_strong_contrast_in_every_theme() {
    use ThemeId::*;
    for theme in [MidnightGrid, RedCircuit, AmberRain, Ghost] {
        let mut scene = Scene::quiet(160, 48);
        scene.theme = theme;
        let buf = scene.draw(160, 48);
        let l = screen_layout(buf.area, ViewMode::Split);
        for area in [l.header, l.summary, l.table, l.footer] {
            for pos in area.positions() {
                let cell = &buf[pos];
                if cell.symbol().chars().all(char::is_alphanumeric) {
                    let ratio = contrast(cell.fg, cell.bg);
                    assert!(ratio >= 3.4, "{theme:?} {pos}: {ratio} {cell:?}");
                }
            }
        }
    }
}

#[test]
fn limited_terminals_get_no_rgb_and_no_unicode() {
    let mut scene = Scene::overloaded(160, 48);
    scene.caps = TermCaps {
        truecolor: false,
        unicode: false,
    };
    for action in [UserAction::Dismiss, UserAction::ToggleHelp] {
        scene.tasks.handle(action);
        for cell in &scene.draw(160, 48).content {
            assert!(cell.symbol().is_ascii(), "{cell:?}");
            assert!(!matches!(cell.fg, Color::Rgb(..)) && !matches!(cell.bg, Color::Rgb(..)));
        }
    }
    let ours = "▸▾▼↑↓●▌▐█━│╲·…°░▒▓╳⣿";
    let mut buf = Buffer::with_lines([ours]);
    let area = buf.area;
    caps::apply(&mut buf, area, scene.caps);
    assert!(!all(&buf).contains('?'), "{}", all(&buf));
}
