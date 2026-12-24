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
            cpu_percent,
            memory_bytes,
            disk_read_bytes_per_sec: Some(120_000),
            disk_write_bytes_per_sec: Some(48_000),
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
            temp_celsius: 61.0,
            utilization_percent: Some(35.0),
            vram_bytes: Some((3 * GIB, 8 * GIB)),
        }),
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
        gpu.temp_celsius = 91.0;
    }
    s
}

/// A hand-built city with one building per top process, for renderer and scanner tests.
pub fn city(width: u16, height: u16, tier: PsychosisTier) -> CityState {
    let snap = snapshot(SourceKind::Demo, 1, 10);
    let slots = usize::from(width / 13).clamp(1, TOP_PROCESS_COUNT);
    let height_px = height * 2;
    let buildings = (0..usize::from(width / 13))
        .map(|i| Building {
            id: i,
            x: i as u16 * 13,
            width: 12,
            height_px: (height_px * (4 + (i as u16 % 3))) / 9,
            window_cols: 5,
            window_rows: height_px / 6,
            window_seed: 77 + i as u64,
            billboard: snap
                .processes
                .get(i)
                .filter(|_| i < slots)
                .map(|p| Billboard {
                    slot_index: i,
                    identity: p.identity.clone(),
                    label: p.name.to_uppercase(),
                    load_percent: p.cpu_percent.unwrap_or(0.0),
                    is_spiking: i == 0,
                    blackout_remaining_ms: 0,
                }),
        })
        .collect();
    let index = match tier {
        PsychosisTier::Baseline => 0.2,
        PsychosisTier::Overclocked => 0.5,
        PsychosisTier::SignalBleed => 0.7,
        PsychosisTier::NeuralOverload => 0.93,
    };
    let breached = tier >= PsychosisTier::SignalBleed;
    CityState {
        width,
        height,
        elapsed_ms: 10_000,
        buildings,
        spinners: (0..6)
            .map(|i| TrafficSpinner {
                x: f32::from(width) * i as f32 / 6.0,
                y_px: 2 + i as u16 * 2,
                speed: if i % 2 == 0 { 14.0 } else { -9.0 },
                trail_len: 5,
                core_index: i,
                hot: i == 0,
            })
            .collect(),
        rain: (0..40)
            .map(|i| RainDrop {
                x: (i * 7 % width.max(1)) as f32,
                y: (i * 3 % height.max(1)) as f32,
                speed: 12.0,
                slant: 0.4,
            })
            .collect(),
        shuttles: vec![StreetShuttle {
            x: 5.0,
            speed: 20.0,
            width: 6,
            is_write: true,
        }],
        psychosis: PsychosisState {
            index,
            raw_index: index,
            tier,
            breach_reason: breached.then(|| "GPU THERMAL 84°C".into()),
            suggestion: breached.then(|| {
                (
                    snap.processes[0].identity.clone(),
                    snap.processes[0].name.clone(),
                )
            }),
            neural_history: (0..NEURAL_HISTORY_LEN).map(|i| i as f32 / 64.0).collect(),
        },
        ram_ratio: 0.56,
        swap_ratio: 0.12,
        effective_temp_c: 61.0,
        net_kbps: 970.0,
        disk_mbps: 16.0,
    }
}
