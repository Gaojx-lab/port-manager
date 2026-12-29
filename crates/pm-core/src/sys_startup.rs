//! 开机启动应用管理（对标 Velt Startup）：读取 HKCU/HKLM `Run` 与用户 `Startup` 目录，
//! 联动 `StartupApproved` 启用/禁用，支持新增与安全删除（系统受保护项仅允许禁用）。

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY,
    REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
    SHFileOperationW,
};
use windows_core::{PCWSTR, PWSTR, w};

use crate::config::{AppError, AppResult, CODE_ACCESS_DENIED};
use crate::model::StartupItemVO;
use crate::win_encoding::{decode_utf16_nul, to_wide_null};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED_RUN: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const APPROVED_FOLDER: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder");

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: closing owned registry handle.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn open_reg(root: HKEY, subkey: PCWSTR, access: REG_SAM_FLAGS) -> Result<Option<RegKeyGuard>, AppError> {
    let mut h = HKEY::default();
    // SAFETY: opening registry key under predefined root.
    let st = unsafe { RegOpenKeyExW(root, subkey, Some(0), access, &mut h) };
    if st.0 == 0 {
        Ok(Some(RegKeyGuard(h)))
    } else if st == ERROR_ACCESS_DENIED {
        Err(AppError::new(
            CODE_ACCESS_DENIED,
            "权限不足：修改此启动项需要以管理员身份运行软件",
        ))
    } else {
        Ok(None)
    }
}

fn create_reg(root: HKEY, subkey: PCWSTR) -> AppResult<RegKeyGuard> {
    let mut h = HKEY::default();
    // SAFETY: creating/opening registry key with write access.
    let st = unsafe {
        RegCreateKeyExW(
            root,
            subkey,
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            None,
            &mut h,
            None,
        )
    };
    if st.0 == 0 {
        Ok(RegKeyGuard(h))
    } else if st == ERROR_ACCESS_DENIED {
        Err(AppError::new(
            CODE_ACCESS_DENIED,
            "权限不足：写入启动项注册表需要以管理员身份运行",
        ))
    } else {
        Err(AppError::internal(format!(
            "打开启动项注册表失败 (Win32={})",
            st.0
        )))
    }
}

