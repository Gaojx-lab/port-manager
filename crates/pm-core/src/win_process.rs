use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeZone, Utc};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, FILETIME, HANDLE, HWND, LPARAM, STILL_ACTIVE, WAIT_OBJECT_0,
    WPARAM,
};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_UNKNOWN};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess,
    GetExitCodeProcess, GetPriorityClass, GetProcessTimes, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, IsWow64Process2, NORMAL_PRIORITY_CLASS, OpenProcess, OpenProcessToken,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION_CLASS, PROCESS_NAME_WIN32,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROCESS_VM_READ,
    ProcessPowerThrottling, QueryFullProcessImageNameW, REALTIME_PRIORITY_CLASS, SetPriorityClass,
    SetProcessInformation, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{SetCurrentProcessExplicitAppUserModelID, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
};
use windows_core::{BOOL, PCWSTR, PWSTR};

use crate::config::{AppError, AppResult};
use crate::win_encoding::{decode_utf16_nul, to_wide_null};
use crate::win_telemetry::calc_process_cpu_percent;

#[derive(Debug, Clone)]
pub struct BasicProcEntry {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct DetailedProcMeta {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe: String,
    pub cmdline: String,
    pub username: String,
    pub status: String,
    pub memory_mb: Option<f64>,
    pub cpu_percent: Option<f64>,
    pub priority: String,
    pub efficiency_mode: bool,
    pub create_time: String,
    pub create_time_ns: i64,
}

#[repr(C)]
#[derive(Default)]
struct ProcessBasicInformation {
    reserved1: usize,
    peb_base_address: usize,
    reserved2: [usize; 2],
    unique_process_id: usize,
    reserved3: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RemoteUnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: usize,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        information_class: u32,
        information: *mut c_void,
        information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

struct OwnedWinHandle(HANDLE);

impl Drop for OwnedWinHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: self.0 is a live owned Win32 kernel handle.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

static ECO_MODE_MAP: OnceLock<Mutex<HashMap<u32, i64>>> = OnceLock::new();

fn eco_map() -> &'static Mutex<HashMap<u32, i64>> {
    ECO_MODE_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn filetime_to_100ns(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn filetime_to_unix_ns(ft: FILETIME) -> i64 {
    const WINDOWS_EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let raw = filetime_to_100ns(ft);
    if raw < WINDOWS_EPOCH_DIFF_100NS {
        return 0;
    }
    ((raw - WINDOWS_EPOCH_DIFF_100NS) as i64).saturating_mul(100)
}

fn format_unix_ns(ns: i64) -> String {
    if ns <= 0 {
        return String::new();
    }
    let secs = ns / 1_000_000_000;
    let sub_ns = (ns % 1_000_000_000).max(0) as u32;
    if let Some(utc) = Utc.timestamp_opt(secs, sub_ns).single() {
        let local: DateTime<Local> = utc.into();
        return local.format("%Y-%m-%d %H:%M:%S").to_string();
    }
    String::new()
}

/// 采集全系统进程快照（Toolhelp32，单次 < 1ms）
pub fn snapshot_processes() -> AppResult<HashMap<u32, BasicProcEntry>> {
    // SAFETY: CreateToolhelp32Snapshot takes process snapshot with pid 0.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| AppError::internal(format!("采集系统进程快照失败: {e}")))?;
    let _guard = OwnedWinHandle(snap);

    let mut result = HashMap::with_capacity(256);
    let mut pe = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    // SAFETY: pe.dwSize is initialized and snap is a valid Toolhelp snapshot.
    if unsafe { Process32FirstW(snap, &mut pe) }.is_err() {
        return Ok(result);
    }

    loop {
        let pid = pe.th32ProcessID;
        let ppid = pe.th32ParentProcessID;
        let mut name = decode_utf16_nul(&pe.szExeFile);
        if name.is_empty() && pid == 0 {
            name = "System Idle Process".to_owned();
        }
        result.insert(pid, BasicProcEntry { pid, ppid, name });

        // SAFETY: advancing Toolhelp iterator over the same snapshot.
        if unsafe { Process32NextW(snap, &mut pe) }.is_err() {
            break;
        }
    }
    Ok(result)
}

pub fn query_process_create_time_ns(pid: u32) -> Option<i64> {
    if pid == 0 {
        return None;
    }
    // SAFETY: querying limited process times only.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let _guard = OwnedWinHandle(h);
    let (mut ct, mut et, mut kt, mut ut) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: valid process handle and stack FILETIME pointers.
    unsafe { GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut) }.ok()?;
    Some(filetime_to_unix_ns(ct))
}

/// 收集当前进程启动时的祖先进程链（带启动时间防 PID 复用与防环校验）
pub fn collect_ancestor_pids(self_pid: u32) -> HashSet<u32> {
    let mut ancestors = HashSet::new();
    let Ok(snap) = snapshot_processes() else {
        return ancestors;
    };
    let mut visited = HashSet::new();
    visited.insert(self_pid);
    let mut cur = self_pid;
    for _ in 0..32 {
        let Some(entry) = snap.get(&cur) else {
            break;
        };
        if entry.ppid == 0 || visited.contains(&entry.ppid) {
            break;
        }
        if !snap.contains_key(&entry.ppid) {
            break;
        }
        if let (Some(child_ct), Some(parent_ct)) = (
            query_process_create_time_ns(cur),
            query_process_create_time_ns(entry.ppid),
        ) && parent_ct > child_ct
        {
            break;
        }
        ancestors.insert(entry.ppid);
        visited.insert(entry.ppid);
        cur = entry.ppid;
    }
    ancestors
}

/// 按自底向上顺序收集指定根进程的全部递归子孙进程（便于先杀子孙、后杀父进程）
pub fn collect_descendants_ordered(
    root_pid: u32,
    snap: &HashMap<u32, BasicProcEntry>,
) -> Vec<BasicProcEntry> {
    let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();
    for entry in snap.values() {
        children_map.entry(entry.ppid).or_default().push(entry.pid);
    }

    let mut bfs_order = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(root_pid);
    let mut queue = VecDeque::new();
    queue.push_back(root_pid);

    while let Some(cur) = queue.pop_front() {
        let cur_ct = query_process_create_time_ns(cur);
        if let Some(kids) = children_map.get(&cur) {
            for &kid in kids {
                if !visited.insert(kid) {
                    continue;
                }
                if let (Some(pct), Some(kct)) = (cur_ct, query_process_create_time_ns(kid))
                    && kct < pct
                {
                    continue;
                }
                if let Some(entry) = snap.get(&kid) {
                    bfs_order.push(entry.clone());
                    queue.push_back(kid);
                }
            }
        }
    }

    bfs_order.reverse();
    bfs_order
}

/// 检查目标 PID 当前是否仍然存活
pub fn process_exists(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    // SAFETY: querying process exit status with limited access.
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let _guard = OwnedWinHandle(h);
    let mut code = 0u32;
    // SAFETY: valid handle and writable u32 exit code.
    if unsafe { GetExitCodeProcess(h, &mut code) }.is_err() {
        return false;
    }
    code == STILL_ACTIVE.0 as u32
}

fn read_remote_bytes(handle: HANDLE, addr: usize, buf: &mut [u8]) -> bool {
    if addr == 0 || buf.is_empty() {
        return false;
    }
    let mut read = 0usize;
    // SAFETY: handle has PROCESS_VM_READ; buf is valid writable slice.
    unsafe {
        ReadProcessMemory(
            handle,
            addr as *const c_void,
            buf.as_mut_ptr().cast(),
            buf.len(),
            Some(&mut read),
        )
    }
    .is_ok()
        && read >= buf.len()
}

fn read_remote_usize(handle: HANDLE, addr: usize) -> Option<usize> {
    let mut buf = [0u8; size_of::<usize>()];
    read_remote_bytes(handle, addr, &mut buf).then(|| usize::from_ne_bytes(buf))
}

fn read_remote_unicode_string(handle: HANDLE, addr: usize) -> Option<String> {
    let mut raw = [0u8; size_of::<RemoteUnicodeString>()];
    if !read_remote_bytes(handle, addr, &mut raw) {
        return None;
    }
    // SAFETY: raw has exact length of RemoteUnicodeString.
    let us = unsafe { raw.as_ptr().cast::<RemoteUnicodeString>().read_unaligned() };
    let byte_len = (us.length as usize).min(32_768);
    if byte_len < 2 || us.buffer == 0 {
        return Some(String::new());
    }
    let mut bytes = vec![0u8; byte_len];
    if !read_remote_bytes(handle, us.buffer, &mut bytes) {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    Some(decode_utf16_nul(&units))
}

fn read_peb_strings(pid: u32) -> (String, String) {
    if pid <= 4 {
        return (String::new(), String::new());
    }
    // SAFETY: opening target process for PEB read.
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) })
    else {
        return (String::new(), String::new());
    };
    let _guard = OwnedWinHandle(h);

