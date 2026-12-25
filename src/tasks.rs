//! The task list: grouping, sorting, filtering, selection and the "End task" question.
//! Performs no I/O.

use crate::contracts::*;
use crate::optic::is_protected_name;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const BANNER_MS: u32 = 5000;
const NAME_WIDTH: usize = 32;
const FILTER_LEN: usize = 40;
/// Rows stay where they are for this long after a selection key, so that the list does not
/// move under the cursor.
const HOLD_ORDER: Duration = Duration::from_secs(3);
const MEMORY_HIGH: f32 = 85.0;
const CPU_HIGH: f32 = 70.0;
const HOT_CELSIUS: f32 = 85.0;

#[derive(Default)]
pub struct TaskList {
    state: TaskListState,
    snapshot: Option<SystemSnapshot>,
    /// In display order, unfiltered.
    apps: Vec<AppUsage>,
    /// `None` follows the top row until the user picks something.
    selected: Option<RowKey>,
    expanded: HashSet<String>,
    /// CPU percent and memory bytes per app, one entry per sample.
    histories: HashMap<String, Vec<(f32, f32)>>,
    hold_order: Duration,
    page: usize,
    /// Confirmed, no final outcome yet. Outlives a source switch, as the signal does.
    in_flight: Vec<EndTask>,
    /// Why ending tasks is currently refused.
    blocked: Option<String>,
}

fn short(name: &str) -> String {
    fit_text(name, NAME_WIDTH)
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "process" } else { "processes" }
}

fn push_history<T>(history: &mut Vec<T>, value: T) {
    if history.len() == HISTORY_LEN {
        history.remove(0);
    }
    history.push(value);
}

fn can_end(process: &ProcessSample) -> bool {
    let id = &process.identity;
    id.creation_id.is_some() && id.owner_id.is_some() && !is_protected_name(&process.name)
}

impl TaskList {
    pub fn state(&self) -> &TaskListState {
        &self.state
    }

    /// Every app, biggest first by the current column.
    pub fn apps(&self) -> &[AppUsage] {
        &self.apps
    }

    pub fn observe(&mut self, snapshot: &SystemSnapshot) {
        self.apps = group_apps(snapshot);
        let mut old = std::mem::take(&mut self.histories);
        for app in &self.apps {
            let mut history = old.remove(&app.key).unwrap_or_default();
            if let Some(cpu) = app.usage.cpu_percent {
                push_history(&mut history, (cpu, app.usage.memory_bytes as f32));
            }
            self.histories.insert(app.key.clone(), history);
        }
        self.expanded.retain(|key| self.histories.contains_key(key));
        self.snapshot = Some(snapshot.clone());
        if let Some(task) = &self.state.confirm {
            let running = |r: &FlatlineRequest| {
                let mut processes = snapshot.processes.iter();
                processes.any(|p| p.identity == r.identity)
            };
            if !task.targets.iter().any(running) {
                let gone = format!("{} has already closed", short(&task.title));
                self.cancel_question(&gone);
            }
        }
        self.arrange();
        self.keep_selection_visible();
    }

    /// Drops everything tied to the old source. Called at the instant of a mode switch.
    pub fn reset_source(&mut self) {
        self.cancel_question("the data source changed");
        self.snapshot = None;
        self.apps.clear();
        self.histories.clear();
        self.expanded.clear();
        self.selected = None;
        self.hold_order = Duration::ZERO;
        self.arrange();
    }

    /// Rows that fit on the screen.
    pub fn set_page(&mut self, rows: usize) {
        if self.page != rows {
            self.page = rows;
            self.keep_selection_visible();
        }
    }

    /// While refused (stale data, paused, screen too small) an open question is withdrawn.
    pub fn set_blocked(&mut self, reason: Option<&str>) {
        if let Some(reason) = reason {
            self.cancel_question(reason);
        }
        self.blocked = reason.map(str::to_owned);
    }

    pub fn tick(&mut self, dt: Duration) {
        self.hold_order = self.hold_order.saturating_sub(dt);
        // Rounded up, so frames shorter than a millisecond still make progress.
        let ms = u32::try_from(dt.as_micros().div_ceil(1000)).unwrap_or(u32::MAX);
        let banner = self.state.banner.take();
        self.state.banner = banner
            .map(|(text, left)| (text, left.saturating_sub(ms)))
            .filter(|(_, left)| *left > 0);
    }

    pub fn show_banner(&mut self, message: impl Into<String>) {
        self.state.banner = Some((message.into(), BANNER_MS));
    }

