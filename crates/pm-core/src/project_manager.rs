use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use chrono::Local;
use regex::Regex;

use crate::bat_parser::clean_path_str;
use crate::config::{
    AppError, AppResult, CODE_PROJECT_PORT_CONFLICT, PROTOCOL_ALL, PROTOCOL_TCP, default_data_dir,
};
use crate::fast_java::{
    clear_java_build_cache, execute_smart_maven_pipeline, find_spring_boot_main_class,
};
use crate::model::{
    PortBindingVO, ProcessInfoVO, ProjectBatchStartResultVO, ProjectConfigItem,
    ProjectInspectResultVO, ProjectItemVO, ProjectListResponseVO, ProjectRuntimeVO,
    SaveProjectRequest, ScriptLogVO, ToolchainSummaryVO,
};
use crate::port_service::PortService;
use crate::project_detector::{
    PackageJsonModel, detect_node_package_manager, detect_node_package_manager_for_dir,
    find_runnable_jar, has_explicit_node_pm_signal, inspect_directory,
};
use crate::store_util::{generate_id, truncate_log_tail_if_oversize, write_json_atomic};
use crate::toolchain::{build_process_env, detect_toolchains, match_best_jdk_home};
use crate::win_encoding::decode_console_bytes;
use crate::win_job::{CREATE_NO_WINDOW, ManagedJob};
use crate::win_process::{BasicProcEntry, inspect_process, wait_pids_exit};

const MAX_PROJ_LOG_TAIL_BYTES: u64 = 256 * 1024;
const MAX_PROJ_LOG_LINES: usize = 700;
const MAX_PROJ_LOG_FILE_BYTES: u64 = 16 * 1024 * 1024;
const KEEP_PROJ_LOG_TAIL: u64 = 2 * 1024 * 1024;

fn re_ansi_escape() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[a-zA-Z]|\x1b\][^\x07]*\x07").unwrap())
}

fn re_log_http_url() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r#"https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]|192\.168\.\d+\.\d+|10\.\d+\.\d+\.\d+):\d{2,5}(?:/[^\s"'\x1b]*)?"#,
        )
        .unwrap()
    })
}

fn re_std_node_run_cmd() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)^(npm|pnpm|yarn|bun)\s+run\s+([A-Za-z0-9_:.\-]+)$").unwrap())
}

// ==================== 项目持久化 Store ====================

pub struct ProjectStore {
    file_path: PathBuf,
    items: RwLock<Vec<ProjectConfigItem>>,
}

impl ProjectStore {
    pub fn new(custom_path: Option<PathBuf>) -> Self {
        let file_path = custom_path.unwrap_or_else(|| default_data_dir().join("projects.json"));
        let mut items = Vec::new();
        let mut migrated = false;
        if let Ok(raw) = fs::read(&file_path)
            && !raw.is_empty()
            && let Ok(mut loaded) = serde_json::from_slice::<Vec<ProjectConfigItem>>(&raw)
        {
            for it in &mut loaded {
                if it.package_manager == "maven" && !it.sub_module.is_empty() {
                    let legacy = format!("mvn -pl {} -am spring-boot:run", it.sub_module);
                    if it.start_command.trim() == legacy {
                        let inst = format!(
                            "mvn -pl {} -am install -Dmaven.test.skip=true -Dspring-boot.repackage.skip=true",
                            it.sub_module
                        );
                        it.install_command = inst.clone();
                        it.start_command =
                            format!("{inst} && mvn -pl {} spring-boot:run", it.sub_module);
                        migrated = true;
                    }
                }
            }
            items = loaded;
        }
        let store = Self {
            file_path,
            items: RwLock::new(items),
        };
        if migrated {
            let guard = store.items.read().unwrap_or_else(|e| e.into_inner());
            let _ = write_json_atomic(&store.file_path, &*guard);
        }
        store
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    pub fn list(&self) -> Vec<ProjectConfigItem> {
        self.items.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn get(&self, id: &str) -> Option<ProjectConfigItem> {
        self.items
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|i| i.id == id)
            .cloned()
    }

    pub fn upsert(&self, mut item: ProjectConfigItem) -> AppResult<ProjectConfigItem> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        let clean_wd = clean_path_str(Path::new(&item.work_dir));
        let found = guard.iter_mut().find(|existing| {
            existing.id == item.id
                || (item.id.is_empty()
                    && clean_path_str(Path::new(&existing.work_dir))
                        .eq_ignore_ascii_case(&clean_wd)
                    && existing.sub_module == item.sub_module)
        });
        if let Some(existing) = found {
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
            *existing = item.clone();
        } else {
            if item.id.is_empty() {
                item.id = generate_id("prj");
            }
            guard.push(item.clone());
        }
        write_json_atomic(&self.file_path, &*guard)?;
        Ok(item)
    }

    pub fn delete(&self, id: &str) -> AppResult<()> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|i| i.id != id);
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

    pub fn list_by_root_dir(&self, root_dir: &str) -> Vec<ProjectConfigItem> {
        let target = clean_path_str(Path::new(root_dir)).to_ascii_lowercase();
        self.items
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|it| {
                let r = if it.root_dir.is_empty() {
                    &it.work_dir
                } else {
                    &it.root_dir
                };
                clean_path_str(Path::new(r)).to_ascii_lowercase() == target
            })
            .cloned()
            .collect()
    }

    pub fn replace_all(&self, items: Vec<ProjectConfigItem>) -> AppResult<()> {
        let mut guard = self.items.write().unwrap_or_else(|e| e.into_inner());
        *guard = items;
        write_json_atomic(&self.file_path, &*guard)
    }
}

// ==================== 运行时托管会话 ====================

struct ProjSessionState {
    clear_offset: u64,
    installing: bool,
    stopping: bool,
    exited: bool,
    exit_code: Option<i32>,
}

struct ManagedProjectSession {
    job: Arc<ManagedJob>,
    log_file_path: PathBuf,
    started_at: Instant,
    state: Mutex<ProjSessionState>,
}

impl ManagedProjectSession {
    fn append_system_line(&self, text: &str) {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_file_path)
        {
            let _ = write!(f, "[{}] {text}\r\n", Local::now().format("%H:%M:%S"));
        }
    }
}

