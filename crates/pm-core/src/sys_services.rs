//! Windows 系统服务管理（对标 Velt Services）：基于 SCM 枚举、启动、停止、重启与启动类型修改，内置 30 项系统关键服务保护。

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA};
use windows::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, ControlService, ENUM_SERVICE_STATUS_PROCESSW,
    EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW,
    QueryServiceConfig2W, QueryServiceConfigW, QueryServiceStatus, SC_ENUM_PROCESS_INFO, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_AUTO_START, SERVICE_BOOT_START,
    SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONFIG_DESCRIPTION,
    SERVICE_CONTROL_STOP, SERVICE_DELAYED_AUTO_START_INFO, SERVICE_DEMAND_START,
    SERVICE_DESCRIPTIONW, SERVICE_DISABLED, SERVICE_NO_CHANGE, SERVICE_PAUSED,
    SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_START_PENDING, SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE,
    SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_SYSTEM_START, SERVICE_WIN32,
    StartServiceW,
};
use windows_core::PCWSTR;

use crate::config::{AppError, AppResult, CODE_ACCESS_DENIED};
use crate::model::WindowsServiceVO;
use crate::win_encoding::{decode_utf16_nul, to_wide_null};

/// 30 项 Windows 核心关键系统服务保护名单（禁止误停或禁用）
pub const CRITICAL_WINDOWS_SERVICES: &[&str] = &[
    "RpcSs",
    "RpcEptMapper",
    "DcomLaunch",
    "PlugPlay",
    "Power",
    "EventLog",
    "SamSs",
    "LSM",
    "ProfSvc",
    "UserManager",
    "BrokerInfrastructure",
    "SystemEventsBroker",
    "Schedule",
    "Winmgmt",
    "BFE",
    "MpsSvc",
    "WinDefend",
    "WdNisSvc",
    "SecurityHealthService",
    "wscsvc",
    "CryptSvc",
    "KeyIso",
    "gpsvc",
    "nsi",
    "Dhcp",
    "Dnscache",
    "Appinfo",
    "TrustedInstaller",
    "Wininit",
    "Winlogon",
];

pub fn is_critical_windows_service(name: &str) -> bool {
    CRITICAL_WINDOWS_SERVICES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(name.trim()))
}

struct ScHandleGuard(SC_HANDLE);

impl Drop for ScHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: closing owned SCM/Service handle.
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }
}

fn map_sc_err(action: &str, err: windows_core::Error) -> AppError {
    if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
        AppError::new(
            CODE_ACCESS_DENIED,
            format!("权限不足：{action}需要以管理员身份运行软件"),
        )
    } else {
        AppError::internal(format!("{action}失败: {err}"))
    }
}

