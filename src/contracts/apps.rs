//! Processes grouped into the programs a person recognizes, the way Task Manager lists them.

use super::telemetry::{ProcessSample, SystemSnapshot};
use std::collections::HashMap;

/// A column of the list. Sorting by one also makes it the height of the towers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metric {
    #[default]
    Cpu,
    Memory,
    Gpu,
    Io,
}

impl Metric {
    pub const ALL: [Self; 4] = [Self::Cpu, Self::Memory, Self::Gpu, Self::Io];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Gpu => "GPU",
            Self::Io => "Disk I/O",
        }
    }
}

/// What one process or one app uses. `None` means unknown, never zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    /// 0..=100 of the whole machine, like Task Manager.
    pub cpu_percent: Option<f32>,
    pub memory_bytes: u64,
    pub gpu_percent: Option<f32>,
    /// Bytes per second, read plus written.
    pub io: Option<u64>,
}

fn add<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

impl Usage {
    pub fn of(process: &ProcessSample, snapshot: &SystemSnapshot) -> Self {
        let cores = snapshot.cpu_per_core.len().max(1) as f32;
        Self {
            cpu_percent: process.cpu_percent.map(|c| (c / cores).clamp(0.0, 100.0)),
            memory_bytes: process.memory_bytes,
            gpu_percent: process.gpu_percent,
            io: add(
                process.disk_read_bytes_per_sec,
                process.disk_write_bytes_per_sec,
            ),
        }
    }

    fn plus(self, other: Self) -> Self {
        let capped = |v: Option<f32>| v.map(|v| v.min(100.0));
        Self {
            cpu_percent: capped(add(self.cpu_percent, other.cpu_percent)),
            memory_bytes: self.memory_bytes.saturating_add(other.memory_bytes),
            gpu_percent: capped(add(self.gpu_percent, other.gpu_percent)),
            io: add(self.io, other.io),
        }
    }

    /// For ordering only; unknown sorts below zero.
    pub fn amount(&self, metric: Metric) -> f64 {
        match metric {
            Metric::Cpu => self.cpu_percent.map_or(-1.0, f64::from),
            Metric::Memory => self.memory_bytes as f64,
            Metric::Gpu => self.gpu_percent.map_or(-1.0, f64::from),
            Metric::Io => self.io.map_or(-1.0, |b| b as f64),
        }
    }