    let mut proc_machine = IMAGE_FILE_MACHINE::default();
    let mut native_machine = IMAGE_FILE_MACHINE::default();
    // SAFETY: checking WOW64 process architecture.
    if unsafe { IsWow64Process2(h, &mut proc_machine, Some(&mut native_machine)) }.is_ok()
        && proc_machine != IMAGE_FILE_MACHINE_UNKNOWN
    {
        return (String::new(), String::new());
    }

    let mut pbi = ProcessBasicInformation::default();
    let mut ret_len = 0u32;
    // SAFETY: querying ProcessBasicInformation (0) on live handle.
    let status = unsafe {
        NtQueryInformationProcess(
            h,
            0,
            (&mut pbi as *mut ProcessBasicInformation).cast(),
            size_of::<ProcessBasicInformation>() as u32,
            &mut ret_len,
        )
    };
    if status < 0 || pbi.peb_base_address == 0 {
        return (String::new(), String::new());
    }
    let Some(params_ptr) = read_remote_usize(h, pbi.peb_base_address + 0x20) else {
        return (String::new(), String::new());
    };
    if params_ptr == 0 {
        return (String::new(), String::new());
    }
    let cwd = read_remote_unicode_string(h, params_ptr + 0x38).unwrap_or_default();
    let cmd = read_remote_unicode_string(h, params_ptr + 0x70).unwrap_or_default();
    (cmd, cwd)
}