fn read_wide_in_buf(buf: &[u8], ptr: *const u16) -> String {
    let Some(off) = (ptr as usize).checked_sub(buf.as_ptr() as usize) else {
        return String::new();
    };
    let Some(slice) = buf.get(off..) else {
        return String::new();
    };
    let wide: Vec<u16> = slice
        .chunks_exact(2)
        .map(|c| u16::from_ne_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    decode_utf16_nul(&wide)
}

fn status_labels(st: SERVICE_STATUS_CURRENT_STATE) -> (&'static str, &'static str) {
    match st {
        SERVICE_RUNNING => ("RUNNING", "运行中"),
        SERVICE_STOPPED => ("STOPPED", "已停止"),
        SERVICE_PAUSED => ("PAUSED", "已暂停"),
        SERVICE_START_PENDING => ("PENDING", "启动中"),
        SERVICE_STOP_PENDING => ("PENDING", "停止中"),
        _ => ("OTHER", "其他"),
    }
}

fn start_type_labels(raw: u32, delayed: bool) -> (&'static str, &'static str) {
    if raw == SERVICE_AUTO_START.0 {
        if delayed {
            ("AUTO_DELAYED", "自动(延迟)")
        } else {
            ("AUTO", "自动")
        }
    } else if raw == SERVICE_DEMAND_START.0 {
        ("MANUAL", "手动")
    } else if raw == SERVICE_DISABLED.0 {
        ("DISABLED", "已禁用")
    } else if raw == SERVICE_BOOT_START.0 || raw == SERVICE_SYSTEM_START.0 {
        ("SYSTEM", "系统引导")
    } else {
        ("UNKNOWN", "未知")
    }
}

fn query_meta(
    scm: SC_HANDLE,
    name: &str,
    cfg_buf: &mut Vec<u8>,
    desc_buf: &mut Vec<u8>,
) -> (&'static str, &'static str, String) {
    let wide = to_wide_null(name);
    let Ok(svc_raw) = (unsafe { OpenServiceW(scm, PCWSTR(wide.as_ptr()), SERVICE_QUERY_CONFIG) })
    else {
        return ("UNKNOWN", "未知", String::new());
    };
    let svc = ScHandleGuard(svc_raw);

    let mut needed = 0u32;
    let mut ok = unsafe {
        QueryServiceConfigW(
            svc.0,
            Some(cfg_buf.as_mut_ptr().cast()),
            cfg_buf.len() as u32,
            &mut needed,
        )
    };
    if ok
        .as_ref()
        .is_err_and(|e| e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult())
        && needed as usize > cfg_buf.len()
    {
        cfg_buf.resize(needed as usize, 0);
        ok = unsafe {
            QueryServiceConfigW(
                svc.0,
                Some(cfg_buf.as_mut_ptr().cast()),
                cfg_buf.len() as u32,
                &mut needed,
            )
        };
    }

    let (st_code, st_lbl) = if ok.is_ok() && cfg_buf.len() >= size_of::<QUERY_SERVICE_CONFIGW>() {
        // SAFETY: QueryServiceConfigW succeeded with complete header.
        let cfg = unsafe {
            cfg_buf
                .as_ptr()
                .cast::<QUERY_SERVICE_CONFIGW>()
                .read_unaligned()
        };
        let mut delayed = false;
        if cfg.dwStartType == SERVICE_AUTO_START {
            let mut dinfo = SERVICE_DELAYED_AUTO_START_INFO::default();
            let mut dneed = 0u32;
            if unsafe {
                QueryServiceConfig2W(
                    svc.0,
                    SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                    Some(std::slice::from_raw_parts_mut(
                        (&mut dinfo as *mut SERVICE_DELAYED_AUTO_START_INFO).cast::<u8>(),
                        size_of::<SERVICE_DELAYED_AUTO_START_INFO>(),
                    )),
                    &mut dneed,
                )
            }
            .is_ok()
            {
                delayed = dinfo.fDelayedAutostart.as_bool();
            }
        }
        start_type_labels(cfg.dwStartType.0, delayed)
    } else {
        ("UNKNOWN", "未知")
    };

    let mut dneed = 0u32;
    let mut dok =
        unsafe { QueryServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, Some(desc_buf), &mut dneed) };
    if dok
        .as_ref()
        .is_err_and(|e| e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult())
        && dneed as usize > desc_buf.len()
    {
        desc_buf.resize(dneed as usize, 0);
        dok = unsafe {
            QueryServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, Some(desc_buf), &mut dneed)
        };
    }
    let description = if dok.is_ok() && desc_buf.len() >= size_of::<SERVICE_DESCRIPTIONW>() {
        // SAFETY: reading description pointer into desc_buf.
        let desc = unsafe {
            desc_buf
                .as_ptr()
                .cast::<SERVICE_DESCRIPTIONW>()
                .read_unaligned()
        };
        read_wide_in_buf(desc_buf, desc.lpDescription.0)
    } else {
        String::new()
    };

    (st_code, st_lbl, description)
}

/// 枚举本机全部 Windows 服务（按运行中优先、服务名升序排列）
pub fn list_windows_services() -> AppResult<Vec<WindowsServiceVO>> {
    // SAFETY: opening local SCM with enumerate permission.
    let scm = ScHandleGuard(
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) }
            .map_err(|e| map_sc_err("打开服务控制管理器", e))?,
    );

    let mut needed = 0u32;
    let mut count = 0u32;
    let mut resume = 0u32;
    let _ = unsafe {
        EnumServicesStatusExW(
            scm.0,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            None,
            &mut needed,
            &mut count,
            Some(&mut resume),
            PCWSTR::null(),
        )
    };

    let mut buf = vec![0u8; needed.max(64 * 1024) as usize];
    let mut cfg_buf = vec![0u8; 4096];
    let mut desc_buf = vec![0u8; 4096];
    let mut out = Vec::new();
    let entry_size = size_of::<ENUM_SERVICE_STATUS_PROCESSW>();
    resume = 0;

    for _ in 0..32 {
        needed = 0;
        count = 0;
        let res = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(&mut buf),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        let has_more = match res {
            Ok(()) => false,
            Err(e) if (e.code().0 as u32 & 0xFFFF) == ERROR_MORE_DATA.0 => true,
            Err(e) => return Err(map_sc_err("枚举系统服务", e)),
        };

        let total_bytes = (count as usize).saturating_mul(entry_size);
        let slice = buf.get(..total_bytes).unwrap_or(&buf);
        for chunk in slice.chunks_exact(entry_size) {
            // SAFETY: chunk matches ENUM_SERVICE_STATUS_PROCESSW.
            let entry = unsafe {
                chunk
                    .as_ptr()
                    .cast::<ENUM_SERVICE_STATUS_PROCESSW>()
                    .read_unaligned()
            };
            let name = read_wide_in_buf(&buf, entry.lpServiceName.0);
            let display_name = read_wide_in_buf(&buf, entry.lpDisplayName.0);
            let pid = (entry.ServiceStatusProcess.dwProcessId != 0)
                .then_some(entry.ServiceStatusProcess.dwProcessId);
            let (st_code, st_lbl) = status_labels(entry.ServiceStatusProcess.dwCurrentState);
            let (start_code, start_lbl, description) =
                query_meta(scm.0, &name, &mut cfg_buf, &mut desc_buf);
            let is_critical = is_critical_windows_service(&name);
            out.push(WindowsServiceVO {
                name,
                display_name,
                pid,
                status: st_code.to_owned(),
                status_label: st_lbl.to_owned(),
                start_type: start_code.to_owned(),
                start_label: start_lbl.to_owned(),
                description,
                is_critical,
            });
        }
        if !has_more {
            break;
        }
        if count == 0 && needed as usize > buf.len() {
            buf.resize((needed as usize).min(4 * 1024 * 1024), 0);
        }
    }

    out.sort_by(|a, b| {
        let ar = a.status == "RUNNING";
        let br = b.status == "RUNNING";
        br.cmp(&ar)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(out)
}

pub fn start_windows_service(name: &str) -> AppResult<()> {
    let wide = to_wide_null(name);
    let scm = ScHandleGuard(
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
            .map_err(|e| map_sc_err("连接服务管理器", e))?,
    );
    let svc = ScHandleGuard(
        unsafe { OpenServiceW(scm.0, PCWSTR(wide.as_ptr()), SERVICE_START) }
            .map_err(|e| map_sc_err(&format!("打开服务 {name}"), e))?,
    );
    unsafe { StartServiceW(svc.0, None) }.map_err(|e| map_sc_err(&format!("启动服务 {name}"), e))
}

pub fn stop_windows_service(name: &str) -> AppResult<()> {
    if is_critical_windows_service(name) {
        return Err(AppError::new(
            CODE_ACCESS_DENIED,
            format!("安全拦截：拒绝停止 Windows 关键系统服务 {name}"),
        ));
    }
    let wide = to_wide_null(name);
    let scm = ScHandleGuard(
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
            .map_err(|e| map_sc_err("连接服务管理器", e))?,
    );
    let svc = ScHandleGuard(
        unsafe { OpenServiceW(scm.0, PCWSTR(wide.as_ptr()), SERVICE_STOP | SERVICE_QUERY_STATUS) }
            .map_err(|e| map_sc_err(&format!("打开服务 {name}"), e))?,
    );
    let mut status = SERVICE_STATUS::default();
    unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) }
        .map_err(|e| map_sc_err(&format!("停止服务 {name}"), e))
}

