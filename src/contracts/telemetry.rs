//! Telemetry samples. Units: bytes, bytes/second, percent, degrees Celsius.

/// Which pipeline produced a value. Part of [`ProcessIdentity`], so a synthetic process can
/// never compare equal to a real one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Live,
    Demo,
}

/// A process instance. A PID alone is display state and never authorizes termination.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProcessIdentity {
    pub source: SourceKind,
    pub pid: u32,
    /// Platform-native creation stamp (Windows FILETIME, Linux start-time ticks).
    /// `None` means the OS would not tell us, which makes the process read-only.
    pub creation_id: Option<u64>,
    /// Owner SID (Windows) or effective UID (Linux). `None` also means read-only.
    pub owner_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessSample {
    pub identity: ProcessIdentity,
    /// Already passed through [`super::sanitize`].
    pub name: String,
    /// What the publisher calls it, e.g. `Google Chrome`. Sanitized.
    pub title: Option<String>,
    /// One-logical-core scale: a process saturating four cores reads 400. `None` in warmup.
    pub cpu_percent: Option<f32>,
    pub memory_bytes: u64,
    pub disk_read_bytes_per_sec: Option<u64>,
    pub disk_write_bytes_per_sec: Option<u64>,
    /// 0..=100 of the GPU engine it uses most.
    pub gpu_percent: Option<f32>,
    /// Already passed through [`super::sanitize`].
    pub exe_path: Option<String>,
}

impl ProcessSample {
    /// Billboard rank: `cpu_percent + memory_ratio * 100 * 0.6`.
    pub fn rank_score(&self, ram_total_bytes: u64) -> f32 {
        let mem_ratio = if ram_total_bytes == 0 {
            0.0
        } else {
            (self.memory_bytes as f64 / ram_total_bytes as f64) as f32
        };
        self.cpu_percent.unwrap_or(0.0) + mem_ratio * 100.0 * 0.6
    }
}

/// Highest rank first; ties break on ascending PID so ordering is deterministic.
pub fn sort_by_rank(processes: &mut [ProcessSample], ram_total_bytes: u64) {
    processes.sort_by(|a, b| {
        b.rank_score(ram_total_bytes)
            .total_cmp(&a.rank_score(ram_total_bytes))
            .then(a.identity.pid.cmp(&b.identity.pid))
    });
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuMetrics {
    pub name: String,
    pub temp_celsius: Option<f32>,
    pub utilization_percent: Option<f32>,
    /// `(used, total)`.
    pub vram_bytes: Option<(u64, u64)>,
}

/// Temperature driving the sky and the thermal contribution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thermal {
    pub celsius: f32,
    /// True when derived from CPU load, not a sensor. The UI must say that it is an estimate.
    pub is_proxy: bool,
}

/// Generations are handed out this far apart per mode switch, so a source may add small
/// increments of its own (the demo adds one per 45 s cycle) without colliding.
pub const GENERATION_STRIDE: u64 = 1 << 32;

/// One sample. `(source_generation, sample_sequence)` identifies it uniquely: consumers apply
/// each pair at most once and drop all history when the generation changes.
/// `None` means unavailable or still warming up, never zero.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemSnapshot {
    pub source: SourceKind,
    /// Monotonic milliseconds since the source was created.
    pub timestamp_ms: u64,
    pub source_generation: u64,
    /// Starts at 0 in each generation and rises by one per sample.
    pub sample_sequence: u64,
    /// 0..=100 across the whole host.
    pub cpu_total_percent: Option<f32>,
    /// 0..=100 each. Empty in warmup.
    pub cpu_per_core: Vec<f32>,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
    pub net_rx_bytes_per_sec: Option<u64>,
    pub net_tx_bytes_per_sec: Option<u64>,
    pub disk_read_bytes_per_sec: Option<u64>,
    pub disk_write_bytes_per_sec: Option<u64>,
    pub gpu: Option<GpuMetrics>,
    /// The machine's own thermal sensor, used when the GPU reports no temperature.
    pub sensor_celsius: Option<f32>,
    /// Every non-idle process, ordered by [`sort_by_rank`].
    pub processes: Vec<ProcessSample>,
    /// Keys of the apps the demo script ended in this sample. Always empty for live sources.
    pub simulated_exits: Vec<String>,
}

fn ratio(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        ((used as f64 / total as f64) as f32).clamp(0.0, 1.0)
    }
}

impl SystemSnapshot {
    pub fn ram_ratio(&self) -> f32 {
        ratio(self.ram_used_bytes, self.ram_total_bytes)
    }

    pub fn swap_ratio(&self) -> f32 {
        ratio(self.swap_used_bytes, self.swap_total_bytes)
    }

    /// GPU sensor, else machine sensor, else `38 + cpu * 0.52` labelled as a proxy, else `None`.
    pub fn thermal(&self) -> Option<Thermal> {
        let gpu = self.gpu.as_ref().and_then(|g| g.temp_celsius);
        if let Some(celsius) = gpu.or(self.sensor_celsius) {
            return Some(Thermal {
                celsius,
                is_proxy: false,
            });
        }
        self.cpu_total_percent.map(|cpu| Thermal {
            celsius: 38.0 + cpu.clamp(0.0, 100.0) * 0.52,
            is_proxy: true,
        })
    }
}

/// Called once per second on the polling worker, never on the UI thread.
pub trait TelemetrySource: Send {
    /// `None` when the source has no answer right now; the screen then turns stale.
    fn sample(&mut self) -> Option<SystemSnapshot>;
    /// Shown in the header, e.g. `Windows`, `Linux`, `Demo`.
    fn source_name(&self) -> &'static str;
}

#[cfg(test)]
mod tests {
    use super::super::fixtures;
    use super::*;

    #[test]
    fn zero_totals_do_not_divide_by_zero() {
        let mut s = fixtures::snapshot(SourceKind::Live, 1, 0);
        s.ram_total_bytes = 0;
        s.swap_total_bytes = 0;
        assert_eq!((s.ram_ratio(), s.swap_ratio()), (0.0, 0.0));
    }

    #[test]
    fn thermal_labels_the_cpu_proxy() {
        let mut s = fixtures::snapshot(SourceKind::Live, 1, 0);
        s.gpu = None;
        s.cpu_total_percent = Some(100.0);
        assert_eq!(
            s.thermal(),
            Some(Thermal {
                celsius: 90.0,
                is_proxy: true
            })
        );
        s.cpu_total_percent = None;
        assert_eq!(s.thermal(), None);
        s.sensor_celsius = Some(45.0);
        assert_eq!(
            s.thermal().map(|t| (t.celsius, t.is_proxy)),
            Some((45.0, false))
        );
    }

    #[test]
    fn rank_ties_break_on_pid() {
        let mut p = fixtures::snapshot(SourceKind::Live, 1, 0).processes;
        for s in &mut p {
            s.cpu_percent = Some(5.0);
            s.memory_bytes = 0;
        }
        p.reverse();
        sort_by_rank(&mut p, 1);
        assert!(p.windows(2).all(|w| w[0].identity.pid < w[1].identity.pid));
    }
}