pub fn read_process_cwd(pid: u32) -> Option<String> {
    let (_, cwd) = read_peb_strings(pid);
    let trimmed = cwd.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn priority_class_label(raw: u32) -> &'static str {
    if raw == REALTIME_PRIORITY_CLASS.0 {
        "realtime"
    } else if raw == HIGH_PRIORITY_CLASS.0 {
        "high"
    } else if raw == ABOVE_NORMAL_PRIORITY_CLASS.0 {
        "above_normal"
    } else if raw == BELOW_NORMAL_PRIORITY_CLASS.0 {
        "below_normal"
    } else if raw == IDLE_PRIORITY_CLASS.0 {
        "idle"
    } else {
        "normal"
    }
}

/// 采集单个进程的详细元数据（路径、PEB 命令行、内存、CPU%、调度优先级与 EcoQoS 状态）
pub fn inspect_process_opt(
    pid: u32,
    snap: &HashMap<u32, BasicProcEntry>,
    skip_cmdline: bool,
) -> Option<DetailedProcMeta> {
    let basic = snap.get(&pid);
    if pid == 0 {
        return Some(DetailedProcMeta {
            pid: 0,
            ppid: Some(0),
            name: "System Idle Process".to_owned(),
            exe: String::new(),
            cmdline: String::new(),
            username: "SYSTEM".to_owned(),
            status: "running".to_owned(),
            memory_mb: Some(0.0),
            cpu_percent: Some(0.0),
            priority: "normal".to_owned(),
            efficiency_mode: false,
            create_time: String::new(),
            create_time_ns: 0,
        });
    }

    // SAFETY: opening process with limited query access.
    let h_opt = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok();
    if h_opt.is_none() && basic.is_none() {
        return None;
    }

    let mut name = basic.map(|b| b.name.clone()).unwrap_or_default();
    let ppid = basic.map(|b| b.ppid);
    let mut exe = String::new();
    let mut memory_mb = None;
    let mut cpu_percent = None;
    let mut priority = "normal".to_owned();
    let mut create_time_ns = 0i64;
    let mut create_time = String::new();

    if let Some(h) = h_opt {
        let _guard = OwnedWinHandle(h);
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: buf is writable for len wide chars.
        if unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }
            .is_ok()
        {
            exe = String::from_utf16_lossy(&buf[..len as usize]);
            if name.is_empty()
                && let Some(base) = Path::new(&exe).file_name().and_then(|n| n.to_str())
            {
                name = base.to_owned();
            }
        }

        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        // SAFETY: querying working set memory counters on valid handle.
        if unsafe { GetProcessMemoryInfo(h, &mut pmc, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) }
            .is_ok()
        {
            let mb = ((pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0;
            memory_mb = Some(mb);
        }

        let (mut ct, mut et, mut kt, mut ut) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: querying process CPU & creation times.
        if unsafe { GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut) }.is_ok() {
            create_time_ns = filetime_to_unix_ns(ct);
            create_time = format_unix_ns(create_time_ns);
            let k_ns = (filetime_to_100ns(kt) as i64).saturating_mul(100);
            let u_ns = (filetime_to_100ns(ut) as i64).saturating_mul(100);
            cpu_percent = Some(calc_process_cpu_percent(pid, create_time_ns, k_ns, u_ns, snap));
        }

        // SAFETY: GetPriorityClass takes valid process handle.
        let pcls = unsafe { GetPriorityClass(h) };
        if pcls != 0 {
            priority = priority_class_label(pcls).to_owned();
        }
    }

    let cmdline = if skip_cmdline {
        String::new()
    } else {
        read_peb_strings(pid).0
    };

    let efficiency_mode = eco_map()
        .lock()
        .ok()
        .and_then(|m| m.get(&pid).copied())
        .is_some_and(|saved_ct| saved_ct == create_time_ns && create_time_ns > 0);

    if name.is_empty() {
        name = format!("PID-{pid}");
    }

    Some(DetailedProcMeta {
        pid,
        ppid,
        name,
        exe,
        cmdline,
        username: String::new(),
        status: "running".to_owned(),
        memory_mb,
        cpu_percent,
        priority,
        efficiency_mode,
        create_time,
        create_time_ns,
    })
}

