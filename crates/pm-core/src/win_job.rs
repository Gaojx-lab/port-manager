use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible, SW_HIDE, ShowWindow,
};
use windows_core::BOOL;

use crate::config::{AppError, AppResult};
use crate::win_encoding::decode_console_bytes;
use crate::win_process::process_exists;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// 封装 Windows 内核 JobObject（绑定 `KILL_ON_JOB_CLOSE`，防逃逸追踪全部脱壳子孙进程）
pub struct ManagedJob {
    handle: Mutex<Option<usize>>,
}

impl ManagedJob {
    pub fn create_kill_on_close() -> AppResult<Self> {
        // SAFETY: creating unnamed kernel job object.
        let h = unsafe { CreateJobObjectW(None, None) }
            .map_err(|e| AppError::internal(format!("创建内核作业对象失败: {e}")))?;

        let mut ext = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        ext.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        // SAFETY: ext matches JobObjectExtendedLimitInformation layout.
        if let Err(e) = unsafe {
            SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                (&ext as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } {
            unsafe {
                let _ = CloseHandle(h);
            }
            return Err(AppError::internal(format!("配置内核作业限制失败: {e}")));
        }

        Ok(Self {
            handle: Mutex::new(Some(h.0 as usize)),
        })
    }

    /// 将指定 PID 纳入当前作业对象监管（其后续派生子孙进程自动继承）
    pub fn assign_process(&self, pid: u32) -> AppResult<()> {
        let guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        let Some(raw_h) = *guard else {
            return Err(AppError::internal("作业对象已关闭"));
        };
        let job_h = HANDLE(raw_h as *mut _);
        // SAFETY: opening target process to assign to JobObject.
        let proc_h = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) }
            .map_err(|e| AppError::internal(format!("打开进程 PID {pid} 失败: {e}")))?;
        let res = unsafe { AssignProcessToJobObject(job_h, proc_h) };
        unsafe {
            let _ = CloseHandle(proc_h);
        }
        res.map_err(|e| AppError::internal(format!("绑定进程至作业对象失败: {e}")))
    }

    /// 查询作业对象内所有仍在存活运行的 PID（含 `start` 脱壳子进程）
    pub fn list_active_pids(&self) -> Vec<u32> {
        let guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        let Some(raw_h) = *guard else {
            return Vec::new();
        };
        let job_h = HANDLE(raw_h as *mut _);

        const MAX_PROCS: usize = 256;
        let buf_size = 8 + MAX_PROCS * size_of::<usize>();
        let mut buf = vec![0u8; buf_size];
        let mut ret_len = 0u32;

        // SAFETY: buf matches JOBOBJECT_BASIC_PROCESS_ID_LIST header + usize array.
        let ok = unsafe {
            QueryInformationJobObject(
                Some(job_h),
                JobObjectBasicProcessIdList,
                buf.as_mut_ptr().cast(),
                buf_size as u32,
                Some(&mut ret_len),
            )
        }
        .is_ok();
        if !ok || buf.len() < 8 {
            return Vec::new();
        }
        let count = (u32::from_le_bytes(buf[4..8].try_into().unwrap()) as usize).min(MAX_PROCS);
        let mut alive = Vec::with_capacity(count);
        let mut seen = HashSet::with_capacity(count);
        let elem = size_of::<usize>();
        for i in 0..count {
            let start = 8 + i * elem;
            if start + elem > buf.len() {
                break;
            }
            let pid_val = usize::from_ne_bytes(buf[start..start + elem].try_into().unwrap()) as u32;
            if pid_val > 0 && seen.insert(pid_val) && process_exists(pid_val) {
                alive.push(pid_val);
            }
        }
        alive
    }

    /// 自动隐藏作业对象内部由嵌套 `start` 派生的可见控制台黑框窗口（仅限 ConsoleWindowClass，绝不误伤浏览器等 GUI 窗口）
    pub fn hide_child_console_windows(&self) {
        let pids = self.list_active_pids();
        if pids.is_empty() {
            return;
        }
        let self_pid = std::process::id();
        let pid_set: HashSet<u32> = pids.into_iter().filter(|&p| p != self_pid).collect();
        if pid_set.is_empty() {
            return;
        }
        unsafe extern "system" fn hide_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: lparam points to live HashSet<u32> on the calling stack.
            let set = unsafe { &*(lparam.0 as *const HashSet<u32>) };
            unsafe {
                if IsWindowVisible(hwnd).as_bool() {
                    let mut win_pid = 0u32;
                    GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
                    if set.contains(&win_pid) {
                        let mut cls = [0u16; 64];
                        let len = GetClassNameW(hwnd, &mut cls) as usize;
                        if len > 0
                            && String::from_utf16_lossy(&cls[..len])
                                .eq_ignore_ascii_case("ConsoleWindowClass")
                        {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                }
            }
            BOOL(1)
        }
        let ptr = (&pid_set as *const HashSet<u32>) as isize;
        // SAFETY: hide_cb only borrows pid_set synchronously during EnumWindows.
        unsafe {
            let _ = EnumWindows(Some(hide_cb), LPARAM(ptr));
        }
    }

    /// 原子终止作业对象内全部子孙进程并释放内核句柄
    pub fn terminate_and_close(&self) {
        let mut guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(raw_h) = guard.take() {
            let job_h = HANDLE(raw_h as *mut _);
            // SAFETY: terminating and closing owned job object handle.
            unsafe {
                let _ = TerminateJobObject(job_h, 1);
                let _ = CloseHandle(job_h);
            }
        }
    }
}

