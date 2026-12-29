use std::collections::{HashMap, VecDeque};
use std::net::UdpSocket;
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW,
};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows_core::PCWSTR;

use crate::model::{DiskSpaceVO, HostOverviewVO, SystemTelemetryVO};
use crate::win_encoding::{decode_utf16_nul, to_wide_null};
use crate::win_proxy::get_system_proxy_info;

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
        host: collect_host_overview(),
    }
}

/// 将秒数格式化为可读中文开机时长（如 `2天 06小时 18分 42秒`）
pub fn format_uptime_cn(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_s = secs % 60;
    if days > 0 {
        format!("{days}天 {hours:02}小时 {mins:02}分 {rem_s:02}秒")
    } else if hours > 0 {
        format!("{hours}小时 {mins:02}分 {rem_s:02}秒")
    } else if mins > 0 {
        format!("{mins}分 {rem_s:02}秒")
    } else {
        format!("{rem_s}秒")
    }
}

#[derive(Clone)]
struct StaticHostInfo {
    hostname: String,
    username: String,
    os_version: String,
    arch: String,
    cpu_model: String,
}

#[derive(Default)]
struct DynamicHostCache {
    refreshed_at: Option<Instant>,
    lan_ip: String,
    proxy_enabled: bool,
    proxy_summary: String,
    process_count: u32,
    thread_count: u32,
    handle_count: u32,
    disks: Vec<DiskSpaceVO>,
}

static STATIC_HOST: OnceLock<StaticHostInfo> = OnceLock::new();
static DYNAMIC_HOST: OnceLock<Mutex<DynamicHostCache>> = OnceLock::new();