pub fn inspect_process(pid: u32, snap: &HashMap<u32, BasicProcEntry>) -> Option<DetailedProcMeta> {
    inspect_process_opt(pid, snap, false)
}

unsafe extern "system" fn enum_close_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let target_pid = lparam.0 as u32;
    let mut win_pid = 0u32;
    // SAFETY: querying owning pid of enumerated HWND.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        if win_pid == target_pid && IsWindowVisible(hwnd).as_bool() {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    BOOL(1)
}

/// 向目标进程发送终止信号，返回 `(already_exited, access_denied, error)`
pub fn signal_terminate_process(pid: u32, force: bool) -> (bool, bool, Option<String>) {
    if !process_exists(pid) {
        return (true, false, None);
    }
    if !force {
        // 优雅模式：先向该进程所有可见顶层窗口发送 WM_CLOSE
        // SAFETY: callback only reads target_pid and posts WM_CLOSE.
        unsafe {
            let _ = EnumWindows(Some(enum_close_windows_cb), LPARAM(pid as isize));
        }
        return (false, false, None);
    }

    // SAFETY: opening process with PROCESS_TERMINATE.
    let h = match unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) } {
        Ok(h) => h,
        Err(e) => {
            if !process_exists(pid) {
                return (true, false, None);
            }
            let denied = e.code() == ERROR_ACCESS_DENIED.to_hresult();
            return (false, denied, Some(e.to_string()));
        }
    };
    let _guard = OwnedWinHandle(h);
    // SAFETY: terminating target process with exit code 1.
    if let Err(e) = unsafe { TerminateProcess(h, 1) } {
        if !process_exists(pid) {
            return (true, false, None);
        }
        let denied = e.code() == ERROR_ACCESS_DENIED.to_hresult();
        return (false, denied, Some(e.to_string()));
    }
    (false, false, None)
}

