use crate::contracts::*;
use crate::platform;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};
use sysinfo::{
    DiskRefreshKind, Disks, MINIMUM_CPU_UPDATE_INTERVAL, Networks, Process, ProcessRefreshKind,
    ProcessStatus, ProcessesToUpdate, System, ThreadKind, UpdateKind,
};

/// A longer gap means the machine slept or sampling was paused, so an average over it would
/// describe neither the past nor the present.
const MAX_GAP: Duration = Duration::from_secs(5);

fn is_usable(elapsed: Duration) -> bool {
    !elapsed.is_zero() && elapsed <= MAX_GAP
}

/// Turns a cumulative byte counter into bytes per second. Every reading becomes the next
/// baseline, including the ones that yield no rate.
#[derive(Default)]
struct RateCounter(Option<u64>);

impl RateCounter {
    fn update(&mut self, total: u64, elapsed: Duration) -> Option<u64> {
        let previous = self.0.replace(total)?;
        let delta = total.checked_sub(previous)?;
        is_usable(elapsed).then_some((delta as f64 / elapsed.as_secs_f64()) as u64)
    }
}

/// One counter pair (read/write or receive/transmit) per device, so a device that appears or
/// disappears never shows up as a jump in the total.
#[derive(Default)]
struct DeviceRates(HashMap<String, [RateCounter; 2]>);

impl DeviceRates {
    /// `None` only when no device has a rate yet.
    fn update(&mut self, totals: HashMap<String, [u64; 2]>, elapsed: Duration) -> [Option<u64>; 2] {
        self.0.retain(|device, _| totals.contains_key(device));
        let mut sums = [None, None];
        for (device, totals) in totals {
            let counters = self.0.entry(device).or_default();
            for ((counter, total), sum) in counters.iter_mut().zip(totals).zip(&mut sums) {
                if let Some(rate) = counter.update(total, elapsed) {
                    *sum = Some(sum.unwrap_or(0) + rate);
                }
            }
        }
        sums
    }
}

/// Whether sysinfo's per-process CPU figure is a rate yet, given how many refreshes at least
/// [`MINIMUM_CPU_UPDATE_INTERVAL`] apart have followed the first sighting. On Windows the first
/// sighting stores no baseline, so the next figure is an average since boot.
fn has_cpu_baseline(refreshes: u32, windows: bool) -> bool {
    refreshes >= if windows { 2 } else { 1 }
}

/// Bridges, veth pairs and tunnels repeat traffic that a hardware interface also carries, so
/// they count only where there is no hardware interface (containers).
fn without_repeated_traffic(
    interfaces: Vec<(String, bool, [u64; 2])>,
) -> HashMap<String, [u64; 2]> {
    let any_hardware = interfaces.iter().any(|i| i.1);
    interfaces
        .into_iter()
        .filter(|(_, hardware, _)| *hardware || !any_hardware)
        .map(|(name, _, total)| (name, total))
        .collect()
}

/// macOS gives every volume the counters of the physical disk below it.
fn drop_shared_counters(volumes: &mut Vec<(String, [u64; 2])>) {
    let mut seen = HashSet::new();
    volumes.retain(|(_, total)| seen.insert(*total));
}

/// What is looked up once per process instance and what carries over between its samples.
struct Known {
    native: Option<platform::NativeIdentity>,
    disk_readable: bool,
    cpu_refreshes: u32,
    disk: [RateCounter; 2],
}

impl Known {
    fn look_up(pid: u32) -> Self {
        let native = platform::probe(pid);
        // sysinfo reports 0 for counters it may not read, so find out which zeros are real.
        let disk_readable = if cfg!(target_os = "linux") {
            std::fs::read(format!("/proc/{pid}/io")).is_ok()
        } else {
            native.is_some()
        };
        Self {
            native,
            disk_readable,
            cpu_refreshes: 0,
            disk: Default::default(),
        }
    }
}

