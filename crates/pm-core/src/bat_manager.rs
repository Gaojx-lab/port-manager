use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;

use crate::bat_parser::{
    canonical_url_key, clean_path_str, extract_local_urls_from_text, normalize_access_url,
    parse_script_profile,
};
use crate::config::{
    AppError, AppResult, CODE_SCRIPT_PORT_CONFLICT, PROTOCOL_ALL, default_data_dir,
};
use crate::model::{
    PortBindingVO, ProcessInfoVO, SaveScriptRequest, ScriptBatchStartResultVO, ScriptConfigItem,
    ScriptItemVO, ScriptListResponseVO, ScriptLogVO, ScriptRuntimeVO, ScriptStaticProfileVO,
};
use crate::port_service::PortService;
use crate::store_util::{generate_id, truncate_log_tail_if_oversize, write_json_atomic};
use crate::win_encoding::decode_console_bytes;
use crate::win_job::{ManagedJob, configure_silent_command};
use crate::win_process::{BasicProcEntry, inspect_process, wait_pids_exit};

const MAX_CONSOLE_TAIL_BYTES: u64 = 256 * 1024;
const MAX_CONSOLE_LINES: usize = 600;
const MAX_DISK_FALLBACK_LINES: usize = 220;
const BASE_STARTUP_GRACE_SECS: i64 = 25;
const MAX_BAT_LOG_BYTES: u64 = 16 * 1024 * 1024;
const KEEP_BAT_LOG_TAIL: u64 = 2 * 1024 * 1024;

// ==================== BAT 配置持久化 Store ====================

pub struct BatStore {
    file_path: PathBuf,
    items: RwLock<Vec<ScriptConfigItem>>,
}

impl BatStore {
    pub fn new(custom_path: Option<PathBuf>) -> Self {
        let file_path = custom_path.unwrap_or_else(|| default_data_dir().join("scripts.json"));
        let mut items = Vec::new();
        if let Ok(raw) = fs::read(&file_path)
            && !raw.is_empty()
            && let Ok(loaded) = serde_json::from_slice::<Vec<ScriptConfigItem>>(&raw)
        {
            items = loaded;
        }
        Self {
            file_path,
            items: RwLock::new(items),
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    pub fn list(&self) -> Vec<ScriptConfigItem> {
        self.items.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn get(&self, id: &str) -> Option<ScriptConfigItem> {
        self.items
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|it| it.id == id)
            .cloned()
    }

    pub fn upsert(&self, mut item: ScriptConfigItem) -> AppResult<ScriptConfigItem> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        let target_clean = clean_path_str(Path::new(&item.path));
        if let Some(existing) = guard.iter_mut().find(|it| {
            it.id == item.id || clean_path_str(Path::new(&it.path)).eq_ignore_ascii_case(&target_clean)
        }) {
            let is_same_id = existing.id == item.id;
            item.id = existing.id.clone();
            if item.created_at.is_empty() {
                item.created_at = existing.created_at.clone();
            }
            if item.learned_ports.is_empty() {
                item.learned_ports = existing.learned_ports.clone();
            }
            if item.launch_count == 0 {
                item.launch_count = existing.launch_count;
            }
            if item.last_launched_at.is_empty() {
                item.last_launched_at = existing.last_launched_at.clone();
            }
            if !is_same_id {
                if item.access_url.is_empty() {
                    item.access_url = existing.access_url.clone();
                }
                if !item.auto_start {
                    item.auto_start = existing.auto_start;
                }
            }
            *existing = item.clone();
        } else {
            guard.push(item.clone());
        }
        write_json_atomic(&self.file_path, &*guard)?;
        Ok(item)
    }

    pub fn toggle_auto_start(&self, id: &str) -> AppResult<ScriptConfigItem> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        let Some(it) = guard.iter_mut().find(|x| x.id == id) else {
            return Err(AppError::validation("未找到指定的脚本配置记录"));
        };
        it.auto_start = !it.auto_start;
        let cloned = it.clone();
        write_json_atomic(&self.file_path, &*guard)?;
        Ok(cloned)
    }

    pub fn delete(&self, id: &str) -> AppResult<()> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|it| it.id != id);
        write_json_atomic(&self.file_path, &*guard)
    }

    pub fn move_order(&self, id: &str, direction: i32) -> AppResult<()> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        let Some(idx) = guard.iter().position(|it| it.id == id) else {
            return Ok(());
        };
        let target = idx as i32 + direction;
        if target < 0 || (target as usize) >= guard.len() {
            return Ok(());
        }
        guard.swap(idx, target as usize);
        write_json_atomic(&self.file_path, &*guard)
    }

    pub fn record_launch(&self, id: &str) {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        if let Some(it) = guard.iter_mut().find(|i| i.id == id) {
            it.launch_count = it.launch_count.saturating_add(1);
            it.last_launched_at = Local::now().to_rfc3339();
            let _ = write_json_atomic(&self.file_path, &*guard);
        }
    }

    pub fn record_learned_ports(&self, id: &str, ports: &[u16]) {
        if ports.is_empty() {
            return;
        }
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        if let Some(it) = guard.iter_mut().find(|i| i.id == id) {
            let mut set: BTreeSet<u16> = it.learned_ports.iter().copied().collect();
            let before = set.len();
            for &p in ports {
                if p > 0 {
                    set.insert(p);
                }
            }
            if set.len() != before {
                it.learned_ports = set.into_iter().collect();
                let _ = write_json_atomic(&self.file_path, &*guard);
            }
        }
    }

    pub fn replace_all(&self, items: Vec<ScriptConfigItem>) -> AppResult<()> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        *guard = items;
        write_json_atomic(&self.file_path, &*guard)
    }
}

// ==================== 运行时托管会话 ====================

struct BatSessionState {
    clear_offset: u64,
    stopping: bool,
    exited: bool,
    exit_code: Option<i32>,
    last_error_line: String,
}

struct ManagedBatSession {
    job: Arc<ManagedJob>,
    root_pid: u32,
    console_log_path: PathBuf,
    runner_bat_path: Option<PathBuf>,
    started_at: Instant,
    started_at_iso: String,
    state: Mutex<BatSessionState>,
}

impl ManagedBatSession {
    fn append_meta_line(&self, text: &str) {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.console_log_path)
        {
            let _ = write!(f, "[{}] {text}\r\n", Local::now().format("%H:%M:%S"));
        }
    }
}