    /// Applies one intent. Returns a task only when the user confirmed it; the caller submits it
    /// and, if that is declined, feeds a `Failed` report back.
    pub fn handle(&mut self, action: UserAction) -> Option<EndTask> {
        use UserAction::*;
        if self.state.confirm.is_some() {
            match action {
                Confirm => {
                    let task = self.state.confirm.take()?;
                    self.in_flight.push(task.clone());
                    return Some(task);
                }
                Dismiss => self.cancel_question("nothing was ended"),
                _ => {}
            }
            return None;
        }
        if self.state.show_help {
            if matches!(action, ToggleHelp | Dismiss) {
                self.state.show_help = false;
            }
            return None;
        }
        match action {
            ToggleHelp => self.state.show_help = true,
            Move(by) => {
                let at = self.state.selected.unwrap_or(0) as i64 + i64::from(by);
                self.select_index(usize::try_from(at).unwrap_or(0));
            }
            First => self.select_index(0),
            Last => self.select_index(usize::MAX),
            Expand(open) => self.expand(open),
            ToggleExpand => {
                let open = self.current().is_some_and(|row| !row.expanded);
                self.expand(open);
            }
            SortBy(metric) => {
                self.state.sort = metric;
                self.hold_order = Duration::ZERO;
                self.selected = None;
                self.arrange();
            }
            NextSort => {
                let at = Metric::ALL.iter().position(|m| *m == self.state.sort);
                let next = Metric::ALL[(at.unwrap_or(0) + 1) % Metric::ALL.len()];
                return self.handle(SortBy(next));
            }
            OpenFilter => self.state.typing = true,
            FilterInput(c) if self.state.typing => {
                if self.state.filter.chars().count() < FILTER_LEN {
                    let clean = sanitize(c.encode_utf8(&mut [0; 4]));
                    self.state.filter.push_str(&clean);
                    self.refilter();
                }
            }
            FilterBackspace if self.state.typing => {
                self.state.filter.pop();
                self.refilter();
            }
            FilterDone => self.state.typing = false,
            Dismiss => {
                self.state.typing = false;
                if !self.state.filter.is_empty() {
                    self.state.filter.clear();
                    self.hold_order = Duration::ZERO;
                    self.arrange();
                    self.keep_selection_visible();
                }
            }
            AskEndTask => self.ask(),
            _ => {}
        }
        None
    }

    /// Selects the row at this index, as a click does. Clicking the selected row opens it.
    pub fn click_row(&mut self, index: usize) {
        if index >= self.state.rows.len() {
            return;
        }
        if self.selected.is_some() && self.state.selected == Some(index) {
            self.handle(UserAction::ToggleExpand);
        } else {
            self.select_index(index);
        }
    }

    /// Selects an app wherever it is in the list, as a click on its tower does.
    pub fn select_app(&mut self, key: &str) {
        if !self.matches_filter(key) {
            self.state.filter.clear();
        }
        self.selected = Some(RowKey::App(key.to_owned()));
        self.arrange();
        self.keep_selection_visible();
    }

    /// Shows the outcome. Reports from another generation are ignored.
    pub fn apply_report(&mut self, report: &EndReport) {
        let EndReport {
            task,
            outcome,
            ended,
        } = report;
        if *outcome != KillOutcome::Pending {
            self.in_flight.retain(|t| t != task);
        }
        let current = self.snapshot.as_ref().map(|s| s.source_generation);
        if current != Some(task.source_generation) {
            return;
        }
        let who = short(&task.title);
        let total = task.targets.len();
        let problem = |what: String| match ended {
            0 => what,
            n => format!("Ended {n} of {total} processes. {what}"),
        };
        self.show_banner(match outcome {
            KillOutcome::Pending => format!("Ending {who}..."),
            KillOutcome::Flatlined if total > 1 => {
                format!("Ended {who} ({total} {})", plural(total))
            }
            KillOutcome::Flatlined => format!("Ended {who}"),
            KillOutcome::StillRunning => problem(format!("{who} has not closed yet")),
            KillOutcome::Protected { reason } => problem(format!("{who} is protected: {reason}")),
            KillOutcome::AlreadyExited => format!("{who} had already closed"),
            KillOutcome::IdentityChanged => problem(format!(
                "{who} changed in the meantime, so it was left alone"
            )),
            KillOutcome::Unsupported { reason } => problem(format!("Not possible here: {reason}")),
            KillOutcome::PermissionDenied => {
                problem(format!("{who} needs administrator rights to end"))
            }
            KillOutcome::Failed { error } => problem(format!("Could not end {who}: {error}")),
        });
    }

    fn current(&self) -> Option<&Row> {
        self.state.rows.get(self.state.selected?)
    }

