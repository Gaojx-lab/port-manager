//! 系统内存组成明细、安全温和/深度清理与清理历史持久化（对标 Velt Memory Cleaner）。

use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;

use chrono::Local;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_INCREASE_QUOTA_NAME,
    SE_PRIVILEGE_ENABLED, SE_PROF_SINGLE_PROCESS_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    TOKEN_QUERY,
};
use windows::Win32::System::Memory::SetSystemFileCacheSize;
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, EnumProcesses, GetPerformanceInfo, PERFORMANCE_INFORMATION,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_QUOTA,
};
use windows_core::PCWSTR;

use crate::config::default_data_dir;
use crate::model::{MemoryCleanMode, MemoryCleanReportVO, MemoryOverviewVO};
use crate::store_util::write_json_atomic;

const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
const SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION: u32 = 130;
const MEMORY_FLUSH_MODIFIED_LIST: u32 = 3;
const MEMORY_PURGE_STANDBY_LIST: u32 = 4;
const MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST: u32 = 5;
const STATUS_ACCESS_DENIED: i32 = 0xC000_0022_u32 as i32;
const STATUS_PRIVILEGE_NOT_HELD: i32 = 0xC000_0061_u32 as i32;
const MAX_HISTORY_ENTRIES: usize = 30;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSetSystemInformation(
        information_class: u32,
        information: *mut c_void,
        information_length: u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct MemoryCombineInformationEx {
    handle: usize,
    pages_combined: usize,
    flags: u32,
}

fn history_file_path() -> PathBuf {
    default_data_dir().join("memory_clean_history.json")
}

pub fn load_clean_history() -> Vec<MemoryCleanReportVO> {
    fs::read(history_file_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<MemoryCleanReportVO>>(&b).ok())
        .unwrap_or_default()
}

fn append_clean_history(entry: MemoryCleanReportVO) {
    let mut list = load_clean_history();
    list.insert(0, entry);
    list.truncate(MAX_HISTORY_ENTRIES);
    let _ = write_json_atomic(&history_file_path(), &list);
}

pub fn memory_usage_percent(used: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((used as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 查询系统物理/提交/系统缓存/内核池内存明细及清理历史
pub fn query_memory_overview() -> MemoryOverviewVO {
    let mut pi = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    let (
        phys_total,
        phys_avail,
        phys_used,
        commit_total,
        commit_limit,
        system_cache,
        kernel_paged,
        kernel_nonpaged,
    ) = if unsafe { GetPerformanceInfo(&mut pi, pi.cb) }.is_ok() {
        let page = pi.PageSize as u64;
        let pt = (pi.PhysicalTotal as u64).saturating_mul(page);
        let pa = (pi.PhysicalAvailable as u64).saturating_mul(page);
        (
            pt,
            pa,
            pt.saturating_sub(pa),
            (pi.CommitTotal as u64).saturating_mul(page),
            (pi.CommitLimit as u64).saturating_mul(page),
            (pi.SystemCache as u64).saturating_mul(page),
            (pi.KernelPaged as u64).saturating_mul(page),
            (pi.KernelNonpaged as u64).saturating_mul(page),
        )
    } else {
        let (used, total) = query_phys_usage();
        (total, total.saturating_sub(used), used, 0, 0, 0, 0, 0)
    };

    MemoryOverviewVO {
        phys_total_bytes: phys_total,
        phys_avail_bytes: phys_avail,
        phys_used_bytes: phys_used,
        phys_percent: memory_usage_percent(phys_used, phys_total),
        commit_total_bytes: commit_total,
        commit_limit_bytes: commit_limit,
        system_cache_bytes: system_cache,
        kernel_paged_bytes: kernel_paged,
        kernel_nonpaged_bytes: kernel_nonpaged,
        history: load_clean_history(),
    }
}

fn query_phys_usage() -> (u64, u64) {
    let mut ms = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut ms) }.is_ok() {
        (ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys), ms.ullTotalPhys)
    } else {
        (0, 0)
    }
}

fn enable_privilege(name: PCWSTR) -> bool {
    let mut token = HANDLE::default();
    // SAFETY: opening current process token to adjust memory privileges.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) }
        .is_err()
    {
        return false;
    }
    let mut luid = LUID::default();
    let ok = unsafe { LookupPrivilegeValueW(None, name, &mut luid) }.is_ok() && {
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        unsafe { AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None) }.is_ok()
            && unsafe { GetLastError() } != ERROR_NOT_ALL_ASSIGNED
    };
    unsafe {
        let _ = CloseHandle(token);
    }
    ok
}

