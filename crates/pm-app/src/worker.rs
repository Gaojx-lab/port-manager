//! 后台并发任务调度器：将所有 Win32 扫描、进程启停、文件解锁、网络纯度评测下沉至后台线程，
//! 通过 `mpsc` + `WM_APP_WORKER_READY` 通知 UI 线程无阻塞刷新。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use pm_core::{
    BatManager, CloseTcpConnectionRequest, FileLockInspectVO, MemoryCleanMode, MemoryCleanReportVO,
    MemoryOverviewVO, PerformanceSnapshotVO, PortDetailVO, PortListResponseVO, PortProbeResultVO,
    PortService, ProcessDeepDetailVO, ProjectInspectResultVO, ProjectListResponseVO,
    ProjectManager, PurityBatchProgressVO, PurityBatchRequest, PurityCheckRequest, PurityConfigVO,
    PurityManager, PurityReportVO, SaveProjectRequest, SavePurityConfigRequest, SaveScriptRequest,
    ScriptListResponseVO, ScriptLogVO, SetProcessEfficiencyRequest, SetProcessPriorityRequest,
    StartupItemVO, SystemProcessListVO, SystemTelemetryVO, UnlockFileRequest, V2RayNInventoryVO,
    WindowsServiceVO, config::PROTOCOL_ALL, sys_memory, sys_perf, sys_processes, sys_services,
    sys_startup, toolchain::refresh_toolchains,
};
use pm_win32::post_worker_ready;
use windows::Win32::Foundation::HWND;

#[derive(Debug)]
pub enum WorkerEvent {
    FullSnapshot {
        ports: PortListResponseVO,
        projects: ProjectListResponseVO,
        scripts: ScriptListResponseVO,
        telemetry: SystemTelemetryVO,
    },
    ProjectsLoaded(ProjectListResponseVO),
    ScriptsLoaded(ScriptListResponseVO),
    TelemetryTick(SystemTelemetryVO),
    PortDetailLoaded(PortDetailVO),
    PortProbeLoaded(PortProbeResultVO),
    FileLockLoaded(FileLockInspectVO),
    LogLoaded {
        is_project: bool,
        id: String,
        log: ScriptLogVO,
    },
    ProjectInspectLoaded(ProjectInspectResultVO),
    ProjectAutoDetectLoaded(ProjectInspectResultVO),
    PurityInventoryLoaded {
        config: PurityConfigVO,
        inventory: V2RayNInventoryVO,
    },
    PurityReportLoaded(PurityReportVO),
    PurityBatchProgress(PurityBatchProgressVO),
    SystemProcessesLoaded(SystemProcessListVO),
    ProcessDeepDetailLoaded(ProcessDeepDetailVO),
    PerformanceLoaded(PerformanceSnapshotVO),
    StartupItemsLoaded(Vec<StartupItemVO>),
    WindowsServicesLoaded(Vec<WindowsServiceVO>),
    MemoryOverviewLoaded(MemoryOverviewVO),
    MemoryCleanDone {
        report: MemoryCleanReportVO,
        overview: MemoryOverviewVO,
    },
    Toast {
        text: String,
        is_error: bool,
        refresh_all: bool,
    },
}

pub struct BackendHub {
    pub port_svc: Arc<PortService>,
    pub bat_mgr: Arc<BatManager>,
    pub proj_mgr: Arc<ProjectManager>,
    pub purity_mgr: Arc<PurityManager>,
    tx: mpsc::Sender<WorkerEvent>,
    hwnd_raw: Arc<AtomicUsize>,
    refresh_in_flight: Arc<AtomicBool>,
    refresh_pending: Arc<AtomicBool>,
    refresh_listen_only: Arc<AtomicBool>,
}

impl BackendHub {
    pub fn new(
        port_svc: Arc<PortService>,
        bat_mgr: Arc<BatManager>,
        proj_mgr: Arc<ProjectManager>,
        purity_mgr: Arc<PurityManager>,
    ) -> (Arc<Self>, mpsc::Receiver<WorkerEvent>) {
        let (tx, rx) = mpsc::channel();
        let hub = Arc::new(Self {
            port_svc,
            bat_mgr,
            proj_mgr,
            purity_mgr,
            tx,
            hwnd_raw: Arc::new(AtomicUsize::new(0)),
            refresh_in_flight: Arc::new(AtomicBool::new(false)),
            refresh_pending: Arc::new(AtomicBool::new(false)),
            refresh_listen_only: Arc::new(AtomicBool::new(true)),
        });
        (hub, rx)
    }