pub struct LiveTelemetrySource {
    generation: u64,
    sequence: u64,
    started: Instant,
    last_sample: Option<Instant>,
    name: &'static str,
    system: Option<System>,
    networks: Option<Networks>,
    network_rates: DeviceRates,
    disks: Option<Disks>,
    disk_rates: DeviceRates,
    gpu: Option<gpu::Sensor>,
    /// Keyed by PID and start time in seconds. Rebuilt from the running processes each sample.
    // shortcut: after fast PID reuse the old name and identity can linger together. That is safe because the terminator compares creation and refuses; re-probing alone would pair the old name with the new process.
    known: HashMap<(u32, u64), Known>,
}

impl LiveTelemetrySource {
    /// Never fails: missing sensors become `None` in the snapshots.
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            sequence: 0,
            started: Instant::now(),
            last_sample: None,
            name: if platform::is_wsl_guest() {
                "Linux (inside WSL)"
            } else if cfg!(windows) {
                "Windows"
            } else if cfg!(target_os = "macos") {
                "macOS"
            } else {
                "Linux"
            },
            system: System::new().ok(),
            networks: Networks::new().ok(),
            network_rates: DeviceRates::default(),
            disks: Disks::new().ok(),
            disk_rates: DeviceRates::default(),
            gpu: None,
            known: HashMap::new(),
        }
    }

    /// `elapsed` is the time since the previous sample, zero for the first.
    fn sample_after(&mut self, elapsed: Duration) -> SystemSnapshot {
        let sample_sequence = self.sequence;
        self.sequence += 1;
        if sample_sequence == 0 {
            // Loading the driver library is slow, so it happens here and not on the caller of
            // `new`. A failed attempt is not repeated.
            self.gpu = gpu::Sensor::open();
        }
        let timestamp_ms = self.started.elapsed().as_millis() as u64;
        let [net_rx_bytes_per_sec, net_tx_bytes_per_sec] = self.sample_networks(elapsed);
        let [disk_read_bytes_per_sec, disk_write_bytes_per_sec] = self.sample_disks(elapsed);

        let mut snapshot = SystemSnapshot {
            source: SourceKind::Live,
            timestamp_ms,
            source_generation: self.generation,
            sample_sequence,
            cpu_total_percent: None,
            cpu_per_core: Vec::new(),
            ram_used_bytes: 0,
            ram_total_bytes: 0,
            swap_used_bytes: 0,
            swap_total_bytes: 0,
            net_rx_bytes_per_sec,
            net_tx_bytes_per_sec,
            disk_read_bytes_per_sec,
            disk_write_bytes_per_sec,
            gpu: self.gpu.as_ref().and_then(gpu::Sensor::read),
            sensor_celsius: None,
            processes: Vec::new(),
            simulated_exits: Vec::new(),
        };
        let Some(system) = &mut self.system else {
            return snapshot;
        };

        // CPU first: per-process usage is computed relative to the system-wide counters.
        system.refresh_cpu_usage();
        system.refresh_memory();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cpu()
                .with_memory()
                .with_disk_usage()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );

        let cpu_ready = is_usable(elapsed) && elapsed >= MINIMUM_CPU_UPDATE_INTERVAL;
        if cpu_ready {
            snapshot.cpu_total_percent = Some(system.global_cpu_usage().clamp(0.0, 100.0));
            let cores = system.cpus().iter();
            snapshot.cpu_per_core = cores.map(|c| c.usage().clamp(0.0, 100.0)).collect();
        }
        snapshot.ram_used_bytes = system.used_memory();
        snapshot.ram_total_bytes = system.total_memory();
        snapshot.swap_used_bytes = system.used_swap();
        snapshot.swap_total_bytes = system.total_swap();

        let mut previous = std::mem::take(&mut self.known);
        for (pid, process) in system.processes() {
            let pid = pid.as_u32();
            if !is_running_program(pid, process) {
                continue;
            }
            let key = (pid, process.start_time());
            let seen_before = previous.remove(&key);
            let refreshed = seen_before.is_some() && elapsed >= MINIMUM_CPU_UPDATE_INTERVAL;
            let mut known = seen_before.unwrap_or_else(|| Known::look_up(pid));
            known.cpu_refreshes += u32::from(refreshed);
            let cpu_ready = cpu_ready && has_cpu_baseline(known.cpu_refreshes, cfg!(windows));
            let sample = process_sample(pid, process, &mut known, cpu_ready, elapsed);
            snapshot.processes.push(sample);
            self.known.insert(key, known);
        }
        sort_by_rank(&mut snapshot.processes, snapshot.ram_total_bytes);
        snapshot
    }

    fn sample_networks(&mut self, elapsed: Duration) -> [Option<u64>; 2] {
        let Some(networks) = &mut self.networks else {
            return [None, None];
        };
        networks.refresh(true);
        let interfaces = networks
            .iter()
            // Loopback never leaves the machine; sysinfo already omits it on Windows.
            .filter(|(name, _)| !matches!(name.to_str(), Some("lo" | "lo0")))
            .map(|(name, data)| {
                let hardware = cfg!(target_os = "linux")
                    && Path::new("/sys/class/net")
                        .join(name)
                        .join("device")
                        .exists();
                let total = [data.total_received(), data.total_transmitted()];
                (name.to_string_lossy().into_owned(), hardware, total)
            })
            .collect();
        self.network_rates
            .update(without_repeated_traffic(interfaces), elapsed)
    }

    /// System-wide I/O from each mounted volume's cumulative counters. Where the OS exposes
    /// none, the result is `None`: summing processes instead would count cache and pipe
    /// traffic on Windows and miss other users' processes on Linux.
    fn sample_disks(&mut self, elapsed: Duration) -> [Option<u64>; 2] {
        let Some(disks) = &mut self.disks else {
            return [None, None];
        };
        disks.refresh_specifics(true, DiskRefreshKind::nothing().with_io_usage());
        let mut volumes: Vec<_> = disks
            .iter()
            .filter_map(|disk| {
                let usage = disk.usage();
                let total = [usage.total_read_bytes, usage.total_written_bytes];
                // A mounted volume has been read at least once, so 0/0 means "no counter".
                if total == [0, 0] {
                    return None;
                }
                // Unix lists a device once per mount point, all sharing one counter. On
                // Windows the name is only a label, and may be empty.
                let key = if cfg!(windows) {
                    disk.mount_point().as_os_str()
                } else {
                    disk.name()
                };
                Some((key.to_string_lossy().into_owned(), total))
            })
            .collect();
        if cfg!(target_os = "macos") {
            drop_shared_counters(&mut volumes);
        }
        self.disk_rates
            .update(volumes.into_iter().collect(), elapsed)
    }
}