    fn select_index(&mut self, index: usize) {
        let index = index.min(self.state.rows.len().saturating_sub(1));
        if let Some(row) = self.state.rows.get(index) {
            self.selected = Some(row.key.clone());
            self.hold_order = HOLD_ORDER;
            self.build_rows();
            self.keep_selection_visible();
        }
    }

    fn expand(&mut self, open: bool) {
        let Some(row) = self.current() else { return };
        let key = row.app_key.clone();
        if open && row.count > 1 {
            self.selected = Some(row.key.clone());
            self.expanded.insert(key);
        } else if !open && self.expanded.remove(&key) {
            self.selected = Some(RowKey::App(key));
        }
        self.hold_order = HOLD_ORDER;
        self.build_rows();
        self.keep_selection_visible();
    }

    fn refilter(&mut self) {
        self.selected = None;
        self.hold_order = Duration::ZERO;
        self.state.offset = 0;
        self.arrange();
    }

    fn matches_filter(&self, key: &str) -> bool {
        let wanted = self.state.filter.trim().to_lowercase();
        let app = self.apps.iter().find(|a| a.key == key);
        wanted.is_empty()
            || app.is_some_and(|a| {
                a.key.to_lowercase().contains(&wanted)
                    || self.snapshot.as_ref().is_some_and(|s| {
                        let mut pids = a.members.iter().map(|&i| s.processes[i].identity.pid);
                        pids.any(|pid| pid.to_string() == wanted)
                    })
            })
    }

    /// Orders the apps, then rebuilds the rows.
    fn arrange(&mut self) {
        sort_apps(&mut self.apps, self.state.sort);
        if !self.hold_order.is_zero() {
            let mut places = HashMap::new();
            for (i, row) in self.state.rows.iter().enumerate() {
                places.entry(row.app_key.clone()).or_insert(i);
            }
            self.apps
                .sort_by_key(|a| places.get(&a.key).copied().unwrap_or(usize::MAX));
        }
        self.build_rows();
        self.state.summary = self.summary();
    }

    fn build_rows(&mut self) {
        let mut rows = Vec::new();
        if let Some(snapshot) = &self.snapshot {
            for app in self.apps.iter().filter(|a| self.matches_filter(&a.key)) {
                let expanded = self.expanded.contains(&app.key) && app.members.len() > 1;
                let mut members: Vec<_> = app
                    .members
                    .iter()
                    .map(|&i| &snapshot.processes[i])
                    .collect();
                rows.push(Row {
                    key: RowKey::App(app.key.clone()),
                    app_key: app.key.clone(),
                    name: app.name.clone(),
                    count: members.len(),
                    expanded,
                    usage: app.usage,
                    is_locked: !members.iter().any(|p| can_end(p)),
                });
                if !expanded {
                    continue;
                }
                sort_members(&mut members, snapshot, self.state.sort);
                rows.extend(members.into_iter().map(|p| Row {
                    key: RowKey::Process(p.identity.clone()),
                    app_key: app.key.clone(),
                    name: format!("{} (PID {})", p.name, p.identity.pid),
                    count: 1,
                    expanded: false,
                    usage: Usage::of(p, snapshot),
                    is_locked: !can_end(p),
                }));
            }
            self.state.process_count = snapshot.processes.len();
        } else {
            self.state.process_count = 0;
        }
        self.state.app_count = self.apps.len();

        let last = rows.len().saturating_sub(1);
        let at = match &self.selected {
            None => 0,
            Some(key) => match rows.iter().position(|r| r.key == *key) {
                Some(at) => at,
                None => {
                    // It closed. Stay at the same place instead of jumping to the top.
                    let at = self.state.selected.unwrap_or(0).min(last);
                    self.selected = rows.get(at).map(|r| r.key.clone());
                    at
                }
            },
        };
        self.state.selected = (!rows.is_empty()).then_some(at);
        self.state.rows = rows;
        self.state.offset = self.state.offset.min(last);
        if self.selected.is_none() {
            self.state.offset = 0;
        }
        self.state.detail = self.detail();
    }

    fn keep_selection_visible(&mut self) {
        let (at, page) = (self.state.selected.unwrap_or(0), self.page.max(1));
        if at < self.state.offset {
            self.state.offset = at;
        } else if at >= self.state.offset + page {
            self.state.offset = at + 1 - page;
        }
    }