/// 多语言前后端项目生命周期托管与智能诊断管理器
pub struct ProjectManager {
    store: ProjectStore,
    port_service: Arc<PortService>,
    sessions: Mutex<HashMap<String, Arc<ManagedProjectSession>>>,
}

impl ProjectManager {
    pub fn new(port_service: Arc<PortService>, custom_store_path: Option<PathBuf>) -> Self {
        let mgr = Self {
            store: ProjectStore::new(custom_store_path),
            port_service,
            sessions: Mutex::new(HashMap::new()),
        };
        mgr.sync_saved_node_package_managers();
        mgr
    }

    fn base_dir(&self) -> PathBuf {
        self.store
            .file_path()
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    }

    fn logs_dir(&self) -> PathBuf {
        self.base_dir().join("project_logs")
    }

    fn java_cache_dir(&self) -> PathBuf {
        self.base_dir().join("java_cache")
    }

    fn sync_saved_node_package_managers(&self) {
        let existing = self.store.list();
        if existing.is_empty() {
            return;
        }
        let mut tc_opt: Option<ToolchainSummaryVO> = None;
        for mut cfg in existing {
            let Some(caps) = re_std_node_run_cmd().captures(cfg.start_command.trim()) else {
                continue;
            };
            let tc = tc_opt.get_or_insert_with(detect_toolchains);
            let old_pm = caps[1].to_ascii_lowercase();
            let script = caps[2].to_owned();
            let wd = Path::new(&cfg.work_dir);
            if !wd.is_dir() || !has_explicit_node_pm_signal(wd, tc) {
                continue;
            }
            let real_pm = detect_node_package_manager_for_dir(wd, tc);
            if real_pm.is_empty() || real_pm == old_pm {
                continue;
            }
            cfg.package_manager = real_pm.clone();
            cfg.start_command = format!("{real_pm} run {script}");
            if cfg.install_command.is_empty()
                || cfg
                    .install_command
                    .trim()
                    .eq_ignore_ascii_case(&format!("{old_pm} install"))
            {
                cfg.install_command = format!("{real_pm} install");
            }
            let _ = self.store.upsert(cfg);
        }
    }

    pub fn inspect_dir(&self, dir_path: &str) -> AppResult<ProjectInspectResultVO> {
        let res = inspect_directory(dir_path)?;
        if res.candidates.is_empty() {
            return Err(AppError::validation(
                "未在该目录识别到受支持的前端或后端项目特征（如 package.json / pom.xml / Cargo.toml / go.mod / pyproject.toml / *.csproj）",
            ));
        }
        Ok(res)
    }

    pub fn save_project(&self, req: SaveProjectRequest) -> AppResult<ProjectItemVO> {
        let raw_wd = if !req.work_dir.trim().is_empty() {
            req.work_dir.trim()
        } else {
            req.root_dir.trim()
        };
        if raw_wd.is_empty() {
            return Err(AppError::validation("项目目录不能为空"));
        }
        let clean_wd = clean_path_str(Path::new(raw_wd));
        if !Path::new(&clean_wd).is_dir() {
            return Err(AppError::validation(format!("项目目录不存在：{clean_wd}")));
        }
        let root_dir = if req.root_dir.trim().is_empty() {
            clean_wd.clone()
        } else {
            clean_path_str(Path::new(req.root_dir.trim()))
        };
        let start_cmd = req.start_command.trim();
        if start_cmd.is_empty() {
            return Err(AppError::validation("启动命令不能为空"));
        }
        let name = if req.name.trim().is_empty() {
            Path::new(&clean_wd)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("project")
                .to_owned()
        } else {
            req.name.trim().to_owned()
        };

        let saved = self.store.upsert(ProjectConfigItem {
            id: req.id.trim().to_owned(),
            name,
            description: req.description.trim().to_owned(),
            root_dir,
            work_dir: clean_wd,
            sub_module: req.sub_module.trim().to_owned(),
            category: non_empty_or(&req.category, "backend"),
            language: non_empty_or(&req.language, "Custom"),
            framework: non_empty_or(&req.framework, "Custom Project"),
            package_manager: req.package_manager.trim().to_owned(),
            java_version: req.java_version.trim().to_owned(),
            custom_jdk_home: req.custom_jdk_home.trim().to_owned(),
            start_command: start_cmd.to_owned(),
            install_command: req.install_command.trim().to_owned(),
            custom_ports: sanitize_ports(&req.custom_ports),
            learned_ports: Vec::new(),
            env_overrides: req.env_overrides,
            favorite: req.favorite,
            jvm_args: req.jvm_args.trim().to_owned(),
            spring_profile: req.spring_profile.trim().to_owned(),
            launch_count: 0,
            last_launched_at: String::new(),
            created_at: Local::now().to_rfc3339(),
        })?;
        self.get_project_detail(&saved.id)
    }

    pub fn delete_project(&self, id: &str) -> AppResult<()> {
        let _ = self.stop_project(id);
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        let _ = fs::remove_file(self.logs_dir().join(format!("{id}.log")));
        clear_java_build_cache(&self.java_cache_dir(), id);
        self.store.delete(id)
    }

    pub fn toggle_favorite(&self, id: &str) -> AppResult<ProjectItemVO> {
        let mut cfg = self
            .store
            .get(id)
            .ok_or_else(|| AppError::validation("未找到指定的项目记录"))?;
        cfg.favorite = !cfg.favorite;
        self.store.upsert(cfg)?;
        self.get_project_detail(id)
    }

    pub fn start_project(&self, id: &str, kill_conflicts: bool) -> AppResult<ProjectItemVO> {
        self.launch_command(id, false, kill_conflicts, false)
    }

    pub fn rebuild_start_project(
        &self,
        id: &str,
        kill_conflicts: bool,
    ) -> AppResult<ProjectItemVO> {
        let _ = self.stop_project(id);
        std::thread::sleep(Duration::from_millis(200));
        self.launch_command(id, false, kill_conflicts, true)
    }

    pub fn install_project_deps(&self, id: &str) -> AppResult<ProjectItemVO> {
        self.launch_command(id, true, false, false)
    }

