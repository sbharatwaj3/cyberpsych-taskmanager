//! Live readings of the Windows host, taken from inside WSL. `windows_host.ps1` sends raw
//! counters; everything is turned into rates here, between two samples.

use crate::contracts::*;
use crate::platform::windows_host::{self, Helper};
use std::collections::{HashMap, HashSet};
use std::io;
use std::time::{Duration, Instant};

/// Windows counts time in units of 100 ns.
const TICKS_PER_SEC: f64 = 1e7;
/// A longer gap means the machine slept, so an average over it describes nothing.
const MAX_GAP_SECS: f64 = 5.0;
const PAGE: u64 = 4096;
/// Wait between attempts to start the helper again.
const RETRY: Duration = Duration::from_secs(3);

struct RawProcess {
    pid: u32,
    start: u64,
    cpu: u64,
    memory: u64,
    io: [u64; 2],
    name: String,
}

/// Looked up once per process instance, a moment after it first appears.
#[derive(Clone, Default)]
struct Description {
    owner: Option<String>,
    path: Option<String>,
    title: Option<String>,
}

/// One answer of the helper. Counters only ever grow.
#[derive(Default)]
struct Raw {
    clock: u64,
    /// PID of the helper that sent this.
    helper: Option<u32>,
    /// `(core, idle time, time stamp)`.
    cores: Vec<(String, u64, u64)>,
    memory: [u64; 4],
    disk: Option<[u64; 2]>,
    /// Bytes received and sent per interface.
    nets: HashMap<String, [u64; 2]>,
    /// Busy time and time stamp by process and GPU engine.
    gpu: HashMap<(u32, String), (u64, u64)>,
    kelvin: Vec<u64>,
    processes: Vec<RawProcess>,
    described: Vec<((u32, u64), Description)>,
}

impl Raw {
    /// Skips anything it does not understand; a missing counter is a missing reading.
    fn parse<'a>(lines: impl Iterator<Item = &'a str>) -> Self {
        let mut raw = Self::default();
        for line in lines {
            raw.parse_line(line);
        }
        raw
    }

    fn parse_line(&mut self, line: &str) -> Option<()> {
        let (tag, rest) = line.split_once('\t')?;
        let mut fields = rest.split('\t');
        let mut text = || fields.next();
        fn number(field: Option<&str>) -> Option<u64> {
            field?.trim().parse().ok()
        }
        match tag {
            "T" => {
                self.clock = number(text())?;
                self.helper = number(text()).and_then(|pid| u32::try_from(pid).ok());
            }
            "C" => {
                let core = text()?.to_owned();
                self.cores.push((core, number(text())?, number(text())?));
            }
            "M" => {
                for slot in &mut self.memory {
                    *slot = number(text()).unwrap_or(0);
                }
            }
            "D" => self.disk = Some([number(text())?, number(text())?]),
            "N" => {
                let name = text()?.to_owned();
                self.nets.insert(name, [number(text())?, number(text())?]);
            }
            "G" => {
                // pid_1234_luid_0x..._phys_0_eng_3_engtype_3D
                let (pid, engine) = text()?.strip_prefix("pid_")?.split_once('_')?;
                let key = (pid.parse().ok()?, engine.to_owned());
                self.gpu.insert(key, (number(text())?, number(text())?));
            }
            "H" => {
                text()?;
                self.kelvin.push(number(text())?);
            }
            "P" => {
                let mut next = || number(text());
                let (pid, start) = (u32::try_from(next()?).ok()?, next()?);
                let (cpu, memory, io) = (next()?, next()?, [next()?, next()?]);
                self.processes.push(RawProcess {
                    pid,
                    start,
                    cpu,
                    memory,
                    io,
                    name: program_name(text()?),
                });
            }
            "I" => {
                let key = (u32::try_from(number(text())?).ok()?, number(text())?);
                let mut next = || Some(sanitize(text()?.trim())).filter(|s| !s.is_empty());
                let description = Description {
                    owner: next(),
                    path: next(),
                    title: next(),
                };
                self.described.push((key, description));
            }
            _ => {}
        }
        Some(())
    }
}