    /// Share of the whole machine, 0..=1. I/O has no upper end, so it is logarithmic up to 1 GB/s.
    pub fn share(&self, metric: Metric, ram_total_bytes: u64) -> f32 {
        let amount = self.amount(metric).max(0.0);
        let share = match metric {
            Metric::Cpu | Metric::Gpu => amount / 100.0,
            Metric::Memory => amount / ram_total_bytes.max(1) as f64,
            Metric::Io => (amount / 10e3).ln_1p() / 1e5_f64.ln_1p(),
        };
        if share.is_finite() {
            share.clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    pub fn reading(&self, metric: Metric) -> String {
        match metric {
            Metric::Cpu => percent(self.cpu_percent),
            Metric::Memory => bytes(self.memory_bytes),
            Metric::Gpu => percent(self.gpu_percent),
            Metric::Io => rate(self.io),
        }
    }
}

/// One decimal, so that small but real use does not read as zero.
pub fn percent(value: Option<f32>) -> String {
    match value {
        None => "--".into(),
        Some(v) if v >= 99.95 => "100%".into(),
        Some(v) => format!("{v:.1}%"),
    }
}

/// 1024-based and labelled MB/GB, exactly as Windows does.
pub fn bytes(value: u64) -> String {
    let mb = value as f64 / f64::from(1 << 20);
    match mb {
        m if m < 10.0 => format!("{m:.1} MB"),
        m if m < 999.5 => format!("{m:.0} MB"),
        m => format!("{:.1} GB", m / 1024.0),
    }
}

pub fn rate(value: Option<u64>) -> String {
    match value {
        None => "--".into(),
        Some(b) if b < 1_000 => "0 KB/s".into(),
        Some(b) if b < 999_500 => format!("{:.0} KB/s", b as f64 / 1e3),
        Some(b) if b < 999_500_000 => format!("{:.1} MB/s", b as f64 / 1e6),
        Some(b) => format!("{:.1} GB/s", b as f64 / 1e9),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppUsage {
    /// Stays the same while the program runs, whatever its processes do.
    pub key: String,
    pub name: String,
    pub usage: Usage,
    /// Indexes into `SystemSnapshot::processes`.
    pub members: Vec<usize>,
}

pub fn app_key(process_name: &str) -> String {
    let lower = process_name.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

/// Groups by program. The order is that of the first process of each.
pub fn group_apps(snapshot: &SystemSnapshot) -> Vec<AppUsage> {
    let mut index = HashMap::new();
    let mut apps: Vec<AppUsage> = Vec::new();
    for (i, process) in snapshot.processes.iter().enumerate() {
        let key = app_key(&process.name);
        let usage = Usage::of(process, snapshot);
        let at = *index.entry(key).or_insert_with_key(|key| {
            apps.push(AppUsage {
                key: key.clone(),
                name: String::new(),
                usage: Usage::default(),
                members: Vec::new(),
            });
            apps.len() - 1
        });
        let app = &mut apps[at];
        if app.members.is_empty() {
            app.usage = usage;
        } else {
            app.usage = app.usage.plus(usage);
        }
        if app.name.is_empty() {
            // Names arrive a little later than the processes themselves.
            app.name = process.title.clone().unwrap_or_default();
        }
        app.members.push(i);
    }
    for app in &mut apps {
        if app.name.is_empty() {
            app.name
                .clone_from(&snapshot.processes[app.members[0]].name);
        }
    }
    apps
}

/// Biggest first; ties break on memory and then the name, so idle apps do not shuffle.
pub fn sort_apps(apps: &mut [AppUsage], metric: Metric) {
    apps.sort_by(|a, b| {
        let by = |m| b.usage.amount(m).total_cmp(&a.usage.amount(m));
        by(metric)
            .then_with(|| by(Metric::Memory))
            .then_with(|| a.key.cmp(&b.key))
    });
}

#[cfg(test)]
mod tests {
    use super::super::{SourceKind, fixtures};
    use super::*;

    #[test]
    fn processes_of_one_program_add_up() {
        let mut s = fixtures::snapshot(SourceKind::Live, 1, 0);
        for p in s.processes.iter_mut().filter(|p| p.name == "chrome") {
            p.title = (p.identity.pid == 4110).then(|| "Google Chrome".into());
        }
        let apps = group_apps(&s);
        assert_eq!(apps.len(), 11);
        let chrome = apps.iter().find(|a| a.key == "chrome").unwrap();
        assert_eq!(
            (chrome.members.len(), chrome.name.as_str()),
            (2, "Google Chrome")
        );
        // 38 + 0.5 percent of one core, on 16 cores.
        assert!((chrome.usage.cpu_percent.unwrap() - 38.5 / 16.0).abs() < 1e-4);
        assert_eq!(
            chrome.usage.memory_bytes,
            fixtures::GIB * 5 + fixtures::GIB / 8
        );
        assert_eq!(chrome.usage.io, Some(336_000));
    }

    #[test]
    fn unknown_stays_unknown_and_sorts_last() {
        let mut apps = group_apps(&fixtures::snapshot(SourceKind::Live, 1, 0));
        sort_apps(&mut apps, Metric::Cpu);
        assert_eq!(apps[0].key, "rustc");
        let last = apps.last().unwrap();
        assert_eq!(
            (last.key.as_str(), last.usage.reading(Metric::Cpu)),
            ("warming_up", "--".into())
        );
        sort_apps(&mut apps, Metric::Memory);
        assert_eq!(apps[0].key, "chrome");
    }

    #[test]
    fn readings_use_the_units_of_task_manager() {
        assert_eq!(percent(Some(0.04)), "0.0%");
        assert_eq!(percent(Some(99.97)), "100%");
        assert_eq!(bytes(5 << 20), "5.0 MB");
        assert_eq!(bytes(1023 << 20), "1.0 GB");
        assert_eq!(bytes(3 * fixtures::GIB / 2), "1.5 GB");
        assert_eq!(rate(Some(999)), "0 KB/s");
        assert_eq!(rate(Some(2_500_000)), "2.5 MB/s");
        assert_eq!(app_key("Chrome.EXE"), "chrome");
    }

    #[test]
    fn shares_stay_in_range() {
        let huge = Usage {
            cpu_percent: Some(f32::NAN),
            memory_bytes: u64::MAX,
            gpu_percent: Some(500.0),
            io: Some(u64::MAX),
        };
        for metric in Metric::ALL {
            for total in [0, 1, u64::MAX] {
                assert!((0.0..=1.0).contains(&huge.share(metric, total)));
                assert_eq!(Usage::default().share(metric, total), 0.0);
            }
        }
    }
}