/// Leaves out the Windows idle process, Linux kernel threads, and processes that have exited
/// but not been reaped.
fn is_running_program(pid: u32, process: &Process) -> bool {
    pid != 0
        && process.thread_kind() != Some(ThreadKind::Kernel)
        && !matches!(
            process.status(),
            ProcessStatus::Zombie | ProcessStatus::Dead
        )
}

fn clean(text: &OsStr) -> String {
    sanitize(&text.to_string_lossy())
}

fn process_sample(
    pid: u32,
    process: &Process,
    known: &mut Known,
    cpu_ready: bool,
    elapsed: Duration,
) -> ProcessSample {
    // Without access sysinfo leaves CPU and disk counters at 0, which must not pass for idle.
    let cpu_readable = known.native.is_some() || process.accumulated_cpu_time() > 0;
    let usage = process.disk_usage();
    let totals = [usage.total_read_bytes, usage.total_written_bytes];
    let disk_readable = known.disk_readable || totals != [0, 0];
    let [read, write] = &mut known.disk;
    // sysinfo reads name and path once per PID, but on Linux `exec` replaces both.
    let mut name = clean(process.name());
    let mut exe_path = process.exe().map(|path| clean(path.as_os_str()));
    if let Some(current) = platform::current_name(pid).filter(|current| *current != name) {
        name = current;
        exe_path = std::fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .map(|path| clean(path.as_os_str()));
    }
    ProcessSample {
        identity: ProcessIdentity {
            source: SourceKind::Live,
            pid,
            creation_id: known.native.as_ref().map(|n| n.creation),
            owner_id: known.native.as_ref().map(|n| n.owner.clone()),
        },
        name,
        title: None,
        gpu_percent: None,
        cpu_percent: (cpu_ready && cpu_readable).then(|| process.cpu_usage()),
        memory_bytes: process.memory(),
        disk_read_bytes_per_sec: read.update(totals[0], elapsed).filter(|_| disk_readable),
        disk_write_bytes_per_sec: write.update(totals[1], elapsed).filter(|_| disk_readable),
        // Windows yields an empty path for processes it will not let us inspect.
        exe_path: exe_path.filter(|path| !path.is_empty()),
    }
}