/// Windows tells processes of one program apart as `chrome`, `chrome#1`, `chrome#2`.
fn program_name(instance: &str) -> String {
    let name = match instance.rsplit_once('#') {
        Some((name, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => instance,
    };
    sanitize(name)
}

/// Windows hides the program files of its own services from us, and with them their titles.
fn system_title(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "system" => "Windows system",
        "registry" => "Windows registry",
        "memory compression" => "Compressed memory",
        "svchost" => "Windows services",
        "dwm" => "Desktop Window Manager",
        "msmpeng" => "Microsoft Defender antivirus",
        "mpdefendercoreservice" => "Microsoft Defender core service",
        "nissrv" => "Microsoft Defender network check",
        "searchindexer" => "Windows Search indexer",
        "vmmemwsl" | "vmmem" => "WSL (Linux)",
        "csrss" => "Windows session manager",
        "lsass" => "Windows sign-in security",
        "audiodg" => "Windows audio",
        "spoolsv" => "Print spooler",
        "wmiprvse" => "Windows management (WMI)",
        "tiworker" | "trustedinstaller" => "Windows Update installer",
        _ => return None,
    })
}

fn is_virtual(interface: &str) -> bool {
    let name = interface.to_lowercase();
    [
        "loopback",
        "hyper-v",
        "isatap",
        "teredo",
        "6to4",
        "wan miniport",
    ]
    .iter()
    .any(|part| name.contains(part))
}

fn rate(now: u64, before: u64, seconds: f64) -> Option<u64> {
    Some((now.checked_sub(before)? as f64 / seconds) as u64)
}

/// Percent of `span` that passed between two readings of a timer.
fn busy(now: u64, before: u64, span: f64) -> Option<f32> {
    (span > 0.0).then_some(())?;
    Some((now.checked_sub(before)? as f64 / span * 100.0) as f32)
}

pub struct WindowsHostSource {
    generation: u64,
    sequence: u64,
    started: Instant,
    helper: Option<Helper>,
    retry_at: Instant,
    previous: Option<Raw>,
    described: HashMap<(u32, u64), Description>,
}

