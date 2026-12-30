use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 软件元数据与当前运行权限状态
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppMetaVO {
    pub app_name: String,
    pub version: String,
    pub self_pid: u32,
    pub is_admin: bool,
}

/// 进程详情展示模型
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProcessInfoVO {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub exe: String,
    pub cmdline: String,
    pub username: String,
    pub status: String,
    pub memory_mb: Option<f64>,
    pub cpu_percent: Option<f64>,
    pub priority: String,
    pub efficiency_mode: bool,
    pub create_time: String,
    pub create_time_ns: i64,
    pub is_protected: bool,
    pub protect_reason: String,
}

/// 本地固定磁盘分区空间快照
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DiskSpaceVO {
    pub mount: String,
    pub used_gb: f64,
    pub total_gb: f64,
    pub free_gb: f64,
    pub used_percent: f64,
}

/// 首页本机常用状态与开机时长概览
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HostOverviewVO {
    pub hostname: String,
    pub username: String,
    pub os_version: String,
    pub arch: String,
    pub cpu_model: String,
    pub uptime_seconds: u64,
    pub boot_time: String,
    pub lan_ip: String,
    pub proxy_enabled: bool,
    pub proxy_summary: String,
    pub process_count: u32,
    pub thread_count: u32,
    pub handle_count: u32,
    pub disks: Vec<DiskSpaceVO>,
}

/// 整机 CPU 与物理内存实时遥测及 60s 滚动历史曲线
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemTelemetryVO {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub memory_used_gb: f64,
    pub memory_total_gb: f64,
    pub logical_cores: usize,
    pub cpu_history: Vec<f64>,
    pub memory_history: Vec<f64>,
    pub sampled_at_ms: i64,
    pub host: HostOverviewVO,
}

/// 单条端口与网络连接绑定展示模型
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PortBindingVO {
    pub protocol: String,
    pub ip_version: String,
    pub local_ip: String,
    pub local_port: u16,
    pub remote_ip: String,
    pub remote_port: Option<u16>,
    pub status: String,
    pub is_listening: bool,
    pub pid: Option<u32>,
    pub process: Option<ProcessInfoVO>,
}

/// 端口列表查询聚合结果
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PortListResponseVO {
    pub total: usize,
    pub listening_count: usize,
    pub unique_ports: usize,
    pub unique_pids: usize,
    pub self_pid: u32,
    pub elapsed_ms: f64,
    pub telemetry: Option<SystemTelemetryVO>,
    pub items: Vec<PortBindingVO>,
}

/// 单端口深度诊断详情
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PortDetailVO {
    pub port: u16,
    pub is_occupied: bool,
    pub has_listener: bool,
    pub bindings: Vec<PortBindingVO>,
    pub processes: Vec<ProcessInfoVO>,
}

/// 本地端口 TCP 握手延迟与 HTTP 响应探测结果
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PortProbeResultVO {
    pub port: u16,
    pub host: String,
    pub tcp_reachable: bool,
    pub tcp_latency_ms: f64,
    pub http_status: u16,
    pub http_server: String,
    pub summary: String,
}

/// 被终止的单个进程结果明细
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct KilledProcessItemVO {
    pub pid: u32,
    pub name: String,
    pub role: String,
    pub outcome: String,
}

/// 进程终止操作汇总结果
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct KillResultVO {
    pub target_ports: Vec<u16>,
    pub root_pids: Vec<u32>,
    pub force: bool,
    pub kill_tree: bool,
    pub killed_count: usize,
    pub details: Vec<KilledProcessItemVO>,
}

/// 不断进程断开单条已建立 IPv4 TCP 连接请求
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CloseTcpConnectionRequest {
    pub local_ip: String,
    pub local_port: u16,
    pub remote_ip: String,
    pub remote_port: u16,
    pub pid: u32,
}