impl TelemetrySource for LiveTelemetrySource {
    fn sample(&mut self) -> Option<SystemSnapshot> {
        let now = Instant::now();
        let last = self.last_sample.replace(now);
        Some(self.sample_after(last.map_or(Duration::ZERO, |last| now - last)))
    }

    fn source_name(&self) -> &'static str {
        self.name
    }
}

#[cfg(any(windows, target_os = "linux"))]
mod gpu {
    use crate::contracts::{GpuMetrics, sanitize};
    use nvml_wrapper::{Nvml, enum_wrappers::device::TemperatureSensor};

    pub struct Sensor(Nvml);

    impl Sensor {
        pub fn open() -> Option<Self> {
            Nvml::init().ok().map(Self)
        }

        /// The first NVIDIA device.
        pub fn read(&self) -> Option<GpuMetrics> {
            let device = self.0.device_by_index(0).ok()?;
            Some(GpuMetrics {
                temp_celsius: (device.temperature(TemperatureSensor::Gpu).ok()).map(|t| t as f32),
                name: device.name().map_or("NVIDIA GPU".into(), |n| sanitize(&n)),
                utilization_percent: device.utilization_rates().ok().map(|u| u.gpu as f32),
                vram_bytes: device.memory_info().ok().map(|m| (m.used, m.total)),
            })
        }
    }
}

/// NVML does not exist here, so the GPU is always absent.
#[cfg(not(any(windows, target_os = "linux")))]
mod gpu {
    use crate::contracts::GpuMetrics;

    pub struct Sensor;

    impl Sensor {
        pub fn open() -> Option<Self> {
            None
        }

        pub fn read(&self) -> Option<GpuMetrics> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn rate_needs_two_readings_and_uses_real_elapsed_time() {
        let mut c = RateCounter::default();
        assert_eq!(c.update(1000, Duration::ZERO), None);
        assert_eq!(c.update(3000, 2 * SECOND), Some(1000));
        assert_eq!(c.update(3000, SECOND), Some(0));
    }

    #[test]
    fn rate_rebaselines_after_a_counter_reset_or_unusable_interval() {
        let mut c = RateCounter::default();
        c.update(5000, SECOND);
        assert_eq!(c.update(100, SECOND), None, "counter went backwards");
        assert_eq!(c.update(600, SECOND), Some(500));
        assert_eq!(c.update(900, Duration::ZERO), None, "zero elapsed");
        assert_eq!(c.update(1000, SECOND), Some(100));
        assert_eq!(c.update(9_000_000, 3600 * SECOND), None, "slept an hour");
        assert_eq!(c.update(9_000_070, SECOND), Some(70));
        assert_eq!(c.update(9_000_570, MAX_GAP), Some(100), "5 s is still fine");
    }

    fn totals(devices: &[(&str, u64)]) -> HashMap<String, [u64; 2]> {
        let entry = |&(name, total): &(&str, u64)| (name.to_string(), [total, total / 2]);
        devices.iter().map(entry).collect()
    }