impl WindowsHostSource {
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            sequence: 0,
            started: Instant::now(),
            helper: None,
            retry_at: Instant::now(),
            previous: None,
            described: HashMap::new(),
        }
    }

    fn ask(&mut self) -> io::Result<Raw> {
        let helper = match &mut self.helper {
            Some(helper) => helper,
            empty => empty.insert(Helper::start(include_str!("windows_host.ps1"))?),
        };
        helper.send("S")?;
        let mut lines = Vec::new();
        loop {
            let line = helper.read_line()?;
            if line == "." {
                return Ok(Raw::parse(lines.iter().map(String::as_str)));
            }
            lines.push(line);
        }
    }

    fn snapshot(&mut self, mut raw: Raw) -> SystemSnapshot {
        self.described.extend(raw.described.drain(..));
        let alive: HashSet<_> = raw.processes.iter().map(|p| (p.pid, p.start)).collect();
        self.described.retain(|key, _| alive.contains(key));

        let empty = Raw::default();
        let before = self.previous.as_ref().unwrap_or(&empty);
        let seconds = raw.clock.saturating_sub(before.clock) as f64 / TICKS_PER_SEC;
        let is_usable = self.previous.is_some() && seconds > 0.0 && seconds <= MAX_GAP_SECS;
        let since =
            |now: u64, before: Option<u64>| rate(now, before.filter(|_| is_usable)?, seconds);

        let mut cores: Vec<(u32, f32)> = Vec::new();
        for (name, idle, stamp) in raw.cores.iter().filter(|_| is_usable) {
            let Some(old) = before.cores.iter().find(|c| c.0 == *name) else {
                continue;
            };
            let idle = busy(*idle, old.1, stamp.saturating_sub(old.2) as f64);
            // `group,core`; no machine has a thousand cores in a group.
            let place = name.split(',').filter_map(|n| n.parse::<u32>().ok());
            let place = place.fold(0, |a, n| a * 1000 + n);
            cores.extend(idle.map(|idle| (place, (100.0 - idle).clamp(0.0, 100.0))));
        }
        cores.sort_by_key(|c| c.0);
        let cpu_per_core: Vec<f32> = cores.into_iter().map(|c| c.1).collect();
        let cpu_total_percent = (!cpu_per_core.is_empty())
            .then(|| cpu_per_core.iter().sum::<f32>() / cpu_per_core.len() as f32);

        let mut engines: HashMap<&str, f32> = HashMap::new();
        let mut gpu_by_pid: HashMap<u32, f32> = HashMap::new();
        for (key, (time, stamp)) in raw.gpu.iter().filter(|_| is_usable) {
            let Some(old) = before.gpu.get(key) else {
                continue;
            };
            let span = stamp.saturating_sub(old.1) as f64;
            let used = busy(*time, old.0, span).unwrap_or(0.0).clamp(0.0, 100.0);
            *engines.entry(&key.1).or_default() += used;
            let most = gpu_by_pid.entry(key.0).or_default();
            *most = most.max(used);
        }
        // Like Task Manager: the busiest engine stands for the whole GPU.
        let has_gpu = !raw.gpu.is_empty();
        let utilization = engines.into_values().fold(0.0, f32::max).min(100.0);

        let [mut received, mut sent] = [None, None];
        for (name, now) in raw.nets.iter().filter(|(name, _)| !is_virtual(name)) {
            let old = before.nets.get(name);
            for (sum, i) in [(&mut received, 0), (&mut sent, 1)] {
                if let Some(rate) = since(now[i], old.map(|o| o[i])) {
                    *sum = Some(sum.unwrap_or(0) + rate);
                }
            }
        }
        let disk = |i: usize| since(raw.disk?[i], before.disk.map(|d| d[i]));

        let old: HashMap<_, _> = before
            .processes
            .iter()
            .map(|p| ((p.pid, p.start), p))
            .collect();
        // Our own helpers would only invite the user to break the monitor.
        let ending_helper = windows_host::helper_pid();
        let is_ours = |pid| raw.helper == Some(pid) || ending_helper == Some(pid);
        let listed = raw.processes.iter().filter(|p| !is_ours(p.pid));
        let processes = listed.map(|p| {
            let key = (p.pid, p.start);
            let old = old.get(&key).filter(|_| is_usable);
            let description = self.described.get(&key).cloned().unwrap_or_default();
            ProcessSample {
                identity: ProcessIdentity {
                    source: SourceKind::Live,
                    pid: p.pid,
                    creation_id: Some(p.start),
                    owner_id: description.owner,
                },
                name: p.name.clone(),
                title: system_title(&p.name)
                    .map(str::to_owned)
                    .or(description.title),
                cpu_percent: old.and_then(|o| busy(p.cpu, o.cpu, seconds * TICKS_PER_SEC)),
                memory_bytes: p.memory,
                disk_read_bytes_per_sec: old.and_then(|o| rate(p.io[0], o.io[0], seconds)),
                disk_write_bytes_per_sec: old.and_then(|o| rate(p.io[1], o.io[1], seconds)),
                gpu_percent: (has_gpu && is_usable)
                    .then(|| gpu_by_pid.get(&p.pid).copied().unwrap_or(0.0)),
                exe_path: description.path,
            }
        });
        let mut processes: Vec<_> = processes.collect();
        let [mut total, free, pages_used, pages] = raw.memory;
        if free == 0 {
            // The reading failed. No machine runs without a free byte.
            total = 0;
        }
        sort_by_rank(&mut processes, total);

        // Zero kelvin and the like are how firmware says "no sensor".
        let celsius = raw.kelvin.iter().map(|&k| k as f32 - 273.15);
        let sensor_celsius = celsius
            .filter(|c| (15.0..=115.0).contains(c))
            .reduce(f32::max);
        let snapshot = SystemSnapshot {
            source: SourceKind::Live,
            timestamp_ms: self.started.elapsed().as_millis() as u64,
            source_generation: self.generation,
            sample_sequence: self.sequence,
            cpu_total_percent,
            cpu_per_core,
            ram_used_bytes: total.saturating_sub(free),
            ram_total_bytes: total,
            swap_used_bytes: pages_used.saturating_mul(PAGE),
            swap_total_bytes: pages.saturating_mul(PAGE),
            net_rx_bytes_per_sec: received,
            net_tx_bytes_per_sec: sent,
            disk_read_bytes_per_sec: disk(0),
            disk_write_bytes_per_sec: disk(1),
            gpu: has_gpu.then(|| GpuMetrics {
                name: "GPU".into(),
                temp_celsius: None,
                utilization_percent: is_usable.then_some(utilization),
                vram_bytes: None,
            }),
            sensor_celsius,
            processes,
            simulated_exits: Vec::new(),
        };
        self.sequence += 1;
        self.previous = Some(raw);
        snapshot
    }
}