/// 调整进程调度优先级请求（带 create_time_ns 防 PID 复用）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SetProcessPriorityRequest {
    pub pid: u32,
    pub create_time_ns: i64,
    pub priority: String,
}

/// 切换进程 EcoQoS 效率模式请求
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SetProcessEfficiencyRequest {
    pub pid: u32,
    pub create_time_ns: i64,
    pub enable: bool,
}

/// 单个占用目标文件/目录的进程详情
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FileLockProcessVO {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    pub cmdline: String,
    pub app_type: String,
    pub service_name: String,
    pub lock_reason: String,
    pub memory_mb: Option<f64>,
    pub cpu_percent: Option<f64>,
    pub create_time_ns: i64,
    pub is_protected: bool,
    pub protect_reason: String,
}

/// 文件或目录占用诊断结果汇总
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FileLockInspectVO {
    pub target_path: String,
    pub is_dir: bool,
    pub scanned_files: usize,
    pub locked_count: usize,
    pub killable_count: usize,
    pub processes: Vec<FileLockProcessVO>,
}

/// 一键解除文件占用请求
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UnlockFileRequest {
    pub target_path: String,
    pub pids: Vec<u32>,
    pub force: bool,
    pub kill_tree: bool,
}

// ==================== BAT 脚本工作台 DTO / VO ====================