    #[test]
    fn devices_coming_and_going_never_spike() {
        const HUGE: u64 = 1 << 50;
        let mut rates = DeviceRates::default();
        let mut step = |devices: &[(&str, u64)]| rates.update(totals(devices), SECOND);
        assert_eq!(step(&[("a", 1000)]), [None, None]);
        assert_eq!(step(&[("a", 1200)]), [Some(200), Some(100)]);
        // `b` arrives with a long history: it warms up alone while `a` keeps reporting.
        assert_eq!(step(&[("a", 1400), ("b", HUGE)]), [Some(200), Some(100)]);
        assert_eq!(
            step(&[("a", 1600), ("b", HUGE + 10)]),
            [Some(210), Some(105)]
        );
        assert_eq!(step(&[("a", 1800)]), [Some(200), Some(100)]);
        // Gone for one sample means a fresh baseline on return.
        assert_eq!(step(&[("b", HUGE * 2)]), [None, None]);
        assert_eq!(step(&[]), [None, None]);
        assert!(rates.0.is_empty(), "removed devices are forgotten");
    }

    #[test]
    fn windows_process_cpu_waits_for_a_real_baseline() {
        let ready = |windows| [0, 1, 2, 3].map(|n| has_cpu_baseline(n, windows));
        assert_eq!(ready(false), [false, true, true, true]);
        assert_eq!(ready(true), [false, false, true, true]);
    }

    #[test]
    fn only_hardware_interfaces_count_unless_there_are_none() {
        let interface = |name: &str, hardware| (name.to_string(), hardware, [10, 5]);
        let names = |interfaces| {
            let mut names: Vec<_> = without_repeated_traffic(interfaces).into_keys().collect();
            names.sort();
            names
        };
        let mut host = vec![
            interface("docker0", false),
            interface("eth0", true),
            interface("tun0", false),
            interface("wlan0", true),
        ];
        assert_eq!(names(host.clone()), ["eth0", "wlan0"]);
        host.retain(|i| !i.1);
        assert_eq!(names(host), ["docker0", "tun0"]);
        assert!(names(vec![]).is_empty());
    }

    #[test]
    fn volumes_on_one_physical_disk_count_once() {
        let volume = |name: &str, total| (name.to_string(), total);
        let mut volumes = vec![
            volume("system", [900, 40]),
            volume("usb", [900, 41]),
            volume("data", [900, 40]),
        ];
        drop_shared_counters(&mut volumes);
        assert_eq!(
            volumes,
            [volume("system", [900, 40]), volume("usb", [900, 41])]
        );
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn live_samples_warm_up_then_report_this_process() {
        let mut source = LiveTelemetrySource::new(7);
        let first = source.sample().unwrap();
        assert_eq!((first.source_generation, first.sample_sequence), (7, 0));
        assert_eq!(first.source, SourceKind::Live);
        assert!(first.ram_total_bytes > 0);
        assert_eq!(first.cpu_total_percent, None);
        assert!(first.cpu_per_core.is_empty());
        assert_eq!(first.net_rx_bytes_per_sec, None);
        assert_eq!(first.disk_read_bytes_per_sec, None);
        assert!(first.processes.iter().all(|p| {
            p.cpu_percent.is_none()
                && p.disk_read_bytes_per_sec.is_none()
                && p.disk_write_bytes_per_sec.is_none()
        }));

        std::thread::sleep(Duration::from_millis(300));
        let second = source.sample().unwrap();
        assert_eq!(second.sample_sequence, 1);
        assert!(second.timestamp_ms >= first.timestamp_ms + 300);
        assert!((0.0..=100.0).contains(&second.cpu_total_percent.expect("CPU is warm")));
        assert!(!second.cpu_per_core.is_empty());
        assert!(second.simulated_exits.is_empty());

        let pid = std::process::id();
        let me = second.processes.iter().find(|p| p.identity.pid == pid);
        let me = me.expect("this test is a running process");
        let native = platform::probe(pid).expect("own identity is readable");
        assert_eq!(me.identity.creation_id, Some(native.creation));
        assert_eq!(me.identity.owner_id, Some(native.owner));
        assert_eq!(me.cpu_percent.is_some(), !cfg!(windows), "needs a baseline");
        assert!(me.memory_bytes > 0);
        assert!(me.disk_read_bytes_per_sec.is_some());
        let exe = std::env::current_exe().unwrap();
        assert_eq!(me.exe_path.as_deref(), exe.to_str());

        assert!(second.processes.iter().all(|p| p.identity.pid != 0));
        assert_eq!(source.known.len(), second.processes.len());

        // An hour asleep: everything rate-based warms up again, nothing else is lost.
        let resumed = source.sample_after(3600 * SECOND);
        assert_eq!(resumed.sample_sequence, 2);
        assert_eq!(resumed.cpu_total_percent, None);
        assert!(resumed.cpu_per_core.is_empty());
        assert_eq!(resumed.net_rx_bytes_per_sec, None);
        assert_eq!(resumed.disk_read_bytes_per_sec, None);
        assert!(resumed.processes.iter().all(|p| p.cpu_percent.is_none()));
        let warm = source.sample_after(SECOND);
        assert!(warm.cpu_total_percent.is_some());
        let me = warm.processes.iter().find(|p| p.identity.pid == pid);
        assert!(me.is_some_and(|p| p.cpu_percent.is_some()));
    }

    /// The confirmation prompt must name the program that would actually be ended.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_execs_shows_its_new_program() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "read _; exec sleep 60"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("spawn disposable child");
        let pid = child.id();
        let mut source = LiveTelemetrySource::new(1);
        let mut seen = || {
            let sample = source.sample_after(SECOND);
            let found = sample.processes.into_iter().find(|p| p.identity.pid == pid);
            found.expect("child is listed")
        };
        let before = seen();
        drop(child.stdin.take());
        let after = (0..100).map(|_| seen()).find(|p| p.name == "sleep");
        child.kill().expect("end child");
        child.wait().expect("reap child");
        let after = after.expect("new name shown");
        assert_ne!(before.name, "sleep");
        assert_eq!(before.identity, after.identity);
        assert_ne!(before.exe_path, after.exe_path);
    }

