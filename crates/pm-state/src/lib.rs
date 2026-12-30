//! `pm-state`: 纯 Rust 应用状态仓、筛选/排序/分组/排行榜投影与 CSV 导出（不调用 Win32）。

pub mod project_tree;
pub mod text_input;

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::Local;
use pm_core::{
    APP_VERSION, AppConfigBackupVO, DetectedCandidateVO, FileLockInspectVO, MemoryOverviewVO,
    PerformanceSnapshotVO, PortBindingVO, PortDetailVO, PortListResponseVO, PortProbeResultVO,
    ProcessDeepDetailVO, ProjectConfigItem, ProjectItemVO, ProjectListResponseVO,
    PurityBatchProgressVO, PurityConfigVO, PurityReportVO, ScriptConfigItem, ScriptItemVO,
    ScriptListResponseVO, ScriptLogVO, StartupItemVO, SystemProcessItemVO, SystemProcessListVO,
    SystemTelemetryVO, UiSettings, V2RayNInventoryVO, V2RayNNodeVO, WindowsServiceVO,
};

pub use project_tree::{
    ProjectTreeBuilt, ProjectTreeNode, ProjectTreeNodeKind, ProjectTreeStats, build_project_tree,
};
pub use text_input::{CaretMove, InputSlot, TextField, TextInputManager};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavTab {
    Home = 0,
    Projects = 1,
    Scripts = 2,
    Ports = 3,
    Processes = 4,
    Performance = 5,
    Startup = 6,
    Services = 7,
    Memory = 8,
    FileLock = 9,
    Purity = 10,
    Settings = 11,
}

impl NavTab {
    pub const COUNT: usize = 12;

