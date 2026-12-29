use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Once;

pub const CODE_SUCCESS: &str = "SUCCESS";
pub const CODE_VALIDATION_ERROR: &str = "VALIDATION_ERROR";
pub const CODE_PROCESS_NOT_FOUND: &str = "PROCESS_NOT_FOUND";
pub const CODE_PORT_NOT_OCCUPIED: &str = "PORT_NOT_OCCUPIED";
pub const CODE_PROTECTED_PROC: &str = "PROTECTED_PROCESS";
pub const CODE_ACCESS_DENIED: &str = "PROCESS_ACCESS_DENIED";
pub const CODE_KILL_TIMEOUT: &str = "KILL_TIMEOUT";
pub const CODE_PROJECT_PORT_CONFLICT: &str = "PROJECT_PORT_CONFLICT";
pub const CODE_SCRIPT_PORT_CONFLICT: &str = "SCRIPT_PORT_CONFLICT";
pub const CODE_INTERNAL_ERROR: &str = "INTERNAL_SERVER_ERROR";

pub const PROTOCOL_TCP: &str = "TCP";
pub const PROTOCOL_UDP: &str = "UDP";
pub const PROTOCOL_ALL: &str = "ALL";
pub const STATUS_LISTEN: &str = "LISTEN";
pub const STATUS_UDP_BOUND: &str = "UDP_BOUND";

pub const GRACEFUL_WAIT_MS: u64 = 2500;
pub const FORCE_WAIT_MS: u64 = 3000;
pub const FORCE_RETRY_WAIT_MS: u64 = 1500;

pub const APP_NAME: &str = "Windows Port & Process Manager";
pub const APP_DESKTOP_TITLE: &str = "Porttools - 端口与进程管理";
pub const APP_VERSION: &str = "3.0.0";

/// Windows 内核与核心系统受保护 PID
pub const PROTECTED_PIDS: &[u32] = &[0, 4];

/// Windows 核心系统进程保护名单（小写匹配，防止系统蓝屏或桌面崩溃）
pub const PROTECTED_PROCESS_NAMES: &[&str] = &[
    "system",
    "system idle process",
    "idle",
    "registry",
    "memcompression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "lsm.exe",
    "svchost.exe",
    "winlogon.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "sihost.exe",
    "taskhostw.exe",
    "explorer.exe",
    "spoolsv.exe",
    "wudfhost.exe",
];

pub fn is_protected_pid_const(pid: u32) -> bool {
    PROTECTED_PIDS.contains(&pid)
}

pub fn is_protected_process_name(name: &str) -> bool {
    let norm = name.trim().to_ascii_lowercase();
    !norm.is_empty() && PROTECTED_PROCESS_NAMES.contains(&norm.as_str())
}

/// 业务错误分层模型（统一错误码与可读文案）
#[derive(Debug, Clone)]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
}

impl AppError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn validation(msg: impl Into<String>) -> Self {
        Self::new(CODE_VALIDATION_ERROR, msg)
    }

    pub fn protected_process(pid: u32, reason: &str) -> Self {
        Self::new(
            CODE_PROTECTED_PROC,
            format!("安全拦截：拒绝终止受保护进程 PID {pid}（原因：{reason}）"),
        )
    }

    pub fn process_not_found(pid: u32) -> Self {
        Self::new(
            CODE_PROCESS_NOT_FOUND,
            format!("进程 PID {pid} 已不存在或已提前退出"),
        )
    }

    pub fn access_denied(pid: u32) -> Self {
        Self::new(
            CODE_ACCESS_DENIED,
            format!("权限不足：无法操作进程 PID {pid}，请以管理员身份运行软件"),
        )
    }

    pub fn port_not_occupied(port: u16, detail: impl Into<String>) -> Self {
        Self::new(
            CODE_PORT_NOT_OCCUPIED,
            format!("端口 {port} 无需清理：{}", detail.into()),
        )
    }

    pub fn kill_timeout(alive: &[u32], force: bool) -> Self {
        let mode = if force { "强制终止" } else { "优雅关闭" };
        Self::new(
            CODE_KILL_TIMEOUT,
            format!("{mode}超时，以下进程仍处于存活状态：{alive:?}"),
        )
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(CODE_INTERNAL_ERROR, msg)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for AppError {}

pub type AppResult<T> = Result<T, AppError>;

/// 默认持久化目录（直接兼容 Go 版 `%APPDATA%\PortManager`）
pub fn default_data_dir() -> PathBuf {
    if let Ok(app_data) = std::env::var("APPDATA")
        && !app_data.trim().is_empty()
    {
        return PathBuf::from(app_data).join("PortManager");
    }
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.trim().is_empty()
    {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Roaming")
            .join("PortManager");
    }
    PathBuf::from(".").join("PortManagerData")
}

static INITIAL_BACKUP_ONCE: Once = Once::new();

/// 首次向默认配置目录写入前，自动备份旧 Go 版的 JSON 配置文件至 `backup_before_rust/`（仅执行一次且不覆盖已有备份）
pub fn ensure_initial_migration_backup(data_dir: &Path) {
    INITIAL_BACKUP_ONCE.call_once(|| {
        let backup_dir = data_dir.join("backup_before_rust");
        if backup_dir.exists() {
            return;
        }
        let files = ["projects.json", "scripts.json", "purity_config.json"];
        let any_exists = files.iter().any(|f| data_dir.join(f).is_file());
        if !any_exists {
            return;
        }
        if std::fs::create_dir_all(&backup_dir).is_ok() {
            for f in files {
                let src = data_dir.join(f);
                if src.is_file() {
                    let _ = std::fs::copy(&src, backup_dir.join(f));
                }
            }
        }
    });
}