/// 等待一批 PID 在超时前全部退出，返回 `(已退出映射, 仍存活 PID 列表)`
pub fn wait_pids_exit(pids: &[u32], timeout: Duration) -> (HashMap<u32, bool>, Vec<u32>) {
    let mut gone = HashMap::new();
    let mut remaining: Vec<u32> = pids.to_vec();
    let deadline = Instant::now() + timeout;

    while !remaining.is_empty() && Instant::now() < deadline {
        let mut still_alive = Vec::new();
        for &pid in &remaining {
            if !process_exists(pid) {
                gone.insert(pid, true);
                continue;
            }
            // SAFETY: short wait on process handle if accessible.
            if let Ok(h) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                let _guard = OwnedWinHandle(h);
                let wr = unsafe { WaitForSingleObject(h, 25) };
                if wr == WAIT_OBJECT_0 || !process_exists(pid) {
                    gone.insert(pid, true);
                } else {
                    still_alive.push(pid);
                }
            } else if !process_exists(pid) {
                gone.insert(pid, true);
            } else {
                still_alive.push(pid);
            }
        }
        remaining = still_alive;
        if !remaining.is_empty() {
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    let mut alive = Vec::new();
    for pid in remaining {
        if process_exists(pid) {
            alive.push(pid);
        } else {
            gone.insert(pid, true);
        }
    }
    (gone, alive)
}

fn verify_pid_identity(pid: u32, expected_create_ns: i64) -> AppResult<i64> {
    let cur = query_process_create_time_ns(pid).ok_or_else(|| AppError::process_not_found(pid))?;
    if expected_create_ns > 0 && cur > 0 && (cur - expected_create_ns).abs() > 2_000_000_000 {
        return Err(AppError::validation(format!(
            "安全校验拦截：PID {pid} 启动时间戳已变化（发生进程号复用），请刷新后重试"
        )));
    }
    Ok(cur)
}

/// 调整目标进程调度优先级（内置启动时间戳防 PID 复用校验）
pub fn set_process_priority(
    pid: u32,
    expected_create_ns: i64,
    priority: &str,
) -> Result<(), (bool, String)> {
    if let Err(e) = verify_pid_identity(pid, expected_create_ns) {
        return Err((false, e.message));
    }
    let flags: PROCESS_CREATION_FLAGS = match priority.trim().to_ascii_lowercase().as_str() {
        "idle" => IDLE_PRIORITY_CLASS,
        "below_normal" => BELOW_NORMAL_PRIORITY_CLASS,
        "normal" => NORMAL_PRIORITY_CLASS,
        "above_normal" => ABOVE_NORMAL_PRIORITY_CLASS,
        "high" => HIGH_PRIORITY_CLASS,
        _ => return Err((false, format!("不支持的调度优先级档位: {priority}"))),
    };
    // SAFETY: opening process with PROCESS_SET_INFORMATION.
    let h = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }.map_err(|e| {
        (
            e.code() == ERROR_ACCESS_DENIED.to_hresult(),
            format!("无法打开进程 PID {pid}: {e}"),
        )
    })?;
    let _guard = OwnedWinHandle(h);
    // SAFETY: valid handle and priority class flag.
    unsafe { SetPriorityClass(h, flags) }.map_err(|e| {
        (
            e.code() == ERROR_ACCESS_DENIED.to_hresult(),
            format!("设置进程优先级失败: {e}"),
        )
    })?;
    Ok(())
}