impl Drop for ManagedJob {
    fn drop(&mut self) {
        self.terminate_and_close();
    }
}

/// 构造无控制台黑框的命令（适合单次后台工具或静默运行脚本）
pub fn configure_silent_command(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

// ==================== Windows .lnk 快捷方式纯内存解析 + PowerShell 兜底 ====================

const LNK_HEADER_SIZE: u32 = 0x4C;
const LNK_HAS_TARGET_ID_LIST: u32 = 1 << 0;
const LNK_HAS_LINK_INFO: u32 = 1 << 1;
const LNK_HAS_NAME: u32 = 1 << 2;
const LNK_HAS_RELATIVE_PATH: u32 = 1 << 3;
const LNK_HAS_WORKING_DIR: u32 = 1 << 4;
const LNK_IS_UNICODE: u32 = 1 << 7;

/// 解析 Windows `.lnk` 快捷方式指向的真实目标路径与工作目录
pub fn resolve_lnk_target(lnk_path: &Path) -> AppResult<(PathBuf, PathBuf)> {
    let data = std::fs::read(lnk_path)
        .map_err(|e| AppError::validation(format!("读取快捷方式失败: {e}")))?;
    let lnk_dir = lnk_path.parent().unwrap_or_else(|| Path::new("."));

    let (target, wd) = parse_shell_link_binary(&data, lnk_dir);
    if !target.is_empty() {
        let tp = PathBuf::from(&target);
        if tp.exists() {
            let work = if wd.is_empty() {
                tp.parent().unwrap_or(lnk_dir).to_path_buf()
            } else {
                PathBuf::from(wd)
            };
            return Ok((tp, work));
        }
    }

    // 兜底：无窗口静默调用 WScript.Shell COM 解析特殊快捷方式
    if let Ok((ps_target, ps_wd)) = resolve_lnk_via_powershell(lnk_path)
        && !ps_target.is_empty()
    {
        let tp = PathBuf::from(&ps_target);
        let work = if ps_wd.is_empty() {
            tp.parent().unwrap_or(lnk_dir).to_path_buf()
        } else {
            PathBuf::from(ps_wd)
        };
        return Ok((tp, work));
    }

    if !target.is_empty() {
        let tp = PathBuf::from(&target);
        let work = if wd.is_empty() {
            tp.parent().unwrap_or(lnk_dir).to_path_buf()
        } else {
            PathBuf::from(wd)
        };
        return Ok((tp, work));
    }

    Err(AppError::validation("无法解析快捷方式 (.lnk) 目标路径"))
}

pub fn parse_shell_link_binary(data: &[u8], lnk_dir: &Path) -> (String, String) {
    if data.len() < 76 {
        return (String::new(), String::new());
    }
    let header_size = u32::from_le_bytes(data[0..4].try_into().unwrap());
    if header_size != LNK_HEADER_SIZE {
        return (String::new(), String::new());
    }
    let flags = u32::from_le_bytes(data[20..24].try_into().unwrap());
    let is_unicode = (flags & LNK_IS_UNICODE) != 0;

    let mut offset = 76usize;
    if (flags & LNK_HAS_TARGET_ID_LIST) != 0 {
        if offset + 2 > data.len() {
            return (String::new(), String::new());
        }
        let id_len = u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap()) as usize;
        offset = offset.saturating_add(2 + id_len);
    }

    let mut local_base_path = String::new();
    if (flags & LNK_HAS_LINK_INFO) != 0 {
        if offset + 4 > data.len() {
            return (String::new(), String::new());
        }
        let info_size = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        if info_size >= 28 && offset + info_size <= data.len() {
            let info = &data[offset..offset + info_size];
            let info_hdr_size = u32::from_le_bytes(info[4..8].try_into().unwrap()) as usize;
            let info_flags = u32::from_le_bytes(info[8..12].try_into().unwrap());
            if (info_flags & 1) != 0 {
                if info_hdr_size >= 0x24 && info_hdr_size <= info.len() && info.len() >= 32 {
                    let uni_off = u32::from_le_bytes(info[28..32].try_into().unwrap()) as usize;
                    if uni_off > 0 && uni_off < info.len() {
                        local_base_path = read_nul_utf16(&info[uni_off..]);
                    }
                }
                if local_base_path.is_empty() && info.len() >= 20 {
                    let ansi_off = u32::from_le_bytes(info[16..20].try_into().unwrap()) as usize;
                    if ansi_off > 0 && ansi_off < info.len() {
                        let tail = &info[ansi_off..];
                        let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
                        if end > 0 {
                            local_base_path = decode_console_bytes(&tail[..end]);
                        }
                    }
                }
            }
        }
        offset = offset.saturating_add(info_size);
    }

    let read_str_data = |off: &mut usize| -> String {
        if *off + 2 > data.len() {
            return String::new();
        }
        let count = u16::from_le_bytes(data[*off..*off + 2].try_into().unwrap()) as usize;
        *off += 2;
        if is_unicode {
            let byte_len = count.saturating_mul(2);
            if *off + byte_len > data.len() {
                *off = data.len();
                return String::new();
            }
            let units: Vec<u16> = data[*off..*off + byte_len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            *off += byte_len;
            String::from_utf16_lossy(&units)
        } else {
            if *off + count > data.len() {
                *off = data.len();
                return String::new();
            }
            let s = decode_console_bytes(&data[*off..*off + count]);
            *off += count;
            s
        }
    };

    if (flags & LNK_HAS_NAME) != 0 {
        let _ = read_str_data(&mut offset);
    }
    let mut rel_path = String::new();
    if (flags & LNK_HAS_RELATIVE_PATH) != 0 {
        rel_path = read_str_data(&mut offset);
    }
    let mut work_dir = String::new();
    if (flags & LNK_HAS_WORKING_DIR) != 0 {
        work_dir = read_str_data(&mut offset);
    }

    if local_base_path.is_empty() && !rel_path.is_empty() {
        local_base_path = lnk_dir.join(rel_path).to_string_lossy().into_owned();
    }
    (local_base_path, work_dir)
}

fn read_nul_utf16(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

fn resolve_lnk_via_powershell(lnk_path: &Path) -> Result<(String, String), String> {
    let escaped = lnk_path.to_string_lossy().replace('\'', "''");
    let ps_cmd = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{escaped}'); Write-Output $s.TargetPath; Write-Output $s.WorkingDirectory"
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd]);
    configure_silent_command(&mut cmd);
    let output = cmd.output().map_err(|e| e.to_string())?;
    let text = decode_console_bytes(&output.stdout).replace("\r\n", "\n");
    let mut lines = text.lines();
    let target = lines.next().unwrap_or("").trim().to_owned();
    let wd = lines.next().unwrap_or("").trim().to_owned();
    Ok((target, wd))
}