fn query_reg_raw(h: HKEY, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let wname = to_wide_null(name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut len = 0u32;
    let st = unsafe {
        RegQueryValueExW(h, PCWSTR(wname.as_ptr()), None, Some(&mut kind), None, Some(&mut len))
    };
    if st.0 != 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let st = unsafe {
        RegQueryValueExW(
            h,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if st.0 == 0 {
        buf.truncate(len as usize);
        Some((kind, buf))
    } else {
        None
    }
}

fn decode_reg_sz(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    decode_utf16_nul(&units)
}

fn read_approved_enabled(approved: Option<&RegKeyGuard>, name: &str) -> bool {
    let Some(key) = approved else {
        return true;
    };
    let Some((kind, data)) = query_reg_raw(key.0, name) else {
        return true;
    };
    kind != REG_BINARY || data.first().is_none_or(|&b| b & 1 == 0)
}

pub fn is_protected_startup_item(name: &str, command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    c.contains(r"\windowsapps\")
        || c.contains("shell:appsfolder")
        || c.contains("ms-resource:")
        || n == "securityhealth"
        || c.contains("securityhealthsystray.exe")
}

pub fn format_startup_command(path: &str) -> String {
    let t = path.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return t.to_owned();
    }
    if t.contains(' ') {
        format!("\"{t}\"")
    } else {
        t.to_owned()
    }
}

pub fn startup_name_from_path(path: &str) -> String {
    let t = path.trim().trim_matches('"');
    Path::new(t)
        .file_stem()
        .or_else(|| Path::new(t).file_name())
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("StartupApp")
        .to_owned()
}

/// 列出全部开机启动应用（HKCU Run / HKLM Run / 用户 Startup 目录）
pub fn list_startup_items() -> AppResult<Vec<StartupItemVO>> {
    let mut items = Vec::new();

    for (root, src, src_lbl, hive) in [
        (HKEY_CURRENT_USER, "hkcu", "当前用户注册表", "HKCU"),
        (HKEY_LOCAL_MACHINE, "hklm", "系统注册表", "HKLM"),
    ] {
        let Ok(Some(run)) = open_reg(root, RUN_SUBKEY, KEY_QUERY_VALUE) else {
            continue;
        };
        let approved = open_reg(root, APPROVED_RUN, KEY_QUERY_VALUE).ok().flatten();
        let mut idx = 0u32;
        let mut name_buf = vec![0u16; 256];
        loop {
            let mut len = name_buf.len() as u32;
            let st = unsafe {
                RegEnumValueW(
                    run.0,
                    idx,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if st == ERROR_NO_MORE_ITEMS {
                break;
            }
            if st == ERROR_MORE_DATA {
                name_buf.resize(name_buf.len() * 2, 0);
                continue;
            }
            if st.0 != 0 {
                idx += 1;
                continue;
            }
            let name = String::from_utf16_lossy(&name_buf[..len as usize]);
            if let Some((kind, data)) = query_reg_raw(run.0, &name)
                && (kind == REG_SZ || kind == REG_EXPAND_SZ)
            {
                let command = decode_reg_sz(&data);
                let enabled = read_approved_enabled(approved.as_ref(), &name);
                let is_protected = is_protected_startup_item(&name, &command);
                items.push(StartupItemVO {
                    id: format!("{hive}\\Run\\{name}"),
                    name,
                    command,
                    source: src.to_owned(),
                    source_label: src_lbl.to_owned(),
                    enabled,
                    is_protected,
                });
            }
            idx += 1;
        }
    }

    if let Ok(appdata) = std::env::var("APPDATA") {
        let folder = PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
        let approved = open_reg(HKEY_CURRENT_USER, APPROVED_FOLDER, KEY_QUERY_VALUE)
            .ok()
            .flatten();
        if let Ok(entries) = std::fs::read_dir(&folder) {
            for e in entries.flatten() {
                if !e.path().is_file() {
                    continue;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let path_s = e.path().to_string_lossy().into_owned();
                let enabled = read_approved_enabled(approved.as_ref(), &name);
                let is_protected = is_protected_startup_item(&name, &path_s);
                items.push(StartupItemVO {
                    id: path_s.clone(),
                    name,
                    command: path_s,
                    source: "folder".to_owned(),
                    source_label: "启动文件夹".to_owned(),
                    enabled,
                    is_protected,
                });
            }
        }
    }

    items.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(items)
}

fn write_approval(root: HKEY, subkey: PCWSTR, name: &str, enabled: bool) -> AppResult<()> {
    let key = create_reg(root, subkey)?;
    let wname = to_wide_null(name);
    let mut data = [0u8; 12];
    data[0] = if enabled { 0x02 } else { 0x03 };
    // SAFETY: writing 12-byte StartupApproved binary entry.
    let st = unsafe { RegSetValueExW(key.0, PCWSTR(wname.as_ptr()), Some(0), REG_BINARY, Some(&data)) };
    if st.0 == 0 {
        Ok(())
    } else if st == ERROR_ACCESS_DENIED {
        Err(AppError::new(
            CODE_ACCESS_DENIED,
            "权限不足：切换此系统启动项状态需要管理员权限",
        ))
    } else {
        Err(AppError::internal(format!(
            "写入启动项状态失败 (Win32={})",
            st.0
        )))
    }
}

/// 启用或禁用指定开机启动项
pub fn set_startup_enabled(item: &StartupItemVO, enabled: bool) -> AppResult<()> {
    let (root, subkey) = match item.source.as_str() {
        "hklm" => (HKEY_LOCAL_MACHINE, APPROVED_RUN),
        "folder" => (HKEY_CURRENT_USER, APPROVED_FOLDER),
        _ => (HKEY_CURRENT_USER, APPROVED_RUN),
    };
    write_approval(root, subkey, &item.name, enabled)
}

/// 向当前用户 `HKCU\...\Run` 新增一条开机自启程序
pub fn add_startup_item(path: &str, name: Option<&str>) -> AppResult<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::validation("启动程序路径不能为空"));
    }
    let item_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| startup_name_from_path(trimmed));
    let cmd = format_startup_command(trimmed);
    let data: Vec<u8> = cmd
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let key = create_reg(HKEY_CURRENT_USER, RUN_SUBKEY)?;
    let wname = to_wide_null(&item_name);
    // SAFETY: writing NUL-terminated UTF-16 REG_SZ value.
    let st = unsafe { RegSetValueExW(key.0, PCWSTR(wname.as_ptr()), Some(0), REG_SZ, Some(&data)) };
    if st.0 != 0 {
        return Err(AppError::internal(format!(
            "写入开机启动项失败 (Win32={})",
            st.0
        )));
    }
    write_approval(HKEY_CURRENT_USER, APPROVED_RUN, &item_name, true)?;
    Ok(item_name)
}

/// 移除非系统受保护的开机启动项（注册表删键值，启动文件夹移入回收站）
pub fn remove_startup_item(item: &StartupItemVO) -> AppResult<()> {
    if item.is_protected || is_protected_startup_item(&item.name, &item.command) {
        return Err(AppError::new(
            CODE_ACCESS_DENIED,
            "系统保护或应用包启动项仅支持禁用，禁止直接删除",
        ));
    }
    let wname = to_wide_null(&item.name);
    match item.source.as_str() {
        "hkcu" | "hklm" => {
            let root = if item.source == "hklm" {
                HKEY_LOCAL_MACHINE
            } else {
                HKEY_CURRENT_USER
            };
            if let Some(key) = open_reg(root, RUN_SUBKEY, KEY_SET_VALUE)? {
                let st = unsafe { RegDeleteValueW(key.0, PCWSTR(wname.as_ptr())) };
                if st.0 != 0 && st.0 != 2 {
                    return Err(AppError::internal(format!(
                        "删除启动项键值失败 (Win32={})",
                        st.0
                    )));
                }
            }
            if let Ok(Some(app)) = open_reg(root, APPROVED_RUN, KEY_SET_VALUE) {
                unsafe {
                    let _ = RegDeleteValueW(app.0, PCWSTR(wname.as_ptr()));
                }
            }
            Ok(())
        }
        "folder" => {
            let from: Vec<u16> = item.id.encode_utf16().chain([0, 0]).collect();
            let mut op = SHFILEOPSTRUCTW {
                wFunc: FO_DELETE,
                pFrom: PCWSTR(from.as_ptr()),
                fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
                ..Default::default()
            };
            // SAFETY: from is double-NUL-terminated UTF-16 path.
            let ret = unsafe { SHFileOperationW(&mut op) };
            if ret != 0 || op.fAnyOperationsAborted.as_bool() {
                return Err(AppError::internal("移入回收站失败或已取消"));
            }
            if let Ok(Some(app)) = open_reg(HKEY_CURRENT_USER, APPROVED_FOLDER, KEY_SET_VALUE) {
                unsafe {
                    let _ = RegDeleteValueW(app.0, PCWSTR(wname.as_ptr()));
                }
            }
            Ok(())
        }
        _ => Err(AppError::validation("未知的启动项来源类型")),
    }
}
