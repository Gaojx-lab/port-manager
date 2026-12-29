//! 本机 Windows 定时重启调度与时间计算引擎（支持单次倒计时/间隔 + 每天定点循环）。
//! 内置开机 5 分钟防循环保护、优雅停服后延迟 15 秒系统缓冲以及随时 `shutdown /a` 撤回。

use std::process::Command;

use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone};

use crate::config::{AppError, AppResult};
use crate::win_job::configure_silent_command;

/// 解析 `HH:MM`（支持 `4:00` / `04:30` / 全角冒号 `04：30`）
pub fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let cleaned = raw.trim().replace('：', ":");
    let (h_str, m_str) = cleaned.split_once(':')?;
    let h: u32 = h_str.trim().parse().ok()?;
    let m: u32 = m_str.trim().parse().ok()?;
    if h <= 23 && m <= 59 {
        Some((h, m))
    } else {
        None
    }
}

/// 标准化输出 `HH:MM`
pub fn format_hhmm(hour: u32, minute: u32) -> String {
    format!("{:02}:{:02}", hour.min(23), minute.min(59))
}

/// 计算下一次「每天定点」重启的 Unix 时间戳（秒）。
/// - 若今天的目标时刻已过（或距离现在不足 30 秒），自动顺延到明天；
/// - 防死循环保护：若本机刚刚开机不足 5 分钟（`uptime_secs < 300`）且距离今天目标时刻不足 10 分钟，同样顺延到明天。
pub fn next_daily_epoch_secs(
    hour: u32,
    minute: u32,
    now_local: DateTime<Local>,
    uptime_secs: u64,
) -> i64 {
    let target_time = NaiveTime::from_hms_opt(hour.min(23), minute.min(59), 0)
        .unwrap_or_else(|| NaiveTime::from_hms_opt(4, 0, 0).unwrap());
    let today_naive = now_local.date_naive().and_time(target_time);
    let today_dt = Local
        .from_local_datetime(&today_naive)
        .earliest()
        .unwrap_or(now_local);

    let diff_today = today_dt.timestamp() - now_local.timestamp();
    let min_guard = if uptime_secs < 300 { 600 } else { 30 };
    if diff_today >= min_guard {
        today_dt.timestamp()
    } else {
        let tomorrow_naive = (now_local.date_naive() + Duration::days(1)).and_time(target_time);
        Local
            .from_local_datetime(&tomorrow_naive)
            .earliest()
            .map(|d| d.timestamp())
            .unwrap_or_else(|| now_local.timestamp() + 86_400)
    }
}

/// 将剩余秒数格式化为紧凑倒计时字符串（如 `01:28:45` 或 `1天 03:10:05`）
pub fn format_countdown_hms(remaining_secs: i64) -> String {
    let s = remaining_secs.max(0) as u64;
    let days = s / 86_400;
    let hours = (s % 86_400) / 3_600;
    let mins = (s % 3_600) / 60;
    let rem_s = s % 60;
    if days > 0 {
        format!("{days}天 {hours:02}:{mins:02}:{rem_s:02}")
    } else {
        format!("{hours:02}:{mins:02}:{rem_s:02}")
    }
}

/// 将 Unix 秒时间戳格式化为本地友好时间（如 `今天 23:30` / `明天 04:00` / `12-31 04:00`）
pub fn format_target_datetime(target_epoch: i64, now_local: DateTime<Local>) -> String {
    let Some(dt) = Local.timestamp_opt(target_epoch, 0).single() else {
        return "-".to_owned();
    };
    let today = now_local.date_naive();
    let tdate = dt.date_naive();
    let hm = dt.format("%H:%M");
    if tdate == today {
        format!("今天 {hm}")
    } else if tdate == today + Duration::days(1) {
        format!("明天 {hm}")
    } else {
        dt.format("%m-%d %H:%M").to_string()
    }
}

/// 相对于当前本地时间格式化目标重启时间（供 UI 层免引 chrono 直接调用）
pub fn format_target_datetime_now(target_epoch: i64) -> String {
    format_target_datetime(target_epoch, Local::now())
}

/// 预览单次倒计时 `mins` 分钟后的目标本地时间文本
pub fn preview_countdown_target(mins: u32) -> String {
    let now = Local::now();
    let target = (now + Duration::minutes(mins as i64)).timestamp();
    format_target_datetime(target, now)
}

/// 预览每天定点 `hour:minute` 的下一次目标时间文本与剩余秒数
pub fn preview_daily_target(hour: u32, minute: u32, uptime_secs: u64) -> (String, i64) {
    let now = Local::now();
    let target = next_daily_epoch_secs(hour, minute, now, uptime_secs);
    let rem = (target - now.timestamp()).max(0);
    (format_target_datetime(target, now), rem)
}

/// 调用 Windows 原生 `shutdown.exe /r` 执行本机重启（保留 `grace_secs` 秒缓冲供临时撤回）
pub fn trigger_windows_reboot(grace_secs: u32, reason: &str) -> AppResult<()> {
    let grace = grace_secs.clamp(5, 600);
    let mut cmd = Command::new("shutdown.exe");
    cmd.args([
        "/r",
        "/t",
        &grace.to_string(),
        "/c",
        reason,
        "/d",
        "p:0:0",
    ]);
    configure_silent_command(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| AppError::internal(format!("调用 shutdown.exe 失败: {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        let code = out.status.code().unwrap_or(-1);
        Err(AppError::internal(format!(
            "系统拒绝执行定时重启 (shutdown.exe 退出码 {code})，请确认已以管理员权限运行"
        )))
    }
}

/// 调用 `shutdown.exe /a` 尝试撤回可能已经下发到 Windows 的关机/重启倒计时
pub fn cancel_windows_reboot() -> bool {
    let mut cmd = Command::new("shutdown.exe");
    cmd.arg("/a");
    configure_silent_command(&mut cmd);
    cmd.output().is_ok_and(|o| o.status.success())
}
