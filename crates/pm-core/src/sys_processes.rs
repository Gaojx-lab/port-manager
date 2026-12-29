//! 全系统进程枚举、语义运行时识别与深度检查器（对标 Velt Processes）。

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use crate::config::{AppError, AppResult, is_protected_pid_const, is_protected_process_name};
use crate::model::{ProcessDeepDetailVO, SystemProcessItemVO, SystemProcessListVO};
use crate::port_service::PortService;
use crate::win_encoding::decode_utf16_nul;
use crate::win_process::{BasicProcEntry, inspect_process_opt, read_process_cwd};

/// 识别常见开发与桌面运行时语义标签（参考 Velt `semantic.rs`）
pub fn classify_runtime_tag(name: &str, exe: &str) -> &'static str {
    let n = name.trim().to_ascii_lowercase();
    let e = exe.trim().to_ascii_lowercase();
    match n.as_str() {
        "node.exe" | "deno.exe" | "bun.exe" => "Node.js",
        "java.exe" | "javaw.exe" => "Java / JVM",
        "python.exe" | "pythonw.exe" | "uvicorn.exe" => "Python",
        "go.exe" | "gopls.exe" => "Go",
        "rustc.exe" | "cargo.exe" | "rust-analyzer.exe" => "Rust",
        "dotnet.exe" => ".NET",
        "chrome.exe" | "msedge.exe" | "brave.exe" | "msedgewebview2.exe" => "Chromium",
        "code.exe" | "idea64.exe" | "devenv.exe" | "cursor.exe" | "windsurf.exe" => "IDE",
        "docker.exe" | "com.docker.backend.exe" | "vmmem" | "vmmemwsl" | "wsl.exe" => "WSL/容器",
        "redis-server.exe" | "mysqld.exe" | "postgres.exe" | "mongod.exe" | "nginx.exe" => "中间件",
        "cmd.exe" | "powershell.exe" | "pwsh.exe" | "windowsterminal.exe" => "终端",
        _ if e.contains(r"\windows\system32\") || is_protected_process_name(&n) => "系统组件",
        _ => "",
    }
}

fn classify_process_category(pid: u32, name: &str, exe: &str, has_visible_window: bool) -> &'static str {
    let low = name.trim().to_ascii_lowercase();
    if is_protected_pid_const(pid)
        || is_protected_process_name(&low)
        || exe.to_ascii_lowercase().starts_with(r"c:\windows\system32\")
    {
        return "system";
    }
    if has_visible_window {
        return "app";
    }
    if matches!(
        low.as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "code.exe"
            | "idea64.exe"
            | "wechat.exe"
            | "qq.exe"
            | "feishu.exe"
            | "dingtalk.exe"
            | "steam.exe"
            | "cloudmusic.exe"
            | "windowsterminal.exe"
            | "portmanager.exe"
            | "port-manager.exe"
    ) {
        return "app";
    }
    "background"
}

fn collect_visible_window_pids() -> HashSet<u32> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    };
    use windows_core::BOOL;

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam points to live HashSet on stack.
        let set = unsafe { &mut *(lparam.0 as *mut HashSet<u32>) };
        unsafe {
            if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid > 0 {
                    set.insert(pid);
                }
            }
        }
        BOOL(1)
    }

    let mut pids = HashSet::with_capacity(64);
    let ptr = (&mut pids as *mut HashSet<u32>) as isize;
    // SAFETY: EnumWindows invokes cb synchronously while pids is live.
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(ptr));
    }
    pids
}