impl TelemetrySource for WindowsHostSource {
    fn sample(&mut self) -> Option<SystemSnapshot> {
        if self.helper.is_none() && Instant::now() < self.retry_at {
            return None;
        }
        match self.ask() {
            // Without processes something is wrong on the other side; that is not "nothing runs".
            Ok(raw) if raw.clock > 0 && !raw.processes.is_empty() => Some(self.snapshot(raw)),
            _ => {
                self.helper = None;
                self.described.clear();
                self.retry_at = Instant::now() + RETRY;
                None
            }
        }
    }

    fn source_name(&self) -> &'static str {
        "Windows"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "T\t10000000000\n\
        C\t0,10\t900\t1000\nC\t0,2\t900\t1000\n\
        M\t16000\t4000\t10\t40\n\
        D\t100\t200\n\
        N\tWi-Fi\t1000\t50\nN\tHyper-V Virtual Ethernet Adapter\t9\t9\n\
        G\tpid_7_luid_0x1_eng_0_engtype_3D\t100\t5000\n\
        G\tpid_8_luid_0x1_eng_0_engtype_3D\t100\t5000\n\
        G\tpid_7_luid_0x1_eng_1_engtype_Copy\t100\t5000\n\
        H\tTZ01\t318\nH\tTZ02\t0\n\
        P\t7\t55\t1000000\t2048\t10\t20\tchrome#3\n\
        P\t8\t56\t0\t1024\t0\t0\tC#\n\
        I\t7\t55\tS-1\tC:\\x\\chrome.exe\tGoogle\u{1b} Chrome\n\
        garbage\nP\tnot\ta number\nQ\t1\n";
    const LATER: &str = "T\t10020000000\t9\n\
        P\t9\t1\t0\t1\t0\t0\tpowershell\n\
        C\t0,10\t950\t1100\nC\t0,2\t1000\t1100\n\
        M\t16000\t4000\t10\t40\n\
        D\t2100\t200\n\
        N\tWi-Fi\t3000\t50\nN\tHyper-V Virtual Ethernet Adapter\t99999\t9\n\
        G\tpid_7_luid_0x1_eng_0_engtype_3D\t300\t6000\n\
        G\tpid_8_luid_0x1_eng_0_engtype_3D\t200\t6000\n\
        G\tpid_7_luid_0x1_eng_1_engtype_Copy\t350\t6000\n\
        P\t7\t55\t31000000\t4096\t2010\t20\tchrome#1\n\
        P\t8\t99\t77\t1024\t0\t0\tC#\n";

    fn close(a: Option<f32>, b: f32) {
        assert!(a.is_some_and(|a| (a - b).abs() < 0.01), "{a:?} vs {b}");
    }