    fn detail(&self) -> Option<Detail> {
        let (snapshot, row) = (self.snapshot.as_ref()?, self.current()?);
        let app = self.apps.iter().find(|a| a.key == row.app_key)?;
        let mut members: Vec<_> = app
            .members
            .iter()
            .map(|&i| &snapshot.processes[i])
            .collect();
        sort_members(&mut members, snapshot, self.state.sort);
        let history = self.histories.get(&app.key);
        let history = history.map_or(&[][..], Vec::as_slice);
        Some(Detail {
            app_key: app.key.clone(),
            name: app.name.clone(),
            count: members.len(),
            usage: app.usage,
            path: members.iter().find_map(|p| p.exe_path.clone()),
            endable: members.iter().filter(|p| can_end(p)).count(),
            cpu_history: history.iter().map(|h| h.0).collect(),
            memory_history: history.iter().map(|h| h.1).collect(),
            processes: members
                .iter()
                .map(|p| (p.identity.pid, Usage::of(p, snapshot)))
                .collect(),
        })
    }

    fn ask(&mut self) {
        let (Some(row), Some(snapshot)) = (self.current(), &self.snapshot) else {
            return self.show_banner("Nothing is selected");
        };
        let title = match &row.key {
            RowKey::App(_) => row.name.clone(),
            RowKey::Process(id) => {
                let process = snapshot.processes.iter().find(|p| p.identity == *id);
                process.map_or_else(String::new, |p| p.name.clone())
            }
        };
        let mut targets: Vec<_> = snapshot
            .processes
            .iter()
            .filter(|p| match &row.key {
                RowKey::App(key) => app_key(p) == *key,
                RowKey::Process(id) => p.identity == *id,
            })
            .filter(|p| can_end(p))
            .map(|p| FlatlineRequest {
                identity: p.identity.clone(),
                displayed_name: p.name.clone(),
                source_generation: snapshot.source_generation,
            })
            .collect();
        targets.sort_by_key(|t| (t.identity.creation_id, t.identity.pid));
        let task = EndTask {
            app_key: row.app_key.clone(),
            title,
            app_size: row.count,
            source: snapshot.source,
            source_generation: snapshot.source_generation,
            targets,
        };
        let live = task.source == SourceKind::Live;
        let earlier = self
            .in_flight
            .iter()
            .find(|t| t.app_key == task.app_key || (live && t.source == SourceKind::Live));
        if let Some(reason) = &self.blocked {
            self.show_banner(format!("Tasks can't be ended right now: {reason}"));
        } else if task.targets.is_empty() {
            let name = short(&task.title);
            self.show_banner(format!(
                "{name} belongs to the system, so it can't be ended"
            ));
        } else if let Some(earlier) = earlier {
            self.show_banner(format!("Still ending {}", short(&earlier.title)));
        } else {
            self.selected = Some(row.key.clone());
            self.state.confirm = Some(task);
        }
    }

    fn cancel_question(&mut self, reason: &str) {
        if self.state.confirm.take().is_some() {
            self.show_banner(format!("Cancelled: {reason}"));
        }
    }

    /// Names the bottleneck and who is behind it.
    fn summary(&self) -> String {
        let Some(s) = &self.snapshot else {
            return String::new();
        };
        let top = |metric: Metric| {
            let mut apps = self.apps.iter();
            let first = apps.next()?;
            let most = apps.fold(first, |a, b| {
                if b.usage.amount(metric) > a.usage.amount(metric) {
                    b
                } else {
                    a
                }
            });
            Some((short(&most.name), most.usage.reading(metric)))
        };
        let (Some(cpu), Some((busiest, busy)), Some((biggest, big))) =
            (s.cpu_total_percent, top(Metric::Cpu), top(Metric::Memory))
        else {
            return "Taking the first readings...".into();
        };
        let memory = s.ram_ratio() * 100.0;
        let hot = s
            .thermal()
            .filter(|t| !t.is_proxy && t.celsius >= HOT_CELSIUS);
        if memory >= MEMORY_HIGH {
            format!("Memory is {memory:.0}% full. {biggest} uses the most, {big}.")
        } else if cpu >= CPU_HIGH {
            format!("The processor is {cpu:.0}% busy. {busiest} uses the most, {busy}.")
        } else if let Some(t) = hot {
            let degrees = t.celsius;
            format!("Running hot at {degrees:.0}°C. {busiest} is the busiest, {busy} CPU.")
        } else if busiest == biggest {
            format!("{busiest} uses the most: {busy} CPU and {big} of memory.")
        } else {
            format!("{busiest} uses the most CPU, {busy}. {biggest} uses the most memory, {big}.")
        }
    }
}

fn sort_members(members: &mut [&ProcessSample], snapshot: &SystemSnapshot, metric: Metric) {
    members.sort_by(|a, b| {
        let amount = |p, m| Usage::of(p, snapshot).amount(m);
        amount(b, metric)
            .total_cmp(&amount(a, metric))
            .then(b.memory_bytes.cmp(&a.memory_bytes))
            .then(a.identity.pid.cmp(&b.identity.pid))
    });
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
