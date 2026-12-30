//! 主窗口事件处理器：连接 `pm-win32`、`pm-ui`、`pm-state` 与 `BackendHub`，实现全部交互、快捷键、菜单、托盘与桌面悬浮胶囊。

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use chrono::{Duration as ChronoDuration, Local};
use pm_core::{
    APP_VERSION, CloseTcpConnectionRequest, MemoryCleanMode, PurityBatchRequest,
    PurityCheckRequest, SaveProjectRequest, SavePurityConfigRequest, SaveScriptRequest,
    SetProcessEfficiencyRequest, SetProcessPriorityRequest, UnlockFileRequest,
    sys_reboot::{
        cancel_windows_reboot, format_hhmm, format_target_datetime, next_daily_epoch_secs,
        parse_hhmm, trigger_windows_reboot,
    },
    ui_settings::{load_ui_settings, save_ui_settings},
    win_process::{is_running_as_admin, open_in_explorer, open_url_in_browser, relaunch_as_admin},
};
use pm_state::{
    ActiveOverlay, AppState, CaretMove, InputSlot, KillConfirmState, LogViewerState, NavTab,
    PortDisplayRow, PortSortCol, ProcSortCol, ProjViewMode, ProjectCandidatesState,
    ProjectFormState, PurityMode, PurityTab, RebootModalState, RebootMode, ScriptFormState,
    ThemeId, ThemeMode, parse_env_overrides, parse_ports_csv,
};
use pm_ui::{
    HitCursor, MenuEntry, Painter, PillSnapshot, PmUi, Theme, UiAction, draw_floating_pill,
    draw_popup_menu_surface, hit_test_popup_menu, measure_popup_menu_height,
};
use pm_win32::{
    CursorKind, PillHandler, PopupMenuHandler, TOGGLE_WINDOW_HOTKEY_ID, WindowHandler,
    add_tray_icon, clipboard_get_text, clipboard_set_text, create_pill_window, destroy_pill_window,
    force_close_window, get_pill_pos, hide_window, invalidate_pill, invalidate_window,
    is_window_visible_and_active, minimize_window, pick_folder_dialog, pick_open_file_dialog,
    pick_save_file_dialog, register_default_toggle_hotkey, remove_tray_icon, set_pill_visible,
    set_window_dark_mode, show_and_focus_window, show_popup_menu, toggle_maximize_window,
    unregister_default_toggle_hotkey, update_tray_tooltip,
};
use windows::Win32::Foundation::HWND;

use crate::worker::{BackendHub, ProjectOp, ScriptOp, ServiceOp, WorkerEvent};

const VK_BACK: u16 = 0x08;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_CONTROL: u16 = 0x11;
const VK_ESCAPE: u16 = 0x1B;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_DELETE: u16 = 0x2E;
const VK_F5: u16 = 0x74;
const VK_OEM_COMMA: u16 = 0xBC;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 供悬浮胶囊线程安全读取的共享精简快照
#[derive(Clone)]
struct SharedPillData {
    theme_id: ThemeId,
    theme_mode: ThemeMode,
    snap: PillSnapshot,
    main_hwnd: usize,
    saved_pos: Option<(i32, i32)>,
}

struct PillWindowImpl {
    painter: Painter,
    shared: Arc<Mutex<SharedPillData>>,
}

impl PillHandler for PillWindowImpl {
    fn on_pill_paint(&mut self, hwnd: HWND, dpi: u32) {
        if !self.painter.begin_frame(hwnd, dpi) {
            return;
        }
        let (w, h) = self.painter.logical_size();
        let data = self.shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
        draw_floating_pill(&self.painter, data.theme_id, data.theme_mode, data.snap, w, h);
        self.painter.end_frame();
    }

    fn on_pill_resize(&mut self, _hwnd: HWND, width: u32, height: u32) {
        self.painter.resize(width, height);
    }

    fn on_pill_click(&mut self) {
        let raw = self.shared.lock().map(|d| d.main_hwnd).unwrap_or(0);
        if raw != 0 {
            show_and_focus_window(HWND(raw as *mut _));
        }
    }

    fn on_pill_right_click(&mut self, _hwnd: HWND) {
        let raw = self.shared.lock().map(|d| d.main_hwnd).unwrap_or(0);
        if raw != 0 {
            show_and_focus_window(HWND(raw as *mut _));
        }
    }

    fn on_pill_moved(&mut self, x: i32, y: i32) {
        if let Ok(mut d) = self.shared.lock() {
            d.saved_pos = Some((x, y));
        }
    }
}

struct Direct2DPopupMenu {
    painter: Painter,
    theme: Theme,
    entries: Vec<MenuEntry>,
    width: f32,
    height: f32,
}

impl PopupMenuHandler for Direct2DPopupMenu {
    fn on_menu_paint(&mut self, hwnd: HWND, hover: Option<(f32, f32)>) {
        let dpi = pm_win32::get_window_dpi(hwnd);
        if !self.painter.begin_frame(hwnd, dpi) {
            return;
        }
        draw_popup_menu_surface(
            &self.painter,
            &self.theme,
            &self.entries,
            self.width,
            self.height,
            hover,
        );
        self.painter.end_frame();
    }

    fn on_menu_resize(&mut self, _hwnd: HWND, width: u32, height: u32) {
        self.painter.resize(width, height);
    }

    fn hit_test_command(&self, lx: f32, ly: f32) -> Option<usize> {
        hit_test_popup_menu(&self.entries, lx, ly, self.width)
    }
}

pub struct AppHandler {
    hub: Arc<BackendHub>,
    rx: mpsc::Receiver<WorkerEvent>,
    state: AppState,
    ui: PmUi,
    dpi: u32,
    pill_hwnd: Option<HWND>,
    pill_shared: Arc<Mutex<SharedPillData>>,
    last_refresh_at: Instant,
    last_telemetry_at: Instant,
    last_log_poll_at: Instant,
    last_auto_clean_at: Instant,
    tick_counter: u32,
    allow_force_quit: bool,
}

impl AppHandler {
    pub fn new(hub: Arc<BackendHub>, rx: mpsc::Receiver<WorkerEvent>) -> Result<Self, String> {
        let settings = load_ui_settings();
        let is_admin = is_running_as_admin();
        let self_pid = hub.port_svc.self_pid();
        let state = AppState::from_settings(&settings, self_pid, is_admin);
        let ui = PmUi::new()?;

        let pill_shared = Arc::new(Mutex::new(SharedPillData {
            theme_id: state.theme_id,
            theme_mode: state.theme_mode,
            snap: PillSnapshot::default(),
            main_hwnd: 0,
            saved_pos: settings.pill_x.zip(settings.pill_y),
        }));

        Ok(Self {
            hub,
            rx,
            state,
            ui,
            dpi: 96,
            pill_hwnd: None,
            pill_shared,
            last_refresh_at: Instant::now(),
            last_telemetry_at: Instant::now(),
            last_log_poll_at: Instant::now(),
            last_auto_clean_at: Instant::now(),
            tick_counter: 0,
            allow_force_quit: false,
        })
    }

    fn persist_ui_settings(&self) {
        let pos = self
            .pill_hwnd
            .and_then(get_pill_pos)
            .or_else(|| self.pill_shared.lock().ok().and_then(|d| d.saved_pos));
        let _ = save_ui_settings(&self.state.to_ui_settings(pos));
    }

    fn sync_pill(&mut self, hwnd: HWND) {
        let managed =
            self.hub.proj_mgr.active_managed_count() + self.hub.bat_mgr.active_managed_count();
        if let Ok(mut d) = self.pill_shared.lock() {
            d.theme_id = self.state.theme_id;
            d.theme_mode = self.state.theme_mode;
            d.main_hwnd = hwnd.0 as usize;
            d.snap = PillSnapshot {
                cpu_percent: self.state.telemetry.cpu_percent,
                mem_percent: self.state.telemetry.memory_percent,
                managed_services: managed,
                listening_ports: self.state.ports.listening_count,
            };
        }
        if self.state.floating_pill_enabled {
            if let Some(ph) = self.pill_hwnd {
                set_pill_visible(ph, true);
                invalidate_pill(ph);
            } else if let Ok(painter) = Painter::new() {
                let saved = self.pill_shared.lock().ok().and_then(|d| d.saved_pos);
                let impl_h = PillWindowImpl {
                    painter,
                    shared: Arc::clone(&self.pill_shared),
                };
                self.pill_hwnd = create_pill_window(hwnd, saved, impl_h);
            }
        } else if let Some(ph) = self.pill_hwnd {
            set_pill_visible(ph, false);
        }
    }

    fn update_tray_tip(&self, hwnd: HWND) {
        let managed =
            self.hub.proj_mgr.active_managed_count() + self.hub.bat_mgr.active_managed_count();
        let tip = format!(
            "Porttools v{APP_VERSION} | CPU {:.0}% | 内存 {:.0}% | 托管 {managed}",
            self.state.telemetry.cpu_percent, self.state.telemetry.memory_percent
        );
        update_tray_tooltip(hwnd, &tip);
    }

    fn recount_local_projects(&mut self) {
        let p = &mut self.state.projects;
        p.total = p.items.len();
        p.running_count = p
            .items
            .iter()
            .filter(|i| i.runtime.state == "RUNNING")
            .count();
        p.starting_count = p
            .items
            .iter()
            .filter(|i| matches!(i.runtime.state.as_str(), "STARTING" | "INSTALLING"))
            .count();
        p.favorite_count = p.items.iter().filter(|i| i.favorite).count();
        p.frontend_count = p.items.iter().filter(|i| i.category == "frontend").count();
        p.backend_count = p.total.saturating_sub(p.frontend_count);
    }

    fn trigger_full_refresh(&mut self) {
        self.last_refresh_at = Instant::now();
        self.hub.spawn_full_refresh(self.state.port_listen_only);
    }