struct CachedBatProfile {
    mod_ns: u128,
    size: u64,
    file_exists: bool,
    profile: ScriptStaticProfileVO,
}

/// 嵌入式 BAT 脚本生命周期托管与动态运行诊断管理器
pub struct BatManager {
    store: BatStore,
    port_service: Arc<PortService>,
    sessions: Mutex<HashMap<String, Arc<ManagedBatSession>>>,
    profile_cache: RwLock<HashMap<String, CachedBatProfile>>,
}

impl BatManager {
    pub fn new(port_service: Arc<PortService>, custom_store_path: Option<PathBuf>) -> Self {
        Self {
            store: BatStore::new(custom_store_path),
            port_service,
            sessions: Mutex::new(HashMap::new()),
            profile_cache: RwLock::new(HashMap::new()),
        }
    }

    fn base_dir(&self) -> PathBuf {
        self.store
            .file_path()
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    }

    fn runtime_dir(&self) -> PathBuf {
        self.base_dir().join("runtime")
    }

    fn logs_dir(&self) -> PathBuf {
        self.base_dir().join("logs")
    }

    pub fn save_script(&self, req: SaveScriptRequest) -> AppResult<ScriptItemVO> {
        let raw_path = req.path.trim();
        if raw_path.is_empty() {
            return Err(AppError::validation("脚本路径不能为空"));
        }
        let ext = Path::new(raw_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "bat" && ext != "cmd" && ext != "lnk" {
            return Err(AppError::validation(
                "仅支持添加 .bat、.cmd 脚本文件或指向脚本的 .lnk 快捷方式",
            ));
        }

        let (profile, exists) = parse_script_profile(raw_path);
        if !exists {
            return Err(AppError::validation(
                "无法读取目标脚本文件，请确认路径存在且有效",
            ));
        }
        let resolved_ext = Path::new(&profile.resolved_bat_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if resolved_ext != "bat" && resolved_ext != "cmd" {
            return Err(AppError::validation(
                "该快捷方式指向的目标不是 .bat 或 .cmd 批处理脚本",
            ));
        }

        let name = if req.name.trim().is_empty() {
            Path::new(raw_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("未命名脚本")
                .trim_end_matches(".lnk")
                .to_owned()
        } else {
            req.name.trim().to_owned()
        };

        let id = if req.id.trim().is_empty() {
            generate_id("bat")
        } else {
            req.id.trim().to_owned()
        };

        let saved = self.store.upsert(ScriptConfigItem {
            id,
            name,
            path: clean_path_str(Path::new(raw_path)),
            custom_ports: sanitize_ports(&req.custom_ports),
            learned_ports: Vec::new(),
            access_url: req.access_url.trim().to_owned(),
            auto_start: req.auto_start,
            notes: req.notes.trim().to_owned(),
            launch_count: 0,
            last_launched_at: String::new(),
            created_at: Local::now().to_rfc3339(),
        })?;
        self.get_script_detail(&saved.id)
    }

    pub fn toggle_auto_start(&self, id: &str) -> AppResult<ScriptItemVO> {
        self.store.toggle_auto_start(id)?;
        self.get_script_detail(id)
    }

    pub fn delete_script(&self, id: &str) -> AppResult<()> {
        let _ = self.stop_script(id);
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        if let Some(sess) = removed
            && let Some(rp) = &sess.runner_bat_path
        {
            let _ = fs::remove_file(rp);
        }
        let _ = fs::remove_file(self.logs_dir().join(format!("{id}.console.log")));
        self.store.delete(id)
    }

    fn prepare_runner_script(
        &self,
        id: &str,
        profile: &ScriptStaticProfileVO,
    ) -> (PathBuf, Option<PathBuf>) {
        if !profile.has_pause || profile.delay_seconds == 0 {
            return (PathBuf::from(&profile.resolved_bat_path), None);
        }
        let rt_dir = self.runtime_dir();
        if fs::create_dir_all(&rt_dir).is_err() {
            return (PathBuf::from(&profile.resolved_bat_path), None);
        }
        let bat_dir = Path::new(&profile.resolved_bat_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut out_lines = vec!["@chcp 65001 >nul".to_owned()];
        for raw_line in profile.script_preview.replace("\r\n", "\n").lines() {
            let trimmed = raw_line
                .trim()
                .strip_prefix('@')
                .unwrap_or(raw_line.trim())
                .trim()
                .to_ascii_lowercase();
            if trimmed == "pause" || trimmed.starts_with("pause ") {
                out_lines.push("rem [PortManager auto-skipped pause]".to_owned());
                continue;
            }
            let replaced = raw_line
                .replace("%~dp0", &format!("{bat_dir}\\"))
                .replace("%~DP0", &format!("{bat_dir}\\"))
                .replace("%~f0", &profile.resolved_bat_path);
            out_lines.push(replaced);
        }
        let runner_path = rt_dir.join(format!("{id}_runner.bat"));
        if fs::write(&runner_path, out_lines.join("\r\n")).is_ok() {
            (runner_path.clone(), Some(runner_path))
        } else {
            (PathBuf::from(&profile.resolved_bat_path), None)
        }
    }

    pub fn start_script(&self, id: &str, kill_conflicts: bool) -> AppResult<ScriptItemVO> {
        let cfg = self
            .store
            .get(id)
            .ok_or_else(|| AppError::validation("未找到指定的脚本配置记录"))?;
        let (profile, exists) = parse_script_profile(&cfg.path);
        if !exists {
            return Err(AppError::validation(format!("脚本文件不存在：{}", cfg.path)));
        }

        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.get(id) {
                if !existing.job.list_active_pids().is_empty() {
                    drop(guard);
                    return self.get_script_detail(id);
                }
                existing.job.terminate_and_close();
                guard.remove(id);
            }
        }

        // 1. 预期端口冲突预检
        let expected_ports = merge_expected_ports(&cfg, &profile);
        if !expected_ports.is_empty()
            && let Ok(all_items) = self.port_service.list_runtime_bindings_include_ipv6(true)
        {
            let conflicts = find_port_conflicts(&expected_ports, &all_items);
            if !conflicts.is_empty() {
                if !kill_conflicts {
                    let c0 = &conflicts[0];
                    let pname = c0
                        .process
                        .as_ref()
                        .map(|p| p.name.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("未知进程");
                    return Err(AppError::new(
                        CODE_SCRIPT_PORT_CONFLICT,
                        format!(
                            "启动拦截：预期端口 {} 已被进程 {pname} 占用，可选择释放冲突端口后启动",
                            c0.local_port
                        ),
                    ));
                }
                let mut freed = HashSet::new();
                for c in &conflicts {
                    if freed.insert(c.local_port)
                        && self
                            .port_service
                            .kill_by_port(c.local_port, PROTOCOL_ALL, true, true, true)
                            .is_err()
                        && let Some(pid) = c.pid
                    {
                        let _ = self.port_service.kill_by_pid(pid, true, true);
                    }
                }
            }
        }

        // 2. 准备实时日志文件
        let logs_dir = self.logs_dir();
        fs::create_dir_all(&logs_dir)
            .map_err(|e| AppError::internal(format!("创建日志目录失败: {e}")))?;
        let console_log_path = logs_dir.join(format!("{id}.console.log"));
        let mut log_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&console_log_path)
            .map_err(|e| AppError::internal(format!("创建控制台日志文件失败: {e}")))?;

        let bat_dir = Path::new(&profile.resolved_bat_path)
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let work_dir = if !profile.effective_work_dir.is_empty()
            && Path::new(&profile.effective_work_dir).is_dir()
        {
            PathBuf::from(&profile.effective_work_dir)
        } else if bat_dir.is_dir() {
            bat_dir
        } else {
            PathBuf::from(".")
        };

        let _ = write!(
            log_file,
            "[{}] >>> 静默启动脚本: {} (工作目录: {})\r\n",
            Local::now().format("%H:%M:%S"),
            profile.resolved_bat_path,
            work_dir.display()
        );
        let stderr_file = log_file
            .try_clone()
            .map_err(|e| AppError::internal(format!("克隆日志句柄失败: {e}")))?;

        let job = Arc::new(ManagedJob::create_kill_on_close()?);
        let (exec_bat, temp_runner) = self.prepare_runner_script(id, &profile);

        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/c", &exec_bat.to_string_lossy()]);
        cmd.current_dir(&work_dir);
        cmd.stdout(Stdio::from(log_file));
        cmd.stderr(Stdio::from(stderr_file));
        if profile.has_pause && temp_runner.is_none() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        configure_silent_command(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| {
            job.terminate_and_close();
            AppError::internal(format!("启动脚本进程失败: {e}"))
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"\r\n\r\n");
        }

        let root_pid = child.id();
        if let Err(e) = job.assign_process(root_pid) {
            let _ = child.kill();
            job.terminate_and_close();
            return Err(e);
        }

        let sess = Arc::new(ManagedBatSession {
            job: Arc::clone(&job),
            root_pid,
            console_log_path: console_log_path.clone(),
            runner_bat_path: temp_runner,
            started_at: Instant::now(),
            started_at_iso: Local::now().to_rfc3339(),
            state: Mutex::new(BatSessionState {
                clear_offset: 0,
                stopping: false,
                exited: false,
                exit_code: None,
                last_error_line: String::new(),
            }),
        });

        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned(), Arc::clone(&sess));
        self.store.record_launch(id);

        // 守护线程：静默隐藏子窗口 + 监控全作业组退出 + 大日志轮转
        let sess_bg = Arc::clone(&sess);
        let job_bg = Arc::clone(&job);
        let log_path_bg = console_log_path;
        std::thread::spawn(move || {
            let hide_job = Arc::clone(&job_bg);
            let hide_handle = std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(30);
                while Instant::now() < deadline {
                    if hide_job.list_active_pids().is_empty() {
                        break;
                    }
                    hide_job.hide_child_console_windows();
                    std::thread::sleep(Duration::from_millis(140));
                }
            });

            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            let mut ticks = 0u32;
            while !job_bg.list_active_pids().is_empty() {
                job_bg.hide_child_console_windows();
                ticks = ticks.wrapping_add(1);
                if ticks.is_multiple_of(20)
                    && let Ok(meta) = fs::metadata(&log_path_bg)
                    && meta.len() > MAX_BAT_LOG_BYTES
                {
                    truncate_log_tail_if_oversize(
                        &log_path_bg,
                        MAX_BAT_LOG_BYTES,
                        KEEP_BAT_LOG_TAIL,
                    );
                    if let Ok(mut st) = sess_bg.state.lock() {
                        st.clear_offset = 0;
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            let _ = hide_handle.join();

            let was_stopping = {
                let mut st = sess_bg.state.lock().unwrap_or_else(|e| e.into_inner());
                st.exited = true;
                st.exit_code = Some(code);
                st.stopping
            };
            if was_stopping {
                sess_bg.append_meta_line("<<< 脚本及全部关联子孙进程已安全停止");
            } else {
                sess_bg.append_meta_line(&format!(
                    "<<< 脚本进程组已全部退出 (根进程退出码: {code})"
                ));
            }
            job_bg.terminate_and_close();
        });

        std::thread::sleep(Duration::from_millis(120));
        self.get_script_detail(id)
    }

    pub fn stop_script(&self, id: &str) -> AppResult<()> {
        let cfg = self
            .store
            .get(id)
            .ok_or_else(|| AppError::validation("未找到指定的脚本配置记录"))?;

        let sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned();
        if let Some(s) = sess {
            if let Ok(mut st) = s.state.lock() {
                st.stopping = true;
            }
            let pids = s.job.list_active_pids();
            s.job.terminate_and_close();
            if !pids.is_empty() {
                let _ = wait_pids_exit(&pids, Duration::from_millis(2500));
            }
            return Ok(());
        }

        if let Ok(detail) = self.get_script_detail(&cfg.id) {
            for pid in detail.runtime.active_pids {
                let _ = self.port_service.kill_by_pid(pid, true, true);
            }
        }
        Ok(())
    }

    pub fn restart_script(&self, id: &str) -> AppResult<ScriptItemVO> {
        self.stop_script(id)?;
        std::thread::sleep(Duration::from_millis(220));
        self.start_script(id, true)
    }

    pub fn shutdown_all(&self) {
        let all: Vec<Arc<ManagedBatSession>> = {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain().map(|(_, s)| s).collect()
        };
        for s in all {
            if let Ok(mut st) = s.state.lock() {
                st.stopping = true;
            }
            s.job.terminate_and_close();
        }
    }

    pub fn start_all_scripts(&self, kill_conflicts: bool) -> AppResult<usize> {
        let configs = self.store.list();
        self.start_script_configs(&configs, kill_conflicts)
    }

    pub fn start_auto_start_scripts(&self, kill_conflicts: bool) -> AppResult<usize> {
        let configs: Vec<ScriptConfigItem> = self
            .store
            .list()
            .into_iter()
            .filter(|c| c.auto_start)
            .collect();
        if configs.is_empty() {
            return Ok(0);
        }
        self.start_script_configs(&configs, kill_conflicts)
    }

    fn start_script_configs(
        &self,
        configs: &[ScriptConfigItem],
        kill_conflicts: bool,
    ) -> AppResult<usize> {
        let mut started = 0usize;
        let mut first_err = None;
        for (idx, cfg) in configs.iter().enumerate() {
            if let Ok(d) = self.get_script_detail(&cfg.id)
                && (d.runtime.state == "RUNNING" || d.runtime.state == "STARTING")
            {
                continue;
            }
            match self.start_script(&cfg.id, kill_conflicts) {
                Ok(vo) => {
                    started += 1;
                    if idx + 1 < configs.len()
                        && !vo.expected_ports.is_empty()
                        && vo.profile.service_kind != "client"
                    {
                        let deadline = Instant::now() + Duration::from_secs(6);
                        while Instant::now() < deadline {
                            self.port_service.invalidate_cache();
                            if let Ok(cur) = self.get_script_detail(&cfg.id)
                                && (cur.runtime.state == "RUNNING" || cur.runtime.state == "ERROR")
                            {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(250));
                        }
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        if started == 0
            && let Some(err) = first_err
        {
            return Err(err);
        }
        Ok(started)
    }

    pub fn start_scripts_batch(
        &self,
        ids: &[String],
        kill_conflicts: bool,
    ) -> AppResult<ScriptBatchStartResultVO> {
        let mut uniq = Vec::new();
        let mut seen = HashSet::new();
        for raw in ids {
            let t = raw.trim();
            if !t.is_empty() && seen.insert(t.to_owned()) {
                uniq.push(t.to_owned());
            }
        }
        if uniq.is_empty() {
            return Err(AppError::validation("请至少选择一个要启动的脚本"));
        }

        let mut res = ScriptBatchStartResultVO {
            requested_count: uniq.len(),
            ..Default::default()
        };
        for id in uniq {
            let Some(cfg) = self.store.get(&id) else {
                res.failed_count += 1;
                res.errors.push(format!("脚本 {id} 不存在或已被移除"));
                continue;
            };
            if let Ok(d) = self.get_script_detail(&id)
                && matches!(d.runtime.state.as_str(), "RUNNING" | "STARTING" | "DEGRADED")
            {
                res.skipped_count += 1;
                res.skipped_ids.push(id);
                continue;
            }
            match self.start_script(&id, kill_conflicts) {
                Ok(_) => {
                    res.started_count += 1;
                    res.started_ids.push(id);
                }
                Err(e) if e.code == CODE_SCRIPT_PORT_CONFLICT => {
                    res.conflict_ids.push(id);
                    res.conflict_details
                        .push(format!("{}：{}", cfg.name, e.message));
                }
                Err(e) => {
                    res.failed_count += 1;
                    res.errors.push(format!("{}：{}", cfg.name, e.message));
                }
            }
        }
        Ok(res)
    }

    pub fn stop_scripts_batch(&self, ids: &[String]) -> usize {
        let mut seen = HashSet::new();
        let mut stopped = 0usize;
        for raw in ids {
            let id = raw.trim();
            if id.is_empty() || !seen.insert(id.to_owned()) {
                continue;
            }
            if let Ok(d) = self.get_script_detail(id)
                && !matches!(d.runtime.state.as_str(), "RUNNING" | "STARTING" | "DEGRADED")
            {
                continue;
            }
            if self.stop_script(id).is_ok() {
                stopped += 1;
            }
        }
        stopped
    }

    pub fn move_script_order(&self, id: &str, direction: i32) -> AppResult<ScriptListResponseVO> {
        self.store.move_order(id, direction)?;
        self.list_scripts()
    }

    pub fn active_managed_count(&self) -> usize {
        let list: Vec<Arc<ManagedBatSession>> = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        list.iter()
            .filter(|s| !s.job.list_active_pids().is_empty())
            .count()
    }

    pub fn export_configs(&self) -> Vec<ScriptConfigItem> {
        self.store.list()
    }

    pub fn import_configs(&self, items: Vec<ScriptConfigItem>) -> AppResult<()> {
        self.store.replace_all(items)
    }

    pub fn get_script_logs(&self, id: &str) -> AppResult<ScriptLogVO> {
        let Some(cfg) = self.store.get(id) else {
            return Ok(ScriptLogVO {
                script_id: id.to_owned(),
                source_type: "none".to_owned(),
                ..Default::default()
            });
        };
        let (profile, _) = self.get_cached_profile(&cfg.path);
        let sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned();

        let (console_path, min_off) = if let Some(s) = &sess {
            let off = s
                .state
                .lock()
                .map(|st| st.clear_offset)
                .unwrap_or(0);
            (Some(s.console_log_path.clone()), off)
        } else {
            let cand = self.logs_dir().join(format!("{id}.console.log"));
            (cand.is_file().then_some(cand), 0)
        };

        let mut console_lines = Vec::new();
        if let Some(ref cp) = console_path {
            let (lines, last_err) =
                read_tail_lines_smart_decoded(cp, min_off, MAX_CONSOLE_TAIL_BYTES, MAX_CONSOLE_LINES);
            console_lines = lines;
            if let Some(s) = &sess
                && !last_err.is_empty()
                && let Ok(mut st) = s.state.lock()
            {
                st.last_error_line = last_err;
            }
        }

        let comp_log = discover_component_log_file(&profile);
        let disk_lines = if let Some(ref p) = comp_log {
            read_tail_lines_smart_decoded(p, 0, MAX_CONSOLE_TAIL_BYTES, MAX_DISK_FALLBACK_LINES).0
        } else {
            Vec::new()
        };

        if !console_lines.is_empty() {
            if !disk_lines.is_empty() && console_lines.len() < 35
                && let Some(ref p) = comp_log
            {
                let mut merged = console_lines;
                merged.push(format!(">>> [已自动关联组件运行日志文件: {}]", p.display()));
                merged.extend(disk_lines);
                let total = merged.len();
                return Ok(ScriptLogVO {
                    script_id: id.to_owned(),
                    lines: merged,
                    total_lines: total,
                    source_type: "console+file".to_owned(),
                    source_path: p.to_string_lossy().into_owned(),
                    hint: String::new(),
                });
            }
            let total = console_lines.len();
            return Ok(ScriptLogVO {
                script_id: id.to_owned(),
                lines: console_lines,
                total_lines: total,
                source_type: "console".to_owned(),
                source_path: console_path
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                hint: String::new(),
            });
        }

        if !disk_lines.is_empty()
            && let Some(ref p) = comp_log
        {
            let mut merged = vec![format!(">>> [已自动读取组件磁盘日志文件: {}]", p.display())];
            merged.extend(disk_lines);
            let total = merged.len();
            return Ok(ScriptLogVO {
                script_id: id.to_owned(),
                lines: merged,
                total_lines: total,
                source_type: "file".to_owned(),
                source_path: p.to_string_lossy().into_owned(),
                hint: String::new(),
            });
        }

        let hint = if let Ok(d) = self.get_script_detail(id)
            && !d.runtime.active_pids.is_empty()
            && !d.runtime.managed
        {
            format!(
                "检测到该服务 (PID {:?}) 在打开本软件前已在外部窗口启动，且未生成磁盘 .log 文件；点击「重启」可接管为静默托管并实时捕获输出。",
                d.runtime.active_pids
            )
        } else {
            "当前脚本尚未运行；点击「启动」后将在此实时显示全部标准输出与错误日志。".to_owned()
        };

        Ok(ScriptLogVO {
            script_id: id.to_owned(),
            lines: Vec::new(),
            total_lines: 0,
            source_type: "none".to_owned(),
            source_path: String::new(),
            hint,
        })
    }

    pub fn clear_script_logs(&self, id: &str) {
        let console_path = self.logs_dir().join(format!("{id}.console.log"));
        let sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned();
        if let Some(s) = sess {
            if !s.job.list_active_pids().is_empty() {
                if let Ok(meta) = fs::metadata(&console_path)
                    && let Ok(mut st) = s.state.lock()
                {
                    st.clear_offset = meta.len();
                    st.last_error_line.clear();
                    return;
                }
            }
            if let Ok(mut st) = s.state.lock() {
                st.clear_offset = 0;
                st.last_error_line.clear();
            }
        }
        if console_path.is_file() {
            let _ = OpenOptions::new().write(true).truncate(true).open(&console_path);
        }
    }

    pub fn list_scripts(&self) -> AppResult<ScriptListResponseVO> {
        let configs = self.store.list();
        let all_bindings = self
            .port_service
            .list_runtime_bindings_include_ipv6(false)
            .unwrap_or_default();
        let proc_snap = self.port_service.snapshot_processes_cached();

        let mut items = Vec::with_capacity(configs.len());
        let mut port_owner_map = BTreeMap::new();
        let mut running_count = 0usize;
        let mut starting_count = 0usize;
        let mut error_count = 0usize;
        let mut auto_start_count = 0usize;

        for cfg in configs {
            let vo = self.build_script_item_vo(cfg, &all_bindings, &proc_snap);
            if vo.auto_start {
                auto_start_count += 1;
            }
            match vo.runtime.state.as_str() {
                "RUNNING" => running_count += 1,
                "STARTING" => starting_count += 1,
                "ERROR" | "DEGRADED" => error_count += 1,
                _ => {}
            }
            for &lp in &vo.runtime.listening_ports {
                port_owner_map.insert(lp, vo.name.clone());
            }
            items.push(vo);
        }

        Ok(ScriptListResponseVO {
            total: items.len(),
            running_count,
            starting_count,
            error_count,
            auto_start_count,
            port_owner_map,
            items,
        })
    }

    pub fn get_script_detail(&self, id: &str) -> AppResult<ScriptItemVO> {
        let cfg = self
            .store
            .get(id)
            .ok_or_else(|| AppError::validation("未找到指定的脚本配置记录"))?;
        let all_bindings = self
            .port_service
            .list_runtime_bindings_include_ipv6(false)
            .unwrap_or_default();
        let proc_snap = self.port_service.snapshot_processes_cached();
        Ok(self.build_script_item_vo(cfg, &all_bindings, &proc_snap))
    }

    fn get_cached_profile(&self, entry_path: &str) -> (ScriptStaticProfileVO, bool) {
        let clean = clean_path_str(Path::new(entry_path.trim()));
        let Ok(meta) = fs::metadata(&clean) else {
            return parse_script_profile(entry_path);
        };
        let mod_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let size = meta.len();

        if let Ok(guard) = self.profile_cache.read()
            && let Some(hit) = guard.get(&clean)
            && hit.mod_ns == mod_ns
            && hit.size == size
        {
            return (hit.profile.clone(), hit.file_exists);
        }

        let (prof, exists) = parse_script_profile(entry_path);
        if let Ok(mut guard) = self.profile_cache.write() {
            guard.insert(
                clean,
                CachedBatProfile {
                    mod_ns,
                    size,
                    file_exists: exists,
                    profile: prof.clone(),
                },
            );
        }
        (prof, exists)
    }

    fn build_script_item_vo(
        &self,
        cfg: ScriptConfigItem,
        all_bindings: &[PortBindingVO],
        proc_snap: &HashMap<u32, BasicProcEntry>,
    ) -> ScriptItemVO {
        let (profile, file_exists) = self.get_cached_profile(&cfg.path);
        let expected_ports = merge_expected_ports(&cfg, &profile);
        let sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cfg.id)
            .cloned();

        let mut rt = self.evaluate_runtime(
            &expected_ports,
            &profile,
            file_exists,
            sess.as_ref(),
            all_bindings,
            proc_snap,
        );
        if rt.managed && !rt.listening_ports.is_empty() {
            self.store
                .record_learned_ports(&cfg.id, &rt.listening_ports);
        }

        let log_urls = if let Some(s) = &sess {
            let (lines, _) = read_tail_lines_smart_decoded(&s.console_log_path, 0, 32 * 1024, 80);
            extract_local_urls_from_text(&lines.join("\n"))
        } else {
            Vec::new()
        };
        rt.access_urls = resolve_script_access_urls(
            &cfg.access_url,
            &profile,
            &log_urls,
            &rt.listening_ports,
            &expected_ports,
        );

        ScriptItemVO {
            id: cfg.id,
            name: cfg.name,
            path: cfg.path,
            expected_ports,
            access_url: cfg.access_url,
            auto_start: cfg.auto_start,
            notes: cfg.notes,
            launch_count: cfg.launch_count,
            last_launched_at: cfg.last_launched_at,
            file_exists,
            profile,
            runtime: rt,
        }
    }

    fn evaluate_runtime(
        &self,
        expected_ports: &[u16],
        profile: &ScriptStaticProfileVO,
        file_exists: bool,
        sess: Option<&Arc<ManagedBatSession>>,
        all_bindings: &[PortBindingVO],
        proc_snap: &HashMap<u32, BasicProcEntry>,
    ) -> ScriptRuntimeVO {
        let mut rt = ScriptRuntimeVO {
            state: "STOPPED".to_owned(),
            state_label: "未运行".to_owned(),
            ..Default::default()
        };
        if !file_exists {
            rt.state = "ERROR".to_owned();
            rt.state_label = "文件缺失".to_owned();
            rt.diagnosis = "目标脚本文件或快捷方式指向路径不存在，请检查路径".to_owned();
            return rt;
        }

        let mut pid_set = BTreeSet::new();
        let mut stopping = false;
        let mut sess_exited = false;
        let mut last_err = String::new();

        if let Some(s) = sess {
            let (st_stopping, st_exited, st_code, st_err, st_off) = {
                let st = s.state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.stopping,
                    st.exited,
                    st.exit_code,
                    st.last_error_line.clone(),
                    st.clear_offset,
                )
            };
            stopping = st_stopping;
            sess_exited = st_exited;
            rt.last_exit_code = st_code;
            last_err = if st_err.is_empty() {
                read_tail_lines_smart_decoded(&s.console_log_path, st_off, 32 * 1024, 60).1
            } else {
                st_err
            };

            let job_pids = s.job.list_active_pids();
            if !job_pids.is_empty() {
                rt.managed = true;
                rt.root_pid = Some(s.root_pid);
                rt.started_at = s.started_at_iso.clone();
                rt.uptime_seconds = s.started_at.elapsed().as_secs() as i64;
                for p in job_pids {
                    pid_set.insert(p);
                }
            }
        }

        if pid_set.is_empty() {
            for p in match_external_running_pids(
                profile,
                all_bindings,
                proc_snap,
                self.port_service.self_pid(),
            ) {
                pid_set.insert(p);
            }
        }

        if !pid_set.is_empty() {
            rt.active_pids = pid_set.iter().copied().collect();
            let mut total_mem = 0.0;
            for &pid in &rt.active_pids {
                if let Some(meta) = inspect_process(pid, proc_snap) {
                    let (is_prot, reason) =
                        self.port_service.get_protection_status(Some(pid), &meta.name);
                    if let Some(mb) = meta.memory_mb {
                        total_mem += mb;
                    }
                    rt.processes.push(ProcessInfoVO {
                        pid: meta.pid,
                        ppid: meta.ppid,
                        name: meta.name,
                        exe: meta.exe,
                        cmdline: meta.cmdline,
                        username: meta.username,
                        status: meta.status,
                        memory_mb: meta.memory_mb,
                        cpu_percent: meta.cpu_percent,
                        priority: meta.priority,
                        efficiency_mode: meta.efficiency_mode,
                        create_time: meta.create_time,
                        create_time_ns: meta.create_time_ns,
                        is_protected: is_prot,
                        protect_reason: reason,
                    });
                }
            }
            rt.total_memory_mb = (total_mem * 10.0).round() / 10.0;

            let mut listen_set = BTreeSet::new();
            let mut remote_set = HashSet::new();
            for b in all_bindings {
                let Some(pid) = b.pid else {
                    continue;
                };
                if !pid_set.contains(&pid) {
                    continue;
                }
                if b.is_listening {
                    listen_set.insert(b.local_port);
                } else if b.status == "ESTABLISHED"
                    && !b.remote_ip.is_empty()
                    && let Some(rp) = b.remote_port
                {
                    rt.established_count += 1;
                    let ep = format!("{}:{rp}", b.remote_ip);
                    if remote_set.insert(ep.clone()) && rt.remote_endpoints.len() < 6 {
                        rt.remote_endpoints.push(ep);
                    }
                }
            }
            rt.listening_ports = listen_set.iter().copied().collect();

            let grace = BASE_STARTUP_GRACE_SECS + profile.delay_seconds as i64;
            let in_grace = rt.managed && rt.uptime_seconds <= grace;

            if profile.service_kind == "client" {
                if rt.established_count > 0 {
                    rt.state = "RUNNING".to_owned();
                    rt.state_label = "外连就绪".to_owned();
                    rt.diagnosis = format!(
                        "客户端进程运行正常，已建立 {} 条远端连接 ({})",
                        rt.established_count,
                        rt.remote_endpoints.join(", ")
                    );
                } else if in_grace {
                    rt.state = "STARTING".to_owned();
                    rt.state_label = "正在连接".to_owned();
                    rt.diagnosis = "客户端进程已拉起，正在与远端服务器建立连接...".to_owned();
                } else {
                    rt.state = "DEGRADED".to_owned();
                    rt.state_label = "未建立外连".to_owned();
                    rt.diagnosis = if last_err.is_empty() {
                        "进程存活，但当前未检测到活跃的 ESTABLISHED 远端连接".to_owned()
                    } else {
                        last_err
                    };
                }
                return rt;
            }

            if !expected_ports.is_empty() {
                let mut ready = 0usize;
                let mut missing = Vec::new();
                for &ep in expected_ports {
                    if listen_set.contains(&ep) {
                        ready += 1;
                    } else {
                        missing.push(format!(":{ep}"));
                    }
                }
                if ready == expected_ports.len() || (ready > 0 && expected_ports.len() == 1) {
                    rt.state = "RUNNING".to_owned();
                    rt.state_label = "运行就绪".to_owned();
                    rt.diagnosis = format!(
                        "{} 个关联进程存活，监听端口 {} 已全部就绪",
                        rt.processes.len(),
                        format_ports(&rt.listening_ports)
                    );
                } else if ready == 0 {
                    if in_grace {
                        rt.state = "STARTING".to_owned();
                        rt.state_label = "启动初始化中".to_owned();
                        rt.diagnosis = format!(
                            "进程已启动 ({} 个)，正在等待端口 {} 进入监听...",
                            rt.processes.len(),
                            missing.join(", ")
                        );
                    } else if !rt.listening_ports.is_empty() {
                        rt.state = "RUNNING".to_owned();
                        rt.state_label = "运行就绪".to_owned();
                        rt.diagnosis = format!(
                            "{} 个进程存活，当前实际监听端口 {}",
                            rt.processes.len(),
                            format_ports(&rt.listening_ports)
                        );
                    } else {
                        rt.state = "STARTING".to_owned();
                        rt.state_label = "进程运行中".to_owned();
                        rt.diagnosis = format!(
                            "{} 个关联进程存活，尚未检测到监听端口 {}",
                            rt.processes.len(),
                            missing.join(", ")
                        );
                    }
                } else if in_grace {
                    rt.state = "STARTING".to_owned();
                    rt.state_label = "分阶段启动中".to_owned();
                    rt.diagnosis = format!(
                        "部分端口已就绪 ({})，仍在等待 {} 启动...",
                        format_ports(&rt.listening_ports),
                        missing.join(", ")
                    );
                } else {
                    rt.state = "DEGRADED".to_owned();
                    rt.state_label = "部分组件未就绪".to_owned();
                    rt.diagnosis = format!(
                        "已监听 {}，但预期端口 {} 未就绪",
                        format_ports(&rt.listening_ports),
                        missing.join(", ")
                    );
                }
                return rt;
            }

            rt.state = "RUNNING".to_owned();
            rt.state_label = "运行中".to_owned();
            rt.diagnosis = if !rt.listening_ports.is_empty() {
                format!(
                    "{} 个关联进程运行中，监听端口 {}",
                    rt.processes.len(),
                    format_ports(&rt.listening_ports)
                )
            } else {
                format!("{} 个关联进程正在后台运行", rt.processes.len())
            };
            return rt;
        }

        if !expected_ports.is_empty() {
            rt.port_conflicts = find_port_conflicts(expected_ports, all_bindings);
        }

        if sess.is_some() && sess_exited && !stopping {
            let nonzero = rt.last_exit_code.is_some_and(|c| c != 0);
            if nonzero || !last_err.is_empty() || profile.service_kind != "general" {
                rt.state = "ERROR".to_owned();
                rt.state_label = "启动异常退出".to_owned();
                rt.diagnosis = if !last_err.is_empty() {
                    format!("进程已退出：{last_err}")
                } else if let Some(code) = rt.last_exit_code {
                    format!("脚本启动后已退出 (退出码 {code})，请打开日志查看原因")
                } else {
                    "脚本执行结束，未检测到持续运行的服务进程".to_owned()
                };
                return rt;
            }
        }

        if let Some(c0) = rt.port_conflicts.first() {
            let pname = c0
                .process
                .as_ref()
                .map(|p| format!("{} (PID {})", p.name, p.pid))
                .unwrap_or_else(|| "其他进程".to_owned());
            rt.diagnosis = format!("未启动 · 注意：预期端口 :{} 当前已被 {pname} 占用", c0.local_port);
        } else {
            rt.diagnosis = "脚本当前未运行，所需端口空闲就绪".to_owned();
        }
        rt
    }
}

fn match_external_running_pids(
    profile: &ScriptStaticProfileVO,
    all_bindings: &[PortBindingVO],
    proc_snap: &HashMap<u32, BasicProcEntry>,
    self_pid: u32,
) -> Vec<u32> {
    let work_dir_low = clean_path_str(Path::new(&profile.effective_work_dir)).to_ascii_lowercase();
    let comp_root_low = if work_dir_low.ends_with(r"\bin\windows") {
        Path::new(&work_dir_low)
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| work_dir_low.clone())
    } else if work_dir_low.ends_with(r"\bin") {
        Path::new(&work_dir_low)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| work_dir_low.clone())
    } else {
        work_dir_low.clone()
    };
    let bat_path_low = clean_path_str(Path::new(&profile.resolved_bat_path)).to_ascii_lowercase();

    let exe_targets: HashSet<String> = profile
        .executables
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !matches!(s.as_str(), "java.exe" | "cmd.exe" | "python.exe" | "node.exe"))
        .collect();

    let mut matched = HashSet::new();
    let wd_base = Path::new(&work_dir_low)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    for b in all_bindings {
        let Some(pid) = b.pid else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let Some(proc_vo) = &b.process else {
            continue;
        };
        if proc_vo.is_protected {
            continue;
        }
        let p_exe = proc_vo.exe.to_ascii_lowercase();
        let p_cmd = proc_vo.cmdline.to_ascii_lowercase();
        let p_name = proc_vo.name.to_ascii_lowercase();

        if comp_root_low.len() > 4 && (p_exe.contains(&comp_root_low) || p_cmd.contains(&comp_root_low)) {
            matched.insert(pid);
            continue;
        }
        if !bat_path_low.is_empty() && p_cmd.contains(&bat_path_low) {
            matched.insert(pid);
            continue;
        }
        if exe_targets.contains(&p_name) && !wd_base.is_empty() && p_exe.contains(wd_base) {
            matched.insert(pid);
        }
    }

    if matched.is_empty() && !exe_targets.is_empty() {
        for (&pid, basic) in proc_snap {
            if pid <= 4 || pid == self_pid {
                continue;
            }
            if exe_targets.contains(&basic.name.to_ascii_lowercase())
                && let Some(meta) = inspect_process(pid, proc_snap)
                && comp_root_low.len() > 4
                && meta.exe.to_ascii_lowercase().contains(&comp_root_low)
            {
                matched.insert(pid);
            }
        }
    }

    matched.into_iter().collect()
}

fn discover_component_log_file(profile: &ScriptStaticProfileVO) -> Option<PathBuf> {
    let wd = PathBuf::from(clean_path_str(Path::new(&profile.effective_work_dir)));
    let wd_str = wd.to_string_lossy();
    if wd_str.len() <= 3 {
        return None;
    }
    let wd_low = wd_str.to_ascii_lowercase();
    let base_low = wd
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(base_low.as_str(), "bat" | "scripts" | "desktop") {
        return None;
    }

    let mut search_dirs = vec![wd.join("logs"), wd.clone()];
    if wd_low.ends_with(r"\bin\windows") {
        if let Some(root) = wd.parent().and_then(|p| p.parent())
            && root.to_string_lossy().len() > 4
        {
            search_dirs.insert(0, root.join("logs"));
        }
    } else if wd_low.ends_with(r"\bin")
        && let Some(root) = wd.parent()
        && root.to_string_lossy().len() > 4
    {
        search_dirs.insert(0, root.join("logs"));
    }

    let preferred = |name: &str| -> i32 {
        match name {
            "nacos.log" | "elasticsearch.log" | "server.log" | "redis.log" | "frpc.log"
            | "consul.log" => 100,
            "start.out" => 95,
            "zookeeper.out" => 85,
            _ => 10,
        }
    };

    let mut best: Option<(i32, SystemTime, PathBuf)> = None;
    let mut seen_dirs = HashSet::new();

    for dir in search_dirs {
        let key = dir.to_string_lossy().to_ascii_lowercase();
        if key.len() <= 3 || !seen_dirs.insert(key) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                continue;
            }
            let name_low = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if (!name_low.ends_with(".log") && !name_low.ends_with(".out"))
                || name_low.starts_with("gc.log")
                || name_low.contains("deprecation")
            {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() == 0 {
                continue;
            }
            let score = preferred(&name_low);
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            let replace = match &best {
                None => true,
                Some((bs, bt, _)) => score > *bs || (score == *bs && mtime > *bt),
            };
            if replace {
                best = Some((score, mtime, p));
            }
        }
    }
    best.map(|(_, _, p)| p)
}

pub fn read_tail_lines_smart_decoded(
    path: &Path,
    min_offset: u64,
    max_bytes: u64,
    max_lines: usize,
) -> (Vec<String>, String) {
    let Ok(mut f) = File::open(path) else {
        return (Vec::new(), String::new());
    };
    let Ok(meta) = f.metadata() else {
        return (Vec::new(), String::new());
    };
    if meta.len() == 0 || min_offset >= meta.len() {
        return (Vec::new(), String::new());
    }

    let avail = meta.len() - min_offset;
    let (offset, read_len) = if avail > max_bytes {
        (meta.len() - max_bytes, max_bytes)
    } else {
        (min_offset, avail)
    };
    if f.seek(SeekFrom::Start(offset)).is_err() {
        return (Vec::new(), String::new());
    }
    let mut buf = vec![0u8; read_len as usize];
    let n = f.read(&mut buf).unwrap_or(0);
    buf.truncate(n);

    let slice = if offset > min_offset {
        if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            &buf[nl + 1..]
        } else {
            &buf[..]
        }
    } else {
        &buf[..]
    };