fn set_memory_list(mut cmd: u32) -> Result<(), i32> {
    let st = unsafe {
        NtSetSystemInformation(
            SYSTEM_MEMORY_LIST_INFORMATION,
            (&mut cmd as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    if st >= 0 { Ok(()) } else { Err(st) }
}

fn combine_physical_pages() -> Result<(), i32> {
    let mut info = MemoryCombineInformationEx::default();
    let st = unsafe {
        NtSetSystemInformation(
            SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION,
            (&mut info as *mut MemoryCombineInformationEx).cast(),
            size_of::<MemoryCombineInformationEx>() as u32,
        )
    };
    if st >= 0 { Ok(()) } else { Err(st) }
}

fn empty_safe_working_sets() -> usize {
    let mut pids = vec![0u32; 1024];
    let mut bytes_ret = 0u32;
    loop {
        let cb = (pids.len() * size_of::<u32>()) as u32;
        if unsafe { EnumProcesses(pids.as_mut_ptr(), cb, &mut bytes_ret) }.is_err() {
            return 0;
        }
        let cnt = bytes_ret as usize / size_of::<u32>();
        if cnt < pids.len() {
            pids.truncate(cnt);
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }

    let self_pid = std::process::id();
    let mut trimmed = 0usize;
    for pid in pids {
        // 严禁清理内核进程 (PID <= 4) 或自身进程
        if pid <= 4 || pid == self_pid {
            continue;
        }
        if let Ok(h) = unsafe {
            OpenProcess(
                PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        } {
            if unsafe { EmptyWorkingSet(h) }.is_ok() {
                trimmed += 1;
            }
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
    trimmed
}

/// 执行温和或深度内存清理，返回详细释放报告并自动写入历史记录
pub fn clean_system_memory(mode: MemoryCleanMode, trigger: &str) -> MemoryCleanReportVO {
    let (before_used, total_phys) = query_phys_usage();
    let mut elevated_needed = false;

    let _ = enable_privilege(SE_PROF_SINGLE_PROCESS_NAME);
    let _ = enable_privilege(SE_INCREASE_QUOTA_NAME);

    let trimmed = empty_safe_working_sets();

    let mut note_nt_err = |res: Result<(), i32>| {
        if let Err(code) = res
            && (code == STATUS_ACCESS_DENIED || code == STATUS_PRIVILEGE_NOT_HELD)
        {
            elevated_needed = true;
        }
    };

    match mode {
        MemoryCleanMode::Gentle => {
            note_nt_err(set_memory_list(MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST));
            let _ = combine_physical_pages();
        }
        MemoryCleanMode::Deep => {
            note_nt_err(set_memory_list(MEMORY_FLUSH_MODIFIED_LIST));
            note_nt_err(set_memory_list(MEMORY_PURGE_STANDBY_LIST));
            if unsafe { SetSystemFileCacheSize(usize::MAX, usize::MAX, 0) }.is_err() {
                elevated_needed = true;
            }
            let _ = combine_physical_pages();
        }
    }

    let (after_used, _) = query_phys_usage();
    let freed = before_used.saturating_sub(after_used);
    let before_pct = memory_usage_percent(before_used, total_phys);
    let after_pct = memory_usage_percent(after_used, total_phys);
    let mode_label = match mode {
        MemoryCleanMode::Gentle => "温和清理",
        MemoryCleanMode::Deep => "深度清理",
    };

    let message = if freed > 0 {
        format!(
            "{mode_label}完成：已释放 {}（内存占用 {before_pct}% -> {after_pct}%，修剪 {trimmed} 个进程工作集）{}",
            format_bytes_human(freed),
            if elevated_needed { "；部分内核清单需管理员权限" } else { "" }
        )
    } else if elevated_needed {
        format!("{mode_label}已修剪 {trimmed} 个进程工作集；清理系统待机/文件缓存需管理员权限")
    } else {
        format!("{mode_label}完成：当前物理内存占用 {after_pct}%（已修剪 {trimmed} 个进程）")
    };

    let report = MemoryCleanReportVO {
        timestamp: Local::now().format("%H:%M:%S").to_string(),
        trigger: trigger.to_owned(),
        mode_label: mode_label.to_owned(),
        before_used_bytes: before_used,
        after_used_bytes: after_used,
        freed_bytes: freed,
        before_pct,
        after_pct,
        trimmed_processes: trimmed,
        elevated_needed,
        message,
    };
    append_clean_history(report.clone());
    report
}