    fn drain_worker_events(&mut self, hwnd: HWND) {
        let mut dirty = false;
        while let Ok(ev) = self.rx.try_recv() {
            dirty = true;
            match ev {
                WorkerEvent::FullSnapshot {
                    ports,
                    projects,
                    scripts,
                    telemetry,
                } => {
                    self.state.ports = ports;
                    self.state.projects = projects;
                    self.state.scripts = scripts;
                    self.state.telemetry = telemetry;
                    self.state.busy_label = None;
                    self.sync_pill(hwnd);
                    self.update_tray_tip(hwnd);
                }
                WorkerEvent::ProjectsLoaded(projects) => {
                    self.state.projects = projects;
                    self.state.busy_label = None;
                    self.sync_pill(hwnd);
                    self.update_tray_tip(hwnd);
                }
                WorkerEvent::ScriptsLoaded(scripts) => {
                    self.state.scripts = scripts;
                    self.state.busy_label = None;
                    self.sync_pill(hwnd);
                    self.update_tray_tip(hwnd);
                }
                WorkerEvent::TelemetryTick(tel) => {
                    self.state.telemetry = tel;
                    self.sync_pill(hwnd);
                    self.update_tray_tip(hwnd);
                }
                WorkerEvent::PortDetailLoaded(detail) => {
                    self.state.overlay = ActiveOverlay::PortDetail(detail);
                }
                WorkerEvent::PortProbeLoaded(res) => {
                    self.state.last_probe_result = Some(res);
                }
                WorkerEvent::FileLockLoaded(vo) => {
                    self.state.filelock_busy = false;
                    self.state.filelock_path_input = vo.target_path.clone();
                    self.state.filelock_result = Some(vo);
                }
                WorkerEvent::LogLoaded {
                    is_project,
                    id,
                    log,
                } => {
                    if let ActiveOverlay::LogViewer(ref mut lv) = self.state.overlay
                        && lv.is_project == is_project
                        && lv.item_id == id
                    {
                        lv.log = log;
                    }
                }
                WorkerEvent::ProjectInspectLoaded(res) => {
                    self.state.busy_label = None;
                    let n = res.candidates.len();
                    if n == 1 {
                        let c = &res.candidates[0];
                        self.hub.spawn_save_projects(vec![SaveProjectRequest {
                            id: String::new(),
                            name: c.name.clone(),
                            description: c.description.clone(),
                            root_dir: c.root_dir.clone(),
                            work_dir: c.work_dir.clone(),
                            sub_module: c.sub_module.clone(),
                            category: c.category.clone(),
                            language: c.language.clone(),
                            framework: c.framework.clone(),
                            package_manager: c.package_manager.clone(),
                            java_version: c.java_version.clone(),
                            custom_jdk_home: c.matched_jdk_home.clone(),
                            start_command: c.default_command.clone(),
                            install_command: c.install_command.clone(),
                            custom_ports: c.inferred_ports.clone(),
                            ..Default::default()
                        }]);
                    } else {
                        self.state.overlay =
                            ActiveOverlay::ProjectCandidates(ProjectCandidatesState {
                                selected_dir: res.selected_dir,
                                checked: vec![true; n],
                                candidates: res.candidates,
                            });
                    }
                }
                WorkerEvent::ProjectAutoDetectLoaded(res) => {
                    if let ActiveOverlay::ProjectForm(ref mut pf) = self.state.overlay
                        && let Some(c) = res.candidates.first()
                    {
                        pf.name = c.name.clone();
                        pf.root_dir = c.root_dir.clone();
                        pf.work_dir = c.work_dir.clone();
                        pf.sub_module = c.sub_module.clone();
                        pf.category = c.category.clone();
                        pf.language = c.language.clone();
                        pf.framework = c.framework.clone();
                        pf.package_manager = c.package_manager.clone();
                        pf.java_version = c.java_version.clone();
                        pf.custom_jdk_home = c.matched_jdk_home.clone();
                        pf.start_command = c.default_command.clone();
                        pf.install_command = c.install_command.clone();
                        pf.custom_ports_text = c
                            .inferred_ports
                            .iter()
                            .map(|p| p.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.state.push_toast(
                            format!("已识别项目：{} ({})", c.name, c.framework),
                            false,
                            now_ms(),
                        );
                    }
                }
                WorkerEvent::PurityInventoryLoaded { config, inventory } => {
                    self.state.purity_v2_dir_input = config.v2rayn_dir.clone();
                    if self.state.purity_custom_proxy_input.is_empty() {
                        self.state.purity_custom_proxy_input = config.custom_proxy_url.clone();
                    }
                    self.state.purity_config = config;
                    self.state.purity_inventory = inventory;
                }
                WorkerEvent::PurityReportLoaded(report) => {
                    self.state.purity_checking = false;
                    if !report.node_id.is_empty() {
                        self.state
                            .purity_node_reports
                            .insert(report.node_id.clone(), report.clone());
                    }
                    self.state.purity_history.insert(0, report.clone());
                    self.state.purity_history.truncate(20);
                    self.state.purity_current_report = Some(report);
                    self.state.purity_tab = PurityTab::Report;
                }
                WorkerEvent::PurityBatchProgress(prog) => {
                    if let Some(ref rep) = prog.report
                        && !rep.node_id.is_empty()
                    {
                        self.state
                            .purity_node_reports
                            .insert(rep.node_id.clone(), rep.clone());
                    }
                    if prog.done {
                        self.state.push_toast(
                            format!("批量隔离评测结束：共完成 {} / {}", prog.completed, prog.total),
                            false,
                            now_ms(),
                        );
                    }
                    self.state.purity_batch_progress = Some(prog);
                }
                WorkerEvent::SystemProcessesLoaded(vo) => {
                    self.state.sys_processes = vo;
                }
                WorkerEvent::ProcessDeepDetailLoaded(detail) => {
                    self.state.overlay = ActiveOverlay::ProcessDetail(detail);
                }
                WorkerEvent::PerformanceLoaded(snap) => {
                    self.state.perf = snap;
                }
                WorkerEvent::StartupItemsLoaded(items) => {
                    self.state.startup_items = items;
                }
                WorkerEvent::WindowsServicesLoaded(items) => {
                    self.state.windows_services = items;
                }
                WorkerEvent::MemoryOverviewLoaded(ov) => {
                    self.state.memory_overview = ov;
                }
                WorkerEvent::MemoryCleanDone { report, overview } => {
                    self.state.memory_cleaning = false;
                    self.state.memory_overview = overview;
                    self.state.push_toast(report.message, false, now_ms());
                }
                WorkerEvent::Toast {
                    text,
                    is_error,
                    refresh_all,
                } => {
                    self.state.filelock_busy = false;
                    self.state.busy_label = None;
                    self.state.push_toast(text, is_error, now_ms());
                    if refresh_all {
                        self.trigger_full_refresh();
                    }
                }
            }
        }
        if dirty {
            invalidate_window(hwnd);
        }
    }

    fn show_project_node_menu(&mut self, hwnd: HWND, node_id: &str) {
        let tree = self.state.project_tree();
        let (dir_path, root_dir, is_project, idle_ids, active_ids) =
            if let Some(node) = tree.find_node(node_id) {
                (
                    node.dir_path.clone(),
                    node.root_dir.clone(),
                    node.kind == pm_state::ProjectTreeNodeKind::Project && !node.root_dir.is_empty(),
                    node.idle_ids.clone(),
                    node.active_ids.clone(),
                )
            } else if let Some(g) = self
                .state
                .project_groups()
                .into_iter()
                .find(|g| g.root_dir == node_id)
            {
                let idle: Vec<String> = g
                    .items
                    .iter()
                    .filter(|i| {
                        !matches!(
                            i.runtime.state.as_str(),
                            "RUNNING" | "STARTING" | "INSTALLING"
                        )
                    })
                    .map(|i| i.id.clone())
                    .collect();
                let active: Vec<String> = g
                    .items
                    .iter()
                    .filter(|i| {
                        matches!(
                            i.runtime.state.as_str(),
                            "RUNNING" | "STARTING" | "INSTALLING"
                        )
                    })
                    .map(|i| i.id.clone())
                    .collect();
                (g.root_dir.clone(), g.root_dir, true, idle, active)
            } else {
                return;
            };

        let mut entries = Vec::new();
        let mut actions: Vec<UiAction> = Vec::new();

        if !dir_path.is_empty() {
            entries.push(MenuEntry::item("在资源管理器中打开目录"));
            actions.push(UiAction::ProjOpenExplorer(dir_path.clone()));
            entries.push(MenuEntry::item("复制目录路径"));
            actions.push(UiAction::HomeCopyText("目录路径".into(), dir_path));
        }

        let start_entry = if idle_ids.is_empty() {
            MenuEntry::item("启动未运行服务").disabled().sep()
        } else {
            MenuEntry::item(format!("启动未运行服务 ({})", idle_ids.len())).sep()
        };
        entries.push(start_entry);
        actions.push(UiAction::ProjBatchStartIds(idle_ids));

        let stop_entry = if active_ids.is_empty() {
            MenuEntry::item("停止运行中服务").disabled()
        } else {
            MenuEntry::item(format!("停止运行中服务 ({})", active_ids.len())).danger()
        };
        entries.push(stop_entry);
        actions.push(UiAction::ProjBatchStopIds(active_ids));

        if is_project && !root_dir.is_empty() {
            entries.push(MenuEntry::item("移除整个项目组").danger().sep());
            actions.push(UiAction::ProjDeleteGroup(root_dir));
        }

        let width = 208.0;
        let height = measure_popup_menu_height(&entries);
        let Ok(painter) = Painter::new() else {
            return;
        };
        let theme = Theme::resolve(self.state.theme_id, self.state.theme_mode);
        let menu = Direct2DPopupMenu {
            painter,
            theme,
            entries,
            width,
            height,
        };
        if let Some(idx) = show_popup_menu(hwnd, width, height, false, menu)
            && let Some(act) = actions.into_iter().nth(idx)
        {
            self.handle_action(hwnd, act);
            invalidate_window(hwnd);
        }
    }

    fn show_project_service_menu(&mut self, hwnd: HWND, proj_id: &str) {
        let Some(p) = self
            .state
            .projects
            .items
            .iter()
            .find(|x| x.id == proj_id)
            .cloned()
        else {
            return;
        };

        let mut entries = Vec::new();
        let mut actions: Vec<UiAction> = Vec::new();

        entries.push(MenuEntry::item("查看实时日志"));
        actions.push(UiAction::ProjOpenLogs(p.id.clone()));

        if let Some(url) = p.runtime.access_urls.first() {
            entries.push(MenuEntry::item("在浏览器中访问"));
            actions.push(UiAction::ProjOpenUrl(url.clone()));
        }

        entries.push(MenuEntry::item("打开工作目录").sep());
        actions.push(UiAction::ProjOpenExplorer(p.work_dir.clone()));

        entries.push(MenuEntry::item("编辑项目配置"));
        actions.push(UiAction::ProjOpenEdit(p.id.clone()));

        if !p.install_command.is_empty() {
            entries.push(MenuEntry::item("安装 / 同步依赖"));
            actions.push(UiAction::ProjInstallDeps(p.id.clone()));
        }
        if p.package_manager == "maven" {
            entries.push(MenuEntry::item("强制重编并启动"));
            actions.push(UiAction::ProjRebuildStart(p.id.clone()));
        }

        entries.push(MenuEntry::item("移除此服务").danger().sep());
        actions.push(UiAction::ProjDelete(p.id.clone()));

        let width = 196.0;
        let height = measure_popup_menu_height(&entries);
        let Ok(painter) = Painter::new() else {
            return;
        };
        let theme = Theme::resolve(self.state.theme_id, self.state.theme_mode);
        let menu = Direct2DPopupMenu {
            painter,
            theme,
            entries,
            width,
            height,
        };
        if let Some(idx) = show_popup_menu(hwnd, width, height, false, menu)
            && let Some(act) = actions.into_iter().nth(idx)
        {
            self.handle_action(hwnd, act);
            invalidate_window(hwnd);
        }
    }

    fn show_script_menu(&mut self, hwnd: HWND, script_id: &str) {
        let Some(s) = self
            .state
            .scripts
            .items
            .iter()
            .find(|x| x.id == script_id)
            .cloned()
        else {
            return;
        };

        let mut entries = Vec::new();
        let mut actions: Vec<UiAction> = Vec::new();

        entries.push(MenuEntry::item("查看实时日志"));
        actions.push(UiAction::ScriptOpenLogs(s.id.clone()));

        for (i, u) in s.runtime.access_urls.iter().take(4).enumerate() {
            let lbl = if s.runtime.access_urls.len() == 1 {
                "在浏览器中访问".to_owned()
            } else {
                format!("访问地址 {}：{}", i + 1, u)
            };
            entries.push(MenuEntry::item(lbl));
            actions.push(UiAction::ScriptOpenUrl(u.clone()));
        }
        if let Some(u0) = s.runtime.access_urls.first() {
            entries.push(MenuEntry::item("复制访问地址"));
            actions.push(UiAction::HomeCopyText("访问地址".into(), u0.clone()));
        }

        entries.push(
            MenuEntry::item(if s.auto_start {
                "关闭随软件自启动"
            } else {
                "开启随软件自启动"
            })
            .sep(),
        );
        actions.push(UiAction::ScriptToggleAutoStart(s.id.clone()));

        entries.push(MenuEntry::item("上移编排顺序"));
        actions.push(UiAction::ScriptMoveOrder(s.id.clone(), -1));

        entries.push(MenuEntry::item("下移编排顺序"));
        actions.push(UiAction::ScriptMoveOrder(s.id.clone(), 1));

        let work_dir = if !s.profile.effective_work_dir.is_empty() {
            s.profile.effective_work_dir.clone()
        } else {
            s.path.clone()
        };
        entries.push(MenuEntry::item("打开所在目录").sep());
        actions.push(UiAction::ScriptOpenExplorer(work_dir));

        entries.push(MenuEntry::item("编辑脚本配置"));
        actions.push(UiAction::ScriptOpenEdit(s.id.clone()));

        entries.push(MenuEntry::item("移除此脚本").danger().sep());
        actions.push(UiAction::ScriptDelete(s.id.clone()));

        let width = 224.0;
        let height = measure_popup_menu_height(&entries);
        let Ok(painter) = Painter::new() else {
            return;
        };
        let theme = Theme::resolve(self.state.theme_id, self.state.theme_mode);
        let menu = Direct2DPopupMenu {
            painter,
            theme,
            entries,
            width,
            height,
        };
        if let Some(idx) = show_popup_menu(hwnd, width, height, false, menu)
            && let Some(act) = actions.into_iter().nth(idx)
        {
            self.handle_action(hwnd, act);
            invalidate_window(hwnd);
        }
    }

    fn show_port_context_menu(&mut self, hwnd: HWND, row: &PortDisplayRow) {
        let is_estab_tcp = row.protocol == "TCP" && row.status == "ESTABLISHED" && row.remote_port.is_some();
        let has_pid = row.pid.is_some();
        let eco_lbl = if row.efficiency_mode {
            "关闭效率模式 (EcoQoS)"
        } else {
            "开启效率模式 (EcoQoS)"
        };

        let entries = vec![
            MenuEntry::item("查看端口与进程详情 (Enter)"),
            if is_estab_tcp {
                MenuEntry::item("断开此 TCP 连接 (不断进程)")
            } else {
                MenuEntry::item("断开此 TCP 连接 (需 ESTABLISHED)").disabled()
            },
            MenuEntry::item("一键释放该端口").danger(),
            if has_pid {
                MenuEntry::item("终止该 PID 进程树 (Delete)").danger()
            } else {
                MenuEntry::item("终止该 PID 进程树").disabled()
            },
            MenuEntry::item("优先级 -> 高 (High)").sep(),
            MenuEntry::item("优先级 -> 正常 (Normal)"),
            MenuEntry::item("优先级 -> 较低 (Below Normal)"),
            MenuEntry::item("优先级 -> 低 (Idle)"),
            MenuEntry::item(eco_lbl),
            MenuEntry::item("复制端口号").sep(),
            MenuEntry::item("复制进程 PID"),
            MenuEntry::item("复制完整启动命令行"),
            MenuEntry::item("检测该程序文件占用"),
            MenuEntry::item("在资源管理器中定位文件"),
        ];

        let width = 236.0;
        let height = measure_popup_menu_height(&entries);
        let Ok(painter) = Painter::new() else {
            return;
        };
        let theme = Theme::resolve(self.state.theme_id, self.state.theme_mode);
        let menu = Direct2DPopupMenu {
            painter,
            theme,
            entries,
            width,
            height,
        };

        self.state.freeze_port_order = true;
        let chosen = show_popup_menu(hwnd, width, height, false, menu);
        self.state.freeze_port_order = false;

        let Some(idx) = chosen else {
            return;
        };
        let pid = row.pid.unwrap_or(0);
        match idx {
            0 => self.hub.spawn_port_detail(row.local_port),
            1 if is_estab_tcp => {
                self.hub.spawn_close_tcp(CloseTcpConnectionRequest {
                    local_ip: row.local_ip.clone(),
                    local_port: row.local_port,
                    remote_ip: row.remote_ip.clone(),
                    remote_port: row.remote_port.unwrap_or(0),
                    pid,
                });
            }
            2 => self.open_kill_port_confirm(row.local_port),
            3 if pid > 0 => self.open_kill_pid_confirm(vec![pid], format!("{} (PID {pid})", row.proc_name)),
            4 if pid > 0 => self.hub.spawn_set_priority(SetProcessPriorityRequest {
                pid,
                create_time_ns: row.create_time_ns,
                priority: "high".into(),
            }),
            5 if pid > 0 => self.hub.spawn_set_priority(SetProcessPriorityRequest {
                pid,
                create_time_ns: row.create_time_ns,
                priority: "normal".into(),
            }),
            6 if pid > 0 => self.hub.spawn_set_priority(SetProcessPriorityRequest {
                pid,
                create_time_ns: row.create_time_ns,
                priority: "below_normal".into(),
            }),
            7 if pid > 0 => self.hub.spawn_set_priority(SetProcessPriorityRequest {
                pid,
                create_time_ns: row.create_time_ns,
                priority: "idle".into(),
            }),
            8 if pid > 0 => self.hub.spawn_set_eco(SetProcessEfficiencyRequest {
                pid,
                create_time_ns: row.create_time_ns,
                enable: !row.efficiency_mode,
            }),
            9 => {
                clipboard_set_text(hwnd, &row.local_port.to_string());
                self.state
                    .push_toast(format!("已复制端口 :{}", row.local_port), false, now_ms());
            }
            10 if pid > 0 => {
                clipboard_set_text(hwnd, &pid.to_string());
                self.state
                    .push_toast(format!("已复制 PID {pid}"), false, now_ms());
            }
            11 => {
                let text = if !row.cmdline.is_empty() {
                    row.cmdline.as_str()
                } else {
                    row.exe.as_str()
                };
                clipboard_set_text(hwnd, text);
                self.state.push_toast("已复制启动命令行", false, now_ms());
            }
            12 if !row.exe.is_empty() => {
                self.state.active_tab = NavTab::FileLock;
                self.state.filelock_path_input = row.exe.clone();
                self.state.filelock_busy = true;
                self.hub.spawn_inspect_file_locks(row.exe.clone());
            }
            13 if !row.exe.is_empty() => {
                if let Err(e) = open_in_explorer(&row.exe) {
                    self.state.push_toast(e.message, true, now_ms());
                }
            }
            _ => {}
        }
        invalidate_window(hwnd);
    }

    fn show_tray_menu(&mut self, hwnd: HWND) {
        let managed =
            self.hub.proj_mgr.active_managed_count() + self.hub.bat_mgr.active_managed_count();
        let status_line = format!(
            "CPU {:.0}% · 内存 {:.0}% · 托管 {managed} 个服务",
            self.state.telemetry.cpu_percent, self.state.telemetry.memory_percent
        );
        let entries = vec![
            MenuEntry::item(status_line).disabled(),
            MenuEntry::item("显示 / 隐藏主控制台 (Ctrl+Alt+P)").sep(),
            MenuEntry::item(if self.state.floating_pill_enabled {
                "隐藏桌面悬浮胶囊"
            } else {
                "显示桌面悬浮胶囊"
            }),
            MenuEntry::item("前往：工作台").sep(),
            MenuEntry::item("前往：本地工程"),
            MenuEntry::item("前往：托管脚本"),
            MenuEntry::item("前往：端口监听"),
            MenuEntry::item("前往：活动进程"),
            MenuEntry::item("前往：实时遥测"),
            MenuEntry::item("前往：内存优化"),
            MenuEntry::item("一键轻度释放内存").sep(),
            MenuEntry::item("一键深度优化内存"),
            MenuEntry::item("切换浅色 / 深色外观").sep(),
            MenuEntry::item("停止全部托管服务并退出").danger().sep(),
        ];

        let width = 248.0;
        let height = measure_popup_menu_height(&entries);
        let Ok(painter) = Painter::new() else {
            return;
        };
        let theme = Theme::resolve(self.state.theme_id, self.state.theme_mode);
        let menu = Direct2DPopupMenu {
            painter,
            theme,
            entries,
            width,
            height,
        };

        if let Some(idx) = show_popup_menu(hwnd, width, height, true, menu) {
            match idx {
                1 => {
                    if is_window_visible_and_active(hwnd) {
                        hide_window(hwnd);
                    } else {
                        show_and_focus_window(hwnd);
                    }
                }
                2 => self.handle_action(hwnd, UiAction::ToggleFloatingPill),
                3 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Home));
                    show_and_focus_window(hwnd);
                }
                4 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Projects));
                    show_and_focus_window(hwnd);
                }
                5 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Scripts));
                    show_and_focus_window(hwnd);
                }
                6 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Ports));
                    show_and_focus_window(hwnd);
                }
                7 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Processes));
                    show_and_focus_window(hwnd);
                }
                8 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Performance));
                    show_and_focus_window(hwnd);
                }
                9 => {
                    self.handle_action(hwnd, UiAction::SelectTab(NavTab::Memory));
                    show_and_focus_window(hwnd);
                }
                10 => {
                    self.state.memory_cleaning = true;
                    self.hub.spawn_clean_memory(MemoryCleanMode::Gentle, "托盘");
                }
                11 => {
                    self.state.memory_cleaning = true;
                    self.hub.spawn_clean_memory(MemoryCleanMode::Deep, "托盘");
                }
                12 => self.handle_action(hwnd, UiAction::ToggleThemeMode),
                13 => {
                    self.allow_force_quit = true;
                    force_close_window(hwnd);
                }
                _ => {}
            }
            invalidate_window(hwnd);
        }
    }

    fn open_kill_port_confirm(&mut self, port: u16) {
        self.state.overlay = ActiveOverlay::KillConfirm(KillConfirmState {
            is_port_mode: true,
            port,
            pids: Vec::new(),
            summary: format!("目标端口：:{port}（终止监听该端口的服务端进程）"),
            kill_tree: true,
            force: true,
            listen_only: true,
        });
    }

    fn open_kill_pid_confirm(&mut self, pids: Vec<u32>, summary: String) {
        self.state.overlay = ActiveOverlay::KillConfirm(KillConfirmState {
            is_port_mode: false,
            port: 0,
            pids,
            summary,
            kill_tree: true,
            force: true,
            listen_only: false,
        });
    }

    fn open_log_viewer(&mut self, is_project: bool, id: &str) {
        self.state.log_filter_text.clear();
        if is_project {
            if let Some(p) = self.state.projects.items.iter().find(|x| x.id == id) {
                self.state.overlay = ActiveOverlay::LogViewer(LogViewerState {
                    is_project: true,
                    item_id: p.id.clone(),
                    title: p.name.clone(),
                    subtitle: p.framework.clone(),
                    diagnosis: p.runtime.diagnosis.clone(),
                    work_dir: p.work_dir.clone(),
                    command_or_path: p.start_command.clone(),
                    state_label: p.runtime.state_label.clone(),
                    log: Default::default(),
                    auto_scroll: true,
                    scroll_y: 0.0,
                });
                self.hub.spawn_load_logs(true, id.to_owned());
            }
        } else if let Some(s) = self.state.scripts.items.iter().find(|x| x.id == id) {
            self.state.overlay = ActiveOverlay::LogViewer(LogViewerState {
                is_project: false,
                item_id: s.id.clone(),
                title: s.name.clone(),
                subtitle: s.profile.encoding.clone(),
                diagnosis: s.runtime.diagnosis.clone(),
                work_dir: s.profile.effective_work_dir.clone(),
                command_or_path: s.path.clone(),
                state_label: s.runtime.state_label.clone(),
                log: Default::default(),
                auto_scroll: true,
                scroll_y: 0.0,
            });
            self.hub.spawn_load_logs(false, id.to_owned());
        }
    }

    fn execute_palette_cmd(&mut self, hwnd: HWND, cmd_id: &str) {
        self.state.overlay = ActiveOverlay::None;
        self.state.inputs.blur();
        match cmd_id {
            "nav:home" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Home)),
            "nav:projects" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Projects)),
            "nav:scripts" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Scripts)),
            "nav:ports" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Ports)),
            "nav:processes" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Processes)),
            "nav:performance" => {
                self.handle_action(hwnd, UiAction::SelectTab(NavTab::Performance))
            }
            "nav:startup" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Startup)),
            "nav:services" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Services)),
            "nav:memory" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Memory)),
            "act:clean-mem-gentle" => self.handle_action(hwnd, UiAction::MemoryCleanGentle),
            "act:clean-mem-deep" => self.handle_action(hwnd, UiAction::MemoryCleanDeep),
            "act:reboot-schedule" => self.handle_action(hwnd, UiAction::OpenRebootModal),
            "nav:filelock" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::FileLock)),
            "nav:purity" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Purity)),
            "nav:settings" => self.handle_action(hwnd, UiAction::SelectTab(NavTab::Settings)),
            "act:refresh" => self.handle_action(hwnd, UiAction::RefreshNow),
            "act:toggle-mode" => self.handle_action(hwnd, UiAction::ToggleThemeMode),
            "act:cycle-theme" => {
                let next = match self.state.theme_id {
                    ThemeId::VeltPaper => ThemeId::Fluent,
                    ThemeId::Fluent => ThemeId::Neutral,
                    ThemeId::Neutral => ThemeId::VeltPaper,
                };
                self.handle_action(hwnd, UiAction::SetThemeId(next));
            }
            "act:toggle-pill" => self.handle_action(hwnd, UiAction::ToggleFloatingPill),
            "act:pick-project" => self.handle_action(hwnd, UiAction::ProjPickDir),
            "act:pick-script" => self.handle_action(hwnd, UiAction::ScriptBrowseAdd),
            "act:export-csv" => self.handle_action(hwnd, UiAction::PortExportCsv),
            other if other.starts_with("proj:toggle:") => {
                let id = other.trim_start_matches("proj:toggle:").to_owned();
                let running = self
                    .state
                    .projects
                    .items
                    .iter()
                    .find(|p| p.id == id)
                    .is_some_and(|p| matches!(p.runtime.state.as_str(), "RUNNING" | "STARTING"));
                if running {
                    self.hub.spawn_project_action(ProjectOp::Stop(id));
                } else {
                    self.hub.spawn_project_action(ProjectOp::Start(id, false));
                }
            }
            _ => {}
        }
    }

    fn handle_action(&mut self, hwnd: HWND, action: UiAction) {
        match action {
            UiAction::Noop => {}
            UiAction::WindowMinimize => minimize_window(hwnd),
            UiAction::WindowMaximize => toggle_maximize_window(hwnd),
            UiAction::WindowClose => {
                if !self.on_close_requested(hwnd) {
                    force_close_window(hwnd);
                }
            }
            UiAction::SelectTab(tab) => {
                self.state.active_tab = tab;
                self.state.inputs.blur();
                match tab {
                    NavTab::Processes => self.hub.spawn_system_processes(),
                    NavTab::Performance => self.hub.spawn_performance_sample(),
                    NavTab::Startup => self.hub.spawn_list_startup(),
                    NavTab::Services => self.hub.spawn_list_services(),
                    NavTab::Memory => self.hub.spawn_memory_overview(),
                    NavTab::Purity if !self.state.purity_inventory.detected => {
                        self.hub.spawn_load_purity_inventory();
                    }
                    _ => {}
                }
            }
            UiAction::ToggleSidebar => {
                self.state.sidebar_collapsed = !self.state.sidebar_collapsed;
                self.persist_ui_settings();
            }
            UiAction::ToggleThemeMode => {
                self.state.theme_mode = match self.state.theme_mode {
                    ThemeMode::Dark => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                };
                set_window_dark_mode(hwnd, self.state.theme_mode == ThemeMode::Dark);
                self.sync_pill(hwnd);
                self.persist_ui_settings();
            }
            UiAction::SetThemeId(tid) => {
                self.state.theme_id = tid;
                self.sync_pill(hwnd);
                self.persist_ui_settings();
            }
            UiAction::SetThemeMode(mode) => {
                self.state.theme_mode = mode;
                set_window_dark_mode(hwnd, mode == ThemeMode::Dark);
                self.sync_pill(hwnd);
                self.persist_ui_settings();
            }
            UiAction::ToggleFloatingPill => {
                self.state.floating_pill_enabled = !self.state.floating_pill_enabled;
                self.sync_pill(hwnd);
                self.persist_ui_settings();
            }
            UiAction::SetRefreshInterval(ms) => {
                self.state.refresh_interval_ms = ms;
                self.persist_ui_settings();
            }
            UiAction::OpenCommandPalette => {
                self.state.palette_query.clear();
                self.state.overlay = ActiveOverlay::CommandPalette { selected_idx: 0 };
                self.state.inputs.focus(InputSlot::Palette);
            }
            UiAction::FocusInput(slot) => {
                self.state.inputs.focus(slot);
                self.ui.reset_caret_visible();
            }
            UiAction::ClearInput(slot) => {
                self.state.inputs.focus(slot);
                self.state.edit_focused_slot(|f, s| {
                    s.clear();
                    f.reset();
                });
            }
            UiAction::RefreshNow => {
                self.hub.port_svc.invalidate_cache();
                self.trigger_full_refresh();
                match self.state.active_tab {
                    NavTab::Processes => self.hub.spawn_system_processes(),
                    NavTab::Performance => self.hub.spawn_performance_sample(),
                    NavTab::Startup => self.hub.spawn_list_startup(),
                    NavTab::Services => self.hub.spawn_list_services(),
                    NavTab::Memory => self.hub.spawn_memory_overview(),
                    NavTab::Purity => self.hub.spawn_load_purity_inventory(),
                    _ => {}
                }
                self.state.push_toast("正在刷新实时状态...", false, now_ms());
            }
            UiAction::RequestAdminRelaunch => match relaunch_as_admin() {
                Ok(()) => {
                    self.allow_force_quit = true;
                    force_close_window(hwnd);
                }
                Err(e) => self.state.push_toast(e.message, true, now_ms()),
            },
            UiAction::StagePrimaryAction => match self.state.active_tab {
                NavTab::Home | NavTab::Projects => self.handle_action(hwnd, UiAction::ProjPickDir),
                NavTab::Scripts => self.handle_action(hwnd, UiAction::ScriptBrowseAdd),
                NavTab::Ports => self.handle_action(hwnd, UiAction::PortExportCsv),
                NavTab::Processes => self.handle_action(hwnd, UiAction::MemoryCleanGentle),
                NavTab::Performance => self.hub.spawn_performance_sample(),
                NavTab::Startup => self.handle_action(hwnd, UiAction::StartupAddBrowse),
                NavTab::Services => self.hub.spawn_list_services(),
                NavTab::Memory => self.handle_action(hwnd, UiAction::MemoryCleanDeep),
                NavTab::FileLock => self.handle_action(hwnd, UiAction::FileLockPickFile),
                NavTab::Purity => self.handle_action(hwnd, UiAction::PurityRunCheck),
                NavTab::Settings => self.handle_action(hwnd, UiAction::BackupExport),
            },

            // ==================== 首页排行 ====================
            UiAction::HomeSetCat(c) => self.state.home_cat = c,
            UiAction::HomeToggleSelectProj(id) => {
                if !self.state.home_selected_projs.remove(&id) {
                    self.state.home_selected_projs.insert(id);
                }
            }
            UiAction::HomeSelectIdleProjs => {
                let idle_ids: Vec<String> = self
                    .state
                    .home_project_rank_top10()
                    .into_iter()
                    .filter(|p| !matches!(p.runtime.state.as_str(), "RUNNING" | "STARTING"))
                    .map(|p| p.id.clone())
                    .collect();
                self.state.home_selected_projs = idle_ids.into_iter().collect();
            }
            UiAction::HomeClearProjSel => self.state.home_selected_projs.clear(),
            UiAction::HomeBatchStartProjs => {
                let ids: Vec<String> = self.state.home_selected_projs.drain().collect();
                if !ids.is_empty() {
                    self.hub.spawn_project_action(ProjectOp::BatchStart(ids));
                }
            }
            UiAction::HomeBatchStopProjs => {
                let ids: Vec<String> = self.state.home_selected_projs.drain().collect();
                if !ids.is_empty() {
                    self.hub.spawn_project_action(ProjectOp::BatchStop(ids));
                }
            }
            UiAction::HomeStartFavProjs => self.hub.spawn_project_action(ProjectOp::StartFavs),
            UiAction::HomeStopAllProjs => self.hub.spawn_project_action(ProjectOp::StopAll),
            UiAction::HomeToggleSelectScript(id) => {
                if !self.state.home_selected_scripts.remove(&id) {
                    self.state.home_selected_scripts.insert(id);
                }
            }
            UiAction::HomeSelectIdleScripts => {
                let idle_ids: Vec<String> = self
                    .state
                    .home_script_rank_top3()
                    .into_iter()
                    .filter(|s| !matches!(s.runtime.state.as_str(), "RUNNING" | "STARTING"))
                    .map(|s| s.id.clone())
                    .collect();
                self.state.home_selected_scripts = idle_ids.into_iter().collect();
            }
            UiAction::HomeClearScriptSel => self.state.home_selected_scripts.clear(),
            UiAction::HomeBatchStartScripts => {
                let ids: Vec<String> = self.state.home_selected_scripts.drain().collect();
                if !ids.is_empty() {
                    self.hub.spawn_script_action(ScriptOp::BatchStart(ids));
                }
            }
            UiAction::HomeBatchStopScripts => {
                let ids: Vec<String> = self.state.home_selected_scripts.drain().collect();
                if !ids.is_empty() {
                    self.hub.spawn_script_action(ScriptOp::BatchStop(ids));
                }
            }
            UiAction::HomeCopyText(label, text) => {
                if !text.is_empty() && clipboard_set_text(hwnd, &text) {
                    self.state
                        .push_toast(format!("已复制{label}：{text}"), false, now_ms());
                }
            }

            // ==================== 项目启动器 ====================
            UiAction::ProjSetCat(c) => self.state.proj_cat = c,
            UiAction::ProjSetView(v) => self.state.proj_view = v,
            UiAction::ProjExpandAll => self.state.collapsed_proj_groups.clear(),
            UiAction::ProjCollapseAll => {
                let keys: Vec<String> = match self.state.proj_view {
                    ProjViewMode::Tree => self.state.project_tree().all_folder_ids,
                    ProjViewMode::Flat => self
                        .state
                        .project_groups()
                        .into_iter()
                        .map(|g| g.root_dir)
                        .collect(),
                };
                self.state.collapsed_proj_groups = keys.into_iter().collect();
            }
            UiAction::ProjToggleGroup(root) => {
                if !self.state.collapsed_proj_groups.remove(&root) {
                    self.state.collapsed_proj_groups.insert(root);
                }
            }
            UiAction::ProjStartGroup(root) => {
                self.hub.spawn_project_action(ProjectOp::StartGroup(root))
            }
            UiAction::ProjStopGroup(root) => {
                self.hub.spawn_project_action(ProjectOp::StopGroup(root))
            }
            UiAction::ProjDeleteGroup(root) => {
                let target_norm = pm_state::project_tree::normalize_dir_path(&root);
                self.state.projects.items.retain(|it| {
                    let r = if it.root_dir.is_empty() {
                        &it.work_dir
                    } else {
                        &it.root_dir
                    };
                    let keep = !pm_state::project_tree::normalize_dir_path(r)
                        .eq_ignore_ascii_case(&target_norm);
                    if !keep {
                        self.state.home_selected_projs.remove(&it.id);
                    }
                    keep
                });
                self.recount_local_projects();
                invalidate_window(hwnd);
                self.hub.spawn_project_action(ProjectOp::DeleteGroup(root));
            }
            UiAction::ProjBatchStartIds(ids) => {
                if !ids.is_empty() {
                    self.hub.spawn_project_action(ProjectOp::BatchStart(ids));
                }
            }
            UiAction::ProjBatchStopIds(ids) => {
                if !ids.is_empty() {
                    self.hub.spawn_project_action(ProjectOp::BatchStop(ids));
                }
            }
            UiAction::ProjOpenNodeMenu(node_id) => {
                self.show_project_node_menu(hwnd, &node_id);
            }
            UiAction::ProjOpenServiceMenu(proj_id) => {
                self.show_project_service_menu(hwnd, &proj_id);
            }
            UiAction::ProjSelectService(_) => {}
            UiAction::ProjPickDir => {
                if let Some(dir) =
                    pick_folder_dialog(hwnd, "选择前端或后端项目文件夹（自动识别语言与多模块）")
                {
                    self.state.busy_label = Some("正在扫描识别项目目录...".into());
                    self.hub
                        .spawn_inspect_project_dir(dir.to_string_lossy().into_owned(), false);
                }
            }
            UiAction::ProjOpenManualAdd => {
                self.state.overlay = ActiveOverlay::ProjectForm(ProjectFormState {
                    category: "backend".into(),
                    ..Default::default()
                });
                self.state.inputs.focus(InputSlot::FormField0);
            }
            UiAction::ProjOpenEdit(id) => {
                if let Some(p) = self.state.projects.items.iter().find(|x| x.id == id) {
                    let env_text = p
                        .env_overrides
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join("; ");
                    let ports_text = p
                        .expected_ports
                        .iter()
                        .map(|pt| pt.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.state.overlay = ActiveOverlay::ProjectForm(ProjectFormState {
                        id: p.id.clone(),
                        work_dir: p.work_dir.clone(),
                        root_dir: p.root_dir.clone(),
                        sub_module: p.sub_module.clone(),
                        name: p.name.clone(),
                        category: p.category.clone(),
                        language: p.language.clone(),
                        framework: p.framework.clone(),
                        package_manager: p.package_manager.clone(),
                        java_version: p.java_version.clone(),
                        start_command: p.start_command.clone(),
                        install_command: p.install_command.clone(),
                        custom_jdk_home: p.custom_jdk_home.clone(),
                        custom_ports_text: ports_text,
                        jvm_args: p.jvm_args.clone(),
                        spring_profile: p.spring_profile.clone(),
                        env_text,
                        description: p.description.clone(),
                        favorite: p.favorite,
                    });
                    self.state.inputs.focus(InputSlot::FormField1);
                }
            }
            UiAction::ProjStart(id) => self.hub.spawn_project_action(ProjectOp::Start(id, false)),
            UiAction::ProjRebuildStart(id) => {
                self.hub.spawn_project_action(ProjectOp::RebuildStart(id))
            }
            UiAction::ProjInstallDeps(id) => {
                self.hub.spawn_project_action(ProjectOp::InstallDeps(id))
            }
            UiAction::ProjStop(id) => self.hub.spawn_project_action(ProjectOp::Stop(id)),
            UiAction::ProjRestart(id) => self.hub.spawn_project_action(ProjectOp::Restart(id)),
            UiAction::ProjToggleFav(id) => self.hub.spawn_project_action(ProjectOp::ToggleFav(id)),
            UiAction::ProjDelete(id) => {
                self.state.projects.items.retain(|it| it.id != id);
                self.state.home_selected_projs.remove(&id);
                self.recount_local_projects();
                invalidate_window(hwnd);
                self.hub.spawn_project_action(ProjectOp::Delete(id));
            }
            UiAction::ProjOpenLogs(id) => self.open_log_viewer(true, &id),
            UiAction::ProjOpenUrl(u) | UiAction::ScriptOpenUrl(u) => {
                if let Err(e) = open_url_in_browser(&u) {
                    self.state.push_toast(e.message, true, now_ms());
                }
            }
            UiAction::ProjOpenExplorer(path) | UiAction::ScriptOpenExplorer(path) => {
                if let Err(e) = open_in_explorer(&path) {
                    self.state.push_toast(e.message, true, now_ms());
                }
            }
            UiAction::RefreshToolchains => {
                self.hub.spawn_project_action(ProjectOp::RefreshToolchains)
            }

            // ==================== BAT 脚本工作台 ====================
            UiAction::ScriptSetFilter(f) => self.state.script_filter = f,
            UiAction::ScriptBrowseAdd => {
                let files = pick_open_file_dialog(
                    hwnd,
                    "选择要纳管的 BAT 脚本或快捷方式（支持多选）",
                    &[("Windows 批处理脚本 (*.bat;*.cmd;*.lnk)", "*.bat;*.cmd;*.lnk")],
                    true,
                );
                if !files.is_empty() {
                    let reqs: Vec<SaveScriptRequest> = files
                        .into_iter()
                        .map(|p| SaveScriptRequest {
                            path: p.to_string_lossy().into_owned(),
                            ..Default::default()
                        })
                        .collect();
                    self.hub.spawn_save_scripts(reqs);
                }
            }
            UiAction::ScriptOpenManualAdd => {
                self.state.overlay = ActiveOverlay::ScriptForm(ScriptFormState::default());
                self.state.inputs.focus(InputSlot::FormField0);
            }
            UiAction::ScriptOpenEdit(id) => {
                if let Some(s) = self.state.scripts.items.iter().find(|x| x.id == id) {
                    self.state.overlay = ActiveOverlay::ScriptForm(ScriptFormState {
                        id: s.id.clone(),
                        path: s.path.clone(),
                        name: s.name.clone(),
                        custom_ports_text: s
                            .expected_ports
                            .iter()
                            .map(|p| p.to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                        access_url: s.access_url.clone(),
                        auto_start: s.auto_start,
                        notes: s.notes.clone(),
                    });
                    self.state.inputs.focus(InputSlot::FormField1);
                }
            }
            UiAction::ScriptStartAll => self.hub.spawn_script_action(ScriptOp::StartAll),
            UiAction::ScriptStartAutoStarts => {
                self.hub.spawn_script_action(ScriptOp::StartAutoStarts)
            }
            UiAction::ScriptStopAll => self.hub.spawn_script_action(ScriptOp::StopAll),
            UiAction::ScriptStart(id) => self.hub.spawn_script_action(ScriptOp::Start(id)),
            UiAction::ScriptStop(id) => self.hub.spawn_script_action(ScriptOp::Stop(id)),
            UiAction::ScriptRestart(id) => self.hub.spawn_script_action(ScriptOp::Restart(id)),
            UiAction::ScriptToggleAutoStart(id) => {
                self.hub.spawn_script_action(ScriptOp::ToggleAutoStart(id))
            }
            UiAction::ScriptMoveOrder(id, dir) => {
                self.hub.spawn_script_action(ScriptOp::MoveOrder(id, dir))
            }
            UiAction::ScriptDelete(id) => {
                self.state.scripts.items.retain(|it| it.id != id);
                self.state.home_selected_scripts.remove(&id);
                self.state.scripts.total = self.state.scripts.items.len();
                self.state.scripts.auto_start_count =
                    self.state.scripts.items.iter().filter(|s| s.auto_start).count();
                invalidate_window(hwnd);
                self.hub.spawn_script_action(ScriptOp::Delete(id));
            }
            UiAction::ScriptOpenLogs(id) => self.open_log_viewer(false, &id),
            UiAction::ScriptOpenMenu(id) => self.show_script_menu(hwnd, &id),
            UiAction::ScriptSelect(_) => {}

            // ==================== 端口与进程监控 ====================
            UiAction::PortSetView(v) => {
                self.state.port_view = v;
                self.state.port_page = 1;
            }
            UiAction::PortSetListenOnly(lo) => {
                self.state.port_listen_only = lo;
                self.state.port_page = 1;
                self.trigger_full_refresh();
            }
            UiAction::PortSetProto(p) => {
                self.state.port_proto = p;
                self.state.port_page = 1;
            }
            UiAction::PortCycleStatusFilter => {
                let list = ["ALL", "LISTEN", "UDP_BOUND", "ESTABLISHED", "TIME_WAIT", "CLOSE_WAIT"];
                let pos = list
                    .iter()
                    .position(|&s| s == self.state.port_status_filter)
                    .unwrap_or(0);
                self.state.port_status_filter = list[(pos + 1) % list.len()].to_owned();
                self.state.port_page = 1;
            }
            UiAction::PortSort(col) => {
                if self.state.port_sort_col == col {
                    self.state.port_sort_asc = !self.state.port_sort_asc;
                } else {
                    self.state.port_sort_col = col;
                    self.state.port_sort_asc = !matches!(col, PortSortCol::Cpu | PortSortCol::Memory);
                }
            }
            UiAction::PortPagePrev => {
                self.state.port_page = self.state.port_page.saturating_sub(1).max(1);
            }
            UiAction::PortPageNext => {
                self.state.port_page += 1;
            }
            UiAction::PortSetPageSize(sz) => {
                self.state.port_page_size = sz;
                self.state.port_page = 1;
            }
            UiAction::PortSelectRow(key) => {
                self.state.port_selected_row_key = Some(key);
            }
            UiAction::PortToggleSelectPid(pid) => {
                if !self.state.port_selected_pids.remove(&pid) {
                    self.state.port_selected_pids.insert(pid);
                }
            }
            UiAction::PortToggleSelectAllVisible => {
                let (rows, _, _) = self.state.visible_port_rows_paged();
                let pids: Vec<u32> = rows.into_iter().filter_map(|r| r.pid).collect();
                let all_sel = !pids.is_empty()
                    && pids
                        .iter()
                        .all(|p| self.state.port_selected_pids.contains(p));
                if all_sel {
                    for p in pids {
                        self.state.port_selected_pids.remove(&p);
                    }
                } else {
                    for p in pids {
                        self.state.port_selected_pids.insert(p);
                    }
                }
            }
            UiAction::PortClearBatchSel => self.state.port_selected_pids.clear(),
            UiAction::PortBatchEco => {
                let pids: Vec<u32> = self.state.port_selected_pids.iter().copied().collect();
                if !pids.is_empty() {
                    self.hub.spawn_batch_eco(pids);
                }
            }
            UiAction::PortBatchKill => {
                let pids: Vec<u32> = self.state.port_selected_pids.iter().copied().collect();
                if !pids.is_empty() {
                    let sum = format!("批量终止已勾选的 {} 个进程 PID", pids.len());
                    self.open_kill_pid_confirm(pids, sum);
                }
            }
            UiAction::PortQuickFill(p) => {
                self.state.quick_port_text = p.to_string();
                self.hub.spawn_probe_port(p);
            }
            UiAction::PortToggleFavoriteQuick => {
                if let Ok(p) = self.state.quick_port_text.trim().parse::<u16>()
                    && p > 0
                {
                    if let Some(pos) = self.state.favorite_ports.iter().position(|&x| x == p) {
                        self.state.favorite_ports.remove(pos);
                        self.state
                            .push_toast(format!("已移出常用端口 :{p}"), false, now_ms());
                    } else {
                        self.state.favorite_ports.push(p);
                        self.state
                            .push_toast(format!("已收藏常用端口 :{p}"), false, now_ms());
                    }
                    self.persist_ui_settings();
                }
            }
            UiAction::PortQuickProbe => {
                if let Ok(p) = self.state.quick_port_text.trim().parse::<u16>()
                    && p > 0
                {
                    self.hub.spawn_probe_port(p);
                } else {
                    self.state
                        .push_toast("请输入 1~65535 之间的端口号", true, now_ms());
                }
            }
            UiAction::PortQuickDetail => {
                if let Ok(p) = self.state.quick_port_text.trim().parse::<u16>()
                    && p > 0
                {
                    self.hub.spawn_port_detail(p);
                } else {
                    self.state
                        .push_toast("请输入 1~65535 之间的端口号", true, now_ms());
                }
            }
            UiAction::PortQuickKill => {
                if let Ok(p) = self.state.quick_port_text.trim().parse::<u16>()
                    && p > 0
                {
                    self.open_kill_port_confirm(p);
                } else {
                    self.state
                        .push_toast("请输入 1~65535 之间的端口号", true, now_ms());
                }
            }
            UiAction::PortFilterKeyword(kw) => {
                self.state.port_search = kw;
                self.state.port_page = 1;
            }
            UiAction::PortExportCsv => {
                let default_name = format!("PortManager-Ports-{}.csv", chrono::Local::now().format("%Y%m%d-%H%M"));
                if let Some(path) = pick_save_file_dialog(
                    hwnd,
                    "导出端口与进程 CSV 报表",
                    &default_name,
                    &[("CSV 报表文件 (*.csv)", "*.csv")],
                ) {
                    let csv = self.state.export_ports_csv();
                    match std::fs::write(&path, csv) {
                        Ok(()) => self.state.push_toast(
                            format!("CSV 报表已保存至：{}", path.display()),
                            false,
                            now_ms(),
                        ),
                        Err(e) => self
                            .state
                            .push_toast(format!("导出 CSV 失败: {e}"), true, now_ms()),
                    }
                }
            }
            UiAction::PortOpenDetail(port) => self.hub.spawn_port_detail(port),
            UiAction::PortRequestKillPort(port) => self.open_kill_port_confirm(port),
            UiAction::PortRequestKillPid(pid, name) => {
                self.open_kill_pid_confirm(vec![pid], format!("目标进程：{name} (PID {pid})"));
            }
            UiAction::PortCloseTcp(lip, lp, rip, rp, pid) => {
                self.hub.spawn_close_tcp(CloseTcpConnectionRequest {
                    local_ip: lip,
                    local_port: lp,
                    remote_ip: rip,
                    remote_port: rp,
                    pid,
                });
            }
            UiAction::PortOpenContextMenu(row_key) => {
                let (rows, _, _) = self.state.visible_port_rows_paged();
                if let Some(row) = rows.iter().find(|r| r.row_key == row_key) {
                    self.show_port_context_menu(hwnd, row);
                }
            }

            // ==================== 文件占用解锁 ====================
            UiAction::FileLockPickFile => {
                let files = pick_open_file_dialog(
                    hwnd,
                    "选择要检测占用的文件",
                    &[("所有文件 (*.*)", "*.*")],
                    false,
                );
                if let Some(p) = files.first() {
                    let s = p.to_string_lossy().into_owned();
                    self.state.filelock_path_input = s.clone();
                    self.state.filelock_busy = true;
                    self.hub.spawn_inspect_file_locks(s);
                }
            }
            UiAction::FileLockPickDir => {
                if let Some(dir) = pick_folder_dialog(hwnd, "选择要检测占用进程的文件夹") {
                    let s = dir.to_string_lossy().into_owned();
                    self.state.filelock_path_input = s.clone();
                    self.state.filelock_busy = true;
                    self.hub.spawn_inspect_file_locks(s);
                }
            }
            UiAction::FileLockInspect => {
                let p = self.state.filelock_path_input.trim().to_owned();
                if p.is_empty() {
                    self.state.push_toast("请先输入或选择文件/目录路径", true, now_ms());
                } else {
                    self.state.filelock_busy = true;
                    self.hub.spawn_inspect_file_locks(p);
                }
            }
            UiAction::FileLockUnlockAll => {
                if let Some(ref res) = self.state.filelock_result {
                    self.hub.spawn_unlock_file(UnlockFileRequest {
                        target_path: res.target_path.clone(),
                        pids: Vec::new(),
                        force: true,
                        kill_tree: true,
                    });
                }
            }
            UiAction::FileLockKillPid(pid, name) => {
                self.open_kill_pid_confirm(vec![pid], format!("解除文件占用：{name} (PID {pid})"));
            }
            UiAction::FileLockOpenExplorer => {
                if let Some(ref res) = self.state.filelock_result
                    && let Err(e) = open_in_explorer(&res.target_path)
                {
                    self.state.push_toast(e.message, true, now_ms());
                }
            }

            // ==================== 代理纯度检测与 v2rayN ====================
            UiAction::PuritySetTab(t) => {
                self.state.purity_tab = t;
                if t == PurityTab::V2RayN && !self.state.purity_inventory.detected {
                    self.hub.spawn_load_purity_inventory();
                }
            }
            UiAction::PuritySetMode(m) => self.state.purity_mode = m,
            UiAction::PurityToggleSettings => {
                self.state.purity_show_settings = !self.state.purity_show_settings;
            }
            UiAction::PurityPickV2Dir => {
                if let Some(dir) =
                    pick_folder_dialog(hwnd, "选择 v2rayN 安装目录（包含 guiConfigs 文件夹）")
                {
                    let s = dir.to_string_lossy().into_owned();
                    self.state.purity_v2_dir_input = s.clone();
                    self.hub.spawn_save_purity_config(SavePurityConfigRequest {
                        v2rayn_dir: s,
                        custom_proxy_url: self.state.purity_custom_proxy_input.clone(),
                        ..Default::default()
                    });
                }
            }
            UiAction::PuritySaveConfig => {
                self.hub.spawn_save_purity_config(SavePurityConfigRequest {
                    v2rayn_dir: self.state.purity_v2_dir_input.clone(),
                    abuseipdb_key: self.state.purity_abuse_key_input.clone(),
                    ipqs_key: self.state.purity_ipqs_key_input.clone(),
                    custom_proxy_url: self.state.purity_custom_proxy_input.clone(),
                    ..Default::default()
                });
                self.state.purity_abuse_key_input.clear();
                self.state.purity_ipqs_key_input.clear();
            }
            UiAction::PurityClearKeys => {
                self.hub.spawn_save_purity_config(SavePurityConfigRequest {
                    v2rayn_dir: self.state.purity_v2_dir_input.clone(),
                    clear_abuse_key: true,
                    clear_ipqs_key: true,
                    custom_proxy_url: self.state.purity_custom_proxy_input.clone(),
                    ..Default::default()
                });
            }
            UiAction::PurityRunCheck => {
                self.state.purity_checking = true;
                self.hub.spawn_purity_check(PurityCheckRequest {
                    mode: self.state.purity_mode.as_str().to_owned(),
                    proxy_url: self.state.purity_custom_proxy_input.clone(),
                    v2rayn_node_id: String::new(),
                    skip_services: false,
                    include_direct: self.state.purity_mode != PurityMode::Direct,
                });
            }
            UiAction::PurityCopyReport => {
                if let Some(ref rep) = self.state.purity_current_report {
                    let summary = format!(
                        "【代理节点纯度报告】{}\n评分: {}/100 ({}) - {}\n出口 IPv4: {} | IPv6: {}\n地区: {} ({}) | ASN: {} {}\n网络类型: {} | 属性: {}\nDNS: {}",
                        rep.target_label,
                        rep.score,
                        rep.grade,
                        rep.verdict,
                        rep.exit_ipv4,
                        rep.exit_ipv6,
                        rep.country,
                        rep.country_code,
                        rep.asn,
                        rep.org,
                        rep.network_type_label,
                        rep.native_label,
                        rep.dns_check.summary
                    );
                    clipboard_set_text(hwnd, &summary);
                    self.state.push_toast("纯度检测报告已复制到剪贴板", false, now_ms());
                }
            }
            UiAction::PurityUseDetectedProxy(p) => {
                self.state.purity_mode = PurityMode::Custom;
                self.state.purity_custom_proxy_input = p;
            }
            UiAction::PuritySelectHistory(idx) => {
                if let Some(rep) = self.state.purity_history.get(idx).cloned() {
                    self.state.purity_current_report = Some(rep);
                }
            }
            UiAction::PurityRefreshV2 => self.hub.spawn_load_purity_inventory(),
            UiAction::PurityCycleSubFilter => {
                let mut ids = vec!["ALL".to_owned()];
                for s in &self.state.purity_inventory.subscriptions {
                    ids.push(s.id.clone());
                }
                let pos = ids
                    .iter()
                    .position(|x| x == &self.state.purity_sub_filter)
                    .unwrap_or(0);
                self.state.purity_sub_filter = ids[(pos + 1) % ids.len()].clone();
            }
            UiAction::PurityCycleProtoFilter => {
                let protos = ["ALL", "VLESS", "VMess", "Trojan", "Shadowsocks", "Hysteria2", "TUIC", "AnyTLS"];
                let pos = protos
                    .iter()
                    .position(|&x| x == self.state.purity_proto_filter)
                    .unwrap_or(0);
                self.state.purity_proto_filter = protos[(pos + 1) % protos.len()].to_owned();
            }
            UiAction::PurityToggleSortScore => {
                self.state.purity_sort_by_score = !self.state.purity_sort_by_score;
            }
            UiAction::PurityToggleFastBatch => {
                self.state.purity_fast_batch = !self.state.purity_fast_batch;
            }
            UiAction::PurityToggleSelectAllV2 => {
                let ids: Vec<String> = self
                    .state
                    .filtered_v2rayn_nodes()
                    .into_iter()
                    .filter(|n| n.can_isolate_test)
                    .map(|n| n.index_id.clone())
                    .collect();
                let all_sel = !ids.is_empty()
                    && ids
                        .iter()
                        .all(|id| self.state.purity_selected_nodes.contains(id));
                if all_sel {
                    for id in ids {
                        self.state.purity_selected_nodes.remove(&id);
                    }
                } else {
                    for id in ids {
                        self.state.purity_selected_nodes.insert(id);
                    }
                }
            }
            UiAction::PurityToggleSelectV2Node(id) => {
                if !self.state.purity_selected_nodes.remove(&id) {
                    self.state.purity_selected_nodes.insert(id);
                }
            }
            UiAction::PurityRunV2Node(id) => {
                self.state.purity_checking = true;
                self.hub.spawn_purity_check(PurityCheckRequest {
                    mode: "v2rayn_node".into(),
                    proxy_url: String::new(),
                    v2rayn_node_id: id,
                    skip_services: false,
                    include_direct: false,
                });
            }
            UiAction::PurityStartBatch => {
                let ids: Vec<String> = self.state.purity_selected_nodes.iter().cloned().collect();
                if !ids.is_empty() {
                    self.hub.spawn_purity_batch(PurityBatchRequest {
                        node_ids: ids,
                        concurrency: 3,
                        skip_services: self.state.purity_fast_batch,
                    });
                }
            }
            UiAction::PurityCancelBatch => {
                if let Some(ref prog) = self.state.purity_batch_progress {
                    self.hub.purity_mgr.cancel_batch(&prog.task_id);
                }
            }

            // ==================== 本机定时重启计划 ====================
            UiAction::OpenRebootModal => {
                let default_mode = match self.state.reboot_mode {
                    RebootMode::Daily => RebootMode::Daily,
                    _ => RebootMode::Countdown,
                };
                self.state.overlay = ActiveOverlay::RebootModal(RebootModalState {
                    mode: default_mode,
                    minutes_text: self.state.reboot_last_interval_min.max(1).to_string(),
                    daily_time_text: self.state.reboot_daily_time.clone(),
                });
                self.state.inputs.focus(if default_mode == RebootMode::Daily {
                    InputSlot::FormField1
                } else {
                    InputSlot::FormField0
                });
            }
            UiAction::RebootModalSetMode(is_daily) => {
                if let ActiveOverlay::RebootModal(ref mut rm) = self.state.overlay {
                    rm.mode = if is_daily {
                        RebootMode::Daily
                    } else {
                        RebootMode::Countdown
                    };
                    self.state.inputs.focus(if is_daily {
                        InputSlot::FormField1
                    } else {
                        InputSlot::FormField0
                    });
                }
            }
            UiAction::RebootModalPresetMinutes(mins) => {
                if let ActiveOverlay::RebootModal(ref mut rm) = self.state.overlay {
                    rm.mode = RebootMode::Countdown;
                    rm.minutes_text = mins.to_string();
                    self.state.inputs.focus(InputSlot::FormField0);
                }
            }
            UiAction::RebootModalPresetDaily(hm) => {
                if let ActiveOverlay::RebootModal(ref mut rm) = self.state.overlay {
                    rm.mode = RebootMode::Daily;
                    rm.daily_time_text = hm;
                    self.state.inputs.focus(InputSlot::FormField1);
                }
            }
            UiAction::RebootConfirmSchedule => {
                let rm = match &self.state.overlay {
                    ActiveOverlay::RebootModal(r) => Some(r.clone()),
                    _ => None,
                };
                if let Some(rm) = rm {
                    let now = Local::now();
                    match rm.mode {
                        RebootMode::Daily => {
                            if let Some((hh, mm)) = parse_hhmm(&rm.daily_time_text) {
                                let norm = format_hhmm(hh, mm);
                                let target = next_daily_epoch_secs(
                                    hh,
                                    mm,
                                    now,
                                    self.state.telemetry.host.uptime_seconds,
                                );
                                self.state.reboot_mode = RebootMode::Daily;
                                self.state.reboot_daily_time = norm.clone();
                                self.state.reboot_target_epoch = target;
                                self.state.reboot_warned_60s = false;
                                self.state.reboot_dispatched = false;
                                self.state.overlay = ActiveOverlay::None;
                                self.state.inputs.blur();
                                self.persist_ui_settings();
                                self.state.push_toast(
                                    format!(
                                        "已开启每天 {norm} 定时重启（下次：{}）",
                                        format_target_datetime(target, now)
                                    ),
                                    false,
                                    now_ms(),
                                );
                            } else {
                                self.state.push_toast(
                                    "时间格式无效，请输入 24 小时制 HH:MM（如 04:00）",
                                    true,
                                    now_ms(),
                                );
                            }
                        }
                        _ => match rm.minutes_text.trim().parse::<u32>() {
                            Ok(mins) if (1..=10_080).contains(&mins) => {
                                let target =
                                    (now + ChronoDuration::minutes(mins as i64)).timestamp();
                                self.state.reboot_mode = RebootMode::Countdown;
                                self.state.reboot_last_interval_min = mins;
                                self.state.reboot_target_epoch = target;
                                self.state.reboot_warned_60s = false;
                                self.state.reboot_dispatched = false;
                                self.state.overlay = ActiveOverlay::None;
                                self.state.inputs.blur();
                                self.persist_ui_settings();
                                self.state.push_toast(
                                    format!(
                                        "已开启倒计时重启：{} 分钟后（预计 {}）",
                                        mins,
                                        format_target_datetime(target, now)
                                    ),
                                    false,
                                    now_ms(),
                                );
                            }
                            _ => {
                                self.state.push_toast(
                                    "倒计时分钟数需在 1 ~ 10080 分钟之间",
                                    true,
                                    now_ms(),
                                );
                            }
                        },
                    }
                }
            }
            UiAction::RebootCancelSchedule => {
                self.state.reboot_mode = RebootMode::Off;
                self.state.reboot_target_epoch = 0;
                self.state.reboot_warned_60s = false;
                self.state.reboot_dispatched = false;
                self.persist_ui_settings();
                let sys_aborted = cancel_windows_reboot();
                self.state.push_toast(
                    if sys_aborted {
                        "已取消本机定时重启计划并撤回系统重启倒计时"
                    } else {
                        "已取消本机定时重启计划"
                    },
                    false,
                    now_ms(),
                );
            }

            // ==================== 备份导出与导入 ====================
            UiAction::BackupExport => {
                let default_name = format!(
                    "PortManager-Backup-{}.json",
                    chrono::Local::now().format("%Y%m%d-%H%M")
                );
                if let Some(path) = pick_save_file_dialog(
                    hwnd,
                    "导出开发服务控制台配置备份",
                    &default_name,
                    &[("JSON 备份文件 (*.json)", "*.json")],
                ) {
                    match self.hub.export_backup_to_file(&path) {
                        Ok(msg) => self.state.push_toast(msg, false, now_ms()),
                        Err(e) => self.state.push_toast(e, true, now_ms()),
                    }
                }
            }
            UiAction::BackupImport => {
                let files = pick_open_file_dialog(
                    hwnd,
                    "选择要恢复的 PortManager JSON 备份文件",
                    &[("JSON 备份文件 (*.json)", "*.json")],
                    false,
                );
                if let Some(path) = files.first() {
                    match self.hub.import_backup_from_file(path) {
                        Ok(msg) => {
                            self.state.push_toast(msg, false, now_ms());
                            self.trigger_full_refresh();
                        }
                        Err(e) => self.state.push_toast(e, true, now_ms()),
                    }
                }
            }

            // ==================== 浮层与模态框动作 ====================
            UiAction::CloseOverlay => {
                self.state.overlay = ActiveOverlay::None;
                self.state.inputs.blur();
            }
            UiAction::PaletteExecute(cmd_id) => self.execute_palette_cmd(hwnd, &cmd_id),
            UiAction::KillToggleTree => {
                if let ActiveOverlay::KillConfirm(ref mut kc) = self.state.overlay {
                    kc.kill_tree = !kc.kill_tree;
                }
            }
            UiAction::KillToggleForce => {
                if let ActiveOverlay::KillConfirm(ref mut kc) = self.state.overlay {
                    kc.force = !kc.force;
                }
            }
            UiAction::KillToggleListenOnly => {
                if let ActiveOverlay::KillConfirm(ref mut kc) = self.state.overlay {
                    kc.listen_only = !kc.listen_only;
                }
            }
            UiAction::KillConfirmExecute => {
                let overlay = std::mem::replace(&mut self.state.overlay, ActiveOverlay::None);
                if let ActiveOverlay::KillConfirm(kc) = overlay {
                    if kc.is_port_mode {
                        self.hub
                            .spawn_kill_port(kc.port, kc.listen_only, kc.force, kc.kill_tree);
                    } else {
                        self.state.port_selected_pids.clear();
                        self.hub.spawn_kill_pids(kc.pids, kc.force, kc.kill_tree);
                    }
                }
            }
            UiAction::LogToggleAutoScroll => {
                if let ActiveOverlay::LogViewer(ref mut lv) = self.state.overlay {
                    lv.auto_scroll = !lv.auto_scroll;
                }
            }
            UiAction::LogCopy => {
                if let ActiveOverlay::LogViewer(ref lv) = self.state.overlay {
                    clipboard_set_text(hwnd, &lv.log.lines.join("\r\n"));
                    self.state.push_toast("日志内容已复制到剪贴板", false, now_ms());
                }
            }
            UiAction::LogClear => {
                if let ActiveOverlay::LogViewer(ref mut lv) = self.state.overlay {
                    if lv.is_project {
                        self.hub.proj_mgr.clear_project_logs(&lv.item_id);
                    } else {
                        self.hub.bat_mgr.clear_script_logs(&lv.item_id);
                    }
                    lv.log.lines.clear();
                    self.state.push_toast("日志已清空", false, now_ms());
                }
            }
            UiAction::CandidatesToggle(idx) => {
                if let ActiveOverlay::ProjectCandidates(ref mut pc) = self.state.overlay
                    && let Some(b) = pc.checked.get_mut(idx)
                {
                    *b = !*b;
                }
            }
            UiAction::CandidatesSelectAll => {
                if let ActiveOverlay::ProjectCandidates(ref mut pc) = self.state.overlay {
                    pc.checked.fill(true);
                }
            }
            UiAction::CandidatesSelectNone => {
                if let ActiveOverlay::ProjectCandidates(ref mut pc) = self.state.overlay {
                    pc.checked.fill(false);
                }
            }
            UiAction::CandidatesImport => {
                let overlay = std::mem::replace(&mut self.state.overlay, ActiveOverlay::None);
                if let ActiveOverlay::ProjectCandidates(pc) = overlay {
                    let reqs: Vec<SaveProjectRequest> = pc
                        .candidates
                        .into_iter()
                        .enumerate()
                        .filter(|(i, _)| pc.checked.get(*i).copied().unwrap_or(false))
                        .map(|(_, c)| SaveProjectRequest {
                            name: c.name,
                            description: c.description,
                            root_dir: c.root_dir,
                            work_dir: c.work_dir,
                            sub_module: c.sub_module,
                            category: c.category,
                            language: c.language,
                            framework: c.framework,
                            package_manager: c.package_manager,
                            java_version: c.java_version,
                            custom_jdk_home: c.matched_jdk_home,
                            start_command: c.default_command,
                            install_command: c.install_command,
                            custom_ports: c.inferred_ports,
                            ..Default::default()
                        })
                        .collect();
                    if !reqs.is_empty() {
                        self.hub.spawn_save_projects(reqs);
                    }
                }
            }
            UiAction::FormSetProjCategory(cat) => {
                if let ActiveOverlay::ProjectForm(ref mut pf) = self.state.overlay {
                    pf.category = cat;
                }
            }
            UiAction::FormAutoDetectDir => {
                if let ActiveOverlay::ProjectForm(ref pf) = self.state.overlay {
                    let d = pf.work_dir.trim().to_owned();
                    if !d.is_empty() {
                        self.hub.spawn_inspect_project_dir(d, true);
                    }
                }
            }
            UiAction::FormSetJvmPreset(preset) => {
                if let ActiveOverlay::ProjectForm(ref mut pf) = self.state.overlay {
                    pf.jvm_args = preset;
                }
            }
            UiAction::FormBrowseScriptPath => {
                let files = pick_open_file_dialog(
                    hwnd,
                    "选择 BAT 脚本或快捷方式",
                    &[("Windows 批处理脚本 (*.bat;*.cmd;*.lnk)", "*.bat;*.cmd;*.lnk")],
                    false,
                );
                if let Some(p) = files.first()
                    && let ActiveOverlay::ScriptForm(ref mut sf) = self.state.overlay
                {
                    sf.path = p.to_string_lossy().into_owned();
                }
            }
            UiAction::FormSaveProject => {
                let overlay = std::mem::replace(&mut self.state.overlay, ActiveOverlay::None);
                if let ActiveOverlay::ProjectForm(pf) = overlay {
                    let env_norm = pf.env_text.replace(';', "\n");
                    self.hub.spawn_save_projects(vec![SaveProjectRequest {
                        id: pf.id,
                        name: pf.name,
                        description: pf.description,
                        root_dir: pf.root_dir,
                        work_dir: pf.work_dir,
                        sub_module: pf.sub_module,
                        category: pf.category,
                        language: pf.language,
                        framework: pf.framework,
                        package_manager: pf.package_manager,
                        java_version: pf.java_version,
                        custom_jdk_home: pf.custom_jdk_home,
                        start_command: pf.start_command,
                        install_command: pf.install_command,
                        custom_ports: parse_ports_csv(&pf.custom_ports_text),
                        env_overrides: parse_env_overrides(&env_norm),
                        favorite: pf.favorite,
                        jvm_args: pf.jvm_args,
                        spring_profile: pf.spring_profile,
                    }]);
                }
                self.state.inputs.blur();
            }
            UiAction::FormToggleScriptAutoStart => {
                if let ActiveOverlay::ScriptForm(ref mut sf) = self.state.overlay {
                    sf.auto_start = !sf.auto_start;
                }
            }
            UiAction::FormSaveScript => {
                let overlay = std::mem::replace(&mut self.state.overlay, ActiveOverlay::None);
                if let ActiveOverlay::ScriptForm(sf) = overlay {
                    self.hub.spawn_save_scripts(vec![SaveScriptRequest {
                        id: sf.id,
                        name: sf.name,
                        path: sf.path,
                        custom_ports: parse_ports_csv(&sf.custom_ports_text),
                        access_url: sf.access_url,
                        auto_start: sf.auto_start,
                        notes: sf.notes,
                    }]);
                }
                self.state.inputs.blur();
            }
            UiAction::CloseGuardHideBg => {
                self.state.overlay = ActiveOverlay::None;
                hide_window(hwnd);
            }
            UiAction::CloseGuardMinimize => {
                self.state.overlay = ActiveOverlay::None;
                minimize_window(hwnd);
            }
            UiAction::CloseGuardQuitAll => {
                self.state.overlay = ActiveOverlay::None;
                self.allow_force_quit = true;
                force_close_window(hwnd);
            }

            // ==================== 二期 Velt 进程管理 ====================
            UiAction::ProcSetView(v) => self.state.proc_view = v,
            UiAction::ProcSetCat(c) => self.state.proc_cat = c,
            UiAction::ProcSort(col) => {
                if self.state.proc_sort_col == col {
                    self.state.proc_sort_asc = !self.state.proc_sort_asc;
                } else {
                    self.state.proc_sort_col = col;
                    self.state.proc_sort_asc = matches!(col, ProcSortCol::Name | ProcSortCol::Pid);
                }
            }
            UiAction::ProcToggleGroup(key) => {
                if !self.state.proc_expanded_groups.remove(&key) {
                    self.state.proc_expanded_groups.insert(key);
                }
            }
            UiAction::ProcSelectPid(pid) => self.state.proc_selected_pid = Some(pid),
            UiAction::ProcOpenDetail(pid) => self.hub.spawn_process_deep_detail(pid),
            UiAction::ProcKillPid(pid, name) => {
                self.open_kill_pid_confirm(vec![pid], format!("结束进程树：{name} (PID {pid})"));
            }
            UiAction::ProcSetPriority(pid, ct_ns, prio) => {
                self.hub.spawn_set_priority(SetProcessPriorityRequest {
                    pid,
                    create_time_ns: ct_ns,
                    priority: prio,
                });
                self.hub.spawn_system_processes();
            }
            UiAction::ProcToggleEco(pid, ct_ns, enable) => {
                self.hub.spawn_set_eco(SetProcessEfficiencyRequest {
                    pid,
                    create_time_ns: ct_ns,
                    enable,
                });
                self.hub.spawn_system_processes();
            }
            UiAction::ProcOpenExplorer(path) => {
                if let Err(e) = open_in_explorer(&path) {
                    self.state.push_toast(e.message, true, now_ms());
                }
            }

            // ==================== 二期 Velt 性能监控 ====================
            UiAction::PerfSetSubTab(sub) => {
                self.state.perf_sub_tab = sub;
                self.hub.spawn_performance_sample();
            }

            // ==================== 二期 Velt 开机启动项 ====================
            UiAction::StartupAddBrowse => {
                let files = pick_open_file_dialog(
                    hwnd,
                    "选择要添加到开机自启的程序或脚本",
                    &[("可执行程序或脚本 (*.exe;*.bat;*.cmd;*.lnk)", "*.exe;*.bat;*.cmd;*.lnk")],
                    false,
                );
                if let Some(p) = files.first() {
                    self.hub.spawn_startup_add(p.to_string_lossy().into_owned());
                }
            }
            UiAction::StartupToggleEnabled(id, enabled) => {
                if let Some(item) = self.state.startup_items.iter().find(|x| x.id == id).cloned() {
                    self.hub.spawn_startup_toggle(item, enabled);
                }
            }
            UiAction::StartupRemove(id) => {
                if let Some(item) = self.state.startup_items.iter().find(|x| x.id == id).cloned() {
                    self.hub.spawn_startup_remove(item);
                }
            }
            UiAction::StartupOpenExplorer(cmd) => {
                let raw = cmd.trim();
                let exe_path = if let Some(rest) = raw.strip_prefix('"') {
                    rest.split('"').next().unwrap_or(raw)
                } else {
                    raw.split_whitespace().next().unwrap_or(raw)
                };
                if let Err(e) = open_in_explorer(exe_path) {
                    self.state.push_toast(e.message, true, now_ms());
                }
            }

            // ==================== 二期 Velt Windows 服务 ====================
            UiAction::ServiceSetFilter(f) => self.state.service_filter = f,
            UiAction::ServiceStart(name) => self.hub.spawn_service_op(ServiceOp::Start(name)),
            UiAction::ServiceStop(name) => self.hub.spawn_service_op(ServiceOp::Stop(name)),
            UiAction::ServiceRestart(name) => self.hub.spawn_service_op(ServiceOp::Restart(name)),
            UiAction::ServiceCycleStartType(name, cur) => {
                let next = match cur.as_str() {
                    "AUTO" | "AUTO_DELAYED" => "MANUAL",
                    "MANUAL" => "DISABLED",
                    _ => "AUTO",
                };
                self.hub
                    .spawn_service_op(ServiceOp::SetStartType(name, next.to_owned()));
            }

            // ==================== 二期 Velt 内存清理 ====================
            UiAction::MemoryCleanGentle => {
                self.state.memory_cleaning = true;
                self.hub.spawn_clean_memory(MemoryCleanMode::Gentle, "手动");
            }
            UiAction::MemoryCleanDeep => {
                self.state.memory_cleaning = true;
                self.hub.spawn_clean_memory(MemoryCleanMode::Deep, "手动");
            }
            UiAction::MemorySetAutoThreshold(pct) => {
                self.state.auto_clean_threshold_pct = pct;
                self.persist_ui_settings();
                self.state.push_toast(
                    if pct == 0 {
                        "已关闭内存阈值自动清理".to_owned()
                    } else {
                        format!("已开启：内存超过 {pct}% 自动温和清理")
                    },
                    false,
                    now_ms(),
                );
            }
            UiAction::MemorySetAutoInterval(min) => {
                self.state.auto_clean_interval_min = min;
                self.last_auto_clean_at = Instant::now();
                self.persist_ui_settings();
                self.state.push_toast(
                    if min == 0 {
                        "已关闭内存定时自动清理".to_owned()
                    } else {
                        format!("已开启：每 {min} 分钟自动温和清理")
                    },
                    false,
                    now_ms(),
                );
            }
        }
        invalidate_window(hwnd);
    }
}

impl WindowHandler for AppHandler {
    fn on_create(&mut self, hwnd: HWND, dpi: u32) {
        self.dpi = dpi;
        self.ui.set_dpi(dpi);
        self.hub.bind_hwnd(hwnd);
        set_window_dark_mode(hwnd, self.state.theme_mode == ThemeMode::Dark);
        add_tray_icon(hwnd, "Porttools - 端口与进程管理");
        let _ = register_default_toggle_hotkey(hwnd);
        self.sync_pill(hwnd);
        self.trigger_full_refresh();
        self.hub.spawn_auto_start_scripts();
        self.hub.spawn_performance_sample();
        self.hub.spawn_memory_overview();
        self.hub.spawn_load_purity_inventory();
    }

    fn on_paint(&mut self, hwnd: HWND) {
        self.ui.paint(hwnd, self.dpi, &self.state);
    }

    fn on_resize(&mut self, hwnd: HWND, width: u32, height: u32) {
        self.ui.resize(width, height);
        invalidate_window(hwnd);
    }

    fn on_dpi_changed(&mut self, hwnd: HWND, dpi: u32) {
        self.dpi = dpi;
        self.ui.set_dpi(dpi);
        invalidate_window(hwnd);
    }

    fn on_mouse_move(&mut self, hwnd: HWND, x: f32, y: f32) {
        self.ui.set_hover(Some((x, y)));
        invalidate_window(hwnd);
    }

    fn on_mouse_leave(&mut self, hwnd: HWND) {
        self.ui.set_hover(None);
        invalidate_window(hwnd);
    }

    fn on_mouse_down(&mut self, _hwnd: HWND, _x: f32, _y: f32) {}

    fn on_mouse_up(&mut self, hwnd: HWND, x: f32, y: f32) {
        if let Some(action) = self.ui.hit_test(x, y) {
            self.handle_action(hwnd, action);
        } else {
            self.state.inputs.blur();
            invalidate_window(hwnd);
        }
    }

    fn on_mouse_right_up(&mut self, hwnd: HWND, x: f32, y: f32) {
        if !matches!(self.state.overlay, ActiveOverlay::None) {
            return;
        }
        if self.state.active_tab == NavTab::Ports
            && let Some(UiAction::PortSelectRow(key)) = self.ui.hit_test(x, y)
        {
            self.state.port_selected_row_key = Some(key.clone());
            let (rows, _, _) = self.state.visible_port_rows_paged();
            if let Some(row) = rows.iter().find(|r| r.row_key == key) {
                self.show_port_context_menu(hwnd, row);
            }
            return;
        }
        if self.state.active_tab == NavTab::Projects
            && let Some(act) = self.ui.hit_test(x, y)
        {
            match act {
                UiAction::ProjToggleGroup(node_id) | UiAction::ProjOpenNodeMenu(node_id) => {
                    self.show_project_node_menu(hwnd, &node_id);
                }
                UiAction::ProjSelectService(id)
                | UiAction::ProjOpenServiceMenu(id)
                | UiAction::ProjOpenLogs(id)
                | UiAction::ProjStart(id)
                | UiAction::ProjStop(id) => {
                    self.show_project_service_menu(hwnd, &id);
                }
                _ => {}
            }
            return;
        }
        if self.state.active_tab == NavTab::Scripts
            && let Some(act) = self.ui.hit_test(x, y)
        {
            match act {
                UiAction::ScriptSelect(id)
                | UiAction::ScriptOpenMenu(id)
                | UiAction::ScriptOpenLogs(id)
                | UiAction::ScriptStart(id)
                | UiAction::ScriptStop(id) => {
                    self.show_script_menu(hwnd, &id);
                }
                _ => {}
            }
        }
    }

    fn on_mouse_double_click(&mut self, hwnd: HWND, x: f32, y: f32) {
        if self.ui.is_caption_drag_area(x, y) {
            toggle_maximize_window(hwnd);
            return;
        }
        if self.state.active_tab == NavTab::Ports
            && let Some(UiAction::PortSelectRow(key)) = self.ui.hit_test(x, y)
        {
            let (rows, _, _) = self.state.visible_port_rows_paged();
            if let Some(row) = rows.iter().find(|r| r.row_key == key) {
                self.hub.spawn_port_detail(row.local_port);
            }
        }
    }

    fn on_mouse_wheel(&mut self, hwnd: HWND, _x: f32, _y: f32, delta: f32) {
        self.ui.scroll_page(&mut self.state, delta);
        invalidate_window(hwnd);
    }

    fn on_key_down(&mut self, hwnd: HWND, vk: u16, ctrl: bool, shift: bool, alt: bool) {
        // 按住 Ctrl 临时冻结端口列表排序防跳行
        if vk == VK_CONTROL && self.state.active_tab == NavTab::Ports && !self.state.freeze_port_order
        {
            self.state.frozen_row_order = self
                .state
                .build_all_port_rows()
                .into_iter()
                .map(|r| r.row_key)
                .collect();
            self.state.freeze_port_order = true;
            invalidate_window(hwnd);
        }

        // 全局/工作台快捷键
        if ctrl && vk == b'K' as u16 {
            self.handle_action(hwnd, UiAction::OpenCommandPalette);
            return;
        }
        if ctrl && vk == b'F' as u16 {
            let slot = match self.state.active_tab {
                NavTab::Home => InputSlot::HomeSearch,
                NavTab::Projects => InputSlot::ProjSearch,
                NavTab::Scripts => InputSlot::ScriptSearch,
                NavTab::Ports => InputSlot::PortSearch,
                NavTab::Processes => InputSlot::ProcSearch,
                NavTab::Startup => InputSlot::StartupSearch,
                NavTab::Services => InputSlot::ServiceSearch,
                NavTab::FileLock => InputSlot::FileLockPath,
                NavTab::Purity => InputSlot::PurityV2Search,
                NavTab::Performance | NavTab::Memory | NavTab::Settings => InputSlot::Palette,
            };
            if slot == InputSlot::Palette {
                self.handle_action(hwnd, UiAction::OpenCommandPalette);
            } else {
                self.state.inputs.focus(slot);
                invalidate_window(hwnd);
            }
            return;
        }
        if ctrl && vk == VK_OEM_COMMA {
            self.handle_action(hwnd, UiAction::SelectTab(NavTab::Settings));
            return;
        }
        if (alt || ctrl) && (b'1' as u16..=b'9' as u16).contains(&vk) {
            let idx = (vk - b'1' as u16) as usize;
            self.handle_action(hwnd, UiAction::SelectTab(NavTab::from_index(idx)));
            return;
        }
        if ctrl && vk == VK_TAB {
            let cur = self.state.active_tab as usize;
            let next = if shift {
                (cur + NavTab::ALL.len() - 1) % NavTab::ALL.len()
            } else {
                (cur + 1) % NavTab::ALL.len()
            };
            self.handle_action(hwnd, UiAction::SelectTab(NavTab::from_index(next)));
            return;
        }
        if vk == VK_F5 {
            self.handle_action(hwnd, UiAction::RefreshNow);
            return;
        }
        if vk == VK_ESCAPE {
            if !matches!(self.state.overlay, ActiveOverlay::None) {
                self.state.overlay = ActiveOverlay::None;
                self.state.inputs.blur();
            } else if self.state.inputs.focused().is_some() {
                self.state.inputs.blur();
            }
            invalidate_window(hwnd);
            return;
        }

        // 命令面板上下导航与回车执行
        if let ActiveOverlay::CommandPalette { selected_idx } = self.state.overlay {
            let items = self.state.command_palette_items();
            let count = items.len().min(9);
            if vk == VK_DOWN && count > 0 {
                if let ActiveOverlay::CommandPalette {
                    selected_idx: ref mut idx,
                } = self.state.overlay
                {
                    *idx = (selected_idx + 1) % count;
                }
                invalidate_window(hwnd);
                return;
            }
            if vk == VK_UP && count > 0 {
                if let ActiveOverlay::CommandPalette {
                    selected_idx: ref mut idx,
                } = self.state.overlay
                {
                    *idx = (selected_idx + count - 1) % count;
                }
                invalidate_window(hwnd);
                return;
            }
            if vk == VK_RETURN && !items.is_empty() {
                let idx = selected_idx.min(items.len() - 1);
                let cmd_id = items[idx].id.clone();
                self.execute_palette_cmd(hwnd, &cmd_id);
                return;
            }
        }

        // 焦点文本输入框编辑键与剪贴板
        if let Some(slot) = self.state.inputs.focused() {
            self.ui.reset_caret_visible();
            if ctrl {
                match vk {
                    x if x == b'A' as u16 => {
                        self.state.edit_focused_slot(|f, s| f.select_all(s));
                        invalidate_window(hwnd);
                        return;
                    }
                    x if x == b'C' as u16 => {
                        let txt = self.state.slot_text(slot);
                        let sel = self.state.inputs.field(slot).selected_text(txt);
                        let to_copy = if sel.is_empty() { txt } else { sel };
                        clipboard_set_text(hwnd, to_copy);
                        return;
                    }
                    x if x == b'X' as u16 => {
                        let mut cut = String::new();
                        self.state.edit_focused_slot(|f, s| {
                            cut = f.cut_selection(s);
                        });
                        if !cut.is_empty() {
                            clipboard_set_text(hwnd, &cut);
                        }
                        invalidate_window(hwnd);
                        return;
                    }
                    x if x == b'V' as u16 => {
                        if let Some(clip) = clipboard_get_text(hwnd) {
                            self.state.edit_focused_slot(|f, s| f.insert_str(s, &clip));
                            invalidate_window(hwnd);
                        }
                        return;
                    }
                    _ => {}
                }
            }
            match vk {
                VK_BACK => {
                    self.state.edit_focused_slot(|f, s| {
                        f.pop_char(s);
                    });
                    invalidate_window(hwnd);
                    return;
                }
                VK_DELETE => {
                    self.state.edit_focused_slot(|f, s| {
                        f.delete_forward(s);
                    });
                    invalidate_window(hwnd);
                    return;
                }
                VK_LEFT => {
                    self.state
                        .edit_focused_slot(|f, s| f.move_caret(s, CaretMove::Left, shift));
                    invalidate_window(hwnd);
                    return;
                }
                VK_RIGHT => {
                    self.state
                        .edit_focused_slot(|f, s| f.move_caret(s, CaretMove::Right, shift));
                    invalidate_window(hwnd);
                    return;
                }
                VK_HOME => {
                    self.state
                        .edit_focused_slot(|f, s| f.move_caret(s, CaretMove::Home, shift));
                    invalidate_window(hwnd);
                    return;
                }
                VK_END => {
                    self.state
                        .edit_focused_slot(|f, s| f.move_caret(s, CaretMove::End, shift));
                    invalidate_window(hwnd);
                    return;
                }
                VK_RETURN => {
                    match slot {
                        InputSlot::QuickPort => self.handle_action(hwnd, UiAction::PortQuickProbe),
                        InputSlot::FileLockPath => {
                            self.handle_action(hwnd, UiAction::FileLockInspect)
                        }
                        InputSlot::PurityCustomProxy => {
                            self.handle_action(hwnd, UiAction::PurityRunCheck)
                        }
                        _ => {}
                    }
                    return;
                }
                _ => {}
            }
        }

        // 无输入焦点时在端口页支持 ↑/↓/Enter/Delete 键盘选行操作
        if self.state.active_tab == NavTab::Ports
            && matches!(self.state.overlay, ActiveOverlay::None)
        {
            let (rows, _, _) = self.state.visible_port_rows_paged();
            if !rows.is_empty() {
                let cur_idx = self
                    .state
                    .port_selected_row_key
                    .as_deref()
                    .and_then(|k| rows.iter().position(|r| r.row_key == k));
                if vk == VK_DOWN {
                    let next = cur_idx.map(|i| (i + 1).min(rows.len() - 1)).unwrap_or(0);
                    self.state.port_selected_row_key = Some(rows[next].row_key.clone());
                    invalidate_window(hwnd);
                } else if vk == VK_UP {
                    let prev = cur_idx.map(|i| i.saturating_sub(1)).unwrap_or(0);
                    self.state.port_selected_row_key = Some(rows[prev].row_key.clone());
                    invalidate_window(hwnd);
                } else if vk == VK_RETURN
                    && let Some(i) = cur_idx
                {
                    self.hub.spawn_port_detail(rows[i].local_port);
                } else if vk == VK_DELETE
                    && let Some(i) = cur_idx
                    && let Some(pid) = rows[i].pid
                {
                    self.open_kill_pid_confirm(
                        vec![pid],
                        format!("{} (PID {pid})", rows[i].proc_name),
                    );
                    invalidate_window(hwnd);
                }
            }
        }
    }

    fn on_key_up(&mut self, hwnd: HWND, vk: u16, _ctrl: bool) {
        if vk == VK_CONTROL && self.state.freeze_port_order {
            self.state.freeze_port_order = false;
            self.state.frozen_row_order.clear();
            invalidate_window(hwnd);
        }
    }

    fn on_char(&mut self, hwnd: HWND, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.state.edit_focused_slot(|f, s| f.insert_char(s, ch)) {
            self.ui.reset_caret_visible();
            if let ActiveOverlay::CommandPalette { ref mut selected_idx } = self.state.overlay {
                *selected_idx = 0;
            }
            invalidate_window(hwnd);
        }
    }

    fn on_timer(&mut self, hwnd: HWND) {
        self.tick_counter = self.tick_counter.wrapping_add(1);
        let mut need_paint = false;

        // 光标每 500ms 闪烁一次
        if self.tick_counter.is_multiple_of(2) && self.state.inputs.focused().is_some() {
            self.ui.toggle_caret_blink();
            need_paint = true;
        }

        // 清理过期 Toast
        let before_toasts = self.state.toasts.len();
        self.state.prune_toasts(now_ms());
        if self.state.toasts.len() != before_toasts {
            need_paint = true;
        }

        // 每 1 秒采样一次整机 CPU/内存 60s 遥测（性能页与内存页同步高精度采样）
        if self.last_telemetry_at.elapsed().as_millis() >= 1000 {
            self.last_telemetry_at = Instant::now();
            self.hub.spawn_telemetry_tick();
            if self.state.active_tab == NavTab::Performance {
                self.hub.spawn_performance_sample();
            } else if self.state.active_tab == NavTab::Memory {
                self.hub.spawn_memory_overview();
            }

            // 内存阈值 / 定时自动温和清理检查
            if !self.state.memory_cleaning {
                let thresh = self.state.auto_clean_threshold_pct;
                let interval_min = self.state.auto_clean_interval_min;
                let elapsed_secs = self.last_auto_clean_at.elapsed().as_secs();
                if thresh > 0
                    && self.state.telemetry.memory_percent >= thresh as f64
                    && elapsed_secs >= 300
                {
                    self.last_auto_clean_at = Instant::now();
                    self.state.memory_cleaning = true;
                    self.hub.spawn_clean_memory(MemoryCleanMode::Gentle, "阈值");
                } else if interval_min > 0 && elapsed_secs >= (interval_min as u64) * 60 {
                    self.last_auto_clean_at = Instant::now();
                    self.state.memory_cleaning = true;
                    self.hub.spawn_clean_memory(MemoryCleanMode::Gentle, "定时");
                }
            }

            // 本机定时重启每秒检查（支持开机恢复每天定点计算、60s 提前预警、优雅停服后触发重启）
            if self.state.reboot_mode == RebootMode::Daily
                && self.state.reboot_target_epoch == 0
                && self.state.telemetry.host.uptime_seconds > 0
                && let Some((hh, mm)) = parse_hhmm(&self.state.reboot_daily_time)
            {
                self.state.reboot_target_epoch = next_daily_epoch_secs(
                    hh,
                    mm,
                    Local::now(),
                    self.state.telemetry.host.uptime_seconds,
                );
                need_paint = true;
            }
            if let Some(rem) = self.state.reboot_remaining_secs() {
                need_paint = true;
                if rem <= 60 && rem > 0 && !self.state.reboot_warned_60s {
                    self.state.reboot_warned_60s = true;
                    self.state.push_toast(
                        format!(
                            "定时重启提醒：本机将在 {rem} 秒后重启，点击首页「重启倒计时」可立即取消"
                        ),
                        true,
                        now_ms(),
                    );
                } else if rem == 0 && !self.state.reboot_dispatched {
                    self.state.reboot_dispatched = true;
                    if self.state.reboot_mode == RebootMode::Daily {
                        if let Some((hh, mm)) = parse_hhmm(&self.state.reboot_daily_time) {
                            let tomorrow_base = Local::now() + ChronoDuration::minutes(2);
                            self.state.reboot_target_epoch =
                                next_daily_epoch_secs(hh, mm, tomorrow_base, 0);
                        } else {
                            self.state.reboot_mode = RebootMode::Off;
                            self.state.reboot_target_epoch = 0;
                        }
                    } else {
                        self.state.reboot_mode = RebootMode::Off;
                        self.state.reboot_target_epoch = 0;
                    }
                    self.persist_ui_settings();
                    self.state.push_toast(
                        "定时重启已触发：正在优雅关闭托管服务并在 15 秒后重启计算机...",
                        true,
                        now_ms(),
                    );
                    let hub = Arc::clone(&self.hub);
                    std::thread::spawn(move || {
                        hub.proj_mgr.shutdown_all();
                        hub.bat_mgr.shutdown_all();
                        if let Err(e) = trigger_windows_reboot(
                            15,
                            "Porttools 定时重启计划已触发，15 秒后重启计算机（可执行 shutdown /a 取消）",
                        ) {
                            eprintln!("[PortManager] 定时重启调用失败: {}", e.message);
                        }
                    });
                }
            }
        }

        // 按配置的自动刷新间隔刷新全量数据（冻结期间跳过自动重排刷新）
        if self.state.refresh_interval_ms > 0
            && !self.state.freeze_port_order
            && self.last_refresh_at.elapsed().as_millis() >= self.state.refresh_interval_ms as u128
        {
            self.trigger_full_refresh();
            if self.state.active_tab == NavTab::Processes {
                self.hub.spawn_system_processes();
            }
        }

        // 日志查看器打开时每秒轮询实时日志
        if let ActiveOverlay::LogViewer(ref lv) = self.state.overlay
            && self.last_log_poll_at.elapsed().as_millis() >= 900
        {
            self.last_log_poll_at = Instant::now();
            self.hub.spawn_load_logs(lv.is_project, lv.item_id.clone());
        }

        if need_paint {
            invalidate_window(hwnd);
        }
    }

    fn on_worker_ready(&mut self, hwnd: HWND) {
        self.drain_worker_events(hwnd);
    }

    fn on_files_dropped(&mut self, hwnd: HWND, paths: Vec<String>) {
        if let Some(first) = paths.into_iter().next() {
            show_and_focus_window(hwnd);
            self.state.overlay = ActiveOverlay::None;
            self.state.active_tab = NavTab::FileLock;
            self.state.filelock_path_input = first.clone();
            self.state.filelock_busy = true;
            self.hub.spawn_inspect_file_locks(first);
            invalidate_window(hwnd);
        }
    }

    fn on_hotkey(&mut self, hwnd: HWND, id: i32) {
        if id == TOGGLE_WINDOW_HOTKEY_ID {
            if is_window_visible_and_active(hwnd) {
                hide_window(hwnd);
            } else {
                show_and_focus_window(hwnd);
            }
        }
    }

    fn on_tray_click(&mut self, hwnd: HWND) {
        if is_window_visible_and_active(hwnd) {
            hide_window(hwnd);
        } else {
            show_and_focus_window(hwnd);
        }
    }

    fn on_tray_right_click(&mut self, hwnd: HWND) {
        self.show_tray_menu(hwnd);
    }

    fn on_activate_instance(&mut self, hwnd: HWND) {
        show_and_focus_window(hwnd);
    }

    fn on_close_requested(&mut self, hwnd: HWND) -> bool {
        if self.allow_force_quit {
            return false;
        }
        let running_projects = self.hub.proj_mgr.active_managed_count();
        let running_scripts = self.hub.bat_mgr.active_managed_count();
        if running_projects + running_scripts > 0 {
            self.state.overlay = ActiveOverlay::CloseGuard {
                running_projects,
                running_scripts,
            };
            invalidate_window(hwnd);
            return true;
        }
        false
    }

    fn on_destroy(&mut self, hwnd: HWND) {
        self.persist_ui_settings();
        unregister_default_toggle_hotkey(hwnd);
        remove_tray_icon(hwnd);
        if let Some(ph) = self.pill_hwnd.take() {
            destroy_pill_window(ph);
        }
        self.hub.proj_mgr.shutdown_all();
        self.hub.bat_mgr.shutdown_all();
        self.hub.purity_mgr.shutdown_all();
    }

    fn is_caption_drag_area(&self, x: f32, y: f32) -> bool {
        self.ui.is_caption_drag_area(x, y)
    }

    fn cursor_at(&self, x: f32, y: f32) -> CursorKind {
        match self.ui.cursor_at(x, y) {
            HitCursor::Arrow => CursorKind::Arrow,
            HitCursor::Hand => CursorKind::Hand,
            HitCursor::IBeam => CursorKind::IBeam,
        }
    }

    fn ime_anchor_dip(&self) -> Option<(f32, f32)> {
        self.ui.ime_anchor()
    }
}