fn read_hklm_string(subkey: &str, value_name: &str) -> Option<String> {
    let wsub = to_wide_null(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: read-only open of HKLM subkey.
    let st = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(wsub.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if st.0 != 0 {
        return None;
    }
    let wval = to_wide_null(value_name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    // SAFETY: sizing query on open hkey.
    let q1 = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wval.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    let out = if q1.0 == 0 && size > 0 && kind == REG_SZ {
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: reading string data into properly sized buffer.
        let q2 = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wval.as_ptr()),
                None,
                Some(&mut kind),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if q2.0 == 0 {
            Some(decode_utf16_nul(&buf))
        } else {
            None
        }
    } else {
        None
    };
    // SAFETY: closing opened registry handle.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    out
}

fn read_hklm_dword(subkey: &str, value_name: &str) -> Option<u32> {
    let wsub = to_wide_null(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: read-only open of HKLM subkey.
    let st = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(wsub.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if st.0 != 0 {
        return None;
    }
    let wval = to_wide_null(value_name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: reading REG_DWORD into stack u32.
    let q = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wval.as_ptr()),
            None,
            Some(&mut kind),
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    // SAFETY: closing opened registry handle.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    (q.0 == 0 && kind == REG_DWORD).then_some(data)
}

fn read_static_host_info() -> &'static StaticHostInfo {
    STATIC_HOST.get_or_init(|| {
        let hostname = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Windows-PC".to_owned());
        let username = std::env::var("USERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "-".to_owned());
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "ARM64",
            "x86" => "x86",
            other => other,
        }
        .to_owned();

        let cv_key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let mut prod = read_hklm_string(cv_key, "ProductName")
            .unwrap_or_else(|| "Windows".to_owned());
        let display_ver = read_hklm_string(cv_key, "DisplayVersion")
            .or_else(|| read_hklm_string(cv_key, "ReleaseId"))
            .unwrap_or_default();
        let build_str = read_hklm_string(cv_key, "CurrentBuildNumber").unwrap_or_default();
        let build_num: u32 = build_str.trim().parse().unwrap_or(0);
        if build_num >= 22000 && prod.starts_with("Windows 10") {
            prod = prod.replacen("Windows 10", "Windows 11", 1);
        }
        let ubr = read_hklm_dword(cv_key, "UBR");
        let mut os_version = prod.trim().to_owned();
        if !display_ver.trim().is_empty() {
            os_version.push(' ');
            os_version.push_str(display_ver.trim());
        }
        if !build_str.trim().is_empty() {
            if let Some(u) = ubr {
                os_version.push_str(&format!(" ({}.{u})", build_str.trim()));
            } else {
                os_version.push_str(&format!(" ({})", build_str.trim()));
            }
        }

        let raw_cpu = read_hklm_string(
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        )
        .unwrap_or_else(|| "Windows Processor".to_owned());
        let cpu_model = raw_cpu
            .replace("(R)", "")
            .replace("(TM)", "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        StaticHostInfo {
            hostname,
            username,
            os_version,
            arch,
            cpu_model,
        }
    })
}

fn detect_lan_ipv4() -> String {
    for target in ["223.5.5.5:53", "8.8.8.8:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
            && sock.connect(target).is_ok()
            && let Ok(local) = sock.local_addr()
        {
            let ip = local.ip().to_string();
            if !ip.is_empty() && ip != "0.0.0.0" {
                return ip;
            }
        }
    }
    "127.0.0.1".to_owned()
}

fn collect_fixed_disks() -> Vec<DiskSpaceVO> {
    const DRIVE_FIXED: u32 = 3;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let mut buf = [0u16; 256];
    // SAFETY: GetLogicalDriveStringsW writes NUL-delimited wide drive roots into buf.
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for slice in buf[..len].split(|&c| c == 0) {
        if slice.is_empty() {
            continue;
        }
        let mut wroot = Vec::with_capacity(slice.len() + 1);
        wroot.extend_from_slice(slice);
        wroot.push(0);
        // SAFETY: wroot is NUL-terminated UTF-16 drive root such as "C:\\\0".
        let kind = unsafe { GetDriveTypeW(PCWSTR(wroot.as_ptr())) };
        if kind != DRIVE_FIXED {
            continue;
        }
        let mut avail = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        // SAFETY: pointers are valid stack locals.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wroot.as_ptr()),
                Some(&mut avail),
                Some(&mut total),
                Some(&mut free),
            )
            .is_ok()
        };
        if !ok || total == 0 {
            continue;
        }
        let used = total.saturating_sub(free);
        let total_gb = ((total as f64 / GB) * 10.0).round() / 10.0;
        let free_gb = ((free as f64 / GB) * 10.0).round() / 10.0;
        let used_gb = ((used as f64 / GB) * 10.0).round() / 10.0;
        let used_percent = (((used as f64 / total as f64) * 1000.0).round() / 10.0).clamp(0.0, 100.0);
        let mount = decode_utf16_nul(&wroot)
            .trim_end_matches('\\')
            .to_owned();
        out.push(DiskSpaceVO {
            mount,
            used_gb,
            total_gb,
            free_gb,
            used_percent,
        });
    }
    out
}

fn read_perf_counts() -> (u32, u32, u32) {
    let mut pi = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    // SAFETY: cb is initialized to size_of::<PERFORMANCE_INFORMATION>().
    if unsafe { GetPerformanceInfo(&mut pi, pi.cb) }.is_ok() {
        (pi.ProcessCount, pi.ThreadCount, pi.HandleCount)
    } else {
        (0, 0, 0)
    }
}

fn collect_host_overview() -> HostOverviewVO {
    let static_info = read_static_host_info();
    // SAFETY: GetTickCount64 has no preconditions and returns monotonic uptime in ms.
    let uptime_seconds = unsafe { GetTickCount64() } / 1000;
    let boot_dt = Local::now() - chrono::Duration::seconds(uptime_seconds as i64);
    let boot_time = boot_dt.format("%Y-%m-%d %H:%M").to_string();

    let lock = DYNAMIC_HOST.get_or_init(|| Mutex::new(DynamicHostCache::default()));
    let mut dyn_cache = lock.lock().unwrap_or_else(|e| e.into_inner());
    let need_refresh = dyn_cache
        .refreshed_at
        .is_none_or(|t| t.elapsed() >= Duration::from_secs(10));
    if need_refresh {
        dyn_cache.lan_ip = detect_lan_ipv4();
        let px = get_system_proxy_info();
        dyn_cache.proxy_enabled = px.enabled && !px.server.trim().is_empty();
        dyn_cache.proxy_summary = if dyn_cache.proxy_enabled {
            let short = px
                .http_url
                .trim()
                .strip_prefix("http://")
                .or_else(|| px.http_url.trim().strip_prefix("https://"))
                .unwrap_or(px.server.trim());
            short.to_owned()
        } else {
            "直连（未开启）".to_owned()
        };
        let (procs, threads, handles) = read_perf_counts();
        dyn_cache.process_count = procs;
        dyn_cache.thread_count = threads;
        dyn_cache.handle_count = handles;
        dyn_cache.disks = collect_fixed_disks();
        dyn_cache.refreshed_at = Some(Instant::now());
    }

    HostOverviewVO {
        hostname: static_info.hostname.clone(),
        username: static_info.username.clone(),
        os_version: static_info.os_version.clone(),
        arch: static_info.arch.clone(),
        cpu_model: static_info.cpu_model.clone(),
        uptime_seconds,
        boot_time,
        lan_ip: dyn_cache.lan_ip.clone(),
        proxy_enabled: dyn_cache.proxy_enabled,
        proxy_summary: dyn_cache.proxy_summary.clone(),
        process_count: dyn_cache.process_count,
        thread_count: dyn_cache.thread_count,
        handle_count: dyn_cache.handle_count,
        disks: dyn_cache.disks.clone(),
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