    /// Review focus 1 and 5: hostile names, and state for exited processes.
    #[cfg(target_os = "linux")]
    #[test]
    fn hostile_names_are_inert_and_exited_processes_are_forgotten() {
        let link = std::env::temp_dir().join(format!("e\u{1b}v\u{202e}il-{}", std::process::id()));
        std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
        let mut child = std::process::Command::new(&link)
            .args(["-c", "read line"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::fs::remove_file(&link).unwrap();

        let mut source = LiveTelemetrySource::new(1);
        let pid = child.id();
        let find = |s: &SystemSnapshot| {
            let p = s.processes.iter().find(|p| p.identity.pid == pid);
            p.map(|p| p.name.clone())
        };
        let name = find(&source.sample().unwrap()).expect("child is listed");
        assert!(name.starts_with("evil-"), "{name:?}");
        assert!(source.known.keys().any(|k| k.0 == child.id()));

        // Exited but not yet reaped: a zombie is not a running process.
        drop(child.stdin.take());
        let backend = platform::OsBackend;
        if let Ok(pinned) = platform::ProcessBackend::open(&backend, child.id()) {
            assert_eq!(pinned.wait_exit(5 * SECOND), Ok(true));
        }
        assert_eq!(find(&source.sample().unwrap()), None);
        assert!(source.known.keys().all(|k| k.0 != child.id()));
        child.wait().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_threads_and_threads_are_not_processes() {
        let snapshot = LiveTelemetrySource::new(1).sample().unwrap();
        for p in &snapshot.processes {
            let status = std::fs::read_to_string(format!("/proc/{}/status", p.identity.pid));
            let Ok(status) = status else { continue };
            let field = |name| status.lines().find_map(|l: &str| l.strip_prefix(name));
            assert_eq!(field("Tgid:").map(str::trim), field("Pid:").map(str::trim));
            assert_ne!(field("Kthread:").map(str::trim), Some("1"), "{}", p.name);
        }
    }

    #[test]
    fn source_is_labelled_inside_wsl() {
        let name = LiveTelemetrySource::new(1).source_name();
        assert_eq!(name.contains("WSL"), platform::is_wsl_guest(), "{name}");
    }
}