    fn launch_command(
        &self,
        id: &str,
        is_install: bool,
        kill_conflicts: bool,
        force_rebuild: bool,
    ) -> AppResult<ProjectItemVO> {
        let cfg = self
            .store
            .get(id)
            .ok_or_else(|| AppError::validation("未找到指定的项目记录"))?;
        if !Path::new(&cfg.work_dir).is_dir() {
            return Err(AppError::validation(format!(
                "项目目录不存在：{}",
                cfg.work_dir
            )));
        }

        let target_cmd = if is_install {
            if cfg.install_command.trim().is_empty() {
                return Err(AppError::validation("该项目未配置依赖安装命令"));
            }
            cfg.install_command.clone()
        } else {
            cfg.start_command.clone()
        };

        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.get(id) {
                if !existing.job.list_active_pids().is_empty() {
                    drop(guard);
                    return self.get_project_detail(id);
                }
                existing.job.terminate_and_close();
                guard.remove(id);
            }
        }

        // 后端固定端口冲突预检
        let expected_ports = merge_ports(&cfg.custom_ports, &cfg.learned_ports);
        if !is_install && !expected_ports.is_empty() && cfg.category != "frontend"
            && let Ok(all_items) = self.port_service.list_runtime_bindings_include_ipv6(true)
        {
            let conflicts = match_port_conflicts(&expected_ports, &all_items);
            if !conflicts.is_empty() {
                if !kill_conflicts {
                    let c0 = &conflicts[0];
                    let pname = c0
                        .process
                        .as_ref()
                        .map(|p| p.name.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("其他进程");
                    return Err(AppError::new(
                        CODE_PROJECT_PORT_CONFLICT,
                        format!(
                            "端口冲突：项目预期端口 {} 已被 {pname} 占用，是否释放冲突端口并启动？",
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

        let logs_dir = self.logs_dir();
        fs::create_dir_all(&logs_dir)
            .map_err(|e| AppError::internal(format!("创建项目日志目录失败: {e}")))?;
        let log_path = logs_dir.join(format!("{id}.log"));
        let mut log_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .map_err(|e| AppError::internal(format!("创建项目日志文件失败: {e}")))?;

        let tc = detect_toolchains();
        let effective_jdk = if !cfg.custom_jdk_home.is_empty() {
            cfg.custom_jdk_home.clone()
        } else if cfg.language == "Java" {
            match_best_jdk_home(&cfg.java_version, &tc)
        } else {
            String::new()
        };

        let label = if is_install { "安装项目依赖" } else { "启动项目" };
        let jdk_hint = if effective_jdk.is_empty() {
            String::new()
        } else {
            format!(" | JAVA_HOME={effective_jdk}")
        };
        let ts = Local::now().format("%H:%M:%S").to_string();
        let _ = write!(
            log_file,
            "[{ts}] >>> {label}: {}\r\n[{ts}] >>> 工作目录: {} | 执行命令: {target_cmd}{jdk_hint}\r\n",
            cfg.name, cfg.work_dir
        );

        let job = Arc::new(ManagedJob::create_kill_on_close()?);

        // 命中方案 A：Maven Spring Boot 指纹四级增量秒开引擎
        let mod_dir = if cfg.sub_module.is_empty() {
            PathBuf::from(&cfg.work_dir)
        } else {
            Path::new(&cfg.work_dir).join(&cfg.sub_module)
        };
        let spring_main = if !is_install
            && cfg.package_manager == "maven"
            && cfg.start_command.contains("spring-boot:run")
            && !effective_jdk.is_empty()
        {
            find_spring_boot_main_class(&mod_dir)
        } else {
            None
        };

        if let Some(main_class) = spring_main {
            drop(log_file);
            let sess = Arc::new(ManagedProjectSession {
                job: Arc::clone(&job),
                log_file_path: log_path.clone(),
                started_at: Instant::now(),
                state: Mutex::new(ProjSessionState {
                    clear_offset: 0,
                    installing: false,
                    stopping: false,
                    exited: false,
                    exit_code: None,
                }),
            });
            self.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id.to_owned(), Arc::clone(&sess));
            self.store.record_launch(id);

            let sess_bg = Arc::clone(&sess);
            let job_bg = Arc::clone(&job);
            let cache_dir = self.java_cache_dir();
            let cfg_bg = cfg.clone();
            std::thread::spawn(move || {
                let sess_chk = Arc::clone(&sess_bg);
                let code = execute_smart_maven_pipeline(
                    &cfg_bg,
                    &main_class,
                    &effective_jdk,
                    &tc,
                    &cache_dir,
                    &job_bg,
                    &log_path,
                    force_rebuild,
                    move || sess_chk.state.lock().map(|s| s.stopping).unwrap_or(false),
                );
                wait_job_and_finalize(&sess_bg, &job_bg, &log_path, code);
            });

            std::thread::sleep(Duration::from_millis(120));
            return self.get_project_detail(id);
        }

        // 通用静默命令通道
        let stderr_file = log_file
            .try_clone()
            .map_err(|e| AppError::internal(format!("克隆日志句柄失败: {e}")))?;
        let env = build_process_env(&effective_jdk, &cfg.env_overrides, &tc);

        let mut cmd = Command::new("cmd.exe");
        cmd.raw_arg(format!("/d /s /c \"chcp 65001 >nul && {target_cmd}\""));
        cmd.current_dir(&cfg.work_dir);
        cmd.env_clear();
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.stdout(Stdio::from(log_file));
        cmd.stderr(Stdio::from(stderr_file));
        cmd.stdin(Stdio::null());
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn().map_err(|e| {
            job.terminate_and_close();
            AppError::internal(format!("拉起项目进程失败: {e}"))
        })?;
        if let Err(e) = job.assign_process(child.id()) {
            let _ = child.kill();
            job.terminate_and_close();
            return Err(e);
        }

        let sess = Arc::new(ManagedProjectSession {
            job: Arc::clone(&job),
            log_file_path: log_path.clone(),
            started_at: Instant::now(),
            state: Mutex::new(ProjSessionState {
                clear_offset: 0,
                installing: is_install,
                stopping: false,
                exited: false,
                exit_code: None,
            }),
        });
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned(), Arc::clone(&sess));
        if !is_install {
            self.store.record_launch(id);
        }

        let sess_bg = Arc::clone(&sess);
        let job_bg = Arc::clone(&job);
        std::thread::spawn(move || {
            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            wait_job_and_finalize(&sess_bg, &job_bg, &log_path, code);
        });

        std::thread::sleep(Duration::from_millis(120));
        self.get_project_detail(id)
    }

    pub fn stop_project(&self, id: &str) -> AppResult<()> {
        if self.store.get(id).is_none() {
            return Err(AppError::validation("未找到指定的项目记录"));
        }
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
                return Ok(());
            }
        }
        if let Ok(detail) = self.get_project_detail(id) {
            for pid in detail.runtime.active_pids {
                let _ = self.port_service.kill_by_pid(pid, true, true);
            }
        }
        Ok(())
    }

    pub fn restart_project(&self, id: &str) -> AppResult<ProjectItemVO> {
        self.stop_project(id)?;
        std::thread::sleep(Duration::from_millis(220));
        self.launch_command(id, false, true, false)
    }

    pub fn start_favorite_projects(&self, kill_conflicts: bool) -> AppResult<usize> {
        let favs: Vec<ProjectConfigItem> = self
            .store
            .list()
            .into_iter()
            .filter(|c| c.favorite)
            .collect();
        if favs.is_empty() {
            return Err(AppError::validation(
                "尚未点亮任何星标项目，请先在项目行点亮常用联调服务的星标",
            ));
        }
        let mut started = 0usize;
        let mut first_err = None;
        for c in favs {
            if let Ok(d) = self.get_project_detail(&c.id)
                && matches!(d.runtime.state.as_str(), "RUNNING" | "STARTING" | "INSTALLING")
            {
                continue;
            }
            match self.start_project(&c.id, kill_conflicts) {
                Ok(_) => started += 1,
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
        if started == 0
            && let Some(err) = first_err
        {
            return Err(err);
        }
        Ok(started)
    }

    pub fn start_projects_batch(
        &self,
        ids: &[String],
        kill_conflicts: bool,
    ) -> AppResult<ProjectBatchStartResultVO> {
        let mut uniq = Vec::new();
        let mut seen = HashSet::new();
        for raw in ids {
            let t = raw.trim();
            if !t.is_empty() && seen.insert(t.to_owned()) {
                uniq.push(t.to_owned());
            }
        }
        if uniq.is_empty() {
            return Err(AppError::validation("请至少选择一个要启动的项目"));
        }

        let mut res = ProjectBatchStartResultVO {
            requested_count: uniq.len(),
            ..Default::default()
        };
        for id in uniq {
            let Some(cfg) = self.store.get(&id) else {
                res.failed_count += 1;
                res.errors.push(format!("项目 {id} 不存在或已被移除"));
                continue;
            };
            if let Ok(d) = self.get_project_detail(&id)
                && matches!(d.runtime.state.as_str(), "RUNNING" | "STARTING" | "INSTALLING")
            {
                res.skipped_count += 1;
                res.skipped_ids.push(id);
                continue;
            }
            match self.start_project(&id, kill_conflicts) {
                Ok(_) => {
                    res.started_count += 1;
                    res.started_ids.push(id);
                }
                Err(e) if e.code == CODE_PROJECT_PORT_CONFLICT => {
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

    pub fn stop_projects_batch(&self, ids: &[String]) -> usize {
        let mut seen = HashSet::new();
        let mut stopped = 0usize;
        for raw in ids {
            let id = raw.trim();
            if id.is_empty() || !seen.insert(id.to_owned()) {
                continue;
            }
            if let Ok(d) = self.get_project_detail(id)
                && !matches!(d.runtime.state.as_str(), "RUNNING" | "STARTING" | "INSTALLING")
            {
                continue;
            }
            if self.stop_project(id).is_ok() {
                stopped += 1;
            }
        }
        stopped
    }

    pub fn start_project_group(&self, root_dir: &str, kill_conflicts: bool) -> AppResult<usize> {
        let children = self.store.list_by_root_dir(root_dir);
        if children.is_empty() {
            return Err(AppError::validation("未找到该项目文件夹下的子服务记录"));
        }
        let mut started = 0usize;
        let mut first_err = None;
        for c in children {
            if let Ok(d) = self.get_project_detail(&c.id)
                && matches!(d.runtime.state.as_str(), "RUNNING" | "STARTING" | "INSTALLING")
            {
                continue;
            }
            match self.start_project(&c.id, kill_conflicts) {
                Ok(_) => started += 1,
                Err(e) if first_err.is_none() => first_err = Some(e),
                Err(_) => {}
            }
        }
        if started == 0
            && let Some(err) = first_err
        {
            return Err(err);
        }
        Ok(started)
    }

    pub fn stop_project_group(&self, root_dir: &str) -> usize {
        let children = self.store.list_by_root_dir(root_dir);
        for c in &children {
            let _ = self.stop_project(&c.id);
        }
        children.len()
    }

    pub fn delete_project_group(&self, root_dir: &str) -> usize {
        let children = self.store.list_by_root_dir(root_dir);
        for c in &children {
            let _ = self.delete_project(&c.id);
        }
        children.len()
    }

    pub fn shutdown_all(&self) {
        let active: Vec<Arc<ManagedProjectSession>> = {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain().map(|(_, s)| s).collect()
        };
        for s in active {
            if let Ok(mut st) = s.state.lock() {
                st.stopping = true;
            }
            s.job.terminate_and_close();
        }
    }

    pub fn active_managed_count(&self) -> usize {
        let list: Vec<Arc<ManagedProjectSession>> = self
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

    pub fn export_configs(&self) -> Vec<ProjectConfigItem> {
        self.store.list()
    }

    pub fn import_configs(&self, items: Vec<ProjectConfigItem>) -> AppResult<()> {
        self.store.replace_all(items)
    }

    pub fn get_project_logs(&self, id: &str) -> AppResult<ScriptLogVO> {
        let log_path = self.logs_dir().join(format!("{id}.log"));
        let min_off = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .and_then(|s| s.state.lock().ok().map(|st| st.clear_offset))
            .unwrap_or(0);
        let (lines, _, _) =
            read_clean_project_log_lines(&log_path, min_off, MAX_PROJ_LOG_TAIL_BYTES, MAX_PROJ_LOG_LINES);
        let total = lines.len();
        Ok(ScriptLogVO {
            script_id: id.to_owned(),
            lines,
            total_lines: total,
            source_type: "console".to_owned(),
            source_path: log_path.to_string_lossy().into_owned(),
            hint: "点击「启动项目」后，构建编译进度与服务实时日志将在此滚动展示。".to_owned(),
        })
    }

    pub fn clear_project_logs(&self, id: &str) {
        let log_path = self.logs_dir().join(format!("{id}.log"));
        let sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned();
        if let Some(s) = sess {
            if !s.job.list_active_pids().is_empty()
                && let Ok(meta) = fs::metadata(&log_path)
                && let Ok(mut st) = s.state.lock()
            {
                st.clear_offset = meta.len();
                return;
            }
            if let Ok(mut st) = s.state.lock() {
                st.clear_offset = 0;
            }
        }
        if log_path.is_file() {
            let _ = OpenOptions::new().write(true).truncate(true).open(&log_path);
        }
    }

    pub fn list_projects(&self) -> AppResult<ProjectListResponseVO> {
        let configs = self.store.list();
        let tc = detect_toolchains();
        let all_bindings = self
            .port_service
            .list_runtime_bindings_include_ipv6(false)
            .unwrap_or_default();
        let proc_snap = self.port_service.snapshot_processes_cached();
        let managed_pids = self.collect_all_managed_pids();

        let mut items = Vec::with_capacity(configs.len());
        let mut port_owner_map = BTreeMap::new();
        let mut running_count = 0usize;
        let mut starting_count = 0usize;
        let mut favorite_count = 0usize;
        let mut frontend_count = 0usize;
        let mut backend_count = 0usize;

        for cfg in configs {
            let vo = self.build_project_item_vo(cfg, &tc, &all_bindings, &proc_snap, &managed_pids);
            if vo.favorite {
                favorite_count += 1;
            }
            if vo.category == "frontend" {
                frontend_count += 1;
            } else {
                backend_count += 1;
            }
            match vo.runtime.state.as_str() {
                "RUNNING" => running_count += 1,
                "STARTING" | "INSTALLING" => starting_count += 1,
                _ => {}
            }
            for &lp in &vo.runtime.listening_ports {
                port_owner_map.insert(lp, vo.name.clone());
            }
            items.push(vo);
        }

        items.sort_by(|a, b| b.favorite.cmp(&a.favorite));
        Ok(ProjectListResponseVO {
            total: items.len(),
            running_count,
            starting_count,
            favorite_count,
            frontend_count,
            backend_count,
            port_owner_map,
            toolchains: tc,
            items,
        })
    }

    pub fn get_project_detail(&self, id: &str) -> AppResult<ProjectItemVO> {
        let cfg = self
            .store
            .get(id)
            .ok_or_else(|| AppError::validation("未找到指定的项目记录"))?;
        let tc = detect_toolchains();
        let all_bindings = self
            .port_service
            .list_runtime_bindings_include_ipv6(false)
            .unwrap_or_default();
        let proc_snap = self.port_service.snapshot_processes_cached();
        let managed_pids = self.collect_all_managed_pids();
        Ok(self.build_project_item_vo(cfg, &tc, &all_bindings, &proc_snap, &managed_pids))
    }

    fn collect_all_managed_pids(&self) -> HashSet<u32> {
        let list: Vec<Arc<ManagedProjectSession>> = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        let mut out = HashSet::new();
        for s in list {
            for pid in s.job.list_active_pids() {
                out.insert(pid);
            }
        }
        out
    }

    fn build_project_item_vo(
        &self,
        cfg: ProjectConfigItem,
        tc: &ToolchainSummaryVO,
        all_bindings: &[PortBindingVO],
        proc_snap: &HashMap<u32, BasicProcEntry>,
        managed_pids: &HashSet<u32>,
    ) -> ProjectItemVO {
        let dir_ok = Path::new(&cfg.work_dir).is_dir();
        let expected_ports = merge_ports(&cfg.custom_ports, &cfg.learned_ports);
        let sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cfg.id)
            .cloned();

        let rt = self.evaluate_runtime(
            &cfg,
            tc,
            dir_ok,
            &expected_ports,
            sess.as_ref(),
            all_bindings,
            proc_snap,
            managed_pids,
        );
        if rt.managed && !rt.listening_ports.is_empty() {
            self.store
                .record_learned_ports(&cfg.id, &rt.listening_ports);
        }

        let avail_opts = resolve_available_commands(&cfg, tc);

        ProjectItemVO {
            id: cfg.id,
            name: cfg.name,
            description: cfg.description,
            root_dir: cfg.root_dir,
            work_dir: cfg.work_dir,
            sub_module: cfg.sub_module,
            category: cfg.category,
            language: cfg.language,
            framework: cfg.framework,
            package_manager: cfg.package_manager,
            java_version: cfg.java_version,
            custom_jdk_home: cfg.custom_jdk_home,
            start_command: cfg.start_command,
            install_command: cfg.install_command,
            available_options: avail_opts,
            expected_ports,
            env_overrides: cfg.env_overrides,
            favorite: cfg.favorite,
            jvm_args: cfg.jvm_args,
            spring_profile: cfg.spring_profile,
            launch_count: cfg.launch_count,
            last_launched_at: cfg.last_launched_at,
            dir_exists: dir_ok,
            runtime: rt,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_runtime(
        &self,
        cfg: &ProjectConfigItem,
        tc: &ToolchainSummaryVO,
        dir_ok: bool,
        expected_ports: &[u16],
        sess: Option<&Arc<ManagedProjectSession>>,
        all_bindings: &[PortBindingVO],
        proc_snap: &HashMap<u32, BasicProcEntry>,
        managed_pids: &HashSet<u32>,
    ) -> ProjectRuntimeVO {
        let lang_low = cfg.language.to_ascii_lowercase();
        let deps_ready = if lang_low.contains("node") {
            Path::new(&cfg.work_dir).join("node_modules").is_dir()
                || Path::new(&cfg.root_dir).join("node_modules").is_dir()
        } else if cfg.package_manager == "uv" {
            has_python_venv(Path::new(&cfg.work_dir)) || has_python_venv(Path::new(&cfg.root_dir))
        } else if lang_low.contains("python") {
            let cmd_low = cfg.start_command.to_ascii_lowercase();
            if cmd_low.contains(r".venv\scripts\python.exe")
                || cmd_low.contains(r"venv\scripts\python.exe")
            {
                has_python_venv(Path::new(&cfg.work_dir))
                    || has_python_venv(Path::new(&cfg.root_dir))
            } else {
                true
            }
        } else {
            true
        };

        let eff_jdk = if !cfg.custom_jdk_home.is_empty() {
            cfg.custom_jdk_home.clone()
        } else if cfg.language == "Java" {
            match_best_jdk_home(&cfg.java_version, tc)
        } else {
            String::new()
        };

        let mut rt = ProjectRuntimeVO {
            state: "STOPPED".to_owned(),
            state_label: "未启动".to_owned(),
            deps_installed: deps_ready,
            effective_jdk: eff_jdk.clone(),
            ..Default::default()
        };

        if !dir_ok {
            rt.state = "ERROR".to_owned();
            rt.state_label = "目录不存在".to_owned();
            rt.diagnosis = "项目工作目录不存在或已被移动".to_owned();
            return rt;
        }

        let mut installing = false;
        let mut stopping = false;
        let mut sess_exited = false;
        let mut exit_code = None;
        let mut log_urls = Vec::new();
        let mut last_err = String::new();
        let mut pid_set = BTreeSet::new();

        if let Some(s) = sess {
            let (st_inst, st_stop, st_exit, st_code, st_off) = {
                let st = s.state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    st.installing,
                    st.stopping,
                    st.exited,
                    st.exit_code,
                    st.clear_offset,
                )
            };
            installing = st_inst;
            stopping = st_stop;
            sess_exited = st_exit;
            exit_code = st_code;

            let (_, urls, err_l) =
                read_clean_project_log_lines(&s.log_file_path, st_off, 48 * 1024, 150);
            log_urls = urls;
            last_err = err_l;

            let job_pids = s.job.list_active_pids();
            if !job_pids.is_empty() {
                rt.managed = true;
                rt.uptime_seconds = s.started_at.elapsed().as_secs() as i64;
                for p in job_pids {
                    pid_set.insert(p);
                }
            }
        }

        if pid_set.is_empty() && !installing {
            for p in match_external_project_pids(
                cfg,
                expected_ports,
                all_bindings,
                self.port_service.self_pid(),
                managed_pids,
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

            if installing {
                rt.state = "INSTALLING".to_owned();
                rt.state_label = "安装依赖中".to_owned();
                rt.diagnosis = format!(
                    "正在执行 {} ({}s)，点击日志查看实时进度...",
                    cfg.install_command, rt.uptime_seconds
                );
                return rt;
            }

            let mut listen_set = BTreeSet::new();
            for b in all_bindings {
                if let Some(pid) = b.pid
                    && pid_set.contains(&pid)
                    && b.is_listening
                    && b.protocol == PROTOCOL_TCP
                {
                    listen_set.insert(b.local_port);
                }
            }
            rt.listening_ports = listen_set.into_iter().collect();

            let mut url_seen = HashSet::new();
            for u in log_urls {
                let norm = u.replace("0.0.0.0", "127.0.0.1");
                if url_seen.insert(norm.clone()) {
                    rt.access_urls.push(norm);
                }
            }
            for &lp in &rt.listening_ports {
                let port_tag = format!(":{lp}");
                if !rt.access_urls.iter().any(|u| u.contains(&port_tag)) {
                    rt.access_urls.push(format!("http://localhost:{lp}"));
                }
            }

            if !rt.managed {
                rt.state = "RUNNING".to_owned();
                rt.state_label = "外部运行中".to_owned();
                rt.diagnosis = if let Some(u) = rt.access_urls.first() {
                    format!("外部已启动实例 · 访问地址 {u}（点击重启可接管为静默托管）")
                } else if let Some(&lp) = rt.listening_ports.first() {
                    format!("外部已启动实例 · 监听端口 :{lp}（点击重启可接管为静默托管）")
                } else {
                    "外部已启动关联进程（点击重启可接管为静默托管）".to_owned()
                };
                return rt;
            }

            if !rt.listening_ports.is_empty() || !rt.access_urls.is_empty() {
                rt.state = "RUNNING".to_owned();
                rt.state_label = "运行就绪".to_owned();
                rt.diagnosis = if let Some(u) = rt.access_urls.first() {
                    format!("服务已就绪 · 访问地址 {u}")
                } else {
                    format!("服务运行中 · 监听端口 :{}", rt.listening_ports[0])
                };
                return rt;
            }

            rt.state = "STARTING".to_owned();
            rt.state_label = "编译/启动中".to_owned();
            rt.diagnosis = format!(
                "正在编译并启动项目 ({}s)，等待服务端口绑定监听...",
                rt.uptime_seconds
            );
            return rt;
        }

        if !deps_ready {
            rt.diagnosis = if lang_low.contains("node") {
                format!(
                    "检测到缺少 node_modules，请先点击「装依赖 ({})」",
                    cfg.install_command
                )
            } else if lang_low.contains("python") {
                format!(
                    "检测到缺少 Python 虚拟环境 (.venv)，请先点击「装依赖 ({})」",
                    cfg.install_command
                )
            } else {
                format!(
                    "检测到项目依赖尚未就绪，请先点击「装依赖 ({})」",
                    cfg.install_command
                )
            };
            return rt;
        }

        if sess.is_some() && sess_exited && !stopping && exit_code.is_some_and(|c| c != 0) {
            rt.state = "ERROR".to_owned();
            rt.state_label = "启动失败".to_owned();
            rt.diagnosis = if !last_err.is_empty() {
                format!("异常退出：{last_err}")
            } else {
                format!(
                    "进程非零退出 (退出码 {})，请打开日志排查错误",
                    exit_code.unwrap_or(-1)
                )
            };
            return rt;
        }

        if !expected_ports.is_empty() && cfg.category != "frontend" {
            rt.port_conflicts = match_port_conflicts(expected_ports, all_bindings);
            if let Some(c0) = rt.port_conflicts.first() {
                let pname = c0
                    .process
                    .as_ref()
                    .map(|p| format!("{} (PID {})", p.name, p.pid))
                    .unwrap_or_else(|| "其他进程".to_owned());
                rt.diagnosis = format!("未启动 · 提示：端口 :{} 当前已被 {pname} 占用", c0.local_port);
                return rt;
            }
        }

        rt.diagnosis = if !eff_jdk.is_empty() {
            let jdk_base = Path::new(&eff_jdk)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&eff_jdk);
            format!("就绪 · 已自动绑定 JDK ({jdk_base})")
        } else {
            format!("就绪 · 启动命令：{}", cfg.start_command)
        };
        rt
    }
}

fn wait_job_and_finalize(
    sess: &Arc<ManagedProjectSession>,
    job: &Arc<ManagedJob>,
    log_path: &Path,
    code: i32,
) {
    let mut ticks = 0u32;
    while !job.list_active_pids().is_empty() {
        job.hide_child_console_windows();
        ticks = ticks.wrapping_add(1);
        if ticks.is_multiple_of(20)
            && let Ok(meta) = fs::metadata(log_path)
            && meta.len() > MAX_PROJ_LOG_FILE_BYTES
        {
            truncate_log_tail_if_oversize(log_path, MAX_PROJ_LOG_FILE_BYTES, KEEP_PROJ_LOG_TAIL);
            if let Ok(mut st) = sess.state.lock() {
                st.clear_offset = 0;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }

    let (was_stopping, was_install) = {
        let mut st = sess.state.lock().unwrap_or_else(|e| e.into_inner());
        st.exited = true;
        st.exit_code = Some(code);
        (st.stopping, st.installing)
    };
    if was_stopping {
        sess.append_system_line("<<< 项目服务及全部子进程已停止");
    } else if was_install {
        if code == 0 {
            sess.append_system_line("<<< 依赖安装完成，现在可以点击启动项目");
        } else {
            sess.append_system_line(&format!("<<< 依赖安装异常结束 (退出码: {code})"));
        }
    } else {
        sess.append_system_line(&format!("<<< 项目进程已退出 (退出码: {code})"));
    }
    job.terminate_and_close();
}

fn read_clean_project_log_lines(
    path: &Path,
    min_offset: u64,
    max_bytes: u64,
    max_lines: usize,
) -> (Vec<String>, Vec<String>, String) {
    let Ok(mut f) = File::open(path) else {
        return (Vec::new(), Vec::new(), String::new());
    };
    let Ok(meta) = f.metadata() else {
        return (Vec::new(), Vec::new(), String::new());
    };
    if meta.len() == 0 || min_offset >= meta.len() {
        return (Vec::new(), Vec::new(), String::new());
    }
    let avail = meta.len() - min_offset;
    let (offset, read_len) = if avail > max_bytes {
        (meta.len() - max_bytes, max_bytes)
    } else {
        (min_offset, avail)
    };
    if f.seek(SeekFrom::Start(offset)).is_err() {
        return (Vec::new(), Vec::new(), String::new());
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
    let mut urls = Vec::new();
    let mut last_err = String::new();

    for raw_line in filtered.split(|&b| b == b'\n') {
        let trimmed_cr = raw_line.strip_suffix(&[b'\r']).unwrap_or(raw_line);
        if trimmed_cr.is_empty() {
            continue;
        }
        let decoded = decode_console_bytes(trimmed_cr);
        let cleaned = re_ansi_escape()
            .replace_all(&decoded, "")
            .trim()
            .to_owned();
        if cleaned.is_empty() {
            continue;
        }
        for m in re_log_http_url().find_iter(&cleaned) {
            let u = m.as_str().trim_end_matches(['.', ',', ';', ')']).to_owned();
            urls.push(u);
        }
        let low = cleaned.to_ascii_lowercase();
        if low.contains("error")
            || low.contains("exception")
            || low.contains("failed")
            || cleaned.contains("错误")
        {
            last_err = cleaned.clone();
        }
        lines.push(cleaned);
    }

    if lines.len() > max_lines {
        lines = lines.split_off(lines.len() - max_lines);
    }
    (lines, urls, last_err)
}

fn resolve_available_commands(cfg: &ProjectConfigItem, tc: &ToolchainSummaryVO) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |c: String| {
        let t = c.trim().to_owned();
        if !t.is_empty() && seen.insert(t.clone()) {
            out.push(t);
        }
    };
    add(cfg.start_command.clone());

    let pkg_path = Path::new(&cfg.work_dir).join("package.json");
    if let Ok(raw) = fs::read(&pkg_path)
        && let Ok(pkg) = serde_json::from_slice::<PackageJsonModel>(&raw)
        && !pkg.scripts.is_empty()
    {
        let pm = if !cfg.package_manager.trim().is_empty() {
            cfg.package_manager.trim().to_owned()
        } else {
            detect_node_package_manager(Path::new(&cfg.work_dir), &pkg, tc)
        };
        for k in pkg.scripts.keys() {
            let kl = k.to_ascii_lowercase();
            if kl != "test" && kl != "typecheck" && kl != "lint" && !kl.starts_with("lint:") {
                add(format!("{pm} run {k}"));
            }
        }
    }

    if cfg.package_manager == "maven" {
        let mod_dir = if cfg.sub_module.is_empty() {
            PathBuf::from(&cfg.work_dir)
        } else {
            Path::new(&cfg.work_dir).join(&cfg.sub_module)
        };
        if !cfg.sub_module.is_empty() {
            let inst = format!(
                "mvn -pl {} -am install -Dmaven.test.skip=true -Dspring-boot.repackage.skip=true",
                cfg.sub_module
            );
            add(format!("{inst} && mvn -pl {} spring-boot:run", cfg.sub_module));
        } else {
            add("mvn spring-boot:run".to_owned());
        }
        if let Some(jar) = find_runnable_jar(&mod_dir.join("target")) {
            let rel = jar
                .strip_prefix(&cfg.work_dir)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| jar.to_string_lossy().into_owned());
            add(format!("java -jar \"{rel}\""));
        }
    }

    if cfg.package_manager == "cargo" || cfg.language.eq_ignore_ascii_case("rust") {
        let base = cfg.start_command.trim();
        if base == "cargo run" {
            add("cargo run --release".to_owned());
        } else if let Some(rest) = base.strip_prefix("cargo run --release ") {
            add(format!("cargo run {rest}"));
        } else if base == "cargo run --release" {
            add("cargo run".to_owned());
        } else if let Some(rest) = base.strip_prefix("cargo run ") {
            add(format!("cargo run --release {rest}"));
        }
    }

    if cfg.language.eq_ignore_ascii_case("python") {
        let base = cfg.start_command.trim();
        if base.contains("uvicorn") {
            if base.contains("--reload") {
                add(base.replace(" --reload", "").trim().to_owned());
            } else {
                add(format!("{base} --reload"));
            }
        }
        if let Some(rest) = base.strip_prefix("uv run python ") {
            for venv_rel in [r".venv\Scripts\python.exe", r"venv\Scripts\python.exe"] {
                let vp = Path::new(&cfg.work_dir).join(venv_rel);
                if vp.is_file() {
                    add(format!("\"{}\" {rest}", vp.display()));
                    break;
                }
            }
        }
    }
    out
}

fn has_python_venv(dir: &Path) -> bool {
    [
        r".venv\Scripts\python.exe",
        r"venv\Scripts\python.exe",
        r"env\Scripts\python.exe",
    ]
    .iter()
    .any(|rel| dir.join(rel).is_file())
}

fn extract_cargo_target_exe_stem(cfg: &ProjectConfigItem) -> Option<String> {
    let parts: Vec<&str> = cfg.start_command.split_whitespace().collect();
    for w in parts.windows(2) {
        if w[0] == "--bin" && !w[1].is_empty() {
            return Some(w[1].trim_matches('"').to_ascii_lowercase());
        }
    }
    for w in parts.windows(2) {
        if (w[0] == "-p" || w[0] == "--package") && !w[1].is_empty() {
            return Some(w[1].trim_matches('"').to_ascii_lowercase());
        }
    }
    let trimmed = cfg.name.trim();
    if !trimmed.is_empty() && !trimmed.contains(' ') {
        return Some(trimmed.to_ascii_lowercase());
    }
    None
}

fn match_external_project_pids(
    cfg: &ProjectConfigItem,
    expected_ports: &[u16],
    all_bindings: &[PortBindingVO],
    self_pid: u32,
    managed_pids: &HashSet<u32>,
) -> Vec<u32> {
    let wd_path = Path::new(&cfg.work_dir);
    let has_real_sub_dir = !cfg.sub_module.is_empty() && wd_path.join(&cfg.sub_module).is_dir();
    let mod_dir = if has_real_sub_dir {
        clean_path_str(&wd_path.join(&cfg.sub_module))
    } else {
        clean_path_str(wd_path)
    };
    let mod_low = mod_dir.to_ascii_lowercase();
    let mod_slash = mod_low.replace('\\', "/");
    let wd_low = clean_path_str(wd_path).to_ascii_lowercase();
    let wd_slash = wd_low.replace('\\', "/");
    let port_set: HashSet<u16> = expected_ports.iter().copied().collect();
    let is_cargo = cfg.package_manager == "cargo" || cfg.language.eq_ignore_ascii_case("rust");
    let is_python = cfg.language.eq_ignore_ascii_case("python");
    let cargo_bin_exe = if is_cargo {
        extract_cargo_target_exe_stem(cfg).map(|stem| format!(r"\{stem}.exe"))
    } else {
        None
    };

    let mut matched = HashSet::new();
    for b in all_bindings {
        let Some(pid) = b.pid else {
            continue;
        };
        if !b.is_listening || pid == self_pid || managed_pids.contains(&pid) {
            continue;
        }
        let Some(p) = &b.process else {
            continue;
        };
        if p.is_protected {
            continue;
        }
        let p_cmd = p.cmdline.to_ascii_lowercase();
        let p_exe = p.exe.to_ascii_lowercase();

        if is_cargo && wd_low.len() > 4 {
            let in_cargo_target = p_exe.contains(&format!(r"{wd_low}\target\"));
            if in_cargo_target {
                let exe_matches = cargo_bin_exe
                    .as_deref()
                    .is_some_and(|suffix| p_exe.ends_with(suffix));
                if cfg.sub_module.is_empty() || exe_matches || port_set.contains(&b.local_port) {
                    matched.insert(pid);
                    continue;
                }
            }
        }

        if cfg.sub_module == "python" && is_python && wd_low.len() > 4 {
            let is_py_proc = p_exe.ends_with(r"\python.exe")
                || p_exe.ends_with(r"\pythonw.exe")
                || p_exe.ends_with(r"\uvicorn.exe");
            if is_py_proc
                && (p_cmd.contains(&wd_low) || p_cmd.contains(&wd_slash) || p_exe.contains(&wd_low))
            {
                matched.insert(pid);
            }
            continue;
        }

        if has_real_sub_dir || cfg.sub_module.is_empty() {
            if mod_low.len() > 4
                && (p_cmd.contains(&mod_low)
                    || p_cmd.contains(&mod_slash)
                    || p_exe.contains(&mod_low))
            {
                matched.insert(pid);
                continue;
            }
            if port_set.contains(&b.local_port)
                && cfg.sub_module.is_empty()
                && wd_low.len() > 4
                && (p_cmd.contains(&wd_low)
                    || p_cmd.contains(&wd_slash)
                    || p_exe.contains(&wd_low))
            {
                matched.insert(pid);
            }
        }
    }
    matched.into_iter().collect()
}

fn match_port_conflicts(expected: &[u16], all_bindings: &[PortBindingVO]) -> Vec<PortBindingVO> {
    let set: HashSet<u16> = expected.iter().copied().collect();
    all_bindings
        .iter()
        .filter(|b| b.is_listening && set.contains(&b.local_port))
        .cloned()
        .collect()
}

fn sanitize_ports(ports: &[u16]) -> Vec<u16> {
    let set: BTreeSet<u16> = ports.iter().copied().filter(|&p| p > 0).collect();
    set.into_iter().collect()
}

fn merge_ports(a: &[u16], b: &[u16]) -> Vec<u16> {
    let mut set = BTreeSet::new();
    for &p in a.iter().chain(b.iter()) {
        if p > 0 {
            set.insert(p);
        }
    }
    set.into_iter().collect()
}

fn non_empty_or(s: &str, fallback: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        fallback.to_owned()
    } else {
        t.to_owned()
    }
}