    pub fn bind_hwnd(&self, hwnd: HWND) {
        self.hwnd_raw.store(hwnd.0 as usize, Ordering::Relaxed);
    }

    fn emit(&self, ev: WorkerEvent) {
        let _ = self.tx.send(ev);
        let raw = self.hwnd_raw.load(Ordering::Relaxed);
        if raw != 0 {
            post_worker_ready(HWND(raw as *mut _));
        }
    }

    fn toast(&self, text: impl Into<String>, is_error: bool, refresh_all: bool) {
        self.emit(WorkerEvent::Toast {
            text: text.into(),
            is_error,
            refresh_all,
        });
    }

    fn emit_projects_snapshot(&self) {
        if let Ok(projects) = self.proj_mgr.list_projects() {
            self.emit(WorkerEvent::ProjectsLoaded(projects));
        }
    }

    fn emit_scripts_snapshot(&self) {
        if let Ok(scripts) = self.bat_mgr.list_scripts() {
            self.emit(WorkerEvent::ScriptsLoaded(scripts));
        }
    }

    pub fn spawn_full_refresh(self: &Arc<Self>, listen_only: bool) {
        self.refresh_listen_only
            .store(listen_only, Ordering::Release);
        self.refresh_pending.store(true, Ordering::Release);
        if self.refresh_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let hub = Arc::clone(self);
        std::thread::spawn(move || loop {
            hub.refresh_pending.store(false, Ordering::Release);
            let cur_listen = hub.refresh_listen_only.load(Ordering::Acquire);
            let ports = hub
                .port_svc
                .list_port_bindings(None, "", PROTOCOL_ALL, "ALL", cur_listen)
                .unwrap_or_default();
            let telemetry = ports
                .telemetry
                .clone()
                .unwrap_or_else(|| hub.port_svc.get_system_telemetry());
            let projects = hub.proj_mgr.list_projects().unwrap_or_default();
            let scripts = hub.bat_mgr.list_scripts().unwrap_or_default();
            hub.emit(WorkerEvent::FullSnapshot {
                ports,
                projects,
                scripts,
                telemetry,
            });

            if !hub.refresh_pending.load(Ordering::Acquire) {
                hub.refresh_in_flight.store(false, Ordering::Release);
                if !hub.refresh_pending.load(Ordering::Acquire)
                    || hub.refresh_in_flight.swap(true, Ordering::AcqRel)
                {
                    break;
                }
            }
        });
    }