/// 持久化的单个 BAT 脚本纳管配置项（与 Go 版 scripts.json 100% 兼容）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptConfigItem {
    pub id: String,
    pub name: String,
    pub path: String,
    pub custom_ports: Vec<u16>,
    pub learned_ports: Vec<u16>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub access_url: String,
    #[serde(default)]
    pub auto_start: bool,
    pub notes: String,
    pub launch_count: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_launched_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SaveScriptRequest {
    pub id: String,
    pub name: String,
    pub path: String,
    pub custom_ports: Vec<u16>,
    pub access_url: String,
    pub auto_start: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptStaticProfileVO {
    pub raw_entry_path: String,
    pub resolved_bat_path: String,
    pub is_shortcut: bool,
    pub encoding: String,
    pub effective_work_dir: String,
    pub title: String,
    pub env_vars: BTreeMap<String, String>,
    pub commands: Vec<String>,
    pub executables: Vec<String>,
    pub sub_scripts: Vec<String>,
    pub has_background_start: bool,
    pub has_pause: bool,
    pub delay_seconds: u32,
    pub service_kind: String,
    pub inferred_ports: Vec<u16>,
    pub inferred_urls: Vec<String>,
    pub script_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptRuntimeVO {
    pub state: String,
    pub state_label: String,
    pub managed: bool,
    pub root_pid: Option<u32>,
    pub active_pids: Vec<u32>,
    pub processes: Vec<ProcessInfoVO>,
    pub listening_ports: Vec<u16>,
    pub access_urls: Vec<String>,
    pub established_count: usize,
    pub remote_endpoints: Vec<String>,
    pub total_memory_mb: f64,
    pub started_at: String,
    pub uptime_seconds: i64,
    pub last_exit_code: Option<i32>,
    pub diagnosis: String,
    pub port_conflicts: Vec<PortBindingVO>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptItemVO {
    pub id: String,
    pub name: String,
    pub path: String,
    pub expected_ports: Vec<u16>,
    pub access_url: String,
    pub auto_start: bool,
    pub notes: String,
    pub launch_count: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_launched_at: String,
    pub file_exists: bool,
    pub profile: ScriptStaticProfileVO,
    pub runtime: ScriptRuntimeVO,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptBatchStartResultVO {
    pub requested_count: usize,
    pub started_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub started_ids: Vec<String>,
    pub skipped_ids: Vec<String>,
    pub conflict_ids: Vec<String>,
    pub conflict_details: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptListResponseVO {
    pub total: usize,
    pub running_count: usize,
    pub starting_count: usize,
    pub error_count: usize,
    pub auto_start_count: usize,
    pub port_owner_map: BTreeMap<u16, String>,
    pub items: Vec<ScriptItemVO>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScriptLogVO {
    pub script_id: String,
    pub lines: Vec<String>,
    pub total_lines: usize,
    pub source_type: String,
    pub source_path: String,
    pub hint: String,
}

// ==================== 多语言前后端项目启动器 DTO / VO ====================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ToolchainSummaryVO {
    pub jdks: BTreeMap<String, String>,
    pub maven_bin: String,
    pub gradle_bin: String,
    pub node_bin: String,
    pub npm_bin: String,
    pub pnpm_bin: String,
    pub yarn_bin: String,
    pub bun_bin: String,
    pub go_bin: String,
    pub python_bin: String,
    pub uv_bin: String,
    pub poetry_bin: String,
    pub cargo_bin: String,
    pub rustc_bin: String,
    pub dotnet_bin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DetectedCandidateVO {
    pub name: String,
    pub description: String,
    pub root_dir: String,
    pub work_dir: String,
    pub sub_module: String,
    pub category: String,
    pub language: String,
    pub framework: String,
    pub package_manager: String,
    pub java_version: String,
    pub matched_jdk_home: String,
    pub available_scripts: Vec<String>,
    pub default_command: String,
    pub install_command: String,
    pub deps_installed: bool,
    pub inferred_ports: Vec<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectInspectResultVO {
    pub selected_dir: String,
    pub is_multi_module: bool,
    pub candidates: Vec<DetectedCandidateVO>,
    pub toolchains: ToolchainSummaryVO,
}

/// 持久化保存的项目纳管配置项（与 Go 版 projects.json 100% 兼容）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectConfigItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub root_dir: String,
    pub work_dir: String,
    pub sub_module: String,
    pub category: String,
    pub language: String,
    pub framework: String,
    pub package_manager: String,
    pub java_version: String,
    pub custom_jdk_home: String,
    pub start_command: String,
    pub install_command: String,
    pub custom_ports: Vec<u16>,
    pub learned_ports: Vec<u16>,
    pub env_overrides: BTreeMap<String, String>,
    pub favorite: bool,
    pub jvm_args: String,
    pub spring_profile: String,
    pub launch_count: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_launched_at: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SaveProjectRequest {
    pub id: String,
    pub name: String,
    pub description: String,
    pub root_dir: String,
    pub work_dir: String,
    pub sub_module: String,
    pub category: String,
    pub language: String,
    pub framework: String,
    pub package_manager: String,
    pub java_version: String,
    pub custom_jdk_home: String,
    pub start_command: String,
    pub install_command: String,
    pub custom_ports: Vec<u16>,
    pub env_overrides: BTreeMap<String, String>,
    pub favorite: bool,
    pub jvm_args: String,
    pub spring_profile: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectRuntimeVO {
    pub state: String,
    pub state_label: String,
    pub managed: bool,
    pub active_pids: Vec<u32>,
    pub processes: Vec<ProcessInfoVO>,
    pub listening_ports: Vec<u16>,
    pub access_urls: Vec<String>,
    pub total_memory_mb: f64,
    pub uptime_seconds: i64,
    pub deps_installed: bool,
    pub effective_jdk: String,
    pub diagnosis: String,
    pub port_conflicts: Vec<PortBindingVO>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectItemVO {
    pub id: String,
    pub name: String,
    pub description: String,
    pub root_dir: String,
    pub work_dir: String,
    pub sub_module: String,
    pub category: String,
    pub language: String,
    pub framework: String,
    pub package_manager: String,
    pub java_version: String,
    pub custom_jdk_home: String,
    pub start_command: String,
    pub install_command: String,
    pub available_options: Vec<String>,
    pub expected_ports: Vec<u16>,
    pub env_overrides: BTreeMap<String, String>,
    pub favorite: bool,
    pub jvm_args: String,
    pub spring_profile: String,
    pub launch_count: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_launched_at: String,
    pub dir_exists: bool,
    pub runtime: ProjectRuntimeVO,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectBatchStartResultVO {
    pub requested_count: usize,
    pub started_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub started_ids: Vec<String>,
    pub skipped_ids: Vec<String>,
    pub conflict_ids: Vec<String>,
    pub conflict_details: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectListResponseVO {
    pub total: usize,
    pub running_count: usize,
    pub starting_count: usize,
    pub favorite_count: usize,
    pub frontend_count: usize,
    pub backend_count: usize,
    pub port_owner_map: BTreeMap<u16, String>,
    pub toolchains: ToolchainSummaryVO,
    pub items: Vec<ProjectItemVO>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfigBackupVO {
    pub version: String,
    pub exported_at: String,
    pub projects: Vec<ProjectConfigItem>,
    pub scripts: Vec<ScriptConfigItem>,
}

// ==================== 代理节点纯度检测与 v2rayN DTO / VO ====================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityConfigVO {
    pub v2rayn_dir: String,
    pub has_abuseipdb_key: bool,
    pub abuseipdb_key_masked: String,
    pub has_ipqs_key: bool,
    pub ipqs_key_masked: String,
    pub custom_proxy_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavePurityConfigRequest {
    pub v2rayn_dir: String,
    pub abuseipdb_key: String,
    pub clear_abuse_key: bool,
    pub ipqs_key: String,
    pub clear_ipqs_key: bool,
    pub custom_proxy_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct V2RayNSubVO {
    pub id: String,
    pub remarks: String,
    pub node_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct V2RayNNodeVO {
    pub index_id: String,
    pub remarks: String,
    pub sub_id: String,
    pub sub_name: String,
    pub protocol: String,
    pub config_type: i32,
    pub address: String,
    pub port: u16,
    pub network: String,
    pub security: String,
    pub is_active: bool,
    pub cached_delay_ms: i32,
    pub can_isolate_test: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unsupported_msg: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct V2RayNInventoryVO {
    pub detected: bool,
    pub install_dir: String,
    pub db_path: String,
    pub active_index_id: String,
    pub active_remarks: String,
    pub local_port: u16,
    pub singbox_ready: bool,
    pub xray_ready: bool,
    pub system_proxy_on: bool,
    pub system_proxy_url: String,
    pub detected_proxies: Vec<String>,
    pub subscriptions: Vec<V2RayNSubVO>,
    pub nodes: Vec<V2RayNNodeVO>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityCheckRequest {
    pub mode: String,
    pub proxy_url: String,
    pub v2rayn_node_id: String,
    pub skip_services: bool,
    pub include_direct: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityBatchRequest {
    pub node_ids: Vec<String>,
    pub concurrency: usize,
    pub skip_services: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityDeductionVO {
    pub reason: String,
    pub points: i32,
    pub level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PuritySourceResultVO {
    pub source: String,
    pub ok: bool,
    pub latency_ms: i64,
    pub ip: String,
    pub country_code: String,
    pub country: String,
    pub asn: String,
    pub org: String,
    pub network_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk_score: Option<i32>,
    pub is_proxy: bool,
    pub is_vpn: bool,
    pub is_tor: bool,
    pub is_datacenter: bool,
    pub is_abuser: bool,
    pub is_mobile: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityServiceCheckVO {
    pub id: String,
    pub name: String,
    pub category: String,
    pub status: String,
    pub label: String,
    pub detail: String,
    pub http_code: u16,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
    pub latency_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityDNSCheckVO {
    pub ok: bool,
    pub dns_ip: String,
    pub dns_geo: String,
    pub leak_suspect: bool,
    pub summary: String,
    pub latency_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityReportVO {
    pub checked_at: String,
    pub elapsed_ms: i64,
    pub mode: String,
    pub target_label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub node_id: String,
    pub proxy_used: String,
    pub score: i32,
    pub grade: String,
    pub verdict: String,
    pub deductions: Vec<PurityDeductionVO>,
    pub exit_ipv4: String,
    pub exit_ipv6: String,
    pub direct_ipv4: String,
    pub direct_ipv6: String,
    pub proxy_effective: bool,
    pub ipv6_leak_suspect: bool,
    pub country: String,
    pub country_code: String,
    pub region: String,
    pub city: String,
    pub timezone: String,
    pub cloudflare_colo: String,
    pub cloudflare_warp: String,
    pub asn: String,
    pub org: String,
    pub isp: String,
    pub network_type: String,
    pub network_type_label: String,
    pub native_status: String,
    pub native_label: String,
    pub is_proxy: bool,
    pub is_vpn: bool,
    pub is_tor: bool,
    pub is_datacenter: bool,
    pub is_abuser: bool,
    pub is_mobile: bool,
    pub risk_score: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abuseipdb_score: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipqs_fraud_score: Option<i32>,
    pub dns_check: PurityDNSCheckVO,
    pub sources: Vec<PuritySourceResultVO>,
    pub services: Vec<PurityServiceCheckVO>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PurityBatchProgressVO {
    pub task_id: String,
    pub total: usize,
    pub completed: usize,
    pub current: String,
    pub done: bool,
    pub canceled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<PurityReportVO>,
}

/// Rust 原生端持久化 UI 偏好设置（独立落盘为 rust_ui_settings.json，不破坏 Go 旧配置）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// "velt-paper" | "fluent" | "neutral"
    pub theme_id: String,
    /// "dark" | "light"
    pub theme_mode: String,
    /// 自动刷新间隔（毫秒，0=手动）
    pub refresh_interval_ms: u32,
    /// 是否显示高 DPI 桌面悬浮胶囊
    pub floating_pill_enabled: bool,
    /// Fluent / Neutral 左侧栏折叠状态
    pub sidebar_collapsed: bool,
    /// 端口收藏列表
    pub favorite_ports: Vec<u16>,
    /// 浮窗记忆位置
    pub pill_x: Option<i32>,
    pub pill_y: Option<i32>,
    /// 内存自动清理阈值（%，0=关闭）
    pub auto_clean_threshold_pct: u8,
    /// 内存定时自动清理间隔（分钟，0=关闭）
    pub auto_clean_interval_min: u32,
    /// 本机定时重启模式（"off" | "countdown" | "daily"）
    pub reboot_mode: String,
    /// 本机定时重启目标 Unix 时间戳（秒）
    pub reboot_target_epoch: i64,
    /// 每天定点重启时间（HH:MM，如 "04:00"）
    pub reboot_daily_time: String,
    /// 上次自定义倒计时分钟数（用于弹窗回显）
    pub reboot_last_interval_min: u32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme_id: "velt-paper".to_owned(),
            theme_mode: "dark".to_owned(),
            refresh_interval_ms: 3000,
            floating_pill_enabled: false,
            sidebar_collapsed: false,
            favorite_ports: vec![3000, 5173, 8080, 6379, 8848],
            pill_x: None,
            pill_y: None,
            auto_clean_threshold_pct: 0,
            auto_clean_interval_min: 0,
            reboot_mode: "off".to_owned(),
            reboot_target_epoch: 0,
            reboot_daily_time: "04:00".to_owned(),
            reboot_last_interval_min: 60,
        }
    }
}

// ==================== 二期 Velt 五大系统任务管理模块模型 ====================

/// 全系统进程条目（对标 Velt Processes）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemProcessItemVO {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: String,
    pub category: String, // "app" | "background" | "system"
    pub runtime_tag: String,
    pub thread_count: u32,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub priority: String,
    pub efficiency_mode: bool,
    pub create_time_ns: i64,
    pub listening_ports_count: usize,
    pub is_protected: bool,
    pub protect_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemProcessListVO {
    pub total_processes: usize,
    pub total_threads: u64,
    pub app_count: usize,
    pub background_count: usize,
    pub system_count: usize,
    pub top_memory_proc: String,
    pub elapsed_ms: f64,
    pub items: Vec<SystemProcessItemVO>,
}

/// 单个进程的深度检查器详情
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProcessDeepDetailVO {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: String,
    pub cmdline: String,
    pub cwd: String,
    pub runtime_tag: String,
    pub thread_count: u32,
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub priority: String,
    pub efficiency_mode: bool,
    pub create_time: String,
    pub create_time_ns: i64,
    pub is_protected: bool,
    pub protect_reason: String,
    pub child_pids: Vec<u32>,
    pub bindings: Vec<PortBindingVO>,
}

/// 网卡吞吐快照
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NetAdapterVO {
    pub name: String,
    pub description: String,
    pub is_hardware: bool,
    pub is_default_egress: bool,
    pub rx_bytes_per_sec: u64,
    pub tx_bytes_per_sec: u64,
    pub link_speed_mbps: u64,
}

/// 性能监控全量快照（多核 CPU + 内存组成 + 磁盘吞吐 + 网卡吞吐 + 60s 历史）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PerformanceSnapshotVO {
    pub cpu_total_percent: f64,
    pub per_core_cpu: Vec<f64>,
    pub cpu_history: Vec<f64>,
    pub mem_used_bytes: u64,
    pub mem_avail_bytes: u64,
    pub mem_total_bytes: u64,
    pub mem_percent: f64,
    pub mem_history: Vec<f64>,
    pub commit_total_bytes: u64,
    pub commit_limit_bytes: u64,
    pub system_cache_bytes: u64,
    pub kernel_paged_bytes: u64,
    pub kernel_nonpaged_bytes: u64,
    pub disk_active_percent: f64,
    pub disk_read_bps: u64,
    pub disk_write_bps: u64,
    pub disk_history: Vec<f64>,
    pub net_rx_bps: u64,
    pub net_tx_bps: u64,
    pub net_history_kbps: Vec<f64>,
    pub adapters: Vec<NetAdapterVO>,
}

/// 开机启动应用项（对标 Velt Startup）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StartupItemVO {
    pub id: String,
    pub name: String,
    pub command: String,
    pub source: String,       // "hkcu" | "hklm" | "folder"
    pub source_label: String, // "当前用户注册表" | "系统注册表" | "启动文件夹"
    pub enabled: bool,
    pub is_protected: bool,
}

/// Windows 系统服务条目（对标 Velt Services）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WindowsServiceVO {
    pub name: String,
    pub display_name: String,
    pub pid: Option<u32>,
    pub status: String,       // "RUNNING" | "STOPPED" | "PAUSED" | "PENDING" | "OTHER"
    pub status_label: String,
    pub start_type: String,   // "AUTO" | "AUTO_DELAYED" | "MANUAL" | "DISABLED" | "SYSTEM"
    pub start_label: String,
    pub description: String,
    pub is_critical: bool,
}

/// 内存清理模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryCleanMode {
    Gentle,
    Deep,
}

/// 单次内存清理报告
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MemoryCleanReportVO {
    pub timestamp: String,
    pub trigger: String,
    pub mode_label: String,
    pub before_used_bytes: u64,
    pub after_used_bytes: u64,
    pub freed_bytes: u64,
    pub before_pct: u8,
    pub after_pct: u8,
    pub trimmed_processes: usize,
    pub elevated_needed: bool,
    pub message: String,
}

/// 内存清理页面总览快照
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MemoryOverviewVO {
    pub phys_total_bytes: u64,
    pub phys_avail_bytes: u64,
    pub phys_used_bytes: u64,
    pub phys_percent: u8,
    pub commit_total_bytes: u64,
    pub commit_limit_bytes: u64,
    pub system_cache_bytes: u64,
    pub kernel_paged_bytes: u64,
    pub kernel_nonpaged_bytes: u64,
    pub history: Vec<MemoryCleanReportVO>,
}
