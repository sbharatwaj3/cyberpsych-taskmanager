use super::*;
use UserAction::*;

const GEN: u64 = 1;

fn sample(sequence: u64) -> SystemSnapshot {
    let mut s = fixtures::snapshot(SourceKind::Live, GEN, sequence);
    // An app with a second process, and one that belongs to Windows.
    for p in &mut s.processes {
        match p.identity.pid {
            4110 => p.name = "rustc".into(),
            4109 => p.name = "explorer".into(),
            _ => {}
        }
    }
    s
}

fn list() -> TaskList {
    let mut list = TaskList::default();
    list.set_page(5);
    list.observe(&sample(0));
    list
}

fn selected(list: &TaskList) -> &Row {
    &list.state().rows[list.state().selected.unwrap()]
}

fn names(list: &TaskList) -> Vec<&str> {
    let rows = list.state().rows.iter();
    rows.map(|r| r.app_key.as_str()).collect()
}

fn banner(list: &TaskList) -> &str {
    list.state().banner.as_ref().map_or("", |b| &b.0)
}

fn find(list: &mut TaskList, text: &str) {
    list.handle(OpenFilter);
    for c in text.chars() {
        list.handle(FilterInput(c));
    }
    list.handle(FilterDone);
}

fn report(task: EndTask, outcome: KillOutcome, ended: usize) -> EndReport {
    EndReport {
        task,
        outcome,
        ended,
    }
}

#[test]
fn without_a_choice_the_top_row_is_selected_and_followed() {
    let mut l = list();
    assert_eq!(selected(&l).app_key, "rustc");
    let mut s = sample(1);
    let p = s.processes.iter_mut().find(|p| p.name == "obs_enc");
    p.unwrap().cpu_percent = Some(900.0);
    l.observe(&s);
    assert_eq!(selected(&l).app_key, "obs_enc");
}

#[test]
fn a_chosen_app_stays_selected_when_the_order_changes() {
    let mut l = list();
    l.handle(Move(1));
    let chosen = selected(&l).app_key.clone();
    let before = names(&l).join(" ");
    let mut s = sample(1);
    let p = s.processes.iter_mut().find(|p| p.name == "obs_enc");
    p.unwrap().cpu_percent = Some(900.0);
    l.observe(&s);
    assert_eq!(names(&l).join(" "), before, "holds still while navigating");
    l.tick(Duration::from_secs(4));
    s.sample_sequence = 2;
    l.observe(&s);
    assert_eq!(names(&l)[0], "obs_enc");
    assert_eq!(selected(&l).app_key, chosen);
}

#[test]
fn moving_stops_at_the_ends_and_scrolls() {
    let mut l = list();
    l.handle(Move(-3));
    assert_eq!((l.state().selected, l.state().offset), (Some(0), 0));
    l.handle(Last);
    let last = l.state().rows.len() - 1;
    assert_eq!(l.state().selected, Some(last));
    assert_eq!(l.state().offset, last + 1 - 5);
    l.handle(Move(i32::MAX));
    assert_eq!(l.state().selected, Some(last));
    l.handle(First);
    assert_eq!(l.state().offset, 0);
}

#[test]
fn an_app_opens_into_its_processes_and_closes_again() {
    let mut l = list();
    let apps = l.state().rows.len();
    l.handle(ToggleExpand);
    assert_eq!(l.state().rows.len(), apps + 2);
    l.handle(Move(1));
    assert!(matches!(selected(&l).key, RowKey::Process(_)));
    assert_eq!(selected(&l).app_key, "rustc");
    l.handle(Expand(false));
    assert_eq!(l.state().rows.len(), apps);
    assert_eq!(selected(&l).key, RowKey::App("rustc".into()));
    // One process has nothing to show.
    l.handle(Last);
    l.handle(ToggleExpand);
    assert_eq!(l.state().rows.len(), apps);
}

#[test]
fn search_matches_names_and_pids_and_escape_clears_it() {
    let mut l = list();
    let all = l.state().rows.len();
    find(&mut l, "CHRO");
    assert_eq!(names(&l), ["chrome"]);
    l.handle(Dismiss);
    assert_eq!(l.state().rows.len(), all);
    find(&mut l, "4107");
    assert_eq!(names(&l), ["obs_enc"]);
    l.handle(Dismiss);
    find(&mut l, "nothing like it");
    assert_eq!((l.state().rows.len(), l.state().selected), (0, None));
    l.handle(AskEndTask);
    assert!(l.state().confirm.is_none());
    // A tower can be clicked while the search hides its app.
    l.select_app("chrome");
    assert_eq!(selected(&l).app_key, "chrome");
    assert_eq!(l.state().rows.len(), all);
}