    #[test]
    fn two_answers_become_rates() {
        let mut source = WindowsHostSource::new(3);
        let first = source.snapshot(Raw::parse(ANSWER.lines()));
        assert_eq!(first.processes.len(), 2);
        assert_eq!(
            (first.ram_used_bytes, first.ram_total_bytes),
            (12_000, 16_000)
        );
        assert_eq!(
            (first.swap_used_bytes, first.swap_total_bytes),
            (40_960, 163_840)
        );
        assert!(first.cpu_total_percent.is_none() && first.cpu_per_core.is_empty());
        assert!(first.net_rx_bytes_per_sec.is_none() && first.disk_read_bytes_per_sec.is_none());
        assert!(first.processes.iter().all(|p| p.cpu_percent.is_none()));
        close(first.sensor_celsius, 44.85);
        close(first.thermal().map(|t| t.celsius), 44.85);

        // Two seconds later.
        let s = source.snapshot(Raw::parse(LATER.lines()));
        assert_eq!((s.source_generation, s.sample_sequence), (3, 1));
        assert_eq!(s.processes.len(), 2, "without the helper itself");
        assert_eq!(s.cpu_per_core, [0.0, 50.0], "in numeric order");
        close(s.cpu_total_percent, 25.0);
        assert_eq!(s.disk_read_bytes_per_sec, Some(1000));
        assert_eq!(
            s.net_rx_bytes_per_sec,
            Some(1000),
            "virtual adapters repeat traffic"
        );
        close(s.gpu.unwrap().utilization_percent, 30.0);

        let chrome = s.processes.iter().find(|p| p.identity.pid == 7).unwrap();
        close(chrome.cpu_percent, 150.0);
        close(chrome.gpu_percent, 25.0);
        assert_eq!(chrome.disk_read_bytes_per_sec, Some(1000));
        assert_eq!(chrome.name, "chrome");
        assert_eq!(chrome.title.as_deref(), Some("Google Chrome"));
        assert_eq!(chrome.identity.owner_id.as_deref(), Some("S-1"));

        // Same PID, new process: no baseline and no borrowed description.
        let other = s.processes.iter().find(|p| p.identity.pid == 8).unwrap();
        assert_eq!((other.name.as_str(), other.cpu_percent), ("C#", None));
        assert_eq!(other.identity.owner_id, None);
        assert_eq!(source.described.len(), 1);
    }

    #[test]
    fn a_failed_memory_reading_is_not_a_full_machine() {
        let answer = ANSWER.replace("M\t16000\t4000", "M\t16000\t0");
        let s = WindowsHostSource::new(1).snapshot(Raw::parse(answer.lines()));
        assert_eq!((s.ram_total_bytes, s.ram_ratio()), (0, 0.0));
    }

    #[test]
    fn a_nap_starts_the_rates_over() {
        let mut source = WindowsHostSource::new(1);
        source.snapshot(Raw::parse(ANSWER.lines()));
        let later = LATER.replace("T\t10020000000", "T\t90020000000");
        let s = source.snapshot(Raw::parse(later.lines()));
        assert!(s.cpu_total_percent.is_none() && s.net_rx_bytes_per_sec.is_none());
        assert!(s.processes.iter().all(|p| p.cpu_percent.is_none()));
    }

    /// Reads the real host. Skipped where there is none.
    #[test]
    fn the_real_host_answers() {
        if !crate::platform::windows_host::is_available() {
            return;
        }
        let mut source = WindowsHostSource::new(1);
        let first = source.sample().expect("first answer");
        assert!(first.processes.len() > 20 && first.ram_total_bytes > 1 << 30);
        std::thread::sleep(Duration::from_secs(1));
        let second = source.sample().expect("second answer");
        assert!((0.0..=100.0).contains(&second.cpu_total_percent.expect("CPU")));
        assert!(
            second
                .processes
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case("explorer"))
        );
        assert!(second.processes.iter().any(|p| p.cpu_percent.is_some()));
    }
}
