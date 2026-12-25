//! Synthetic data shared by every module's tests, including the unpleasant cases.

use super::*;

pub const GIB: u64 = 1 << 30;

pub fn identity(source: SourceKind, pid: u32) -> ProcessIdentity {
    ProcessIdentity {
        source,
        pid,
        creation_id: Some(1_000_000 + u64::from(pid)),
        owner_id: Some("fixture-user".into()),
    }
}

/// Twelve processes covering: multi-core load, a wide-glyph name, a very long name, an
/// unreadable owner, and missing disk/path/CPU readings.
pub fn processes(source: SourceKind) -> Vec<ProcessSample> {
    let rows: [(u32, &str, Option<f32>, u64); 12] = [
        (4101, "rustc", Some(244.0), 3 * GIB),
        (4102, "chrome", Some(38.0), 5 * GIB),
        (4103, "neural_sync", Some(27.5), GIB),
        (4104, "relay_daemon", Some(12.0), GIB / 2),
        (4105, "日本語プロセス", Some(9.0), GIB / 4),
        (
            4106,
            "an_extremely_long_process_name_that_never_fits.exe",
            Some(7.0),
            GIB / 4,
        ),
        (4107, "obs_enc", Some(5.0), GIB / 4),
        (4108, "dockerd", Some(4.0), GIB / 4),
        (4109, "shell", Some(1.0), GIB / 8),
        (4110, "chrome", Some(0.5), GIB / 8),
        (4111, "warming_up", None, GIB / 16),
        (4112, "unreadable", Some(0.0), GIB / 32),
    ];
    let mut out: Vec<_> = rows
        .into_iter()
        .map(|(pid, name, cpu_percent, memory_bytes)| ProcessSample {
            identity: identity(source, pid),
            name: name.into(),
            title: None,
            cpu_percent,
            memory_bytes,
            disk_read_bytes_per_sec: Some(120_000),
            disk_write_bytes_per_sec: Some(48_000),
            gpu_percent: None,
            exe_path: Some(format!("/opt/fixture/{name}")),
        })
        .collect();
    let last = out.last_mut().expect("fixture has rows");
    last.identity.creation_id = None;
    last.identity.owner_id = None;
    last.disk_read_bytes_per_sec = None;
    last.disk_write_bytes_per_sec = None;
    last.exe_path = None;
    sort_by_rank(&mut out, 32 * GIB);
    out
}

/// A moderately busy 16-core, 32 GiB machine with a GPU sensor.
pub fn snapshot(source: SourceKind, generation: u64, sequence: u64) -> SystemSnapshot {
    SystemSnapshot {
        source,
        timestamp_ms: sequence * 1000,
        source_generation: generation,
        sample_sequence: sequence,
        cpu_total_percent: Some(42.0),
        cpu_per_core: (0..16).map(|i| (i * 6) as f32).collect(),
        ram_used_bytes: 18 * GIB,
        ram_total_bytes: 32 * GIB,
        swap_used_bytes: GIB,
        swap_total_bytes: 8 * GIB,
        net_rx_bytes_per_sec: Some(850_000),
        net_tx_bytes_per_sec: Some(120_000),
        disk_read_bytes_per_sec: Some(12_000_000),
        disk_write_bytes_per_sec: Some(4_000_000),
        gpu: Some(GpuMetrics {
            name: "Fixture GPU".into(),
            temp_celsius: Some(61.0),
            utilization_percent: Some(35.0),
            vram_bytes: Some((3 * GIB, 8 * GIB)),
        }),
        sensor_celsius: None,
        processes: processes(source),
        simulated_exits: Vec::new(),
    }
}

/// First live sample: no rates, no GPU, no swap, no per-process CPU.
pub fn warmup_snapshot(generation: u64) -> SystemSnapshot {
    let mut s = snapshot(SourceKind::Live, generation, 0);
    s.cpu_total_percent = None;
    s.cpu_per_core.clear();
    s.net_rx_bytes_per_sec = None;
    s.net_tx_bytes_per_sec = None;
    s.disk_read_bytes_per_sec = None;
    s.disk_write_bytes_per_sec = None;
    s.swap_used_bytes = 0;
    s.swap_total_bytes = 0;
    s.gpu = None;
    for p in &mut s.processes {
        p.cpu_percent = None;
        p.disk_read_bytes_per_sec = None;
        p.disk_write_bytes_per_sec = None;
    }
    s
}

/// Every contribution saturated except the spike.
pub fn overload_snapshot(source: SourceKind, generation: u64, sequence: u64) -> SystemSnapshot {
    let mut s = snapshot(source, generation, sequence);
    s.cpu_total_percent = Some(100.0);
    s.cpu_per_core = vec![100.0; 16];
    s.ram_used_bytes = s.ram_total_bytes;
    s.swap_used_bytes = s.swap_total_bytes;
    if let Some(gpu) = &mut s.gpu {
        gpu.temp_celsius = Some(91.0);
    }
    s
}
