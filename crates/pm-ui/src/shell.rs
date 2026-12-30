use pm_core::APP_VERSION;
use pm_state::{AppState, NavTab, ThemeMode};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

pub const TITLEBAR_H: f32 = 46.0;
pub const PAGE_HEAD_H: f32 = 58.0;

pub struct ShellLayout {
    pub content_rect: Rect,
    pub caption_rects: Vec<Rect>,
}

fn nav_icon(tab: NavTab) -> IconGlyph {
    match tab {
        NavTab::Home => IconGlyph::Home,
        NavTab::Projects => IconGlyph::Projects,
        NavTab::Scripts => IconGlyph::Scripts,
        NavTab::Ports => IconGlyph::Ports,
        NavTab::Processes => IconGlyph::Processes,
        NavTab::Performance => IconGlyph::Cpu,
        NavTab::Startup => IconGlyph::Startup,
        NavTab::Services => IconGlyph::Services,
        NavTab::Memory => IconGlyph::Memory,
        NavTab::FileLock => IconGlyph::Unlock,
        NavTab::Purity => IconGlyph::Shield,
        NavTab::Settings => IconGlyph::Settings,
    }
}

fn nav_badge_count(state: &AppState, tab: NavTab) -> Option<usize> {
    match tab {
        NavTab::Home => {
            let n = state.projects.running_count + state.scripts.running_count;
            (n > 0).then_some(n)
        }
        NavTab::Projects => (state.projects.running_count > 0).then_some(state.projects.running_count),
        NavTab::Scripts => (state.scripts.running_count > 0).then_some(state.scripts.running_count),
        NavTab::Ports => (state.ports.listening_count > 0).then_some(state.ports.listening_count),
        NavTab::Processes => {
            (state.sys_processes.total_processes > 0).then_some(state.sys_processes.total_processes)
        }
        NavTab::Memory => (state.memory_overview.phys_percent > 0)
            .then_some(state.memory_overview.phys_percent as usize),
        _ => None,
    }
}

fn primary_action_label(tab: NavTab) -> Option<&'static str> {
    match tab {
        NavTab::Home | NavTab::Projects => Some("+ 添加工程"),
        NavTab::Scripts => Some("+ 添加脚本"),
        NavTab::Ports => Some("导出 CSV"),
        NavTab::Processes => Some("轻度释放"),
        NavTab::Performance => Some("立即采样"),
        NavTab::Startup => Some("+ 新增自启"),
        NavTab::Services => Some("刷新服务"),
        NavTab::Memory => Some("深度优化"),
        NavTab::FileLock => Some("选择文件..."),
        NavTab::Purity => Some("开始体检"),
        NavTab::Settings => Some("导出备份"),
    }
}

