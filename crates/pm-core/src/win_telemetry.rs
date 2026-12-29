use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

use crate::model::SystemTelemetryVO;

const HISTORY_MAX_POINTS: usize = 60;

struct TelemetryState {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    has_prev: bool,
    last_cpu_pct: f64,
    cpu_history: VecDeque<f64>,
    mem_history: VecDeque<f64>,
    last_sampled_ms: i64,
}

impl Default for TelemetryState {
    fn default() -> Self {
        Self {
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
            has_prev: false,
            last_cpu_pct: 0.0,
            cpu_history: VecDeque::with_capacity(HISTORY_MAX_POINTS + 1),
            mem_history: VecDeque::with_capacity(HISTORY_MAX_POINTS + 1),
            last_sampled_ms: 0,
        }
    }
}

struct ProcCpuSample {
    create_ns: i64,
    total_cpu_ns: i64,
    wall_time: Instant,
    last_pct: f64,
}

static SYS_STATE: OnceLock<Mutex<TelemetryState>> = OnceLock::new();
static COLLECTOR_ONCE: Once = Once::new();
static PROC_CPU_CACHE: OnceLock<Mutex<HashMap<u32, ProcCpuSample>>> = OnceLock::new();

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn read_raw_system_cpu() -> Option<(u64, u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: pointers are valid stack locals.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((
        filetime_to_u64(idle),
        filetime_to_u64(kernel),
        filetime_to_u64(user),
    ))
}

pub fn read_raw_system_memory() -> (f64, f64, f64) {
    let mut ms = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: dwLength is initialized to size_of::<MEMORYSTATUSEX>().
    if unsafe { GlobalMemoryStatusEx(&mut ms) }.is_err() || ms.ullTotalPhys == 0 {
        return (0.0, 0.0, 0.0);
    }
    let used_bytes = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys);
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let total_gb = ((ms.ullTotalPhys as f64 / GB) * 10.0).round() / 10.0;
    let used_gb = ((used_bytes as f64 / GB) * 10.0).round() / 10.0;
    let pct = (((used_bytes as f64 / ms.ullTotalPhys as f64) * 1000.0).round() / 10.0)
        .clamp(0.0, 100.0);
    (used_gb, total_gb, pct)
}

fn sample_locked(state: &mut TelemetryState) {
    if let Some((idle, kernel, user)) = read_raw_system_cpu() {
        if state.has_prev {
            let d_kernel = kernel.saturating_sub(state.prev_kernel);
            let d_user = user.saturating_sub(state.prev_user);
            let d_idle = idle.saturating_sub(state.prev_idle);
            let d_total = d_kernel.saturating_add(d_user);
            if d_total > 0 {
                let d_busy = d_total.saturating_sub(d_idle);
                let pct = (((d_busy as f64 / d_total as f64) * 1000.0).round() / 10.0)
                    .clamp(0.0, 100.0);
                state.last_cpu_pct = pct;
            }
        }
        state.prev_idle = idle;
        state.prev_kernel = kernel;
        state.prev_user = user;
        state.has_prev = true;
    }

    let (_, _, mem_pct) = read_raw_system_memory();
    state.cpu_history.push_back(state.last_cpu_pct);
    while state.cpu_history.len() > HISTORY_MAX_POINTS {
        state.cpu_history.pop_front();
    }
    state.mem_history.push_back(mem_pct);
    while state.mem_history.len() > HISTORY_MAX_POINTS {
        state.mem_history.pop_front();
    }
    state.last_sampled_ms = now_unix_ms();
}

fn ensure_collector() {
    let lock = SYS_STATE.get_or_init(|| Mutex::new(TelemetryState::default()));
    COLLECTOR_ONCE.call_once(|| {
        if let Ok(mut st) = lock.lock()
            && let Some((idle, kernel, user)) = read_raw_system_cpu()
        {
            st.prev_idle = idle;
            st.prev_kernel = kernel;
            st.prev_user = user;
            st.has_prev = true;
        }
        std::thread::sleep(Duration::from_millis(50));
        if let Ok(mut st) = lock.lock() {
            sample_locked(&mut st);
        }
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if let Some(m) = SYS_STATE.get()
                    && let Ok(mut st) = m.lock()
                {
                    sample_locked(&mut st);
                }
            }
        });
    });
}

/// 获取整机 CPU / 内存实时负载及最近 60 秒滚动曲线点位
pub fn get_system_telemetry_snapshot() -> SystemTelemetryVO {
    ensure_collector();
    let (used_gb, total_gb, mem_pct) = read_raw_system_memory();
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let lock = SYS_STATE.get_or_init(|| Mutex::new(TelemetryState::default()));
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    if now_unix_ms().saturating_sub(st.last_sampled_ms) >= 900 {
        sample_locked(&mut st);
    }

    SystemTelemetryVO {
        cpu_percent: st.last_cpu_pct,
        memory_percent: mem_pct,
        memory_used_gb: used_gb,
        memory_total_gb: total_gb,
        logical_cores: cores,
        cpu_history: st.cpu_history.iter().copied().collect(),
        memory_history: st.mem_history.iter().copied().collect(),
        sampled_at_ms: st.last_sampled_ms,
    }
}

/// 基于 `(PID, CreateTimeNs)` 与内核/用户态时间片差值计算单进程实时归一化 CPU 占用率 (%)
pub fn calc_process_cpu_percent(
    pid: u32,
    create_ns: i64,
    kernel_ns: i64,
    user_ns: i64,
    alive_pids: &HashMap<u32, crate::win_process::BasicProcEntry>,
) -> f64 {
    if pid == 0 || create_ns <= 0 {
        return 0.0;
    }
    let now = Instant::now();
    let total_cpu = kernel_ns.saturating_add(user_ns);
    let cache_lock = PROC_CPU_CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(512)));
    let mut cache = cache_lock.lock().unwrap_or_else(|e| e.into_inner());

    if cache.len() > 2048 && !alive_pids.is_empty() {
        cache.retain(|k, _| alive_pids.contains_key(k));
    }

    match cache.get(&pid) {
        Some(prev) if prev.create_ns == create_ns => {
            let elapsed_ns = now.duration_since(prev.wall_time).as_nanos() as i64;
            if elapsed_ns < 120_000_000 {
                return prev.last_pct;
            }
            let delta_cpu = total_cpu.saturating_sub(prev.total_cpu_ns).max(0);
            let cores = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1) as f64;
            let pct = (((delta_cpu as f64 / (elapsed_ns as f64 * cores)) * 1000.0).round() / 10.0)
                .clamp(0.0, 100.0);
            cache.insert(
                pid,
                ProcCpuSample {
                    create_ns,
                    total_cpu_ns: total_cpu,
                    wall_time: now,
                    last_pct: pct,
                },
            );
            pct
        }
        _ => {
            cache.insert(
                pid,
                ProcCpuSample {
                    create_ns,
                    total_cpu_ns: total_cpu,
                    wall_time: now,
                    last_pct: 0.0,
                },
            );
            0.0
        }
    }
}