/// 枚举全系统全部进程快照（跳过昂贵 PEB 读取以保持 < 15ms 极速刷新，命令行在点击深度检查器时按需读取）
pub fn list_system_processes(port_svc: &PortService) -> AppResult<SystemProcessListVO> {
    let started = Instant::now();
    // SAFETY: taking system process snapshot with Toolhelp32.
    let snap_h = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| AppError::internal(format!("采集系统进程列表失败: {e}")))?;

    let mut raw_entries: Vec<(u32, u32, String, u32)> = Vec::with_capacity(256);
    let mut basic_map: HashMap<u32, BasicProcEntry> = HashMap::with_capacity(256);
    let mut total_threads = 0u64;

    let mut pe = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: iterating Toolhelp32 snapshot.
    if unsafe { Process32FirstW(snap_h, &mut pe) }.is_ok() {
        loop {
            let pid = pe.th32ProcessID;
            let ppid = pe.th32ParentProcessID;
            let mut name = decode_utf16_nul(&pe.szExeFile);
            if name.is_empty() && pid == 0 {
                name = "System Idle Process".to_owned();
            }
            total_threads += pe.cntThreads as u64;
            basic_map.insert(
                pid,
                BasicProcEntry {
                    pid,
                    ppid,
                    name: name.clone(),
                },
            );
            raw_entries.push((pid, ppid, name, pe.cntThreads));
            if unsafe { Process32NextW(snap_h, &mut pe) }.is_err() {
                break;
            }
        }
    }
    unsafe {
        let _ = CloseHandle(snap_h);
    }

    let visible_pids = collect_visible_window_pids();
    let mut port_counts: HashMap<u32, usize> = HashMap::new();
    if let Ok(bindings) = port_svc.list_runtime_bindings_include_ipv6(true) {
        for b in bindings {
            if let Some(pid) = b.pid {
                *port_counts.entry(pid).or_insert(0) += 1;
            }
        }
    }

    let mut items = Vec::with_capacity(raw_entries.len());
    let mut app_count = 0usize;
    let mut bg_count = 0usize;
    let mut sys_count = 0usize;
    let mut top_mem_val = -1.0f64;
    let mut top_mem_name = String::new();

    for (pid, ppid, name, threads) in raw_entries {
        if pid == 0 {
            continue;
        }
        let meta = inspect_process_opt(pid, &basic_map, true);
        let (exe, cpu, mem, prio, eco, ct_ns) = match meta {
            Some(m) => (
                m.exe,
                m.cpu_percent.unwrap_or(0.0),
                m.memory_mb.unwrap_or(0.0),
                m.priority,
                m.efficiency_mode,
                m.create_time_ns,
            ),
            None => (String::new(), 0.0, 0.0, "normal".to_owned(), false, 0),
        };
        let (is_protected, protect_reason) = port_svc.get_protection_status(Some(pid), &name);
        let category = classify_process_category(pid, &name, &exe, visible_pids.contains(&pid));
        match category {
            "app" => app_count += 1,
            "system" => sys_count += 1,
            _ => bg_count += 1,
        }
        if mem > top_mem_val {
            top_mem_val = mem;
            top_mem_name = name.clone();
        }
        let runtime_tag = classify_runtime_tag(&name, &exe).to_owned();
        items.push(SystemProcessItemVO {
            pid,
            ppid,
            name,
            exe,
            category: category.to_owned(),
            runtime_tag,
            thread_count: threads,
            cpu_percent: cpu,
            memory_mb: mem,
            priority: prio,
            efficiency_mode: eco,
            create_time_ns: ct_ns,
            listening_ports_count: port_counts.get(&pid).copied().unwrap_or(0),
            is_protected,
            protect_reason,
        });
    }

    items.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.pid.cmp(&b.pid))
    });

    let elapsed_ms = ((started.elapsed().as_micros() as f64) / 100.0).round() / 10.0;
    Ok(SystemProcessListVO {
        total_processes: items.len(),
        total_threads,
        app_count,
        background_count: bg_count,
        system_count: sys_count,
        top_memory_proc: top_mem_name,
        elapsed_ms,
        items,
    })
}

/// 深度检查单个进程（含完整 PEB 命令行、当前工作目录、直接子进程列表及绑定套接字）
pub fn inspect_process_deep(port_svc: &PortService, pid: u32) -> AppResult<ProcessDeepDetailVO> {
    let snap = port_svc.snapshot_processes_cached();
    let Some(meta) = inspect_process_opt(pid, &snap, false) else {
        return Err(AppError::process_not_found(pid));
    };
    let (is_protected, protect_reason) = port_svc.get_protection_status(Some(pid), &meta.name);
    let cwd = read_process_cwd(pid).unwrap_or_default();
    let mut child_pids: Vec<u32> = snap
        .values()
        .filter(|e| e.ppid == pid && e.pid != pid)
        .map(|e| e.pid)
        .collect();
    child_pids.sort_unstable();

    let bindings = port_svc
        .list_runtime_bindings_include_ipv6(false)
        .unwrap_or_default()
        .into_iter()
        .filter(|b| b.pid == Some(pid))
        .collect();

    let runtime_tag = classify_runtime_tag(&meta.name, &meta.exe).to_owned();
    Ok(ProcessDeepDetailVO {
        pid: meta.pid,
        ppid: meta.ppid.unwrap_or(0),
        name: meta.name,
        exe: meta.exe,
        cmdline: meta.cmdline,
        cwd,
        runtime_tag,
        thread_count: 0,
        cpu_percent: meta.cpu_percent.unwrap_or(0.0),
        memory_mb: meta.memory_mb.unwrap_or(0.0),
        priority: meta.priority,
        efficiency_mode: meta.efficiency_mode,
        create_time: meta.create_time,
        create_time_ns: meta.create_time_ns,
        is_protected,
        protect_reason,
        child_pids,
        bindings,
    })
}
