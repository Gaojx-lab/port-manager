use pm_state::{
    InputSlot, NavTab, PerfSubTab, PortSortCol, PortViewMode, ProcCatFilter, ProcSortCol,
    ProcViewMode, ProjCatFilter, ProjViewMode, PurityMode, PurityTab, ScriptFilter, ServiceFilter,
    ThemeId, ThemeMode,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitCursor {
    Arrow,
    Hand,
    IBeam,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: Rect,
    pub action: UiAction,
    pub cursor: HitCursor,
}

/// 顶层交互动作枚举（覆盖 7 大页面、标题栏、模态框与快捷操作）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    Noop,
    // 窗口控制与导航
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    SelectTab(NavTab),
    ToggleSidebar,
    ToggleThemeMode,
    SetThemeId(ThemeId),
    SetThemeMode(ThemeMode),
    ToggleFloatingPill,
    SetRefreshInterval(u32),
    OpenCommandPalette,
    FocusInput(InputSlot),
    ClearInput(InputSlot),
    RefreshNow,
    RequestAdminRelaunch,
    StagePrimaryAction,

    // 首页排行榜
    HomeSetCat(ProjCatFilter),
    HomeToggleSelectProj(String),
    HomeSelectIdleProjs,
    HomeClearProjSel,
    HomeBatchStartProjs,
    HomeBatchStopProjs,
    HomeStartFavProjs,
    HomeStopAllProjs,
    HomeToggleSelectScript(String),
    HomeSelectIdleScripts,
    HomeClearScriptSel,
    HomeBatchStartScripts,
    HomeBatchStopScripts,
    HomeCopyText(String, String),

    // 项目启动器
    ProjSetCat(ProjCatFilter),
    ProjSetView(ProjViewMode),
    ProjExpandAll,
    ProjCollapseAll,
    ProjToggleGroup(String),
    ProjStartGroup(String),
    ProjStopGroup(String),
    ProjDeleteGroup(String),
    ProjBatchStartIds(Vec<String>),
    ProjBatchStopIds(Vec<String>),
    ProjOpenNodeMenu(String),
    ProjOpenServiceMenu(String),
    ProjSelectService(String),
    ProjPickDir,
    ProjOpenManualAdd,
    ProjOpenEdit(String),
    ProjStart(String),
    ProjRebuildStart(String),
    ProjInstallDeps(String),
    ProjStop(String),
    ProjRestart(String),
    ProjToggleFav(String),
    ProjDelete(String),
    ProjOpenLogs(String),
    ProjOpenUrl(String),
    ProjOpenExplorer(String),
    RefreshToolchains,

    // BAT 脚本工作台
    ScriptSetFilter(ScriptFilter),
    ScriptBrowseAdd,
    ScriptOpenManualAdd,
    ScriptOpenEdit(String),
    ScriptStartAll,
    ScriptStartAutoStarts,
    ScriptStopAll,
    ScriptStart(String),
    ScriptStop(String),
    ScriptRestart(String),
    ScriptToggleAutoStart(String),
    ScriptMoveOrder(String, i32),
    ScriptDelete(String),
    ScriptOpenLogs(String),
    ScriptOpenUrl(String),
    ScriptOpenExplorer(String),
    ScriptOpenMenu(String),
    ScriptSelect(String),

    // 端口与进程监控
    PortSetView(PortViewMode),
    PortSetListenOnly(bool),
    PortSetProto(String),
    PortCycleStatusFilter,
    PortSort(PortSortCol),
    PortPagePrev,
    PortPageNext,
    PortSetPageSize(usize),
    PortSelectRow(String),
    PortToggleSelectPid(u32),
    PortToggleSelectAllVisible,
    PortClearBatchSel,
    PortBatchEco,
    PortBatchKill,
    PortQuickFill(u16),
    PortToggleFavoriteQuick,
    PortQuickProbe,
    PortQuickDetail,
    PortQuickKill,
    PortFilterKeyword(String),
    PortExportCsv,
    PortOpenDetail(u16),
    PortRequestKillPort(u16),
    PortRequestKillPid(u32, String),
    PortCloseTcp(String, u16, String, u16, u32),
    PortOpenContextMenu(String),

    // 文件占用解锁
    FileLockPickFile,
    FileLockPickDir,
    FileLockInspect,
    FileLockUnlockAll,
    FileLockKillPid(u32, String),
    FileLockOpenExplorer,

    // 代理纯度检测 & v2rayN
    PuritySetTab(PurityTab),
    PuritySetMode(PurityMode),
    PurityToggleSettings,
    PurityPickV2Dir,
    PuritySaveConfig,
    PurityClearKeys,
    PurityRunCheck,
    PurityCopyReport,
    PurityUseDetectedProxy(String),
    PuritySelectHistory(usize),
    PurityRefreshV2,
    PurityCycleSubFilter,
    PurityCycleProtoFilter,
    PurityToggleSortScore,
    PurityToggleFastBatch,
    PurityToggleSelectAllV2,
    PurityToggleSelectV2Node(String),
    PurityRunV2Node(String),
    PurityStartBatch,
    PurityCancelBatch,

    // 设置与配置备份
    BackupExport,
    BackupImport,
    OpenRebootModal,
    RebootModalSetMode(bool),
    RebootModalPresetMinutes(u32),
    RebootModalPresetDaily(String),
    RebootConfirmSchedule,
    RebootCancelSchedule,

    // 模态框与浮层交互
    CloseOverlay,
    PaletteExecute(String),
    KillToggleTree,
    KillToggleForce,
    KillToggleListenOnly,
    KillConfirmExecute,
    LogToggleAutoScroll,
    LogCopy,
    LogClear,
    CandidatesToggle(usize),
    CandidatesSelectAll,
    CandidatesSelectNone,
    CandidatesImport,
    FormSetProjCategory(String),
    FormAutoDetectDir,
    FormSetJvmPreset(String),
    FormBrowseScriptPath,
    FormToggleScriptAutoStart,
    FormSaveProject,
    FormSaveScript,
    CloseGuardHideBg,
    CloseGuardMinimize,
    CloseGuardQuitAll,

    // 二期 Velt 进程管理
    ProcSetView(ProcViewMode),
    ProcSetCat(ProcCatFilter),
    ProcSort(ProcSortCol),
    ProcToggleGroup(String),
    ProcSelectPid(u32),
    ProcOpenDetail(u32),
    ProcKillPid(u32, String),
    ProcSetPriority(u32, i64, String),
    ProcToggleEco(u32, i64, bool),
    ProcOpenExplorer(String),

    // 二期 Velt 性能监控
    PerfSetSubTab(PerfSubTab),

    // 二期 Velt 开机启动项
    StartupAddBrowse,
    StartupToggleEnabled(String, bool),
    StartupRemove(String),
    StartupOpenExplorer(String),

    // 二期 Velt Windows 服务
    ServiceSetFilter(ServiceFilter),
    ServiceStart(String),
    ServiceStop(String),
    ServiceRestart(String),
    ServiceCycleStartType(String, String),

    // 二期 Velt 内存清理
    MemoryCleanGentle,
    MemoryCleanDeep,
    MemorySetAutoThreshold(u8),
    MemorySetAutoInterval(u32),
}
