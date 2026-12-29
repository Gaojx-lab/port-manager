use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::{AppError, AppResult, ensure_initial_migration_backup};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// 线程安全生成轻量短随机十六进制 ID（如 `prj_a1b2c3d4e5f6`）
pub fn generate_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    let mixed = nanos ^ (seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ (pid << 32);
    format!("{prefix}_{:012x}", mixed & 0xFFFF_FFFF_FFFF)
}

/// 原子持久化 JSON 文件（先写同目录 `.tmp`，flush 后原子替换，防止掉电或并发写导致配置损坏）
pub fn write_json_atomic<T: Serialize + ?Sized>(file_path: &Path, value: &T) -> AppResult<()> {
    let Some(parent) = file_path.parent() else {
        return Err(AppError::internal("无效的配置文件路径"));
    };
    fs::create_dir_all(parent)
        .map_err(|e| AppError::internal(format!("创建配置目录失败: {e}")))?;
    ensure_initial_migration_backup(parent);

    let json_bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| AppError::internal(format!("序列化 JSON 失败: {e}")))?;

    let stamp = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data.json");
    let tmp_path = parent.join(format!(".{file_name}.{}.{stamp}.tmp", std::process::id()));

    {
        let mut f = File::create(&tmp_path)
            .map_err(|e| AppError::internal(format!("创建临时配置文件失败: {e}")))?;
        f.write_all(&json_bytes)
            .map_err(|e| AppError::internal(format!("写入临时配置文件失败: {e}")))?;
        let _ = f.sync_all();
    }

    // Windows 下 rename 覆盖已存在文件可能报错，先尝试 rename，失败则回退 copy + remove
    if fs::rename(&tmp_path, file_path).is_err() {
        let res = fs::copy(&tmp_path, file_path);
        let _ = fs::remove_file(&tmp_path);
        res.map_err(|e| AppError::internal(format!("替换配置文件失败: {e}")))?;
    }
    Ok(())
}

/// 若单个控制台日志文件超过上限，保留末尾 `keep_tail_bytes` 并就地截断防止磁盘爆满
pub fn truncate_log_tail_if_oversize(log_path: &Path, max_bytes: u64, keep_tail_bytes: u64) {
    let Ok(meta) = fs::metadata(log_path) else {
        return;
    };
    if meta.len() <= max_bytes {
        return;
    }
    let keep = keep_tail_bytes.min(meta.len());
    let start_off = meta.len().saturating_sub(keep);
    let Ok(mut rf) = File::open(log_path) else {
        return;
    };
    if rf.seek(SeekFrom::Start(start_off)).is_err() {
        return;
    }
    let mut tail = Vec::with_capacity(keep as usize);
    if rf.read_to_end(&mut tail).is_err() {
        return;
    }
    drop(rf);
    if let Ok(mut wf) = OpenOptions::new().write(true).truncate(true).open(log_path) {
        let _ = wf.write_all(&tail);
    }
}