#[test]
fn the_selected_row_is_always_on_screen() {
    let on_screen = |l: &TaskList| {
        let s = l.state();
        (s.offset..s.offset + 5).contains(&s.selected.unwrap())
    };
    let mut l = list();
    find(&mut l, "warming_up");
    l.handle(Move(0));
    l.handle(Dismiss);
    assert_eq!(selected(&l).app_key, "warming_up");
    assert!(on_screen(&l));
    l.handle(First);
    l.tick(Duration::from_secs(4));
    let mut s = sample(1);
    for p in s.processes.iter_mut().filter(|p| p.name == "rustc") {
        p.cpu_percent = Some(0.0);
    }
    l.observe(&s);
    assert_eq!(selected(&l).app_key, "rustc");
    assert!(on_screen(&l), "{:?}", l.state().selected);
}

#[test]
fn sorting_goes_through_the_columns_and_back_to_the_top() {
    let mut l = list();
    l.handle(Last);
    l.handle(NextSort);
    assert_eq!(
        (l.state().sort, l.state().selected),
        (Metric::Memory, Some(0))
    );
    assert_eq!(names(&l)[0], "chrome");
    for _ in 0..3 {
        l.handle(NextSort);
    }
    assert_eq!((l.state().sort, names(&l)[0]), (Metric::Cpu, "rustc"));
}

#[test]
fn ending_an_app_asks_first_and_covers_its_processes_oldest_first() {
    let mut l = list();
    assert_eq!(l.handle(AskEndTask), None);
    let task = l.state().confirm.clone().expect("question");
    assert_eq!(task.targets.len(), 2);
    let born: Vec<_> = task
        .targets
        .iter()
        .map(|t| t.identity.creation_id)
        .collect();
    assert!(born.is_sorted());
    // Nothing else reacts while the question is up.
    l.handle(Move(1));
    l.handle(ToggleHelp);
    assert_eq!(selected(&l).app_key, "rustc");
    assert_eq!(l.handle(Confirm), Some(task));
    assert_eq!(l.handle(Confirm), None);
}

#[test]
fn ending_one_process_leaves_the_rest_of_its_app() {
    let mut l = list();
    l.handle(ToggleExpand);
    l.handle(Move(2));
    let RowKey::Process(chosen) = selected(&l).key.clone() else {
        panic!("not a process row");
    };
    l.handle(AskEndTask);
    let task = l.handle(Confirm).expect("task");
    assert_eq!(task.targets.len(), 1);
    assert_eq!(task.targets[0].identity, chosen);
}

#[test]
fn the_question_keeps_its_targets_when_the_list_changes() {
    let mut l = list();
    l.handle(AskEndTask);
    let before = l.state().confirm.clone();
    let mut s = sample(1);
    s.processes.reverse();
    for (i, p) in s.processes.iter_mut().enumerate() {
        p.cpu_percent = Some(i as f32 * 50.0);
    }
    l.observe(&s);
    assert_eq!(l.state().confirm, before);
    // All of its processes are gone, or their PIDs belong to others now.
    let mut s = sample(2);
    for p in s.processes.iter_mut().filter(|p| p.name == "rustc") {
        p.identity.creation_id = Some(5);
    }
    l.observe(&s);
    assert_eq!(l.state().confirm, None);
    assert!(banner(&l).contains("already closed"), "{}", banner(&l));
}

#[test]
fn system_programs_and_unreadable_ones_are_refused() {
    let mut l = list();
    for name in ["explorer", "unreadable"] {
        find(&mut l, name);
        assert!(selected(&l).is_locked, "{name}");
        l.handle(AskEndTask);
        assert!(l.state().confirm.is_none(), "{name}");
        assert!(banner(&l).contains("system"), "{}", banner(&l));
        l.handle(Dismiss);
    }
}