/// 绘制 Velt Paper（顶部导航）或 WinUI 3 Fluent / Neutral（可折叠左侧导航）窗口壳，返回主页面可滚动内容区
pub fn draw_shell(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    win_w: f32,
    win_h: f32,
) -> ShellLayout {
    ctx.painter.clear(ctx.theme.surface);
    let mut caption_rects = Vec::new();

    if !ctx.theme.uses_left_nav {
        // ==================== Velt Paper: 顶部渐变天空 + 水平主导航 ====================
        ctx.painter.fill_vertical_gradient(
            Rect::new(0.0, 0.0, win_w, TITLEBAR_H + 54.0),
            ctx.theme.sky_top,
            ctx.theme.surface,
        );
        ctx.painter.draw_line(
            0.0,
            TITLEBAR_H,
            win_w,
            TITLEBAR_H,
            ctx.theme.border,
            1.0,
        );

        // 品牌标志
        ctx.painter.draw_brand_logo(14.0, 11.0, 24.0, ctx.theme.accent, ctx.theme.text_1);
        ctx.painter.draw_text(
            "Porttools",
            Rect::new(45.0, 8.0, 82.0, 30.0),
            FontStyle::Brand,
            TextAlign::Left,
            ctx.theme.text_1,
        );

        // 顶部 12 页签紧凑水平导航（适配 980px+ 全分辨率）
        let mut nx = 122.0f32;
        for (i, tab) in NavTab::ALL.iter().copied().enumerate() {
            if i == 4 || i == 9 {
                ctx.painter
                    .draw_line(nx + 2.0, 14.0, nx + 2.0, 32.0, ctx.theme.border_strong, 1.0);
                nx += 7.0;
            }
            let label = tab.short_label();
            let tw = (ctx.painter.measure_text_width(label, FontStyle::SmallMedium) + 16.0).max(40.0);
            let r = Rect::new(nx, 8.0, tw, 30.0);
            let active = state.active_tab == tab;
            let hovered = ctx.is_hovered(r);
            if active {
                ctx.painter.fill_rounded_rect(r, 7.0, ctx.theme.control);
                ctx.painter.stroke_rounded_rect(r, 7.0, ctx.theme.border, 1.0);
            } else if hovered {
                ctx.painter.fill_rounded_rect(r, 7.0, ctx.theme.hover);
            }
            ctx.painter.draw_text(
                label,
                r,
                if active {
                    FontStyle::SmallMedium
                } else {
                    FontStyle::Small
                },
                TextAlign::Center,
                if active {
                    ctx.theme.text_1
                } else {
                    ctx.theme.text_2
                },
            );
            ctx.push_hit(r, UiAction::SelectTab(tab), HitCursor::Hand);
            nx += tw + 3.0;
        }

        // 右上角工具栏：实时迷你读数、指令面板 Ctrl+K、浮窗胶囊、浅深切换、窗口三键
        let win_ctrl_x = win_w - 114.0;
        let cmd_w = 152.0f32.min((win_ctrl_x - nx - 170.0).max(0.0));
        let mut rx = win_ctrl_x - 8.0;

        // 浅/深切换图标按钮
        rx -= 30.0;
        let theme_r = Rect::new(rx, 9.0, 28.0, 28.0);
        if ctx.is_hovered(theme_r) {
            ctx.painter.fill_rounded_rect(theme_r, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_icon(
            if state.theme_mode == ThemeMode::Dark {
                IconGlyph::Sun
            } else {
                IconGlyph::Moon
            },
            theme_r.x + 14.0,
            theme_r.y + 14.0,
            13.0,
            ctx.theme.text_2,
        );
        ctx.push_hit(theme_r, UiAction::ToggleThemeMode, HitCursor::Hand);

        // 桌面悬浮胶囊开关按钮
        rx -= 34.0;
        let pill_r = Rect::new(rx, 9.0, 28.0, 28.0);
        if state.floating_pill_enabled {
            ctx.painter.fill_rounded_rect(pill_r, 6.0, ctx.theme.accent_soft);
        } else if ctx.is_hovered(pill_r) {
            ctx.painter.fill_rounded_rect(pill_r, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_icon(
            IconGlyph::Pill,
            pill_r.x + 14.0,
            pill_r.y + 14.0,
            14.0,
            if state.floating_pill_enabled {
                ctx.theme.accent
            } else {
                ctx.theme.text_2
            },
        );
        ctx.push_hit(pill_r, UiAction::ToggleFloatingPill, HitCursor::Hand);

        // 权限状态徽标 / 提权入口
        rx -= 76.0;
        let priv_r = Rect::new(rx, 11.0, 70.0, 24.0);
        if state.is_admin {
            ctx.badge(priv_r, "管理员", ctx.theme.success_soft, ctx.theme.success);
        } else {
            ctx.button(
                priv_r,
                "提权重启",
                BtnKind::Secondary,
                true,
                UiAction::RequestAdminRelaunch,
            );
        }

        // Ctrl+K 指令面板入口
        if cmd_w >= 90.0 {
            rx -= cmd_w + 8.0;
            let cmd_r = Rect::new(rx, 9.0, cmd_w, 28.0);
            ctx.painter.fill_rounded_rect(cmd_r, 7.0, ctx.theme.control);
            ctx.painter.stroke_rounded_rect(cmd_r, 7.0, ctx.theme.border, 1.0);
            ctx.painter.draw_icon(
                IconGlyph::Search,
                cmd_r.x + 12.0,
                cmd_r.y + 14.0,
                11.0,
                ctx.theme.text_3,
            );
            ctx.painter.draw_text(
                "指令面板...",
                Rect::new(cmd_r.x + 24.0, cmd_r.y, cmd_r.w - 64.0, cmd_r.h),
                FontStyle::Small,
                TextAlign::Left,
                ctx.theme.text_3,
            );
            ctx.badge(
                Rect::new(cmd_r.x + cmd_r.w - 42.0, cmd_r.y + 5.0, 36.0, 18.0),
                "Ctrl+K",
                ctx.theme.subtle,
                ctx.theme.text_3,
            );
            ctx.push_hit(cmd_r, UiAction::OpenCommandPalette, HitCursor::Hand);
        }

        if rx > nx + 16.0 {
            caption_rects.push(Rect::new(nx, 0.0, rx - nx, TITLEBAR_H));
        }

        draw_window_controls(ctx, win_ctrl_x, 0.0, TITLEBAR_H);

        // 动态页头（标题 + 副标题 + 刷新与主蓝按钮）
        let head_r = Rect::new(20.0, TITLEBAR_H + 8.0, win_w - 40.0, PAGE_HEAD_H);
        draw_page_header(ctx, state, head_r);

        // 轻盈底栏状态条（CPU/RAM/耗时/版本）
        let foot_h = 26.0;
        draw_status_footer(ctx, state, Rect::new(0.0, win_h - foot_h, win_w, foot_h));

        let content_y = TITLEBAR_H + PAGE_HEAD_H + 14.0;
        ShellLayout {
            content_rect: Rect::new(
                20.0,
                content_y,
                (win_w - 40.0).max(200.0),
                (win_h - content_y - foot_h - 8.0).max(120.0),
            ),
            caption_rects,
        }
    } else {
        // ==================== Fluent / Neutral: 可折叠左侧导航 + 简洁顶栏 ====================
        let side_w = if state.sidebar_collapsed { 62.0 } else { 208.0 };
        ctx.painter
            .fill_rect(Rect::new(0.0, 0.0, side_w, win_h), ctx.theme.sidebar);
        ctx.painter
            .draw_line(side_w, 0.0, side_w, win_h, ctx.theme.border, 1.0);

        // 左侧顶部品牌区
        ctx.painter.draw_brand_logo(16.0, 12.0, 26.0, ctx.theme.accent, ctx.theme.text_1);
        if !state.sidebar_collapsed {
            ctx.painter.draw_text(
                "Porttools",
                Rect::new(50.0, 10.0, 110.0, 18.0),
                FontStyle::Brand,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_text(
                &format!("v{APP_VERSION} · 原生"),
                Rect::new(50.0, 27.0, 110.0, 14.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
        }
        // 折叠按钮
        let tog_r = Rect::new(side_w - 30.0, 12.0, 22.0, 24.0);
        if ctx.is_hovered(tog_r) {
            ctx.painter.fill_rounded_rect(tog_r, 5.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            if state.sidebar_collapsed { "»" } else { "«" },
            tog_r,
            FontStyle::SmallMedium,
            TextAlign::Center,
            ctx.theme.text_2,
        );
        ctx.push_hit(tog_r, UiAction::ToggleSidebar, HitCursor::Hand);

        // 左侧三分组导航项（工作区 / 系统 / 工具）
        let mut ny = 50.0f32;
        for (idx, tab) in NavTab::ALL.iter().copied().enumerate() {
            let group_label = match idx {
                0 => Some("工作区"),
                4 => Some("系统"),
                9 => Some("工具"),
                _ => None,
            };
            if let Some(glbl) = group_label {
                if idx > 0 {
                    ny += 5.0;
                    if state.sidebar_collapsed {
                        ctx.painter.draw_line(
                            14.0,
                            ny,
                            side_w - 14.0,
                            ny,
                            ctx.theme.border,
                            1.0,
                        );
                        ny += 6.0;
                    }
                }
                if !state.sidebar_collapsed {
                    ctx.painter.draw_text(
                        glbl,
                        Rect::new(16.0, ny, side_w - 32.0, 16.0),
                        FontStyle::Caption,
                        TextAlign::Left,
                        ctx.theme.text_3,
                    );
                    ny += 18.0;
                }
            }
            let r = Rect::new(8.0, ny, side_w - 16.0, 28.0);
            let active = state.active_tab == tab;
            let hovered = ctx.is_hovered(r);
            if active {
                if ctx.theme.mode == ThemeMode::Light {
                    ctx.painter.fill_rounded_rect(
                        Rect::new(r.x, r.y + 1.0, r.w, r.h),
                        ctx.theme.control_radius,
                        D2D1_COLOR_F {
                            r: 0.06,
                            g: 0.09,
                            b: 0.16,
                            a: 0.04,
                        },
                    );
                }
                ctx.painter
                    .fill_rounded_rect(r, ctx.theme.control_radius, ctx.theme.selected);
                ctx.painter.stroke_rounded_rect(
                    r,
                    ctx.theme.control_radius,
                    ctx.theme.border,
                    1.0,
                );
                ctx.painter.fill_rounded_rect(
                    Rect::new(r.x + 2.0, r.y + 7.0, 3.0, r.h - 14.0),
                    1.5,
                    ctx.theme.accent,
                );
            } else if hovered {
                ctx.painter
                    .fill_rounded_rect(r, ctx.theme.control_radius, ctx.theme.hover);
            }

            let icon_cx = if state.sidebar_collapsed {
                r.x + r.w * 0.5
            } else {
                r.x + 18.0
            };
            ctx.painter.draw_icon(
                nav_icon(tab),
                icon_cx,
                r.y + r.h * 0.5,
                13.0,
                if active {
                    ctx.theme.accent
                } else {
                    ctx.theme.text_2
                },
            );
            if !state.sidebar_collapsed {
                ctx.painter.draw_text(
                    tab.label(),
                    Rect::new(r.x + 34.0, r.y, r.w - 66.0, r.h),
                    if active {
                        FontStyle::SmallMedium
                    } else {
                        FontStyle::Small
                    },
                    TextAlign::Left,
                    if active {
                        ctx.theme.text_1
                    } else {
                        ctx.theme.text_2
                    },
                );
                if let Some(cnt) = nav_badge_count(state, tab) {
                    let btxt = if tab == NavTab::Memory {
                        format!("{cnt}%")
                    } else {
                        cnt.to_string()
                    };
                    ctx.badge(
                        Rect::new(r.x + r.w - 34.0, r.y + 6.0, 28.0, 16.0),
                        &btxt,
                        ctx.theme.accent_soft,
                        ctx.theme.accent,
                    );
                }
            }
            ctx.push_hit(r, UiAction::SelectTab(tab), HitCursor::Hand);
            ny += 30.0;
        }

        // 左侧栏底部精简卡片（权限/浅深/浮窗）
        if !state.sidebar_collapsed {
            let card_r = Rect::new(10.0, win_h - 118.0, side_w - 20.0, 106.0);
            ctx.painter
                .fill_rounded_rect(card_r, ctx.theme.card_radius, ctx.theme.card);
            ctx.painter
                .stroke_rounded_rect(card_r, ctx.theme.card_radius, ctx.theme.border, 1.0);

            if state.is_admin {
                ctx.badge(
                    Rect::new(card_r.x + 10.0, card_r.y + 10.0, 62.0, 20.0),
                    "管理员",
                    ctx.theme.success_soft,
                    ctx.theme.success,
                );
            } else {
                ctx.button(
                    Rect::new(card_r.x + 10.0, card_r.y + 8.0, 66.0, 24.0),
                    "提权重启",
                    BtnKind::Secondary,
                    true,
                    UiAction::RequestAdminRelaunch,
                );
            }
            ctx.painter.draw_text(
                &format!("PID {}", state.self_pid),
                Rect::new(card_r.x + 80.0, card_r.y + 10.0, card_r.w - 90.0, 20.0),
                FontStyle::Caption,
                TextAlign::Right,
                ctx.theme.text_3,
            );
            ctx.painter.draw_text(
                &format!(
                    "CPU {:.0}% · MEM {:.0}%",
                    state.telemetry.cpu_percent, state.telemetry.memory_percent
                ),
                Rect::new(card_r.x + 10.0, card_r.y + 38.0, card_r.w - 20.0, 18.0),
                FontStyle::SmallMono,
                TextAlign::Left,
                ctx.theme.text_2,
            );
            let half_w = (card_r.w - 26.0) * 0.5;
            ctx.button(
                Rect::new(card_r.x + 10.0, card_r.y + 66.0, half_w, 28.0),
                if state.theme_mode == ThemeMode::Dark {
                    "浅色"
                } else {
                    "深色"
                },
                BtnKind::Secondary,
                true,
                UiAction::ToggleThemeMode,
            );
            ctx.button(
                Rect::new(card_r.x + 16.0 + half_w, card_r.y + 66.0, half_w, 28.0),
                if state.floating_pill_enabled {
                    "关浮窗"
                } else {
                    "开浮窗"
                },
                if state.floating_pill_enabled {
                    BtnKind::Primary
                } else {
                    BtnKind::Secondary
                },
                true,
                UiAction::ToggleFloatingPill,
            );
        }

        // 右侧顶栏（拖拽条 + 指令面板 + 窗口控制三键）
        let top_h = 40.0;
        let win_ctrl_x = win_w - 114.0;
        let cmd_r = Rect::new(win_ctrl_x - 208.0, 6.0, 196.0, 28.0);
        ctx.painter.fill_rounded_rect(cmd_r, 6.0, ctx.theme.control);
        ctx.painter
            .stroke_rounded_rect(cmd_r, 6.0, ctx.theme.border, 1.0);
        ctx.painter.draw_icon(
            IconGlyph::Search,
            cmd_r.x + 12.0,
            cmd_r.y + 14.0,
            11.0,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            "搜索或执行指令...",
            Rect::new(cmd_r.x + 24.0, cmd_r.y, cmd_r.w - 72.0, cmd_r.h),
            FontStyle::Small,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.badge(
            Rect::new(cmd_r.x + cmd_r.w - 44.0, cmd_r.y + 5.0, 38.0, 18.0),
            "Ctrl+K",
            ctx.theme.subtle,
            ctx.theme.text_3,
        );
        ctx.push_hit(cmd_r, UiAction::OpenCommandPalette, HitCursor::Hand);

        if cmd_r.x > side_w + 10.0 {
            caption_rects.push(Rect::new(side_w, 0.0, cmd_r.x - side_w, top_h));
        }
        draw_window_controls(ctx, win_ctrl_x, 0.0, top_h);

        let stage_x = side_w + 20.0;
        let stage_w = (win_w - side_w - 40.0).max(200.0);
        draw_page_header(ctx, state, Rect::new(stage_x, top_h + 4.0, stage_w, PAGE_HEAD_H));

        let foot_h = 26.0;
        draw_status_footer(ctx, state, Rect::new(side_w, win_h - foot_h, win_w - side_w, foot_h));

        let content_y = top_h + PAGE_HEAD_H + 10.0;
        ShellLayout {
            content_rect: Rect::new(
                stage_x,
                content_y,
                stage_w,
                (win_h - content_y - foot_h - 8.0).max(120.0),
            ),
            caption_rects,
        }
    }
}

fn draw_window_controls(ctx: &mut DrawCtx<'_>, x: f32, y: f32, h: f32) {
    let bw = 38.0;
    let min_r = Rect::new(x, y, bw, h);
    let max_r = Rect::new(x + bw, y, bw, h);
    let cls_r = Rect::new(x + bw * 2.0, y, bw, h);

    if ctx.is_hovered(min_r) {
        ctx.painter.fill_rect(min_r, ctx.theme.hover);
    }
    ctx.painter
        .draw_icon(IconGlyph::Minimize, min_r.x + bw * 0.5, y + h * 0.5, 11.0, ctx.theme.text_2);
    ctx.push_hit(min_r, UiAction::WindowMinimize, HitCursor::Hand);

    if ctx.is_hovered(max_r) {
        ctx.painter.fill_rect(max_r, ctx.theme.hover);
    }
    ctx.painter
        .draw_icon(IconGlyph::Maximize, max_r.x + bw * 0.5, y + h * 0.5, 11.0, ctx.theme.text_2);
    ctx.push_hit(max_r, UiAction::WindowMaximize, HitCursor::Hand);

    let cls_hov = ctx.is_hovered(cls_r);
    if cls_hov {
        ctx.painter.fill_rect(cls_r, ctx.theme.danger);
    }
    ctx.painter.draw_icon(
        IconGlyph::Close,
        cls_r.x + bw * 0.5,
        y + h * 0.5,
        11.0,
        if cls_hov {
            ctx.theme.accent_inv
        } else {
            ctx.theme.text_2
        },
    );
    ctx.push_hit(cls_r, UiAction::WindowClose, HitCursor::Hand);
}

fn draw_page_header(ctx: &mut DrawCtx<'_>, state: &AppState, rect: Rect) {
    ctx.painter.draw_text(
        state.active_tab.label(),
        Rect::new(rect.x, rect.y, rect.w - 260.0, 28.0),
        FontStyle::Title,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        state.active_tab.subtitle(),
        Rect::new(rect.x, rect.y + 30.0, rect.w - 260.0, 20.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    let mut rx = rect.x + rect.w;
    if let Some(lbl) = primary_action_label(state.active_tab) {
        let pw = (ctx.painter.measure_text_width(lbl, FontStyle::SmallMedium) + 28.0).max(96.0);
        rx -= pw;
        ctx.button(
            Rect::new(rx, rect.y + 10.0, pw, 32.0),
            lbl,
            BtnKind::Primary,
            true,
            UiAction::StagePrimaryAction,
        );
        rx -= 8.0;
    }

    let ref_w = 76.0;
    rx -= ref_w;
    ctx.button(
        Rect::new(rx, rect.y + 10.0, ref_w, 32.0),
        "刷新 F5",
        BtnKind::Secondary,
        true,
        UiAction::RefreshNow,
    );
}

fn draw_status_footer(ctx: &mut DrawCtx<'_>, state: &AppState, rect: Rect) {
    ctx.painter.fill_rect(rect, ctx.theme.sky);
    ctx.painter
        .draw_line(rect.x, rect.y, rect.x + rect.w, rect.y, ctx.theme.border, 1.0);

    let left_text = if let Some(ref busy) = state.busy_label {
        format!("处理中：{busy}")
    } else if state.freeze_port_order {
        "按住 Ctrl 防跳行锁定中 · 松开恢复实时重排".to_owned()
    } else {
        format!(
            "{} · 扫描 {:.1}ms · 全局热键 Ctrl+Alt+P",
            state.status_hint, state.ports.elapsed_ms
        )
    };
    ctx.painter.draw_text(
        &left_text,
        Rect::new(rect.x + 14.0, rect.y, rect.w * 0.6, rect.h),
        FontStyle::Caption,
        TextAlign::Left,
        if state.freeze_port_order {
            ctx.theme.amber
        } else {
            ctx.theme.text_3
        },
    );

    let right_text = format!(
        "CPU {:.1}%  |  MEM {:.1}% ({:.1}/{:.1} GB)  |  主题: {}",
        state.telemetry.cpu_percent,
        state.telemetry.memory_percent,
        state.telemetry.memory_used_gb,
        state.telemetry.memory_total_gb,
        state.theme_id.label()
    );
    ctx.painter.draw_text(
        &right_text,
        Rect::new(rect.x + rect.w * 0.4, rect.y, rect.w * 0.6 - 14.0, rect.h),
        FontStyle::Caption,
        TextAlign::Right,
        D2D1_COLOR_F { ..ctx.theme.text_2 },
    );
}