    pub const ALL: [Self; 12] = [
        Self::Home,
        Self::Projects,
        Self::Scripts,
        Self::Ports,
        Self::Processes,
        Self::Performance,
        Self::Startup,
        Self::Services,
        Self::Memory,
        Self::FileLock,
        Self::Purity,
        Self::Settings,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "工作台",
            Self::Projects => "本地工程",
            Self::Scripts => "托管脚本",
            Self::Ports => "端口监听",
            Self::Processes => "活动进程",
            Self::Performance => "实时遥测",
            Self::Startup => "自启管理",
            Self::Services => "系统服务",
            Self::Memory => "内存优化",
            Self::FileLock => "占用解锁",
            Self::Purity => "网络体检",
            Self::Settings => "偏好设置",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Home => "工作台",
            Self::Projects => "工程",
            Self::Scripts => "脚本",
            Self::Ports => "端口",
            Self::Processes => "进程",
            Self::Performance => "遥测",
            Self::Startup => "自启",
            Self::Services => "服务",
            Self::Memory => "内存",
            Self::FileLock => "解锁",
            Self::Purity => "体检",
            Self::Settings => "设置",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Home => "高频服务速启、本机运行态势与常用脚本一览",
            Self::Projects => "多语言前后端目录树管理、自动工具链注入与增量秒开",
            Self::Scripts => "静默无黑框 JobObject 托管本地批处理、中间件脚本与日志关联",
            Self::Ports => "本地端口监听实时洞察、60s 曲线、单连接断连与进程调度",
            Self::Processes => "全系统进程按应用聚合 / 平铺 / 进程树三视图、通配符检索与深度检查器",
            Self::Performance => "多核 CPU 实时矩阵、物理/提交/内核池内存组成、磁盘与网卡 60s 吞吐曲线",
            Self::Startup => "管理系统登录自启项、注册表/启动文件夹条目与受保护项防护",
            Self::Services => "Windows 后台服务全量管理：检索、启停重启与修改启动策略",
            Self::Memory => "物理与内核内存深度分析、轻度/深度优化预设、阈值与定时自动释放",
            Self::FileLock => "基于 RestartManager 与进程工作区双轨定位锁死文件/目录并一键解锁",
            Self::Purity => "出口 IP 纯净度评分、DNS/IPv6 泄漏检测、12 项平台解锁与 v2rayN 批量评测",
            Self::Settings => "外观主题（Paper / Fluent / Neutral）、桌面浮窗、热键、定时重启与配置备份",
        }
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Home,
            1 => Self::Projects,
            2 => Self::Scripts,
            3 => Self::Ports,
            4 => Self::Processes,
            5 => Self::Performance,
            6 => Self::Startup,
            7 => Self::Services,
            8 => Self::Memory,
            9 => Self::FileLock,
            10 => Self::Purity,
            _ => Self::Settings,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcViewMode {
    Grouped,
    Flat,
    Tree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcCatFilter {
    All,
    App,
    Background,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcSortCol {
    Name,
    Pid,
    Cpu,
    Memory,
    Threads,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerfSubTab {
    Cpu,
    Memory,
    Disk,
    Network,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceFilter {
    All,
    Running,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct ProcessDisplayRow {
    pub is_group_header: bool,
    pub group_key: String,
    pub group_count: usize,
    pub expanded: bool,
    pub indent: usize,
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: String,
    pub category: String,
    pub runtime_tag: String,
    pub thread_count: u32,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub priority: String,
    pub efficiency_mode: bool,
    pub create_time_ns: i64,
    pub listening_ports_count: usize,
    pub is_protected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeId {
    VeltPaper,
    Fluent,
    Neutral,
}

impl ThemeId {
    pub const ALL: [Self; 3] = [Self::VeltPaper, Self::Fluent, Self::Neutral];

    pub const fn id(self) -> &'static str {
        match self {
            Self::VeltPaper => "velt-paper",
            Self::Fluent => "fluent",
            Self::Neutral => "neutral",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::VeltPaper => "Velt Paper",
            Self::Fluent => "WinUI 3 / Fluent",
            Self::Neutral => "Neutral 极简灰",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "fluent" | "winui" | "winui3" => Self::Fluent,
            "neutral" | "shadcn" => Self::Neutral,
            _ => Self::VeltPaper,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn from_id(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("light") {
            Self::Light
        } else {
            Self::Dark
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortViewMode {
    Flat,
    ProcessGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortSortCol {
    LocalPort,
    Protocol,
    LocalAddr,
    Status,
    ProcName,
    Cpu,
    Memory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjViewMode {
    Tree,
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjCatFilter {
    All,
    Fav,
    Frontend,
    Backend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptFilter {
    All,
    Running,
    AutoStart,
    Stopped,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurityTab {
    Report,
    V2RayN,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurityMode {
    System,
    Custom,
    Direct,
}

impl PurityMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Custom => "custom",
            Self::Direct => "direct",
        }
    }
}

/// 端口视图单行显示模型（兼容按端口平铺与按进程聚合两种模式）
#[derive(Debug, Clone)]
pub struct PortDisplayRow {
    pub row_key: String,
    pub pid: Option<u32>,
    pub create_time_ns: i64,
    pub local_port: u16,
    pub ports_summary: String,
    pub protocol: String,
    pub addr_summary: String,
    pub local_ip: String,
    pub remote_ip: String,
    pub remote_port: Option<u16>,
    pub status: String,
    pub is_listening: bool,
    pub proc_name: String,
    pub exe: String,
    pub cmdline: String,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub priority: String,
    pub efficiency_mode: bool,
    pub owner_tag: String,
    pub conn_count: usize,
}

#[derive(Debug, Clone)]
pub struct TopLoadChip {
    pub pid: u32,
    pub name: String,
    pub memory_mb: f64,
    pub cpu_percent: f64,
    pub primary_port: u16,
}

#[derive(Debug, Clone)]
pub struct ProjectGroupView {
    pub root_dir: String,
    pub group_name: String,
    pub collapsed: bool,
    pub running_count: usize,
    pub items: Vec<ProjectItemVO>,
}

#[derive(Debug, Clone)]
pub struct PaletteCommand {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub shortcut: String,
}

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub text: String,
    pub is_error: bool,
    pub created_ms: u64,
}

#[derive(Debug, Clone)]
pub struct KillConfirmState {
    pub is_port_mode: bool,
    pub port: u16,
    pub pids: Vec<u32>,
    pub summary: String,
    pub kill_tree: bool,
    pub force: bool,
    pub listen_only: bool,
}

#[derive(Debug, Clone)]
pub struct LogViewerState {
    pub is_project: bool,
    pub item_id: String,
    pub title: String,
    pub subtitle: String,
    pub diagnosis: String,
    pub work_dir: String,
    pub command_or_path: String,
    pub state_label: String,
    pub log: ScriptLogVO,
    pub auto_scroll: bool,
    pub scroll_y: f32,
}

#[derive(Debug, Clone)]
pub struct ProjectCandidatesState {
    pub selected_dir: String,
    pub candidates: Vec<DetectedCandidateVO>,
    pub checked: Vec<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectFormState {
    pub id: String,
    pub work_dir: String,
    pub root_dir: String,
    pub sub_module: String,
    pub name: String,
    pub category: String,
    pub language: String,
    pub framework: String,
    pub package_manager: String,
    pub java_version: String,
    pub start_command: String,
    pub install_command: String,
    pub custom_jdk_home: String,
    pub custom_ports_text: String,
    pub jvm_args: String,
    pub spring_profile: String,
    pub env_text: String,
    pub description: String,
    pub favorite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RebootMode {
    #[default]
    Off,
    Countdown,
    Daily,
}

impl RebootMode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Countdown => "countdown",
            Self::Daily => "daily",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "countdown" => Self::Countdown,
            "daily" => Self::Daily,
            _ => Self::Off,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RebootModalState {
    pub mode: RebootMode,
    pub minutes_text: String,
    pub daily_time_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct ScriptFormState {
    pub id: String,
    pub path: String,
    pub name: String,
    pub custom_ports_text: String,
    pub access_url: String,
    pub auto_start: bool,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub enum ActiveOverlay {
    None,
    CommandPalette { selected_idx: usize },
    PortDetail(PortDetailVO),
    ProcessDetail(ProcessDeepDetailVO),
    KillConfirm(KillConfirmState),
    LogViewer(LogViewerState),
    ProjectCandidates(ProjectCandidatesState),
    ProjectForm(ProjectFormState),
    ScriptForm(ScriptFormState),
    RebootModal(RebootModalState),
    CloseGuard {
        running_projects: usize,
        running_scripts: usize,
    },
}

/// 顶层应用状态仓（由 UI 线程独占读写，后台线程通过消息投递新快照）
pub struct AppState {
    pub active_tab: NavTab,
    pub theme_id: ThemeId,
    pub theme_mode: ThemeMode,
    pub sidebar_collapsed: bool,
    pub refresh_interval_ms: u32,
    pub floating_pill_enabled: bool,
    pub is_admin: bool,
    pub self_pid: u32,

    // 实时业务数据快照
    pub telemetry: SystemTelemetryVO,
    pub ports: PortListResponseVO,
    pub projects: ProjectListResponseVO,
    pub scripts: ScriptListResponseVO,
    pub filelock_result: Option<FileLockInspectVO>,
    pub filelock_busy: bool,

    // 二期 Velt 五大系统管理状态（进程 / 性能 / 启动项 / 服务 / 内存清理）
    pub sys_processes: SystemProcessListVO,
    pub proc_view: ProcViewMode,
    pub proc_cat: ProcCatFilter,
    pub proc_sort_col: ProcSortCol,
    pub proc_sort_asc: bool,
    pub proc_search: String,
    pub proc_selected_pid: Option<u32>,
    pub proc_expanded_groups: HashSet<String>,
    pub perf: PerformanceSnapshotVO,
    pub perf_sub_tab: PerfSubTab,
    pub startup_items: Vec<StartupItemVO>,
    pub startup_search: String,
    pub windows_services: Vec<WindowsServiceVO>,
    pub service_filter: ServiceFilter,
    pub service_search: String,
    pub memory_overview: MemoryOverviewVO,
    pub memory_cleaning: bool,
    pub auto_clean_threshold_pct: u8,
    pub auto_clean_interval_min: u32,

    // 本机定时重启计划状态
    pub reboot_mode: RebootMode,
    pub reboot_target_epoch: i64,
    pub reboot_daily_time: String,
    pub reboot_last_interval_min: u32,
    pub reboot_warned_60s: bool,
    pub reboot_dispatched: bool,

    // 代理纯度检测状态
    pub purity_config: PurityConfigVO,
    pub purity_inventory: V2RayNInventoryVO,
    pub purity_tab: PurityTab,
    pub purity_mode: PurityMode,
    pub purity_sub_filter: String,
    pub purity_proto_filter: String,
    pub purity_sort_by_score: bool,
    pub purity_fast_batch: bool,
    pub purity_show_settings: bool,
    pub purity_checking: bool,
    pub purity_current_report: Option<PurityReportVO>,
    pub purity_history: Vec<PurityReportVO>,
    pub purity_node_reports: HashMap<String, PurityReportVO>,
    pub purity_selected_nodes: HashSet<String>,
    pub purity_batch_progress: Option<PurityBatchProgressVO>,

    // 首页筛选与多选
    pub home_cat: ProjCatFilter,
    pub home_search: String,
    pub home_selected_projs: HashSet<String>,
    pub home_selected_scripts: HashSet<String>,

    // 项目启动器视图状态
    pub proj_cat: ProjCatFilter,
    pub proj_view: ProjViewMode,
    pub proj_search: String,
    pub collapsed_proj_groups: HashSet<String>,

    // BAT 脚本视图状态
    pub script_filter: ScriptFilter,
    pub script_search: String,

    // 端口监控视图状态
    pub port_view: PortViewMode,
    pub port_listen_only: bool,
    pub port_proto: String,
    pub port_status_filter: String,
    pub port_search: String,
    pub port_sort_col: PortSortCol,
    pub port_sort_asc: bool,
    pub port_page: usize,
    pub port_page_size: usize,
    pub port_selected_pids: HashSet<u32>,
    pub port_selected_row_key: Option<String>,
    pub freeze_port_order: bool,
    pub frozen_row_order: Vec<String>,
    pub quick_port_text: String,
    pub favorite_ports: Vec<u16>,
    pub last_probe_result: Option<PortProbeResultVO>,

    // 文件解锁与纯度/日志/命令面板输入缓冲
    pub filelock_path_input: String,
    pub palette_query: String,
    pub log_filter_text: String,
    pub purity_custom_proxy_input: String,
    pub purity_v2_search_input: String,
    pub purity_v2_dir_input: String,
    pub purity_abuse_key_input: String,
    pub purity_ipqs_key_input: String,

    // 多槽位文本输入状态机与浮层
    pub inputs: TextInputManager,
    pub overlay: ActiveOverlay,
    pub toasts: Vec<ToastItem>,
    pub status_hint: String,
    pub busy_label: Option<String>,
}

impl AppState {
    pub fn from_settings(settings: &UiSettings, self_pid: u32, is_admin: bool) -> Self {
        Self {
            active_tab: NavTab::Home,
            theme_id: ThemeId::from_id(&settings.theme_id),
            theme_mode: ThemeMode::from_id(&settings.theme_mode),
            sidebar_collapsed: settings.sidebar_collapsed,
            refresh_interval_ms: settings.refresh_interval_ms,
            floating_pill_enabled: settings.floating_pill_enabled,
            is_admin,
            self_pid,
            telemetry: SystemTelemetryVO::default(),
            ports: PortListResponseVO::default(),
            projects: ProjectListResponseVO::default(),
            scripts: ScriptListResponseVO::default(),
            filelock_result: None,
            filelock_busy: false,
            sys_processes: SystemProcessListVO::default(),
            proc_view: ProcViewMode::Grouped,
            proc_cat: ProcCatFilter::All,
            proc_sort_col: ProcSortCol::Memory,
            proc_sort_asc: false,
            proc_search: String::new(),
            proc_selected_pid: None,
            proc_expanded_groups: HashSet::new(),
            perf: PerformanceSnapshotVO::default(),
            perf_sub_tab: PerfSubTab::Cpu,
            startup_items: Vec::new(),
            startup_search: String::new(),
            windows_services: Vec::new(),
            service_filter: ServiceFilter::All,
            service_search: String::new(),
            memory_overview: MemoryOverviewVO::default(),
            memory_cleaning: false,
            auto_clean_threshold_pct: settings.auto_clean_threshold_pct,
            auto_clean_interval_min: settings.auto_clean_interval_min,
            reboot_mode: {
                let m = RebootMode::from_id(&settings.reboot_mode);
                if m == RebootMode::Countdown
                    && settings.reboot_target_epoch <= Local::now().timestamp() + 15
                {
                    RebootMode::Off
                } else {
                    m
                }
            },
            reboot_target_epoch: {
                let m = RebootMode::from_id(&settings.reboot_mode);
                if m == RebootMode::Countdown
                    && settings.reboot_target_epoch > Local::now().timestamp() + 15
                {
                    settings.reboot_target_epoch
                } else {
                    0
                }
            },
            reboot_daily_time: if settings.reboot_daily_time.trim().is_empty() {
                "04:00".to_owned()
            } else {
                settings.reboot_daily_time.trim().to_owned()
            },
            reboot_last_interval_min: settings.reboot_last_interval_min.max(1),
            reboot_warned_60s: false,
            reboot_dispatched: false,
            purity_config: PurityConfigVO::default(),
            purity_inventory: V2RayNInventoryVO::default(),
            purity_tab: PurityTab::Report,
            purity_mode: PurityMode::System,
            purity_sub_filter: "ALL".to_owned(),
            purity_proto_filter: "ALL".to_owned(),
            purity_sort_by_score: false,
            purity_fast_batch: false,
            purity_show_settings: false,
            purity_checking: false,
            purity_current_report: None,
            purity_history: Vec::new(),
            purity_node_reports: HashMap::new(),
            purity_selected_nodes: HashSet::new(),
            purity_batch_progress: None,
            home_cat: ProjCatFilter::All,
            home_search: String::new(),
            home_selected_projs: HashSet::new(),
            home_selected_scripts: HashSet::new(),
            proj_cat: ProjCatFilter::All,
            proj_view: ProjViewMode::Tree,
            proj_search: String::new(),
            collapsed_proj_groups: HashSet::new(),
            script_filter: ScriptFilter::All,
            script_search: String::new(),
            port_view: PortViewMode::Flat,
            port_listen_only: true,
            port_proto: "ALL".to_owned(),
            port_status_filter: "ALL".to_owned(),
            port_search: String::new(),
            port_sort_col: PortSortCol::LocalPort,
            port_sort_asc: true,
            port_page: 1,
            port_page_size: 30,
            port_selected_pids: HashSet::new(),
            port_selected_row_key: None,
            freeze_port_order: false,
            frozen_row_order: Vec::new(),
            quick_port_text: String::new(),
            favorite_ports: if settings.favorite_ports.is_empty() {
                vec![3000, 5173, 8080, 6379, 8848]
            } else {
                settings.favorite_ports.clone()
            },
            last_probe_result: None,
            filelock_path_input: String::new(),
            palette_query: String::new(),
            log_filter_text: String::new(),
            purity_custom_proxy_input: String::new(),
            purity_v2_search_input: String::new(),
            purity_v2_dir_input: String::new(),
            purity_abuse_key_input: String::new(),
            purity_ipqs_key_input: String::new(),
            inputs: TextInputManager::default(),
            overlay: ActiveOverlay::None,
            toasts: Vec::new(),
            status_hint: "就绪 · Direct2D 原生渲染".to_owned(),
            busy_label: None,
        }
    }

    pub fn to_ui_settings(&self, pill_pos: Option<(i32, i32)>) -> UiSettings {
        UiSettings {
            theme_id: self.theme_id.id().to_owned(),
            theme_mode: self.theme_mode.id().to_owned(),
            refresh_interval_ms: self.refresh_interval_ms,
            floating_pill_enabled: self.floating_pill_enabled,
            sidebar_collapsed: self.sidebar_collapsed,
            favorite_ports: self.favorite_ports.clone(),
            pill_x: pill_pos.map(|p| p.0),
            pill_y: pill_pos.map(|p| p.1),
            auto_clean_threshold_pct: self.auto_clean_threshold_pct,
            auto_clean_interval_min: self.auto_clean_interval_min,
            reboot_mode: self.reboot_mode.id().to_owned(),
            reboot_target_epoch: self.reboot_target_epoch,
            reboot_daily_time: self.reboot_daily_time.clone(),
            reboot_last_interval_min: self.reboot_last_interval_min,
        }
    }

    pub fn reboot_remaining_secs(&self) -> Option<i64> {
        if self.reboot_mode == RebootMode::Off || self.reboot_target_epoch <= 0 {
            return None;
        }
        Some((self.reboot_target_epoch - Local::now().timestamp()).max(0))
    }

    pub fn push_toast(&mut self, text: impl Into<String>, is_error: bool, now_ms: u64) {
        self.toasts.push(ToastItem {
            text: text.into(),
            is_error,
            created_ms: now_ms,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn prune_toasts(&mut self, now_ms: u64) {
        self.toasts
            .retain(|t| now_ms.saturating_sub(t.created_ms) < 4200);
    }

    /// 定位某个槽位对应的可变文本引用
    pub fn slot_text(&self, slot: InputSlot) -> &str {
        match slot {
            InputSlot::Palette => &self.palette_query,
            InputSlot::HomeSearch => &self.home_search,
            InputSlot::ProjSearch => &self.proj_search,
            InputSlot::ScriptSearch => &self.script_search,
            InputSlot::PortSearch => &self.port_search,
            InputSlot::QuickPort => &self.quick_port_text,
            InputSlot::FileLockPath => &self.filelock_path_input,
            InputSlot::PurityCustomProxy => &self.purity_custom_proxy_input,
            InputSlot::PurityV2Search => &self.purity_v2_search_input,
            InputSlot::PurityV2Dir => &self.purity_v2_dir_input,
            InputSlot::PurityAbuseKey => &self.purity_abuse_key_input,
            InputSlot::PurityIpqsKey => &self.purity_ipqs_key_input,
            InputSlot::LogFilter => &self.log_filter_text,
            InputSlot::FormField0 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.work_dir,
                ActiveOverlay::ScriptForm(f) => &f.path,
                ActiveOverlay::RebootModal(r) => &r.minutes_text,
                _ => "",
            },
            InputSlot::FormField1 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.name,
                ActiveOverlay::ScriptForm(f) => &f.name,
                ActiveOverlay::RebootModal(r) => &r.daily_time_text,
                _ => "",
            },
            InputSlot::FormField2 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.start_command,
                ActiveOverlay::ScriptForm(f) => &f.custom_ports_text,
                _ => "",
            },
            InputSlot::FormField3 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.custom_ports_text,
                ActiveOverlay::ScriptForm(f) => &f.notes,
                _ => "",
            },
            InputSlot::FormField4 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.custom_jdk_home,
                ActiveOverlay::ScriptForm(f) => &f.access_url,
                _ => "",
            },
            InputSlot::FormField5 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.spring_profile,
                _ => "",
            },
            InputSlot::FormField6 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.jvm_args,
                _ => "",
            },
            InputSlot::FormField7 => match &self.overlay {
                ActiveOverlay::ProjectForm(f) => &f.env_text,
                _ => "",
            },
            InputSlot::ProcSearch => &self.proc_search,
            InputSlot::StartupSearch => &self.startup_search,
            InputSlot::ServiceSearch => &self.service_search,
        }
    }

    pub fn edit_focused_slot(&mut self, f: impl FnOnce(&mut TextField, &mut String)) -> bool {
        let Some(slot) = self.inputs.focused() else {
            return false;
        };
        let mut buf = self.slot_text(slot).to_owned();
        let field = self.inputs.field_mut(slot);
        f(field, &mut buf);
        match slot {
            InputSlot::Palette => self.palette_query = buf,
            InputSlot::HomeSearch => self.home_search = buf,
            InputSlot::ProjSearch => self.proj_search = buf,
            InputSlot::ScriptSearch => self.script_search = buf,
            InputSlot::PortSearch => {
                self.port_search = buf;
                self.port_page = 1;
            }
            InputSlot::QuickPort => self.quick_port_text = buf,
            InputSlot::FileLockPath => self.filelock_path_input = buf,
            InputSlot::PurityCustomProxy => self.purity_custom_proxy_input = buf,
            InputSlot::PurityV2Search => self.purity_v2_search_input = buf,
            InputSlot::PurityV2Dir => self.purity_v2_dir_input = buf,
            InputSlot::PurityAbuseKey => self.purity_abuse_key_input = buf,
            InputSlot::PurityIpqsKey => self.purity_ipqs_key_input = buf,
            InputSlot::LogFilter => self.log_filter_text = buf,
            InputSlot::FormField0 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.work_dir = buf,
                ActiveOverlay::ScriptForm(sf) => sf.path = buf,
                ActiveOverlay::RebootModal(rm) => rm.minutes_text = buf,
                _ => return false,
            },
            InputSlot::FormField1 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.name = buf,
                ActiveOverlay::ScriptForm(sf) => sf.name = buf,
                ActiveOverlay::RebootModal(rm) => rm.daily_time_text = buf,
                _ => return false,
            },
            InputSlot::FormField2 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.start_command = buf,
                ActiveOverlay::ScriptForm(sf) => sf.custom_ports_text = buf,
                _ => return false,
            },
            InputSlot::FormField3 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.custom_ports_text = buf,
                ActiveOverlay::ScriptForm(sf) => sf.notes = buf,
                _ => return false,
            },
            InputSlot::FormField4 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.custom_jdk_home = buf,
                ActiveOverlay::ScriptForm(sf) => sf.access_url = buf,
                _ => return false,
            },
            InputSlot::FormField5 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.spring_profile = buf,
                _ => return false,
            },
            InputSlot::FormField6 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.jvm_args = buf,
                _ => return false,
            },
            InputSlot::FormField7 => match &mut self.overlay {
                ActiveOverlay::ProjectForm(pf) => pf.env_text = buf,
                _ => return false,
            },
            InputSlot::ProcSearch => self.proc_search = buf,
            InputSlot::StartupSearch => self.startup_search = buf,
            InputSlot::ServiceSearch => self.service_search = buf,
        }
        true
    }

    // ==================== 首页排行榜投影 ====================

    pub fn home_project_rank_top10(&self) -> Vec<&ProjectItemVO> {
        let kw = self.home_search.trim().to_ascii_lowercase();
        let mut list: Vec<&ProjectItemVO> = self
            .projects
            .items
            .iter()
            .filter(|p| match self.home_cat {
                ProjCatFilter::All => true,
                ProjCatFilter::Fav => p.favorite,
                ProjCatFilter::Frontend => p.category == "frontend",
                ProjCatFilter::Backend => p.category != "frontend",
            })
            .filter(|p| kw.is_empty() || project_matches_kw(p, &kw))
            .collect();

        list.sort_by(|a, b| {
            b.launch_count
                .cmp(&a.launch_count)
                .then_with(|| b.last_launched_at.cmp(&a.last_launched_at))
                .then_with(|| b.favorite.cmp(&a.favorite))
                .then_with(|| a.name.cmp(&b.name))
        });
        list.truncate(10);
        list
    }

    pub fn home_script_rank_top3(&self) -> Vec<&ScriptItemVO> {
        let mut list: Vec<&ScriptItemVO> = self.scripts.items.iter().collect();
        list.sort_by(|a, b| {
            b.launch_count
                .cmp(&a.launch_count)
                .then_with(|| b.last_launched_at.cmp(&a.last_launched_at))
                .then_with(|| a.name.cmp(&b.name))
        });
        list.truncate(3);
        list
    }

    // ==================== 项目启动器分组/树形投影 ====================

    pub fn filtered_projects(&self) -> Vec<ProjectItemVO> {
        let kw = self.proj_search.trim().to_ascii_lowercase();
        self.projects
            .items
            .iter()
            .filter(|p| match self.proj_cat {
                ProjCatFilter::All => true,
                ProjCatFilter::Fav => p.favorite,
                ProjCatFilter::Frontend => p.category == "frontend",
                ProjCatFilter::Backend => p.category != "frontend",
            })
            .filter(|p| kw.is_empty() || project_matches_kw(p, &kw))
            .cloned()
            .collect()
    }

    pub fn project_tree(&self) -> ProjectTreeBuilt {
        build_project_tree(&self.filtered_projects())
    }

    pub fn is_tree_node_collapsed(&self, node: &ProjectTreeNode) -> bool {
        if !self.proj_search.trim().is_empty() {
            return false;
        }
        self.collapsed_proj_groups.contains(&node.id)
            || (!node.root_dir.is_empty() && self.collapsed_proj_groups.contains(&node.root_dir))
    }

    pub fn is_flat_group_collapsed(&self, root_dir: &str) -> bool {
        if !self.proj_search.trim().is_empty() {
            return false;
        }
        self.collapsed_proj_groups.contains(root_dir)
    }

    pub fn project_groups(&self) -> Vec<ProjectGroupView> {
        let mut grouped: BTreeMap<String, Vec<ProjectItemVO>> = BTreeMap::new();
        for p in self.filtered_projects() {
            let root = if p.root_dir.is_empty() {
                p.work_dir.clone()
            } else {
                p.root_dir.clone()
            };
            grouped.entry(root).or_default().push(p);
        }

        grouped
            .into_iter()
            .map(|(root_dir, items)| {
                let group_name = std::path::Path::new(&root_dir)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&root_dir)
                    .to_owned();
                let running_count = items
                    .iter()
                    .filter(|i| {
                        matches!(
                            i.runtime.state.as_str(),
                            "RUNNING" | "STARTING" | "INSTALLING"
                        )
                    })
                    .count();
                let collapsed = self.is_flat_group_collapsed(&root_dir);
                ProjectGroupView {
                    root_dir,
                    group_name,
                    collapsed,
                    running_count,
                    items,
                }
            })
            .collect()
    }

    // ==================== BAT 脚本筛选投影 ====================

    pub fn filtered_scripts(&self) -> Vec<&ScriptItemVO> {
        let kw = self.script_search.trim().to_ascii_lowercase();
        self.scripts
            .items
            .iter()
            .filter(|s| match self.script_filter {
                ScriptFilter::All => true,
                ScriptFilter::Running => matches!(s.runtime.state.as_str(), "RUNNING" | "STARTING"),
                ScriptFilter::AutoStart => s.auto_start,
                ScriptFilter::Stopped => s.runtime.state == "STOPPED",
                ScriptFilter::Error => matches!(s.runtime.state.as_str(), "ERROR" | "DEGRADED"),
            })
            .filter(|s| {
                kw.is_empty()
                    || s.name.to_ascii_lowercase().contains(&kw)
                    || s.path.to_ascii_lowercase().contains(&kw)
                    || s.access_url.to_ascii_lowercase().contains(&kw)
                    || s.runtime
                        .access_urls
                        .iter()
                        .any(|u| u.to_ascii_lowercase().contains(&kw))
                    || s.expected_ports.iter().any(|p| p.to_string().contains(&kw))
                    || s.runtime
                        .listening_ports
                        .iter()
                        .any(|p| p.to_string().contains(&kw))
            })
            .collect()
    }

    // ==================== 端口与进程监控投影（平铺/聚合/防跳行/排序/分页） ====================

    pub fn build_all_port_rows(&self) -> Vec<PortDisplayRow> {
        let kw = self.port_search.trim().to_ascii_lowercase();
        let owner_map = |port: u16| -> String {
            self.projects
                .port_owner_map
                .get(&port)
                .or_else(|| self.scripts.port_owner_map.get(&port))
                .cloned()
                .unwrap_or_default()
        };

        let filtered: Vec<&PortBindingVO> = self
            .ports
            .items
            .iter()
            .filter(|b| !self.port_listen_only || b.is_listening)
            .filter(|b| self.port_proto == "ALL" || b.protocol == self.port_proto)
            .filter(|b| {
                self.port_status_filter == "ALL"
                    || b.status.eq_ignore_ascii_case(&self.port_status_filter)
            })
            .filter(|b| kw.is_empty() || binding_matches_kw(b, &kw))
            .collect();

        let mut rows: Vec<PortDisplayRow> = match self.port_view {
            PortViewMode::Flat => filtered
                .into_iter()
                .map(|b| {
                    let proc_name = b
                        .process
                        .as_ref()
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "Unknown".to_owned());
                    let exe = b.process.as_ref().map(|p| p.exe.clone()).unwrap_or_default();
                    let cmdline = b
                        .process
                        .as_ref()
                        .map(|p| p.cmdline.clone())
                        .unwrap_or_default();
                    let cpu = b.process.as_ref().and_then(|p| p.cpu_percent).unwrap_or(0.0);
                    let mem = b.process.as_ref().and_then(|p| p.memory_mb).unwrap_or(0.0);
                    let prio = b
                        .process
                        .as_ref()
                        .map(|p| p.priority.clone())
                        .unwrap_or_else(|| "normal".to_owned());
                    let eco = b.process.as_ref().is_some_and(|p| p.efficiency_mode);
                    let ct = b.process.as_ref().map(|p| p.create_time_ns).unwrap_or(0);
                    let addr_summary = if let Some(rp) = b.remote_port {
                        format!("{}:{} -> {}:{rp}", b.local_ip, b.local_port, b.remote_ip)
                    } else {
                        format!("{}:{}", b.local_ip, b.local_port)
                    };
                    let pid_num = b.pid.unwrap_or(0);
                    PortDisplayRow {
                        row_key: format!(
                            "flat:{}:{}:{}:{}:{}",
                            b.protocol,
                            b.local_ip,
                            b.local_port,
                            b.remote_port.unwrap_or(0),
                            pid_num
                        ),
                        pid: b.pid,
                        create_time_ns: ct,
                        local_port: b.local_port,
                        ports_summary: format!(":{}", b.local_port),
                        protocol: b.protocol.clone(),
                        addr_summary,
                        local_ip: b.local_ip.clone(),
                        remote_ip: b.remote_ip.clone(),
                        remote_port: b.remote_port,
                        status: b.status.clone(),
                        is_listening: b.is_listening,
                        proc_name,
                        exe,
                        cmdline,
                        cpu_percent: cpu,
                        memory_mb: mem,
                        priority: prio,
                        efficiency_mode: eco,
                        owner_tag: owner_map(b.local_port),
                        conn_count: 1,
                    }
                })
                .collect(),
            PortViewMode::ProcessGroup => {
                let mut by_pid: BTreeMap<u32, Vec<&PortBindingVO>> = BTreeMap::new();
                for b in filtered {
                    by_pid.entry(b.pid.unwrap_or(0)).or_default().push(b);
                }
                by_pid
                    .into_iter()
                    .map(|(pid, group)| {
                        let first = group[0];
                        let mut uniq_ports: Vec<u16> = group.iter().map(|b| b.local_port).collect();
                        uniq_ports.sort_unstable();
                        uniq_ports.dedup();
                        let ports_summary = if uniq_ports.len() <= 4 {
                            uniq_ports
                                .iter()
                                .map(|p| format!(":{p}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        } else {
                            let head = uniq_ports[..3]
                                .iter()
                                .map(|p| format!(":{p}"))
                                .collect::<Vec<_>>()
                                .join(" ");
                            format!("{head} +{}", uniq_ports.len() - 3)
                        };
                        let has_tcp = group.iter().any(|b| b.protocol == "TCP");
                        let has_udp = group.iter().any(|b| b.protocol == "UDP");
                        let proto = match (has_tcp, has_udp) {
                            (true, true) => "TCP/UDP".to_owned(),
                            (true, false) => "TCP".to_owned(),
                            _ => "UDP".to_owned(),
                        };
                        let owner = uniq_ports
                            .iter()
                            .find_map(|&p| {
                                let o = owner_map(p);
                                (!o.is_empty()).then_some(o)
                            })
                            .unwrap_or_default();
                        let p = first.process.as_ref();
                        PortDisplayRow {
                            row_key: format!("proc:{pid}"),
                            pid: (pid > 0).then_some(pid),
                            create_time_ns: p.map(|x| x.create_time_ns).unwrap_or(0),
                            local_port: uniq_ports[0],
                            ports_summary,
                            protocol: proto,
                            addr_summary: format!("{} 条连接 · {} 端口", group.len(), uniq_ports.len()),
                            local_ip: first.local_ip.clone(),
                            remote_ip: String::new(),
                            remote_port: None,
                            status: if group.iter().any(|b| b.is_listening) {
                                "LISTEN".to_owned()
                            } else {
                                first.status.clone()
                            },
                            is_listening: group.iter().any(|b| b.is_listening),
                            proc_name: p
                                .map(|x| x.name.clone())
                                .unwrap_or_else(|| format!("PID {pid}")),
                            exe: p.map(|x| x.exe.clone()).unwrap_or_default(),
                            cmdline: p.map(|x| x.cmdline.clone()).unwrap_or_default(),
                            cpu_percent: p.and_then(|x| x.cpu_percent).unwrap_or(0.0),
                            memory_mb: p.and_then(|x| x.memory_mb).unwrap_or(0.0),
                            priority: p
                                .map(|x| x.priority.clone())
                                .unwrap_or_else(|| "normal".to_owned()),
                            efficiency_mode: p.is_some_and(|x| x.efficiency_mode),
                            owner_tag: owner,
                            conn_count: group.len(),
                        }
                    })
                    .collect()
            }
        };

        // 若处于 Ctrl 防跳行冻结状态，按冻结键顺序稳定重排
        if self.freeze_port_order && !self.frozen_row_order.is_empty() {
            let order_idx: HashMap<&str, usize> = self
                .frozen_row_order
                .iter()
                .enumerate()
                .map(|(i, k)| (k.as_str(), i))
                .collect();
            rows.sort_by_key(|r| {
                order_idx
                    .get(r.row_key.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
            return rows;
        }

        let asc = self.port_sort_asc;
        rows.sort_by(|a, b| {
            let ord = match self.port_sort_col {
                PortSortCol::LocalPort => a.local_port.cmp(&b.local_port),
                PortSortCol::Protocol => a.protocol.cmp(&b.protocol),
                PortSortCol::LocalAddr => a.addr_summary.cmp(&b.addr_summary),
                PortSortCol::Status => a.status.cmp(&b.status),
                PortSortCol::ProcName => a
                    .proc_name
                    .to_ascii_lowercase()
                    .cmp(&b.proc_name.to_ascii_lowercase()),
                PortSortCol::Cpu => a
                    .cpu_percent
                    .partial_cmp(&b.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal),
                PortSortCol::Memory => a
                    .memory_mb
                    .partial_cmp(&b.memory_mb)
                    .unwrap_or(std::cmp::Ordering::Equal),
            };
            let primary = if asc { ord } else { ord.reverse() };
            primary
                .then_with(|| a.local_port.cmp(&b.local_port))
                .then_with(|| a.pid.unwrap_or(0).cmp(&b.pid.unwrap_or(0)))
        });
        rows
    }

    pub fn visible_port_rows_paged(&self) -> (Vec<PortDisplayRow>, usize, usize) {
        let all = self.build_all_port_rows();
        let total = all.len();
        let page_size = self.port_page_size.max(1);
        let total_pages = total.div_ceil(page_size).max(1);
        let page = self.port_page.clamp(1, total_pages);
        let start = (page - 1) * page_size;
        let paged = all.into_iter().skip(start).take(page_size).collect();
        (paged, total, total_pages)
    }

    pub fn top_load_processes(&self) -> Vec<TopLoadChip> {
        let mut by_pid: HashMap<u32, TopLoadChip> = HashMap::new();
        for b in &self.ports.items {
            let Some(pid) = b.pid else { continue };
            let Some(p) = &b.process else { continue };
            by_pid.entry(pid).or_insert_with(|| TopLoadChip {
                pid,
                name: p.name.clone(),
                memory_mb: p.memory_mb.unwrap_or(0.0),
                cpu_percent: p.cpu_percent.unwrap_or(0.0),
                primary_port: b.local_port,
            });
        }
        let mut list: Vec<TopLoadChip> = by_pid.into_values().collect();
        list.sort_by(|a, b| {
            b.memory_mb
                .partial_cmp(&a.memory_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        list.truncate(5);
        list
    }

    // ==================== v2rayN 节点筛选投影 ====================

    pub fn filtered_v2rayn_nodes(&self) -> Vec<&V2RayNNodeVO> {
        let kw = self.purity_v2_search_input.trim().to_ascii_lowercase();
        let mut nodes: Vec<&V2RayNNodeVO> = self
            .purity_inventory
            .nodes
            .iter()
            .filter(|n| self.purity_sub_filter == "ALL" || n.sub_id == self.purity_sub_filter)
            .filter(|n| {
                self.purity_proto_filter == "ALL"
                    || n.protocol.eq_ignore_ascii_case(&self.purity_proto_filter)
            })
            .filter(|n| {
                kw.is_empty()
                    || n.remarks.to_ascii_lowercase().contains(&kw)
                    || n.address.to_ascii_lowercase().contains(&kw)
                    || n.sub_name.to_ascii_lowercase().contains(&kw)
            })
            .collect();

        if self.purity_sort_by_score {
            nodes.sort_by(|a, b| {
                let sa = self
                    .purity_node_reports
                    .get(&a.index_id)
                    .map(|r| r.score)
                    .unwrap_or(-1);
                let sb = self
                    .purity_node_reports
                    .get(&b.index_id)
                    .map(|r| r.score)
                    .unwrap_or(-1);
                sb.cmp(&sa).then_with(|| a.remarks.cmp(&b.remarks))
            });
        }
        nodes
    }

    // ==================== Velt 风格指令面板 (Ctrl+K) ====================

    pub fn command_palette_items(&self) -> Vec<PaletteCommand> {
        let mut cmds = vec![
            PaletteCommand {
                id: "nav:home".into(),
                title: "前往 工作台".into(),
                subtitle: "高频服务速启与全局运行态势".into(),
                shortcut: "Alt+1".into(),
            },
            PaletteCommand {
                id: "nav:projects".into(),
                title: "前往 本地工程".into(),
                subtitle: "多语言前后端目录树管理与增量秒开".into(),
                shortcut: "Alt+2".into(),
            },
            PaletteCommand {
                id: "nav:scripts".into(),
                title: "前往 托管脚本".into(),
                subtitle: "静默托管本地批处理与中间件脚本".into(),
                shortcut: "Alt+3".into(),
            },
            PaletteCommand {
                id: "nav:ports".into(),
                title: "前往 端口监听".into(),
                subtitle: "实时端口洞察、连接断连与进程调度".into(),
                shortcut: "Alt+4".into(),
            },
            PaletteCommand {
                id: "nav:processes".into(),
                title: "前往 活动进程".into(),
                subtitle: "按应用聚合 / 平铺 / 进程树与深度检查器".into(),
                shortcut: "Alt+5".into(),
            },
            PaletteCommand {
                id: "nav:performance".into(),
                title: "前往 实时遥测".into(),
                subtitle: "多核 CPU 矩阵、内存组成、磁盘与网卡吞吐".into(),
                shortcut: "Alt+6".into(),
            },
            PaletteCommand {
                id: "nav:startup".into(),
                title: "前往 自启管理".into(),
                subtitle: "管理注册表与启动文件夹登录自启项".into(),
                shortcut: "Alt+7".into(),
            },
            PaletteCommand {
                id: "nav:services".into(),
                title: "前往 系统服务".into(),
                subtitle: "Windows 后台服务启停与启动策略管理".into(),
                shortcut: "Alt+8".into(),
            },
            PaletteCommand {
                id: "nav:memory".into(),
                title: "前往 内存优化".into(),
                subtitle: "物理/提交/缓存明细、轻度与深度释放".into(),
                shortcut: "Alt+9".into(),
            },
            PaletteCommand {
                id: "act:clean-mem-gentle".into(),
                title: "执行轻度内存优化 (clean mem)".into(),
                subtitle: "释放非受保护进程工作集与低优先级待机缓存".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:clean-mem-deep".into(),
                title: "执行深度内存优化 (clean mem deep)".into(),
                subtitle: "深度回收待机清单、修改页与系统文件缓存".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:reboot-schedule".into(),
                title: "设置本机定时重启（倒计时 / 每天定点）".into(),
                subtitle: "配置 Windows 自动重启倒计时或每日定点重启计划".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "nav:filelock".into(),
                title: "前往 占用解锁".into(),
                subtitle: "RestartManager 定位锁死文件的进程".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "nav:purity".into(),
                title: "前往 网络体检".into(),
                subtitle: "IP 纯净度评分、DNS 泄漏与 12 项平台解锁".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "nav:settings".into(),
                title: "前往 偏好设置".into(),
                subtitle: "外观主题、浅/深模式、浮窗、定时重启与备份".into(),
                shortcut: "Ctrl+,".into(),
            },
            PaletteCommand {
                id: "act:refresh".into(),
                title: "立即刷新当前工作台数据".into(),
                subtitle: "强制重新采集端口、项目与脚本运行状态".into(),
                shortcut: "F5".into(),
            },
            PaletteCommand {
                id: "act:toggle-mode".into(),
                title: "切换浅色 / 深色外观模式".into(),
                subtitle: "即时同步 Direct2D 表面与窗口标题栏".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:cycle-theme".into(),
                title: "切换主题风格 (Paper / Fluent / Neutral)".into(),
                subtitle: format!("当前主题：{}", self.theme_id.label()),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:toggle-pill".into(),
                title: "显示 / 隐藏桌面悬浮胶囊 (Floating Pill)".into(),
                subtitle: "高 DPI 迷你悬浮监控条，实时查看 CPU/内存与托管服务数".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:pick-project".into(),
                title: "选择项目文件夹自动识别并导入".into(),
                subtitle: "支持 Vue/React/Spring Boot/Go/Rust/Python/.NET".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:pick-script".into(),
                title: "浏览添加 .bat / .cmd / .lnk 脚本".into(),
                subtitle: "自动静态解析工作目录与端口".into(),
                shortcut: String::new(),
            },
            PaletteCommand {
                id: "act:export-csv".into(),
                title: "导出当前端口与进程列表为 CSV 报表".into(),
                subtitle: "带 UTF-8 BOM，Excel 打开无乱码".into(),
                shortcut: String::new(),
            },
        ];

        // 动态追加高频项目快速直启命令
        for p in self.projects.items.iter().take(8) {
            let running = matches!(p.runtime.state.as_str(), "RUNNING" | "STARTING");
            cmds.push(PaletteCommand {
                id: format!("proj:toggle:{}", p.id),
                title: format!(
                    "{}项目：{}",
                    if running { "停止" } else { "启动" },
                    p.name
                ),
                subtitle: format!("{} · {}", p.framework, p.start_command),
                shortcut: if running { "运行中".into() } else { "未启动".into() },
            });
        }

        let kw = self.palette_query.trim().to_ascii_lowercase();
        if kw.is_empty() {
            return cmds;
        }
        cmds.into_iter()
            .filter(|c| {
                c.title.to_ascii_lowercase().contains(&kw)
                    || c.subtitle.to_ascii_lowercase().contains(&kw)
                    || c.id.to_ascii_lowercase().contains(&kw)
            })
            .collect()
    }

    // ==================== CSV 导出与配置备份 ====================

    pub fn export_ports_csv(&self) -> String {
        let rows = self.build_all_port_rows();
        let mut out = String::from("\u{FEFF}端口,协议,地址/连接,状态,PID,进程名,CPU(%),内存(MB),归属服务,可执行路径,命令行\r\n");
        for r in rows {
            let fields = [
                r.ports_summary,
                r.protocol,
                r.addr_summary,
                r.status,
                r.pid.map(|p| p.to_string()).unwrap_or_default(),
                r.proc_name,
                format!("{:.1}", r.cpu_percent),
                format!("{:.1}", r.memory_mb),
                r.owner_tag,
                r.exe,
                r.cmdline,
            ];
            let line = fields
                .into_iter()
                .map(|v| csv_escape(&v))
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&line);
            out.push_str("\r\n");
        }
        out
    }

    pub fn build_config_backup(
        projects: Vec<ProjectConfigItem>,
        scripts: Vec<ScriptConfigItem>,
    ) -> AppConfigBackupVO {
        AppConfigBackupVO {
            version: APP_VERSION.to_owned(),
            exported_at: Local::now().to_rfc3339(),
            projects,
            scripts,
        }
    }

    // ==================== 二期 Velt 进程 / 启动项 / 服务投影 ====================

    pub fn visible_process_rows(&self) -> Vec<ProcessDisplayRow> {
        let kw = self.proc_search.trim().to_ascii_lowercase();
        let filtered: Vec<&SystemProcessItemVO> = self
            .sys_processes
            .items
            .iter()
            .filter(|p| match self.proc_cat {
                ProcCatFilter::All => true,
                ProcCatFilter::App => p.category == "app",
                ProcCatFilter::Background => p.category == "background",
                ProcCatFilter::System => p.category == "system",
            })
            .filter(|p| kw.is_empty() || proc_matches_query(p, &kw))
            .collect();

        match self.proc_view {
            ProcViewMode::Flat => {
                let mut rows: Vec<ProcessDisplayRow> = filtered
                    .into_iter()
                    .map(|p| item_to_proc_row(p, 0))
                    .collect();
                sort_proc_rows(&mut rows, self.proc_sort_col, self.proc_sort_asc);
                rows
            }
            ProcViewMode::Grouped => {
                let mut by_name: BTreeMap<String, Vec<&SystemProcessItemVO>> = BTreeMap::new();
                for p in filtered {
                    by_name
                        .entry(p.name.to_ascii_lowercase())
                        .or_default()
                        .push(p);
                }
                let mut groups: Vec<(ProcessDisplayRow, Vec<ProcessDisplayRow>)> = by_name
                    .into_iter()
                    .map(|(gkey, list)| {
                        if list.len() == 1 {
                            (item_to_proc_row(list[0], 0), Vec::new())
                        } else {
                            let first = list[0];
                            let sum_cpu: f64 = list.iter().map(|x| x.cpu_percent).sum();
                            let sum_mem: f64 = list.iter().map(|x| x.memory_mb).sum();
                            let sum_threads: u32 = list.iter().map(|x| x.thread_count).sum();
                            let sum_ports: usize = list.iter().map(|x| x.listening_ports_count).sum();
                            let expanded = self.proc_expanded_groups.contains(&gkey);
                            let header = ProcessDisplayRow {
                                is_group_header: true,
                                group_key: gkey,
                                group_count: list.len(),
                                expanded,
                                indent: 0,
                                pid: first.pid,
                                ppid: first.ppid,
                                name: first.name.clone(),
                                exe: first.exe.clone(),
                                category: first.category.clone(),
                                runtime_tag: first.runtime_tag.clone(),
                                thread_count: sum_threads,
                                cpu_percent: (sum_cpu * 10.0).round() / 10.0,
                                memory_mb: (sum_mem * 10.0).round() / 10.0,
                                priority: first.priority.clone(),
                                efficiency_mode: list.iter().all(|x| x.efficiency_mode),
                                create_time_ns: first.create_time_ns,
                                listening_ports_count: sum_ports,
                                is_protected: list.iter().any(|x| x.is_protected),
                            };
                            let mut children: Vec<ProcessDisplayRow> = if expanded {
                                list.into_iter().map(|c| item_to_proc_row(c, 1)).collect()
                            } else {
                                Vec::new()
                            };
                            sort_proc_rows(&mut children, self.proc_sort_col, self.proc_sort_asc);
                            (header, children)
                        }
                    })
                    .collect();

                groups.sort_by(|(a, _), (b, _)| {
                    compare_proc_row(a, b, self.proc_sort_col, self.proc_sort_asc)
                });
                let mut out = Vec::with_capacity(groups.len());
                for (hdr, kids) in groups {
                    out.push(hdr);
                    out.extend(kids);
                }
                out
            }
            ProcViewMode::Tree => {
                let id_set: HashSet<u32> = filtered.iter().map(|p| p.pid).collect();
                let mut children_map: HashMap<u32, Vec<&SystemProcessItemVO>> = HashMap::new();
                let mut roots = Vec::new();
                for p in &filtered {
                    if p.ppid != 0 && p.ppid != p.pid && id_set.contains(&p.ppid) {
                        children_map.entry(p.ppid).or_default().push(*p);
                    } else {
                        roots.push(*p);
                    }
                }
                roots.sort_by(|a, b| {
                    b.memory_mb
                        .partial_cmp(&a.memory_mb)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                let mut out = Vec::with_capacity(filtered.len());
                let mut visited = HashSet::new();
                fn dfs<'a>(
                    node: &'a SystemProcessItemVO,
                    depth: usize,
                    cmap: &HashMap<u32, Vec<&'a SystemProcessItemVO>>,
                    visited: &mut HashSet<u32>,
                    out: &mut Vec<ProcessDisplayRow>,
                ) {
                    if !visited.insert(node.pid) || depth > 8 {
                        return;
                    }
                    out.push(item_to_proc_row(node, depth));
                    if let Some(kids) = cmap.get(&node.pid) {
                        for k in kids {
                            dfs(k, depth + 1, cmap, visited, out);
                        }
                    }
                }
                for r in roots {
                    dfs(r, 0, &children_map, &mut visited, &mut out);
                }
                out
            }
        }
    }

    pub fn filtered_startup_items(&self) -> Vec<&StartupItemVO> {
        let kw = self.startup_search.trim().to_ascii_lowercase();
        self.startup_items
            .iter()
            .filter(|it| {
                kw.is_empty()
                    || it.name.to_ascii_lowercase().contains(&kw)
                    || it.command.to_ascii_lowercase().contains(&kw)
                    || it.source_label.to_ascii_lowercase().contains(&kw)
            })
            .collect()
    }

    pub fn filtered_windows_services(&self) -> Vec<&WindowsServiceVO> {
        let kw = self.service_search.trim().to_ascii_lowercase();
        self.windows_services
            .iter()
            .filter(|s| match self.service_filter {
                ServiceFilter::All => true,
                ServiceFilter::Running => s.status == "RUNNING",
                ServiceFilter::Stopped => s.status == "STOPPED",
            })
            .filter(|s| {
                kw.is_empty()
                    || s.name.to_ascii_lowercase().contains(&kw)
                    || s.display_name.to_ascii_lowercase().contains(&kw)
                    || s.description.to_ascii_lowercase().contains(&kw)
                    || s.pid.is_some_and(|p| p.to_string().contains(&kw))
            })
            .collect()
    }
}

/// 支持 `*` 与 `?` 的通配符匹配（对标 Velt 进程搜索通配符特性）
pub fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn proc_matches_query(p: &SystemProcessItemVO, kw: &str) -> bool {
    if kw.contains('*') || kw.contains('?') {
        return wildcard_matches(kw, &p.name.to_ascii_lowercase())
            || wildcard_matches(kw, &p.exe.to_ascii_lowercase());
    }
    p.name.to_ascii_lowercase().contains(kw)
        || p.pid.to_string().contains(kw)
        || p.runtime_tag.to_ascii_lowercase().contains(kw)
        || p.exe.to_ascii_lowercase().contains(kw)
}

fn item_to_proc_row(p: &SystemProcessItemVO, indent: usize) -> ProcessDisplayRow {
    ProcessDisplayRow {
        is_group_header: false,
        group_key: p.name.to_ascii_lowercase(),
        group_count: 1,
        expanded: false,
        indent,
        pid: p.pid,
        ppid: p.ppid,
        name: p.name.clone(),
        exe: p.exe.clone(),
        category: p.category.clone(),
        runtime_tag: p.runtime_tag.clone(),
        thread_count: p.thread_count,
        cpu_percent: p.cpu_percent,
        memory_mb: p.memory_mb,
        priority: p.priority.clone(),
        efficiency_mode: p.efficiency_mode,
        create_time_ns: p.create_time_ns,
        listening_ports_count: p.listening_ports_count,
        is_protected: p.is_protected,
    }
}

fn compare_proc_row(
    a: &ProcessDisplayRow,
    b: &ProcessDisplayRow,
    col: ProcSortCol,
    asc: bool,
) -> std::cmp::Ordering {
    let ord = match col {
        ProcSortCol::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
        ProcSortCol::Pid => a.pid.cmp(&b.pid),
        ProcSortCol::Cpu => a
            .cpu_percent
            .partial_cmp(&b.cpu_percent)
            .unwrap_or(std::cmp::Ordering::Equal),
        ProcSortCol::Memory => a
            .memory_mb
            .partial_cmp(&b.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal),
        ProcSortCol::Threads => a.thread_count.cmp(&b.thread_count),
    };
    if asc { ord } else { ord.reverse() }.then_with(|| a.pid.cmp(&b.pid))
}

fn sort_proc_rows(rows: &mut [ProcessDisplayRow], col: ProcSortCol, asc: bool) {
    rows.sort_by(|a, b| compare_proc_row(a, b, col, asc));
}

fn project_matches_kw(p: &ProjectItemVO, kw: &str) -> bool {
    p.name.to_ascii_lowercase().contains(kw)
        || p.work_dir.to_ascii_lowercase().contains(kw)
        || p.framework.to_ascii_lowercase().contains(kw)
        || p.expected_ports.iter().any(|pt| pt.to_string().contains(kw))
        || p.runtime
            .listening_ports
            .iter()
            .any(|pt| pt.to_string().contains(kw))
}

fn binding_matches_kw(b: &PortBindingVO, kw: &str) -> bool {
    if b.local_port.to_string().contains(kw) || b.local_ip.to_ascii_lowercase().contains(kw) {
        return true;
    }
    if let Some(pid) = b.pid
        && pid.to_string().contains(kw)
    {
        return true;
    }
    if let Some(p) = &b.process {
        return p.name.to_ascii_lowercase().contains(kw)
            || p.exe.to_ascii_lowercase().contains(kw)
            || p.cmdline.to_ascii_lowercase().contains(kw);
    }
    false
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// 将逗号/空格分隔的端口字符串解析为有效端口列表
pub fn parse_ports_csv(raw: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for tok in raw.split([',', ';', ' ', '，']) {
        if let Ok(p) = tok.trim().parse::<u16>()
            && p > 0
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out.sort_unstable();
    out
}

/// 将多行 `KEY=VALUE` 文本解析为有序环境变量映射
pub fn parse_env_overrides(raw: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim();
            if !key.is_empty() {
                out.insert(key.to_owned(), v.trim().to_owned());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pm_core::ProcessInfoVO;

    #[test]
    fn text_field_utf8_editing_and_selection() {
        let mut mgr = TextInputManager::default();
        mgr.focus(InputSlot::PortSearch);
        let mut s = String::new();
        let f = mgr.field_mut(InputSlot::PortSearch);
        f.insert_str(&mut s, "你好Rust");
        assert_eq!(s, "你好Rust");
        f.move_caret(&s, CaretMove::Left, true);
        f.move_caret(&s, CaretMove::Left, true);
        assert_eq!(f.selected_text(&s), "st");
        f.insert_str(&mut s, "端口");
        assert_eq!(s, "你好Ru端口");
        f.select_all(&s);
        assert_eq!(f.cut_selection(&mut s), "你好Ru端口");
        assert!(s.is_empty());
    }

    #[test]
    fn home_rank_top10_and_project_groups() {
        let mut st = AppState::from_settings(&UiSettings::default(), 100, true);
        for i in 0..12 {
            st.projects.items.push(ProjectItemVO {
                id: format!("p{i}"),
                name: format!("svc-{i}"),
                root_dir: if i < 6 { r"D:\work\group-a".into() } else { r"D:\work\group-b".into() },
                work_dir: format!(r"D:\work\svc-{i}"),
                category: if i % 2 == 0 { "frontend".into() } else { "backend".into() },
                launch_count: i as u32 * 3,
                ..Default::default()
            });
        }
        let top = st.home_project_rank_top10();
        assert_eq!(top.len(), 10);
        assert_eq!(top[0].id, "p11");
        assert_eq!(st.project_groups().len(), 2);
    }

    #[test]
    fn port_process_aggregation_and_csv_escape() {
        let mut st = AppState::from_settings(&UiSettings::default(), 100, true);
        let proc_vo = ProcessInfoVO {
            pid: 5555,
            name: "node.exe".into(),
            cmdline: "node \"server,app.js\"".into(),
            memory_mb: Some(128.5),
            ..Default::default()
        };
        st.ports.items = vec![
            PortBindingVO {
                protocol: "TCP".into(),
                local_ip: "127.0.0.1".into(),
                local_port: 3000,
                status: "LISTEN".into(),
                is_listening: true,
                pid: Some(5555),
                process: Some(proc_vo.clone()),
                ..Default::default()
            },
            PortBindingVO {
                protocol: "TCP".into(),
                local_ip: "127.0.0.1".into(),
                local_port: 5173,
                status: "LISTEN".into(),
                is_listening: true,
                pid: Some(5555),
                process: Some(proc_vo),
                ..Default::default()
            },
        ];

        st.port_view = PortViewMode::ProcessGroup;
        let rows = st.build_all_port_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].conn_count, 2);
        assert!(rows[0].ports_summary.contains(":3000"));
        assert!(rows[0].ports_summary.contains(":5173"));

        let csv = st.export_ports_csv();
        assert!(csv.starts_with('\u{FEFF}'));
        assert!(csv.contains("\"node \"\"server,app.js\"\"\""));
    }

    #[test]
    fn velt_process_views_and_wildcard_search() {
        assert!(wildcard_matches("chr*e.exe", "chrome.exe"));
        assert!(wildcard_matches("webview?.exe", "webview2.exe"));
        assert!(wildcard_matches("web?view*", "web-view2.exe"));
        assert!(!wildcard_matches("web?view*", "webview2.exe"));
        assert!(!wildcard_matches("java*", "node.exe"));

        let mut st = AppState::from_settings(&UiSettings::default(), 100, true);
        st.sys_processes.items = vec![
            SystemProcessItemVO {
                pid: 1000,
                ppid: 1,
                name: "chrome.exe".into(),
                category: "app".into(),
                memory_mb: 320.0,
                ..Default::default()
            },
            SystemProcessItemVO {
                pid: 1001,
                ppid: 1000,
                name: "chrome.exe".into(),
                category: "app".into(),
                memory_mb: 180.0,
                ..Default::default()
            },
            SystemProcessItemVO {
                pid: 2000,
                ppid: 1,
                name: "node.exe".into(),
                category: "background".into(),
                memory_mb: 90.0,
                ..Default::default()
            },
        ];

        st.proc_view = ProcViewMode::Grouped;
        let grouped = st.visible_process_rows();
        assert_eq!(grouped.len(), 2);
        assert!(grouped[0].is_group_header);
        assert_eq!(grouped[0].group_count, 2);
        assert_eq!(grouped[0].memory_mb, 500.0);

        st.proc_view = ProcViewMode::Tree;
        let tree = st.visible_process_rows();
        assert_eq!(tree.len(), 3);
        assert_eq!(tree[0].pid, 1000);
        assert_eq!(tree[1].pid, 1001);
        assert_eq!(tree[1].indent, 1);

        st.proc_search = "chr*".into();
        st.proc_view = ProcViewMode::Flat;
        assert_eq!(st.visible_process_rows().len(), 2);
    }

    #[test]
    fn compact_project_tree_hierarchy_compression_and_search_expand() {
        let mut st = AppState::from_settings(&UiSettings::default(), 100, true);
        let mk = |id: &str, name: &str, root: &str, sub: &str, lang: &str, running: bool| {
            let mut p = ProjectItemVO {
                id: id.into(),
                name: name.into(),
                root_dir: root.into(),
                work_dir: root.into(),
                sub_module: sub.into(),
                language: lang.into(),
                ..Default::default()
            };
            p.runtime.state = if running { "RUNNING".into() } else { "STOPPED".into() };
            p
        };

        st.projects.items = vec![
            // D:\cd-work\cd-credit-platform：含 2 个 modules/* 服务（应建折叠子模块）+ 1 个 gateway/*（应压缩直出带前缀）
            mk("c1", "auth-svc", r"D:\cd-work\cd-credit-platform", "modules/auth", "Java", true),
            mk("c2", "credit-svc", r"D:\cd-work\cd-credit-platform", "modules/credit", "Java", false),
            mk("c3", "gw-app", r"D:\cd-work\cd-credit-platform", "gateway/app", "Java", false),
            // D:\cd-work\cheng_du_credit：2 个服务
            mk("d1", "cdc-api", r"D:\cd-work\cheng_du_credit", "api", "Java", false),
            mk("d2", "cdc-job", r"D:\cd-work\cheng_du_credit", "job", "Java", false),
            // D:\sxt-work\smt：2 个服务
            mk("s1", "smt-core", r"D:\sxt-work\smt", "core", "Java", false),
            mk("s2", "smt-web", r"D:\sxt-work\smt", "web", "Node.js", false),
            // D:\sxt-work\smt-web\*：两个单服务项目，共享 smt-web 工作区且各自直出为叶子
            mk("w1", "shang_pin_fang_ent_web", r"D:\sxt-work\smt-web\shang_pin_fang_ent_web", "", "Node.js", false),
            mk("w2", "shang_pin_fang_supervise_web", r"D:\sxt-work\smt-web\shang_pin_fang_supervise_web", "", "Node.js", true),
            // D:\sxt-work\ydjg-service\backend：单链单服务，应直出在 D:\sxt-work 下并保留前缀 ydjg-service
            mk("b1", "backend", r"D:\sxt-work\ydjg-service\backend", "", "Python", false),
        ];

        let built = st.project_tree();
        // 单盘符 D:\ 自动解包 -> 顶层仅 2 个工作区：D:\cd-work 与 D:\sxt-work
        assert_eq!(built.roots.len(), 2);
        assert_eq!(built.roots[0].kind, ProjectTreeNodeKind::Workspace);
        assert_eq!(built.roots[0].name, r"D:\cd-work");
        assert_eq!(built.roots[0].stats.total, 5);
        assert_eq!(built.roots[0].stats.active, 1);
        assert_eq!(built.roots[0].active_ids, vec!["c1"]);
        assert_eq!(built.roots[0].idle_ids.len(), 4);

        // D:\cd-work -> [cd-credit-platform, cheng_du_credit]
        assert_eq!(built.roots[0].children.len(), 2);
        let plat = &built.roots[0].children[0];
        assert_eq!(plat.kind, ProjectTreeNodeKind::Project);
        assert_eq!(plat.name, "cd-credit-platform");
        assert_eq!(plat.children.len(), 2);
        assert_eq!(plat.children[0].kind, ProjectTreeNodeKind::Submodule);
        assert_eq!(plat.children[0].name, "modules");
        assert_eq!(plat.children[0].children.len(), 2);
        assert_eq!(plat.children[1].kind, ProjectTreeNodeKind::Service);
        assert_eq!(plat.children[1].name, "gw-app");
        assert_eq!(plat.children[1].path_prefix, "gateway");

        // D:\sxt-work -> [smt(Project), smt-web(Workspace -> 2 leaves), backend(Service with prefix ydjg-service)]
        let sxt = &built.roots[1];
        assert_eq!(sxt.kind, ProjectTreeNodeKind::Workspace);
        assert_eq!(sxt.name, r"D:\sxt-work");
        assert_eq!(sxt.stats.total, 5);
        assert_eq!(sxt.stats.active, 1);
        assert_eq!(sxt.children.len(), 3);
        assert_eq!(sxt.children[0].kind, ProjectTreeNodeKind::Project);
        assert_eq!(sxt.children[0].name, "smt");
        assert_eq!(sxt.children[1].kind, ProjectTreeNodeKind::Workspace);
        assert_eq!(sxt.children[1].name, "smt-web");
        assert_eq!(sxt.children[1].children.len(), 2);
        assert_eq!(sxt.children[1].children[0].kind, ProjectTreeNodeKind::Service);
        assert_eq!(sxt.children[1].children[0].path_prefix, "");
        assert_eq!(sxt.children[2].kind, ProjectTreeNodeKind::Service);
        assert_eq!(sxt.children[2].name, "backend");
        assert_eq!(sxt.children[2].path_prefix, "ydjg-service");

        // 折叠与搜索自动展开 + 技术栈缩写与节点查找
        assert_eq!(built.roots[0].stats.stack_tag, "Java");
        assert_eq!(built.roots[1].children[1].stats.stack_tag, "Node/TS");
        assert!(built.find_node(&built.roots[1].children[1].id).is_some());

        st.collapsed_proj_groups = built.all_folder_ids.iter().cloned().collect();
        assert!(st.is_tree_node_collapsed(&built.roots[0]));
        st.proj_search = "backend".into();
        assert!(!st.is_tree_node_collapsed(&built.roots[0]));
    }

    #[test]
    fn top_level_single_service_keeps_project_folder_while_nested_flattens() {
        let mut st = AppState::from_settings(&UiSettings::default(), 100, true);
        let mk = |id: &str, name: &str, root: &str, work: &str, sub: &str, lang: &str| {
            let mut p = ProjectItemVO {
                id: id.into(),
                name: name.into(),
                root_dir: root.into(),
                work_dir: work.into(),
                sub_module: sub.into(),
                language: lang.into(),
                ..Default::default()
            };
            p.runtime.state = "STOPPED".into();
            p
        };

        // 场景 1：与多项目工作区并存时，顶层单服务项目 D:\rust-spaces\dydraft 保留可折叠 Project 目录
        st.projects.items = vec![
            mk("s1", "a-svc", r"D:\sxt-work\smt", r"D:\sxt-work\smt\a", "a", "Java"),
            mk("s2", "b-svc", r"D:\sxt-work\smt", r"D:\sxt-work\smt\b", "b", "Java"),
            mk(
                "b1",
                "backend",
                r"D:\sxt-work\ydjg-service\backend",
                r"D:\sxt-work\ydjg-service\backend",
                "",
                "Python",
            ),
            mk(
                "r1",
                "dydraft",
                r"D:\rust-spaces\dydraft",
                r"D:\rust-spaces\dydraft\crates\dydraft",
                "crates/dydraft",
                "Rust",
            ),
        ];

        let built = st.project_tree();
        assert_eq!(built.roots.len(), 2);

        // 顶层单服务 D:\rust-spaces\dydraft 保留为 Project 目录节点，使用完整路径名按自然序排在 D:\sxt-work 前
        let rust_root = &built.roots[0];
        assert_eq!(rust_root.kind, ProjectTreeNodeKind::Project);
        assert_eq!(rust_root.name, r"D:\rust-spaces\dydraft");
        assert_eq!(rust_root.dir_path, r"D:\rust-spaces\dydraft");
        assert_eq!(rust_root.root_dir, r"D:\rust-spaces\dydraft");
        assert_eq!(rust_root.stats.total, 1);
        assert_eq!(rust_root.stats.stack_tag, "Rust");
        assert!(built.all_folder_ids.contains(&rust_root.id));
        assert_eq!(rust_root.children.len(), 1);
        assert_eq!(rust_root.children[0].kind, ProjectTreeNodeKind::Service);
        assert_eq!(rust_root.children[0].name, "dydraft");
        assert_eq!(rust_root.children[0].path_prefix, "crates");

        assert_eq!(built.roots[1].kind, ProjectTreeNodeKind::Workspace);
        assert_eq!(built.roots[1].name, r"D:\sxt-work");
        // 非顶层单服务 ydjg-service/backend 仍直出为叶子
        assert_eq!(built.roots[1].children[1].kind, ProjectTreeNodeKind::Service);
        assert_eq!(built.roots[1].children[1].path_prefix, "ydjg-service");

        // 场景 2：全列表仅剩单个顶层项目时，仍保留顶层 Project 目录节点并使用完整路径名
        st.projects.items = vec![mk(
            "r1",
            "dydraft",
            r"D:\rust-spaces\dydraft",
            r"D:\rust-spaces\dydraft",
            "",
            "Rust",
        )];
        let single = st.project_tree();
        assert_eq!(single.roots.len(), 1);
        assert_eq!(single.roots[0].kind, ProjectTreeNodeKind::Project);
        assert_eq!(single.roots[0].name, r"D:\rust-spaces\dydraft");
        assert_eq!(single.roots[0].children.len(), 1);
        assert_eq!(single.roots[0].children[0].kind, ProjectTreeNodeKind::Service);
        assert_eq!(single.roots[0].children[0].path_prefix, "");
    }
}