    let filtered: Vec<u8> = slice.iter().copied().filter(|&b| b != 0).collect();
    let mut lines = Vec::new();
    let mut last_err = String::new();

    for raw_line in filtered.split(|&b| b == b'\n') {
        let trimmed_cr = raw_line.strip_suffix(&[b'\r']).unwrap_or(raw_line);
        if trimmed_cr.is_empty() {
            continue;
        }
        let decoded = decode_console_bytes(trimmed_cr);
        let low = decoded.to_ascii_lowercase();
        if low.contains("error")
            || low.contains("exception")
            || low.contains("fatal")
            || low.contains("already in use")
            || low.contains("failed")
            || decoded.contains("错误")
            || decoded.contains("失败")
        {
            last_err = decoded.clone();
        }
        lines.push(decoded);
    }

    if lines.len() > max_lines {
        lines = lines.split_off(lines.len() - max_lines);
    }
    (lines, last_err)
}

fn sanitize_ports(ports: &[u16]) -> Vec<u16> {
    let set: BTreeSet<u16> = ports.iter().copied().filter(|&p| p > 0).collect();
    set.into_iter().collect()
}

fn merge_expected_ports(cfg: &ScriptConfigItem, profile: &ScriptStaticProfileVO) -> Vec<u16> {
    if !cfg.custom_ports.is_empty() {
        return sanitize_ports(&cfg.custom_ports);
    }
    let mut set = BTreeSet::new();
    for &p in &profile.inferred_ports {
        if p > 0 {
            set.insert(p);
        }
    }
    for &p in &cfg.learned_ports {
        if p > 0 {
            set.insert(p);
        }
    }
    set.into_iter().collect()
}