/// 开启或关闭目标进程的 Windows EcoQoS 效率模式
pub fn set_process_efficiency_mode(
    pid: u32,
    expected_create_ns: i64,
    enable: bool,
) -> Result<(), (bool, String)> {
    let actual_ct = verify_pid_identity(pid, expected_create_ns).map_err(|e| (false, e.message))?;
    // SAFETY: opening process with PROCESS_SET_INFORMATION.
    let h = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }.map_err(|e| {
        (
            e.code() == ERROR_ACCESS_DENIED.to_hresult(),
            format!("无法打开进程 PID {pid}: {e}"),
        )
    })?;
    let _guard = OwnedWinHandle(h);

    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if enable {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    // SAFETY: state matches ProcessPowerThrottling struct layout and size.
    unsafe {
        SetProcessInformation(
            h,
            PROCESS_INFORMATION_CLASS(ProcessPowerThrottling.0),
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .map_err(|e| {
        (
            e.code() == ERROR_ACCESS_DENIED.to_hresult(),
            format!("切换进程 EcoQoS 效率模式失败: {e}"),
        )
    })?;

    if enable {
        let _ = unsafe { SetPriorityClass(h, IDLE_PRIORITY_CLASS) };
        if let Ok(mut map) = eco_map().lock() {
            map.insert(pid, actual_ct);
        }
    } else {
        let _ = unsafe { SetPriorityClass(h, NORMAL_PRIORITY_CLASS) };
        if let Ok(mut map) = eco_map().lock() {
            map.remove(&pid);
        }
    }
    Ok(())
}

/// 判断当前进程是否以 Windows 管理员权限运行
pub fn is_running_as_admin() -> bool {
    let mut token = HANDLE::default();
    // SAFETY: querying current process token elevation.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let _guard = OwnedWinHandle(token);
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    // SAFETY: elev matches TokenElevation size.
    if unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .is_err()
    {
        return false;
    }
    elev.TokenIsElevated != 0
}

/// 通过 Windows UAC `runas` 重新以管理员权限启动当前程序
pub fn relaunch_as_admin() -> AppResult<()> {
    let exe = std::env::current_exe()
        .map_err(|e| AppError::internal(format!("定位当前程序路径失败: {e}")))?;
    let exe_w = to_wide_null(&exe.to_string_lossy());
    let verb_w = to_wide_null("runas");
    // SAFETY: ShellExecuteW with NUL-terminated UTF-16 verb and exe path.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(AppError::new(
            crate::config::CODE_ACCESS_DENIED,
            "未授予管理员权限，继续保持当前窗口",
        ));
    }
    Ok(())
}

/// 在 Windows 资源管理器中打开目录或高亮选中目标文件
pub fn open_in_explorer(target_path: &str) -> AppResult<()> {
    let trimmed = target_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::validation("目标路径为空"));
    }
    let p = Path::new(trimmed);
    if !p.exists() {
        return Err(AppError::validation(format!("目标路径不存在：{trimmed}")));
    }
    if p.is_dir() {
        Command::new("explorer.exe")
            .arg(p)
            .spawn()
            .map_err(|e| AppError::internal(format!("打开资源管理器失败: {e}")))?;
    } else {
        Command::new("explorer.exe")
            .arg(format!("/select,{}", p.display()))
            .spawn()
            .map_err(|e| AppError::internal(format!("定位文件失败: {e}")))?;
    }
    Ok(())
}

/// 在默认浏览器中打开 URL
pub fn open_url_in_browser(url: &str) -> AppResult<()> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(AppError::validation("仅支持打开 http:// 或 https:// 地址"));
    }
    let open_w = to_wide_null("open");
    let url_w = to_wide_null(trimmed);
    // SAFETY: ShellExecuteW opens URL in default browser.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(open_w.as_ptr()),
            PCWSTR(url_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(AppError::internal("调用默认浏览器打开地址失败"));
    }
    Ok(())
}

/// 绑定进程级 Windows 任务栏应用标识（AppUserModelID）
pub fn set_app_user_model_id(app_id: &str) {
    let wide = to_wide_null(app_id);
    // SAFETY: wide is NUL-terminated UTF-16.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr()));
    }
}