#[test]
fn blocking_withdraws_the_question_and_says_why() {
    let mut l = list();
    l.handle(AskEndTask);
    l.set_blocked(Some("the monitor is paused"));
    assert!(l.state().confirm.is_none());
    assert!(banner(&l).contains("paused"));
    l.handle(AskEndTask);
    assert!(l.state().confirm.is_none() && banner(&l).contains("paused"));
    l.set_blocked(None);
    l.handle(AskEndTask);
    l.handle(Dismiss);
    assert!(l.state().confirm.is_none());
    assert!(banner(&l).contains("nothing was ended"));
}

#[test]
fn one_live_task_at_a_time_until_its_final_answer() {
    let mut l = list();
    l.handle(AskEndTask);
    let task = l.handle(Confirm).unwrap();
    l.apply_report(&report(task.clone(), KillOutcome::Pending, 0));
    assert!(banner(&l).contains("Ending rustc"));
    find(&mut l, "chrome");
    l.handle(AskEndTask);
    assert!(l.state().confirm.is_none());
    assert!(banner(&l).contains("Still ending rustc"));
    l.apply_report(&report(task, KillOutcome::Flatlined, 2));
    assert_eq!(banner(&l), "Ended rustc (2 processes)");
    l.handle(AskEndTask);
    assert!(l.state().confirm.is_some());
}

#[test]
fn a_partial_result_is_not_reported_as_success() {
    let mut l = list();
    l.handle(AskEndTask);
    let task = l.handle(Confirm).unwrap();
    l.apply_report(&report(task.clone(), KillOutcome::PermissionDenied, 1));
    let text = banner(&l);
    assert!(text.starts_with("Ended 1 of 2 processes."), "{text}");
    assert!(text.contains("administrator"), "{text}");
    // Late answers from another source are dropped.
    let old = EndTask {
        source_generation: 77,
        ..task
    };
    l.show_banner("x");
    l.apply_report(&report(old, KillOutcome::Flatlined, 2));
    assert_eq!(banner(&l), "x");
}

#[test]
fn a_closed_app_leaves_the_selection_in_place() {
    let mut l = list();
    l.handle(Move(2));
    let gone = selected(&l).app_key.clone();
    let mut s = sample(1);
    s.processes.retain(|p| app_key(p) != gone);
    l.observe(&s);
    assert_eq!(l.state().selected, Some(2));
    assert_ne!(selected(&l).app_key, gone);
}

#[test]
fn changing_the_source_forgets_everything() {
    let mut l = list();
    l.handle(Move(1));
    l.handle(ToggleExpand);
    l.handle(AskEndTask);
    l.reset_source();
    let s = l.state();
    assert!(s.rows.is_empty() && s.confirm.is_none() && s.detail.is_none());
    assert_eq!(
        (s.selected, s.process_count, s.summary.as_str()),
        (None, 0, "")
    );
}

#[test]
fn the_summary_names_the_bottleneck() {
    let summary = |edit: fn(&mut SystemSnapshot)| {
        let mut s = sample(0);
        edit(&mut s);
        let mut l = TaskList::default();
        l.observe(&s);
        l.state().summary.clone()
    };
    assert_eq!(
        summary(|_| {}),
        "rustc uses the most CPU, 15.3%. chrome uses the most memory, 5.0 GB."
    );
    let full = summary(|s| s.ram_used_bytes = s.ram_total_bytes / 100 * 91);
    assert!(full.starts_with("Memory is 91% full. chrome"), "{full}");
    let busy = summary(|s| s.cpu_total_percent = Some(83.0));
    assert!(
        busy.starts_with("The processor is 83% busy. rustc"),
        "{busy}"
    );
    let hot = summary(|s| s.gpu.as_mut().unwrap().temp_celsius = Some(92.0));
    assert!(hot.starts_with("Running hot at 92°C"), "{hot}");
    assert!(summary(|s| s.cpu_total_percent = None).contains("first readings"));
}

#[test]
fn histories_are_bounded_and_forget_closed_apps() {
    let mut l = TaskList::default();
    for i in 0..100 {
        let mut s = sample(i);
        s.processes[3].name = format!("short-lived-{i}");
        l.observe(&s);
    }
    assert_eq!(l.histories.len(), l.apps.len());
    assert!(l.histories.values().all(|h| h.len() <= HISTORY_LEN));
    assert_eq!(
        l.state().detail.as_ref().unwrap().cpu_history.len(),
        HISTORY_LEN
    );
}