pub fn restart_windows_service(name: &str) -> AppResult<()> {
    if is_critical_windows_service(name) {
        return Err(AppError::new(
            CODE_ACCESS_DENIED,
            format!("安全拦截：拒绝重启 Windows 关键系统服务 {name}"),
        ));
    }
    let wide = to_wide_null(name);
    let scm = ScHandleGuard(
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
            .map_err(|e| map_sc_err("连接服务管理器", e))?,
    );
    let svc = ScHandleGuard(
        unsafe {
            OpenServiceW(
                scm.0,
                PCWSTR(wide.as_ptr()),
                SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS,
            )
        }
        .map_err(|e| map_sc_err(&format!("打开服务 {name}"), e))?,
    );
    let mut status = SERVICE_STATUS::default();
    let _ = unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) };

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if unsafe { QueryServiceStatus(svc.0, &mut status) }.is_err()
            || status.dwCurrentState == SERVICE_STOPPED
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    unsafe { StartServiceW(svc.0, None) }.map_err(|e| map_sc_err(&format!("重启服务 {name}"), e))
}

/// 更改 Windows 服务启动类型（`"AUTO"` / `"MANUAL"` / `"DISABLED"`）
pub fn set_windows_service_start_type(name: &str, start_type: &str) -> AppResult<()> {
    if is_critical_windows_service(name) && start_type.eq_ignore_ascii_case("DISABLED") {
        return Err(AppError::new(
            CODE_ACCESS_DENIED,
            format!("安全拦截：禁止禁用 Windows 关键系统服务 {name}"),
        ));
    }
    let raw_type = match start_type.trim().to_ascii_uppercase().as_str() {
        "AUTO" => SERVICE_AUTO_START,
        "MANUAL" => SERVICE_DEMAND_START,
        "DISABLED" => SERVICE_DISABLED,
        other => return Err(AppError::validation(format!("不支持的服务启动类型: {other}"))),
    };
    let wide = to_wide_null(name);
    let scm = ScHandleGuard(
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
            .map_err(|e| map_sc_err("连接服务管理器", e))?,
    );
    let svc = ScHandleGuard(
        unsafe { OpenServiceW(scm.0, PCWSTR(wide.as_ptr()), SERVICE_CHANGE_CONFIG) }
            .map_err(|e| map_sc_err(&format!("修改服务 {name} 配置"), e))?,
    );
    // SAFETY: changing only dwStartType while passing SERVICE_NO_CHANGE for other fields.
    unsafe {
        ChangeServiceConfigW(
            svc.0,
            windows::Win32::System::Services::ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            raw_type,
            windows::Win32::System::Services::SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
    }
    .map_err(|e| map_sc_err(&format!("更新服务 {name} 启动类型"), e))
}