fn find_port_conflicts(expected: &[u16], all_bindings: &[PortBindingVO]) -> Vec<PortBindingVO> {
    let set: HashSet<u16> = expected.iter().copied().collect();
    all_bindings
        .iter()
        .filter(|b| b.is_listening && set.contains(&b.local_port))
        .cloned()
        .collect()
}

fn format_ports(ports: &[u16]) -> String {
    if ports.is_empty() {
        return "-".to_owned();
    }
    ports
        .iter()
        .map(|p| format!(":{p}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_non_http_infra_port(port: u16) -> bool {
    matches!(
        port,
        22 | 53 | 135 | 139 | 445 | 1433 | 1521 | 2181 | 3306 | 5353 | 5432 | 6379 | 9092 | 9300 | 9848 | 11211 | 27017
    )
}

pub fn parse_configured_urls(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in raw.split(|c: char| matches!(c, ',' | ';' | '\n' | '\r' | ' ' | '\t')) {
        if let Some(norm) = normalize_access_url(tok) {
            let key = canonical_url_key(&norm);
            if !out.iter().any(|ex| canonical_url_key(ex) == key) {
                out.push(norm);
            }
        }
    }
    out
}

pub fn resolve_script_access_urls(
    configured_raw: &str,
    profile: &ScriptStaticProfileVO,
    log_urls: &[String],
    listening_ports: &[u16],
    expected_ports: &[u16],
) -> Vec<String> {
    fn push_unique(out: &mut Vec<String>, cand: &str) {
        if out.len() >= 4 {
            return;
        }
        let key = canonical_url_key(cand);
        if !key.is_empty() && !out.iter().any(|ex| canonical_url_key(ex) == key) {
            out.push(cand.to_owned());
        }
    }

    let mut out: Vec<String> = Vec::new();

    // 1. 用户手工配置的前端地址（最高优先级）
    for u in parse_configured_urls(configured_raw) {
        push_unique(&mut out, &u);
    }
    // 2. 运行时控制台日志中实际打印的本地访问地址
    for u in log_urls {
        push_unique(&mut out, u);
    }
    // 3. .bat 脚本静态展开后推断的本地 URL
    for u in &profile.inferred_urls {
        push_unique(&mut out, u);
    }
    // 4. 若仍无明确地址且非客户端类型，用非中间件监听/预期端口兜底
    if out.is_empty() && profile.service_kind != "client" {
        let port_source = if !listening_ports.is_empty() {
            listening_ports
        } else {
            expected_ports
        };
        for &p in port_source {
            if p > 0 && !is_non_http_infra_port(p) {
                push_unique(&mut out, &format!("http://127.0.0.1:{p}"));
            }
        }
    }
    out
}
