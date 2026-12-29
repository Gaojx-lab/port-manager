use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_APP_TYPE, RM_PROCESS_INFO, RM_REBOOT_REASON, RmCritical, RmEndSession,
    RmGetList, RmMainWindow, RmOtherWindow, RmRegisterResources, RmService, RmStartSession,
};
use windows_core::{PCWSTR, PWSTR};

use crate::config::{AppError, AppResult};
use crate::win_encoding::{decode_utf16_nul, to_wide_null};
use crate::win_process::{BasicProcEntry, inspect_process_opt, read_process_cwd};

#[derive(Debug, Clone)]
pub struct FileLockHit {
    pub pid: u32,
    pub app_name: String,
    pub service_name: String,
    pub app_type: String,
    pub lock_reason: String,
}

struct RmSession(u32);

impl Drop for RmSession {
    fn drop(&mut self) {
        // SAFETY: self.0 is a live Restart Manager session handle.
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

fn app_type_label(t: RM_APP_TYPE) -> &'static str {
    if t == RmMainWindow {
        "桌面窗口应用"
    } else if t == RmOtherWindow {
        "后台窗口进程"
    } else if t == RmService {
        "Windows 服务"
    } else if t == RmCritical {
        "系统关键进程"
    } else {
        "普通进程"
    }
}

fn collect_dir_files(dir: &Path, max_files: usize, max_depth: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back((dir.to_path_buf(), 0usize));

    while let Some((cur, depth)) = queue.pop_front() {
        if files.len() >= max_files {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if depth < max_depth {
                    queue.push_back((p, depth + 1));
                }
            } else {
                files.push(p);
                if files.len() >= max_files {
                    break;
                }
            }
        }
    }
    files
}

fn query_restart_manager(files: &[String], reason_prefix: &str) -> Vec<FileLockHit> {
    if files.is_empty() {
        return Vec::new();
    }
    let mut session = 0u32;
    let mut key_buf = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: session and key_buf match RmStartSession signature.
    let status = unsafe { RmStartSession(&mut session, Some(0), PWSTR(key_buf.as_mut_ptr())) };
    if status.0 != 0 {
        return Vec::new();
    }
    let _guard = RmSession(session);

    for chunk in files.chunks(64) {
        let wide_paths: Vec<Vec<u16>> = chunk.iter().map(|s| to_wide_null(s)).collect();
        let ptrs: Vec<PCWSTR> = wide_paths.iter().map(|w| PCWSTR(w.as_ptr())).collect();
        // SAFETY: ptrs hold live NUL-terminated UTF-16 strings.
        let _ = unsafe { RmRegisterResources(session, Some(&ptrs), None, None) };
    }

    let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
    let mut reboot_reasons = RM_REBOOT_REASON::default();

    for _ in 0..4 {
        let mut needed = 0u32;
        let mut count = infos.len() as u32;
        let ptr = (!infos.is_empty()).then_some(infos.as_mut_ptr());
        // SAFETY: infos buffer is writable for `count` items.
        let st = unsafe {
            RmGetList(
                session,
                &mut needed,
                &mut count,
                ptr,
                &mut reboot_reasons.0 as *mut i32 as *mut u32,
            )
        };
        if st == ERROR_MORE_DATA {
            infos.resize(needed as usize, RM_PROCESS_INFO::default());
            continue;
        }
        if st.0 == 0 {
            return infos
                .into_iter()
                .take(count as usize)
                .map(|info| FileLockHit {
                    pid: info.Process.dwProcessId,
                    app_name: decode_utf16_nul(&info.strAppName),
                    service_name: decode_utf16_nul(&info.strServiceShortName),
                    app_type: app_type_label(info.ApplicationType).to_owned(),
                    lock_reason: reason_prefix.to_owned(),
                })
                .collect();
        }
        break;
    }
    Vec::new()
}

/// 融合 RestartManager + 运行进程镜像路径/PEB 当前目录双轨定位占用文件或目录的全部进程
pub fn find_locking_processes(
    raw_path: &str,
    proc_snap: &HashMap<u32, BasicProcEntry>,
) -> AppResult<(String, bool, usize, Vec<FileLockHit>)> {
    let trimmed = raw_path
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
    if trimmed.is_empty() {
        return Err(AppError::validation("请输入或拖入需要检测的文件或文件夹路径"));
    }
    let path = PathBuf::from(trimmed);
    if !path.exists() {
        return Err(AppError::validation(format!("目标路径不存在：{trimmed}")));
    }
    let clean_str = path.to_string_lossy().into_owned();
    let is_dir = path.is_dir();

    let scan_files: Vec<String> = if is_dir {
        collect_dir_files(&path, 256, 4)
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    } else {
        vec![clean_str.clone()]
    };
    let scanned_count = scan_files.len();

    let mut hits = Vec::new();
    let mut seen_pids = HashSet::new();

    for h in query_restart_manager(&scan_files, "RestartManager 句柄占用") {
        if h.pid > 0 && seen_pids.insert(h.pid) {
            hits.push(h);
        }
    }

    // 第二轨：比对运行中进程的可执行文件镜像与工作目录（命中目录锁定、执行中 .exe/.dll 等场景）
    let target_low = clean_str
        .to_ascii_lowercase()
        .trim_end_matches(['\\', '/'])
        .to_owned();
    let dir_prefix = format!("{target_low}\\");

    for (&pid, basic) in proc_snap {
        if pid <= 4 || seen_pids.contains(&pid) {
            continue;
        }
        if let Some(meta) = inspect_process_opt(pid, proc_snap, true) {
            let exe_low = meta.exe.to_ascii_lowercase();
            let exe_match = if is_dir {
                exe_low.starts_with(&dir_prefix) || exe_low == target_low
            } else {
                exe_low == target_low
            };
            if exe_match {
                seen_pids.insert(pid);
                hits.push(FileLockHit {
                    pid,
                    app_name: basic.name.clone(),
                    service_name: String::new(),
                    app_type: "正在运行的程序镜像".to_owned(),
                    lock_reason: "进程可执行文件位于目标路径".to_owned(),
                });
                continue;
            }
        }
        if is_dir
            && let Some(cwd) = read_process_cwd(pid)
        {
            let cwd_low = cwd
                .to_ascii_lowercase()
                .trim_end_matches(['\\', '/'])
                .to_owned();
            if cwd_low == target_low || cwd_low.starts_with(&dir_prefix) {
                seen_pids.insert(pid);
                hits.push(FileLockHit {
                    pid,
                    app_name: basic.name.clone(),
                    service_name: String::new(),
                    app_type: "目录工作区占用".to_owned(),
                    lock_reason: format!("进程当前工作目录位于目标文件夹 ({cwd})"),
                });
            }
        }
    }

    hits.sort_by_key(|h| h.pid);
    Ok((clean_str, is_dir, scanned_count, hits))
}