    pub fn spawn_telemetry_tick(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let tel = hub.port_svc.get_system_telemetry();
            hub.emit(WorkerEvent::TelemetryTick(tel));
        });
    }

    pub fn spawn_port_detail(self: &Arc<Self>, port: u16) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.port_svc.get_port_detail(port) {
            Ok(detail) => hub.emit(WorkerEvent::PortDetailLoaded(detail)),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_probe_port(self: &Arc<Self>, port: u16) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.port_svc.probe_local_port(port) {
            Ok(res) => {
                let msg = res.summary.clone();
                hub.emit(WorkerEvent::PortProbeLoaded(res));
                hub.toast(msg, false, false);
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_kill_port(
        self: &Arc<Self>,
        port: u16,
        listen_only: bool,
        force: bool,
        kill_tree: bool,
    ) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            match hub
                .port_svc
                .kill_by_port(port, PROTOCOL_ALL, listen_only, force, kill_tree)
            {
                Ok(res) => hub.toast(
                    format!("端口 :{port} 已释放，共终止 {} 个关联进程", res.killed_count),
                    false,
                    true,
                ),
                Err(e) => hub.toast(e.message, true, false),
            }
        });
    }

    pub fn spawn_kill_pids(self: &Arc<Self>, pids: Vec<u32>, force: bool, kill_tree: bool) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let res = if pids.len() == 1 {
                hub.port_svc.kill_by_pid(pids[0], force, kill_tree)
            } else {
                hub.port_svc.batch_kill_pids(&pids, force, kill_tree)
            };
            match res {
                Ok(r) => hub.toast(
                    format!("清理完成：共终止 {} 个进程", r.killed_count),
                    false,
                    true,
                ),
                Err(e) => hub.toast(e.message, true, false),
            }
        });
    }

    pub fn spawn_close_tcp(self: &Arc<Self>, req: CloseTcpConnectionRequest) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.port_svc.close_tcp_connection(&req) {
            Ok(()) => hub.toast(
                format!(
                    "已断开 TCP 连接 {}:{} -> {}:{}",
                    req.local_ip, req.local_port, req.remote_ip, req.remote_port
                ),
                false,
                true,
            ),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_set_priority(self: &Arc<Self>, req: SetProcessPriorityRequest) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.port_svc.update_process_priority(&req) {
            Ok(()) => hub.toast(
                format!("已将 PID {} 优先级设为 {}", req.pid, req.priority),
                false,
                true,
            ),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_set_eco(self: &Arc<Self>, req: SetProcessEfficiencyRequest) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            match hub.port_svc.update_process_efficiency_mode(&req) {
                Ok(()) => hub.toast(
                    format!(
                        "PID {} 效率模式 (EcoQoS) {}",
                        req.pid,
                        if req.enable { "已开启" } else { "已关闭" }
                    ),
                    false,
                    true,
                ),
                Err(e) => hub.toast(e.message, true, false),
            }
        });
    }

    pub fn spawn_batch_eco(self: &Arc<Self>, pids: Vec<u32>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let mut ok_n = 0usize;
            for pid in pids {
                if hub
                    .port_svc
                    .update_process_efficiency_mode(&SetProcessEfficiencyRequest {
                        pid,
                        create_time_ns: 0,
                        enable: true,
                    })
                    .is_ok()
                {
                    ok_n += 1;
                }
            }
            hub.toast(format!("已为 {ok_n} 个进程开启效率模式 (EcoQoS)"), false, true);
        });
    }

    pub fn spawn_inspect_file_locks(self: &Arc<Self>, path: String) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.port_svc.inspect_file_locks(&path) {
            Ok(vo) => hub.emit(WorkerEvent::FileLockLoaded(vo)),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_unlock_file(self: &Arc<Self>, req: UnlockFileRequest) {
        let hub = Arc::clone(self);
        let path_back = req.target_path.clone();
        std::thread::spawn(move || match hub.port_svc.unlock_file_locks(&req) {
            Ok(res) => {
                hub.toast(
                    format!("文件解锁完成：共终止 {} 个占用进程", res.killed_count),
                    false,
                    true,
                );
                if !path_back.is_empty()
                    && let Ok(vo) = hub.port_svc.inspect_file_locks(&path_back)
                {
                    hub.emit(WorkerEvent::FileLockLoaded(vo));
                }
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    // ==================== 项目启动器异步任务 ====================

    pub fn spawn_inspect_project_dir(self: &Arc<Self>, dir: String, for_form: bool) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.proj_mgr.inspect_dir(&dir) {
            Ok(res) => {
                if for_form {
                    hub.emit(WorkerEvent::ProjectAutoDetectLoaded(res));
                } else {
                    hub.emit(WorkerEvent::ProjectInspectLoaded(res));
                }
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_save_projects(self: &Arc<Self>, reqs: Vec<SaveProjectRequest>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let mut ok = 0usize;
            let mut last_err = None;
            for req in reqs {
                match hub.proj_mgr.save_project(req) {
                    Ok(_) => ok += 1,
                    Err(e) => last_err = Some(e.message),
                }
            }
            if ok > 0 {
                hub.emit_projects_snapshot();
                hub.toast(format!("已保存/导入 {ok} 个项目配置"), false, true);
            } else if let Some(err) = last_err {
                hub.toast(err, true, false);
            }
        });
    }

    pub fn spawn_project_action(self: &Arc<Self>, kind: ProjectOp) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match kind {
            ProjectOp::Start(id, kill_c) => match hub.proj_mgr.start_project(&id, kill_c) {
                Ok(v) => hub.toast(format!("正在后台启动：{}", v.name), false, true),
                Err(e) if !kill_c && e.code == pm_core::config::CODE_PROJECT_PORT_CONFLICT => {
                    // 自动释放冲突并启动（给出清晰提示）
                    match hub.proj_mgr.start_project(&id, true) {
                        Ok(v) => hub.toast(
                            format!("已自动释放冲突端口并启动：{}", v.name),
                            false,
                            true,
                        ),
                        Err(e2) => hub.toast(e2.message, true, false),
                    }
                }
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::RebuildStart(id) => match hub.proj_mgr.rebuild_start_project(&id, true) {
                Ok(v) => hub.toast(format!("正在强制重编并启动：{}", v.name), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::InstallDeps(id) => match hub.proj_mgr.install_project_deps(&id) {
                Ok(v) => hub.toast(format!("正在后台安装依赖：{}", v.name), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::Stop(id) => match hub.proj_mgr.stop_project(&id) {
                Ok(()) => hub.toast("已停止项目及关联子进程", false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::Restart(id) => match hub.proj_mgr.restart_project(&id) {
                Ok(v) => hub.toast(format!("正在重启项目：{}", v.name), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::ToggleFav(id) => match hub.proj_mgr.toggle_favorite(&id) {
                Ok(v) => {
                    hub.emit_projects_snapshot();
                    hub.toast(
                        if v.favorite {
                            format!("已加入星标联调组合：{}", v.name)
                        } else {
                            "已取消星标".to_owned()
                        },
                        false,
                        true,
                    );
                }
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::Delete(id) => match hub.proj_mgr.delete_project(&id) {
                Ok(()) => {
                    hub.emit_projects_snapshot();
                    hub.toast("已从启动器移除该项目", false, true);
                }
                Err(e) => {
                    hub.emit_projects_snapshot();
                    hub.toast(e.message, true, false);
                }
            },
            ProjectOp::StartFavs => match hub.proj_mgr.start_favorite_projects(true) {
                Ok(n) => hub.toast(format!("已批量启动星标组合 ({n} 项)"), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::StopAll => {
                hub.proj_mgr.shutdown_all();
                hub.toast("已停止全部运行中的项目", false, true);
            }
            ProjectOp::BatchStart(ids) => match hub.proj_mgr.start_projects_batch(&ids, true) {
                Ok(r) => hub.toast(
                    format!(
                        "多选启动完成：已启 {} · 跳过 {} · 失败 {}",
                        r.started_count, r.skipped_count, r.failed_count
                    ),
                    r.failed_count > 0 && r.started_count == 0,
                    true,
                ),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::BatchStop(ids) => {
                let n = hub.proj_mgr.stop_projects_batch(&ids);
                hub.toast(format!("已批量停止 {n} 个项目"), false, true);
            }
            ProjectOp::StartGroup(root) => match hub.proj_mgr.start_project_group(&root, true) {
                Ok(n) => hub.toast(format!("已启动该组 {n} 项服务"), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ProjectOp::StopGroup(root) => {
                let n = hub.proj_mgr.stop_project_group(&root);
                hub.toast(format!("已停止该组 {n} 项服务"), false, true);
            }
            ProjectOp::DeleteGroup(root) => {
                let n = hub.proj_mgr.delete_project_group(&root);
                hub.emit_projects_snapshot();
                hub.toast(format!("已移除项目组及下属 {n} 项服务"), false, true);
            }
            ProjectOp::RefreshToolchains => {
                let _ = refresh_toolchains();
                hub.emit_projects_snapshot();
                hub.toast("已重新扫描本机多语言工具链环境", false, true);
            }
        });
    }

    // ==================== BAT 脚本异步任务 ====================

    pub fn spawn_save_scripts(self: &Arc<Self>, reqs: Vec<SaveScriptRequest>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let mut ok = 0usize;
            let mut last_err = None;
            for req in reqs {
                match hub.bat_mgr.save_script(req) {
                    Ok(_) => ok += 1,
                    Err(e) => last_err = Some(e.message),
                }
            }
            if ok > 0 {
                hub.emit_scripts_snapshot();
                hub.toast(format!("已保存 {ok} 个 BAT 脚本配置"), false, true);
            } else if let Some(err) = last_err {
                hub.toast(err, true, false);
            }
        });
    }

    pub fn spawn_script_action(self: &Arc<Self>, kind: ScriptOp) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match kind {
            ScriptOp::Start(id) => match hub.bat_mgr.start_script(&id, false) {
                Ok(v) => hub.toast(format!("已在后台静默启动：{}", v.name), false, true),
                Err(e) if e.code == pm_core::config::CODE_SCRIPT_PORT_CONFLICT => {
                    match hub.bat_mgr.start_script(&id, true) {
                        Ok(v) => hub.toast(
                            format!("已自动释放冲突端口并启动：{}", v.name),
                            false,
                            true,
                        ),
                        Err(e2) => hub.toast(e2.message, true, false),
                    }
                }
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::Stop(id) => match hub.bat_mgr.stop_script(&id) {
                Ok(()) => hub.toast("已停止脚本及关联子进程", false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::Restart(id) => match hub.bat_mgr.restart_script(&id) {
                Ok(v) => hub.toast(format!("已重启脚本：{}", v.name), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::ToggleAutoStart(id) => match hub.bat_mgr.toggle_auto_start(&id) {
                Ok(v) => {
                    hub.emit_scripts_snapshot();
                    hub.toast(
                        if v.auto_start {
                            format!("已开启自启动模式：{}", v.name)
                        } else {
                            format!("已关闭自启动模式：{}", v.name)
                        },
                        false,
                        true,
                    );
                }
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::MoveOrder(id, dir) => match hub.bat_mgr.move_script_order(&id, dir) {
                Ok(_) => {
                    hub.emit_scripts_snapshot();
                    hub.toast("已调整脚本编排顺序", false, true);
                }
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::Delete(id) => match hub.bat_mgr.delete_script(&id) {
                Ok(()) => {
                    hub.emit_scripts_snapshot();
                    hub.toast("已移除该脚本配置", false, true);
                }
                Err(e) => {
                    hub.emit_scripts_snapshot();
                    hub.toast(e.message, true, false);
                }
            },
            ScriptOp::StartAll => match hub.bat_mgr.start_all_scripts(true) {
                Ok(n) => hub.toast(format!("已按编排顺序启动 {n} 个脚本"), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::StartAutoStarts => match hub.bat_mgr.start_auto_start_scripts(true) {
                Ok(0) => hub.toast("所有已开启自启动的脚本均在运行或暂无自启项", false, true),
                Ok(n) => hub.toast(format!("已启动 {n} 个自启动脚本服务"), false, true),
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::StopAll => {
                hub.bat_mgr.shutdown_all();
                hub.toast("已停止全部托管脚本", false, true);
            }
            ScriptOp::BatchStart(ids) => match hub.bat_mgr.start_scripts_batch(&ids, true) {
                Ok(r) => hub.toast(
                    format!(
                        "多选启动脚本完成：已启 {} · 跳过 {} · 失败 {}",
                        r.started_count, r.skipped_count, r.failed_count
                    ),
                    r.failed_count > 0 && r.started_count == 0,
                    true,
                ),
                Err(e) => hub.toast(e.message, true, false),
            },
            ScriptOp::BatchStop(ids) => {
                let n = hub.bat_mgr.stop_scripts_batch(&ids);
                hub.toast(format!("已批量停止 {n} 个脚本"), false, true);
            }
        });
    }

    /// 应用启动时在后台按编排顺序自动拉起所有开启自启动模式且尚未运行的脚本
    pub fn spawn_auto_start_scripts(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(450));
            match hub.bat_mgr.start_auto_start_scripts(false) {
                Ok(0) => {}
                Ok(n) => hub.toast(
                    format!("自启动模式：已在后台自动启动 {n} 个脚本服务"),
                    false,
                    true,
                ),
                Err(e) => hub.toast(format!("自启动脚本失败：{}", e.message), true, true),
            }
        });
    }

    pub fn spawn_load_logs(self: &Arc<Self>, is_project: bool, id: String) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let res = if is_project {
                hub.proj_mgr.get_project_logs(&id)
            } else {
                hub.bat_mgr.get_script_logs(&id)
            };
            if let Ok(log) = res {
                hub.emit(WorkerEvent::LogLoaded {
                    is_project,
                    id,
                    log,
                });
            }
        });
    }

    // ==================== 代理节点纯度检测与 v2rayN 异步任务 ====================

    pub fn spawn_load_purity_inventory(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let config = hub.purity_mgr.get_config();
            let inventory = hub.purity_mgr.get_v2rayn_inventory();
            hub.emit(WorkerEvent::PurityInventoryLoaded { config, inventory });
        });
    }

    pub fn spawn_save_purity_config(self: &Arc<Self>, req: SavePurityConfigRequest) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.purity_mgr.save_config(req) {
            Ok(config) => {
                let inventory = hub.purity_mgr.get_v2rayn_inventory();
                hub.emit(WorkerEvent::PurityInventoryLoaded { config, inventory });
                hub.toast("纯度检测配置已保存（API Key 已用 Windows DPAPI 加密）", false, false);
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_purity_check(self: &Arc<Self>, req: PurityCheckRequest) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match hub.purity_mgr.run_check(&req) {
            Ok(report) => hub.emit(WorkerEvent::PurityReportLoaded(report)),
            Err(e) => {
                hub.emit(WorkerEvent::PurityReportLoaded(PurityReportVO {
                    grade: "D".into(),
                    verdict: "检测失败".into(),
                    error: e.message.clone(),
                    ..Default::default()
                }));
                hub.toast(e.message, true, false);
            }
        });
    }

    pub fn spawn_purity_batch(self: &Arc<Self>, req: PurityBatchRequest) {
        let hub = Arc::clone(self);
        let hub_cb = Arc::clone(self);
        let cb: Arc<dyn Fn(PurityBatchProgressVO) + Send + Sync> = Arc::new(move |prog| {
            hub_cb.emit(WorkerEvent::PurityBatchProgress(prog));
        });
        if let Err(e) = hub.purity_mgr.start_batch_check(req, cb) {
            hub.toast(e.message, true, false);
        }
    }

    // ==================== 备份恢复异步任务 ====================

    pub fn export_backup_to_file(&self, path: &PathBuf) -> Result<String, String> {
        let payload = pm_state::AppState::build_config_backup(
            self.proj_mgr.export_configs(),
            self.bat_mgr.export_configs(),
        );
        let raw = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        std::fs::write(path, raw).map_err(|e| e.to_string())?;
        Ok(format!("配置备份已导出至：{}", path.display()))
    }

    pub fn import_backup_from_file(&self, path: &PathBuf) -> Result<String, String> {
        let raw = std::fs::read(path).map_err(|e| format!("读取备份文件失败: {e}"))?;
        let payload: pm_core::AppConfigBackupVO =
            serde_json::from_slice(&raw).map_err(|_| "备份文件不是合法的 JSON 格式".to_owned())?;
        let pn = payload.projects.len();
        let sn = payload.scripts.len();
        self.proj_mgr
            .import_configs(payload.projects)
            .map_err(|e| e.message)?;
        self.bat_mgr
            .import_configs(payload.scripts)
            .map_err(|e| e.message)?;
        Ok(format!("已恢复配置备份：项目 {pn} 个 · 脚本 {sn} 个"))
    }

    // ==================== 二期 Velt 五大系统任务管理异步调度 ====================

    pub fn spawn_system_processes(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match sys_processes::list_system_processes(&hub.port_svc) {
            Ok(vo) => hub.emit(WorkerEvent::SystemProcessesLoaded(vo)),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_process_deep_detail(self: &Arc<Self>, pid: u32) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            match sys_processes::inspect_process_deep(&hub.port_svc, pid) {
                Ok(detail) => hub.emit(WorkerEvent::ProcessDeepDetailLoaded(detail)),
                Err(e) => hub.toast(e.message, true, false),
            }
        });
    }

    pub fn spawn_performance_sample(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let snap = sys_perf::sample_performance_snapshot();
            hub.emit(WorkerEvent::PerformanceLoaded(snap));
        });
    }

    pub fn spawn_list_startup(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match sys_startup::list_startup_items() {
            Ok(items) => hub.emit(WorkerEvent::StartupItemsLoaded(items)),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_startup_toggle(self: &Arc<Self>, item: StartupItemVO, enabled: bool) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match sys_startup::set_startup_enabled(&item, enabled) {
            Ok(()) => {
                if let Ok(items) = sys_startup::list_startup_items() {
                    hub.emit(WorkerEvent::StartupItemsLoaded(items));
                }
                hub.toast(
                    format!(
                        "已{}开机启动项：{}",
                        if enabled { "启用" } else { "禁用" },
                        item.name
                    ),
                    false,
                    false,
                );
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_startup_add(self: &Arc<Self>, path: String) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match sys_startup::add_startup_item(&path, None) {
            Ok(name) => {
                if let Ok(items) = sys_startup::list_startup_items() {
                    hub.emit(WorkerEvent::StartupItemsLoaded(items));
                }
                hub.toast(format!("已添加到开机启动项：{name}"), false, false);
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_startup_remove(self: &Arc<Self>, item: StartupItemVO) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match sys_startup::remove_startup_item(&item) {
            Ok(()) => {
                if let Ok(items) = sys_startup::list_startup_items() {
                    hub.emit(WorkerEvent::StartupItemsLoaded(items));
                }
                hub.toast(format!("已移除开机启动项：{}", item.name), false, false);
            }
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_list_services(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || match sys_services::list_windows_services() {
            Ok(items) => hub.emit(WorkerEvent::WindowsServicesLoaded(items)),
            Err(e) => hub.toast(e.message, true, false),
        });
    }

    pub fn spawn_service_op(self: &Arc<Self>, op: ServiceOp) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let res = match op {
                ServiceOp::Start(ref n) => sys_services::start_windows_service(n)
                    .map(|()| format!("已请求启动服务：{n}")),
                ServiceOp::Stop(ref n) => sys_services::stop_windows_service(n)
                    .map(|()| format!("已请求停止服务：{n}")),
                ServiceOp::Restart(ref n) => sys_services::restart_windows_service(n)
                    .map(|()| format!("已重启服务：{n}")),
                ServiceOp::SetStartType(ref n, ref st) => {
                    sys_services::set_windows_service_start_type(n, st)
                        .map(|()| format!("已将服务 {n} 启动类型修改为 {st}"))
                }
            };
            match res {
                Ok(msg) => {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    if let Ok(items) = sys_services::list_windows_services() {
                        hub.emit(WorkerEvent::WindowsServicesLoaded(items));
                    }
                    hub.toast(msg, false, false);
                }
                Err(e) => hub.toast(e.message, true, false),
            }
        });
    }

    pub fn spawn_memory_overview(self: &Arc<Self>) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let ov = sys_memory::query_memory_overview();
            hub.emit(WorkerEvent::MemoryOverviewLoaded(ov));
        });
    }

    pub fn spawn_clean_memory(self: &Arc<Self>, mode: MemoryCleanMode, trigger: &'static str) {
        let hub = Arc::clone(self);
        std::thread::spawn(move || {
            let report = sys_memory::clean_system_memory(mode, trigger);
            let overview = sys_memory::query_memory_overview();
            hub.emit(WorkerEvent::MemoryCleanDone { report, overview });
        });
    }
}

pub enum ServiceOp {
    Start(String),
    Stop(String),
    Restart(String),
    SetStartType(String, String),
}

pub enum ProjectOp {
    Start(String, bool),
    RebuildStart(String),
    InstallDeps(String),
    Stop(String),
    Restart(String),
    ToggleFav(String),
    Delete(String),
    StartFavs,
    StopAll,
    BatchStart(Vec<String>),
    BatchStop(Vec<String>),
    StartGroup(String),
    StopGroup(String),
    DeleteGroup(String),
    RefreshToolchains,
}

pub enum ScriptOp {
    Start(String),
    Stop(String),
    Restart(String),
    ToggleAutoStart(String),
    MoveOrder(String, i32),
    Delete(String),
    StartAll,
    StartAutoStarts,
    StopAll,
    BatchStart(Vec<String>),
    BatchStop(Vec<String>),
}
