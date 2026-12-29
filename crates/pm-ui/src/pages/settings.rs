use pm_core::{
    APP_VERSION,
    config::default_data_dir,
    sys_reboot::{format_countdown_hms, format_target_datetime_now},
};
use pm_state::{AppState, RebootMode, ThemeId, ThemeMode};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染对标 Velt 风格的设置与配置备份页（三套主题实时切换、浅深模式、浮窗开关、刷新频率、提权与备份）
pub fn draw_settings_page(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    scroll_y: f32,
) -> f32 {
    let mut y = area.y - scroll_y;

    // 1. 主题与外观卡片（三套像素级主题实时切换 + 浅/深模式）
    let th_r = Rect::new(area.x, y, area.w, 186.0);
    ctx.card(th_r);
    ctx.painter.draw_text(
        "外观与主题风格（参考 Velt 三套原生主题，零 WebView2 即时切换）",
        Rect::new(th_r.x + 16.0, th_r.y + 14.0, th_r.w - 190.0, 22.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.tab_pill(
        Rect::new(th_r.x + th_r.w - 156.0, th_r.y + 12.0, 68.0, 26.0),
        "浅色模式",
        state.theme_mode == ThemeMode::Light,
        UiAction::SetThemeMode(ThemeMode::Light),
    );
    ctx.tab_pill(
        Rect::new(th_r.x + th_r.w - 84.0, th_r.y + 12.0, 68.0, 26.0),
        "深色模式",
        state.theme_mode == ThemeMode::Dark,
        UiAction::SetThemeMode(ThemeMode::Dark),
    );

    let card_gap = 14.0;
    let tw = (th_r.w - 32.0 - card_gap * 2.0) / 3.0;
    let theme_descs = [
        (
            ThemeId::VeltPaper,
            "Velt Paper",
            "顶部导航 + 渐变天空 + Cobalt Blue 极简质感",
        ),
        (
            ThemeId::Fluent,
            "WinUI 3 / Fluent",
            "可折叠左侧导航 + Mica 分层表面 + Fluent 控件",
        ),
        (
            ThemeId::Neutral,
            "Neutral 极简灰",
            "Shadcn Zinc 高对比纯灰描边卡片 + 紧凑侧栏",
        ),
    ];
    for (i, (tid, title, desc)) in theme_descs.iter().enumerate() {
        let cr = Rect::new(
            th_r.x + 16.0 + i as f32 * (tw + card_gap),
            th_r.y + 52.0,
            tw,
            116.0,
        );
        let active = state.theme_id == *tid;
        ctx.painter.fill_rounded_rect(
            cr,
            8.0,
            if active {
                ctx.theme.selected
            } else {
                ctx.theme.subtle
            },
        );
        ctx.painter.stroke_rounded_rect(
            cr,
            8.0,
            if active {
                ctx.theme.accent
            } else {
                ctx.theme.border
            },
            if active { 1.8 } else { 1.0 },
        );
        // 迷你布局示意条
        let preview_r = Rect::new(cr.x + 12.0, cr.y + 12.0, cr.w - 24.0, 42.0);
        ctx.painter
            .fill_rounded_rect(preview_r, 5.0, ctx.theme.surface);
        if *tid == ThemeId::VeltPaper {
            ctx.painter.fill_rounded_rect(
                Rect::new(preview_r.x, preview_r.y, preview_r.w, 12.0),
                4.0,
                ctx.theme.accent_soft,
            );
        } else {
            ctx.painter.fill_rounded_rect(
                Rect::new(preview_r.x, preview_r.y, 28.0, preview_r.h),
                4.0,
                ctx.theme.accent_soft,
            );
        }
        ctx.painter.draw_text(
            title,
            Rect::new(cr.x + 12.0, cr.y + 62.0, cr.w - 24.0, 20.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            desc,
            Rect::new(cr.x + 12.0, cr.y + 84.0, cr.w - 24.0, 20.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.push_hit(cr, UiAction::SetThemeId(*tid), HitCursor::Hand);
    }

    y += 198.0;

    // 2. 监控、桌面浮窗胶囊、定时重启与系统权限卡片
    let sys_r = Rect::new(area.x, y, area.w, 248.0);
    ctx.card(sys_r);
    ctx.painter.draw_text(
        "运行监控、桌面悬浮胶囊与系统集成",
        Rect::new(sys_r.x + 16.0, sys_r.y + 14.0, 360.0, 22.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );

    // 行 1：自动刷新频率
    let mut ry = sys_r.y + 48.0;
    ctx.painter.draw_text(
        "自动刷新间隔",
        Rect::new(sys_r.x + 16.0, ry, 200.0, 28.0),
        FontStyle::BodyMedium,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        "控制端口与项目/脚本运行状态自动采样周期（按住 Ctrl 键可随时冻结列表防跳行）",
        Rect::new(sys_r.x + 16.0, ry + 22.0, sys_r.w - 310.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    let mut rx = sys_r.x + sys_r.w - 16.0;
    for (ms, lbl) in [(10_000u32, "10s"), (5000, "5s"), (3000, "3s"), (0, "手动")] {
        rx -= 56.0;
        ctx.tab_pill(
            Rect::new(rx, ry + 4.0, 52.0, 26.0),
            lbl,
            state.refresh_interval_ms == ms,
            UiAction::SetRefreshInterval(ms),
        );
    }

    // 行 2：桌面悬浮胶囊
    ry += 48.0;
    ctx.painter
        .draw_line(sys_r.x + 16.0, ry - 4.0, sys_r.x + sys_r.w - 16.0, ry - 4.0, ctx.theme.border, 1.0);
    ctx.painter.draw_text(
        "高 DPI 桌面悬浮胶囊 (Floating Pill)",
        Rect::new(sys_r.x + 16.0, ry, 280.0, 24.0),
        FontStyle::BodyMedium,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        "置顶显示实时 CPU / 内存占用与托管服务数，支持自由拖拽，单击即可呼出主窗口",
        Rect::new(sys_r.x + 16.0, ry + 22.0, sys_r.w - 220.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.button(
        Rect::new(sys_r.x + sys_r.w - 116.0, ry + 6.0, 100.0, 28.0),
        if state.floating_pill_enabled {
            "已开启 · 关闭"
        } else {
            "开启浮窗"
        },
        if state.floating_pill_enabled {
            BtnKind::Primary
        } else {
            BtnKind::Secondary
        },
        true,
        UiAction::ToggleFloatingPill,
    );

    // 行 3：管理员权限与全局热键
    ry += 50.0;
    ctx.painter
        .draw_line(sys_r.x + 16.0, ry - 4.0, sys_r.x + sys_r.w - 16.0, ry - 4.0, ctx.theme.border, 1.0);
    ctx.painter.draw_text(
        &format!(
            "运行权限：{}  ·  全局呼出热键：Ctrl + Alt + P",
            if state.is_admin {
                "管理员模式（支持断 TCP 连接与完整进程控制）"
            } else {
                "普通权限"
            }
        ),
        Rect::new(sys_r.x + 16.0, ry + 6.0, sys_r.w - 180.0, 24.0),
        FontStyle::BodyMedium,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    if !state.is_admin {
        ctx.button(
            Rect::new(sys_r.x + sys_r.w - 136.0, ry + 4.0, 120.0, 28.0),
            "以管理员身份重启",
            BtnKind::Primary,
            true,
            UiAction::RequestAdminRelaunch,
        );
    }

    // 行 4：本机定时重启计划
    ry += 48.0;
    ctx.painter.draw_line(
        sys_r.x + 16.0,
        ry - 4.0,
        sys_r.x + sys_r.w - 16.0,
        ry - 4.0,
        ctx.theme.border,
        1.0,
    );
    ctx.painter.draw_text(
        "本机定时重启计划",
        Rect::new(sys_r.x + 16.0, ry, 200.0, 24.0),
        FontStyle::BodyMedium,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    let active_rem = state.reboot_remaining_secs();
    let (rb_desc, rb_col) = if let Some(rem) = active_rem {
        let mode_lbl = if state.reboot_mode == RebootMode::Daily {
            format!("每天 {}", state.reboot_daily_time)
        } else {
            "单次倒计时".to_owned()
        };
        (
            format!(
                "已启用 [{mode_lbl}] · 剩余 {} · 预计 {} 重启",
                format_countdown_hms(rem),
                format_target_datetime_now(state.reboot_target_epoch)
            ),
            if rem <= 60 {
                ctx.theme.danger
            } else {
                ctx.theme.amber
            },
        )
    } else {
        (
            "支持按间隔倒计时或每天定点重启本机，触发前先优雅关闭托管服务并留 15 秒缓冲"
                .to_owned(),
            ctx.theme.text_3,
        )
    };
    ctx.painter.draw_text(
        &rb_desc,
        Rect::new(sys_r.x + 16.0, ry + 22.0, sys_r.w - 230.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        rb_col,
    );
    if active_rem.is_some() {
        ctx.button(
            Rect::new(sys_r.x + sys_r.w - 102.0, ry + 6.0, 86.0, 28.0),
            "取消计划",
            BtnKind::Danger,
            true,
            UiAction::RebootCancelSchedule,
        );
        ctx.button(
            Rect::new(sys_r.x + sys_r.w - 196.0, ry + 6.0, 86.0, 28.0),
            "修改计划",
            BtnKind::Secondary,
            true,
            UiAction::OpenRebootModal,
        );
    } else {
        ctx.button(
            Rect::new(sys_r.x + sys_r.w - 116.0, ry + 6.0, 100.0, 28.0),
            "设置定时重启",
            BtnKind::Secondary,
            true,
            UiAction::OpenRebootModal,
        );
    }

    y += 260.0;

    // 3. 全局配置备份与环境信息卡片
    let bk_r = Rect::new(area.x, y, area.w, 126.0);
    ctx.card(bk_r);
    ctx.painter.draw_text(
        "配置备份、迁移与本机数据目录",
        Rect::new(bk_r.x + 16.0, bk_r.y + 14.0, 320.0, 22.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        &format!(
            "版本 v{APP_VERSION} (Rust Direct2D 原生版)  ·  配置目录（兼容 Go 版）：{}",
            default_data_dir().display()
        ),
        Rect::new(bk_r.x + 16.0, bk_r.y + 42.0, bk_r.w - 32.0, 20.0),
        FontStyle::SmallMono,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    ctx.button(
        Rect::new(bk_r.x + 16.0, bk_r.y + 76.0, 144.0, 30.0),
        "导出配置备份 (.json)",
        BtnKind::Primary,
        true,
        UiAction::BackupExport,
    );
    ctx.button(
        Rect::new(bk_r.x + 170.0, bk_r.y + 76.0, 152.0, 30.0),
        "从备份文件导入恢复...",
        BtnKind::Secondary,
        true,
        UiAction::BackupImport,
    );
    ctx.button(
        Rect::new(bk_r.x + 332.0, bk_r.y + 76.0, 134.0, 30.0),
        "重新扫描开发工具链",
        BtnKind::Secondary,
        true,
        UiAction::RefreshToolchains,
    );

    (y - (area.y - scroll_y)) + 146.0
}
