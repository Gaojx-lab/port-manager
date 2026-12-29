use pm_state::{AppState, InputSlot, ScriptFilter};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染嵌入式 BAT 脚本工作台页面
pub fn draw_scripts_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let mut y = area.y - scroll_y;

    let tb_r = Rect::new(area.x, y, area.w, 82.0);
    ctx.card(tb_r);

    let r1y = tb_r.y + 10.0;
    let mut lx = tb_r.x + 12.0;
    for (f, lbl) in [
        (ScriptFilter::All, "全部"),
        (ScriptFilter::Running, "运行中"),
        (ScriptFilter::AutoStart, "自启"),
        (ScriptFilter::Stopped, "未运行"),
        (ScriptFilter::Error, "异常"),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 54.0, 26.0),
            lbl,
            state.script_filter == f,
            UiAction::ScriptSetFilter(f),
        );
        lx += 58.0;
    }

    let search_w = (tb_r.w * 0.28)
        .clamp(160.0, 340.0)
        .min((tb_r.w - 330.0).max(120.0));
    ctx.text_input(
        state,
        Rect::new(tb_r.x + tb_r.w - search_w - 12.0, r1y, search_w, 26.0),
        InputSlot::ScriptSearch,
        "搜索脚本名称、路径、端口或地址...",
        false,
        true,
    );

    let r2y = tb_r.y + 46.0;
    ctx.painter.draw_text(
        &format!(
            "总计 {} · 运行 {} · 自启 {} · 异常 {}",
            state.scripts.total,
            state.scripts.running_count,
            state.scripts.auto_start_count,
            state.scripts.error_count
        ),
        Rect::new(tb_r.x + 14.0, r2y, (tb_r.w - 340.0).max(140.0), 26.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    let mut rx = tb_r.x + tb_r.w - 12.0;
    rx -= 76.0;
    ctx.button(
        Rect::new(rx, r2y, 76.0, 26.0),
        "手动路径",
        BtnKind::Secondary,
        true,
        UiAction::ScriptOpenManualAdd,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "全部停止",
        BtnKind::Danger,
        state.scripts.running_count + state.scripts.starting_count > 0,
        UiAction::ScriptStopAll,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "全部启动",
        BtnKind::Primary,
        state.scripts.total > 0,
        UiAction::ScriptStartAll,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "启动自启",
        BtnKind::Success,
        state.scripts.auto_start_count > 0,
        UiAction::ScriptStartAutoStarts,
    );

    y += 94.0;

    let scripts = state.filtered_scripts();
    if scripts.is_empty() {
        let er = Rect::new(area.x, y, area.w, 164.0);
        ctx.card(er);
        ctx.painter.draw_text(
            "尚未添加或筛选到匹配的 BAT 脚本服务",
            Rect::new(er.x + 20.0, er.y + 34.0, er.w - 40.0, 24.0),
            FontStyle::Section,
            TextAlign::Center,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            "支持纳管 .bat / .cmd / .lnk（支持随软件自启动与前端地址快速打开），JobObject 静默无黑框托管",
            Rect::new(er.x + 30.0, er.y + 64.0, er.w - 60.0, 20.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
        let mid = er.x + er.w * 0.5;
        ctx.button(
            Rect::new(mid - 146.0, er.y + 100.0, 140.0, 32.0),
            "浏览选择脚本...",
            BtnKind::Primary,
            true,
            UiAction::ScriptBrowseAdd,
        );
        ctx.button(
            Rect::new(mid + 6.0, er.y + 100.0, 140.0, 32.0),
            "手动输入路径",
            BtnKind::Secondary,
            true,
            UiAction::ScriptOpenManualAdd,
        );
        return (y - (area.y - scroll_y)) + 184.0;
    }

    for s in scripts {
        let has_urls = !s.runtime.access_urls.is_empty();
        let card_h = if has_urls { 112.0 } else { 84.0 };
        let cr = Rect::new(area.x, y, area.w, card_h);
        ctx.card(cr);

        let right_edge = cr.x + cr.w - 14.0;
        let running = matches!(s.runtime.state.as_str(), "RUNNING" | "STARTING" | "DEGRADED");

        // 右侧第一排（y+12..40，高 28px）：统一描边/实底主动作按钮（严格右对齐）
        let mut ax = right_edge;
        let r1_y = cr.y + 12.0;
        let r1_h = 28.0;
        if let Some(primary_url) = s.runtime.access_urls.first() {
            ax -= 72.0;
            ctx.button(
                Rect::new(ax, r1_y, 72.0, r1_h),
                "打开网页",
                if running {
                    BtnKind::Success
                } else {
                    BtnKind::Secondary
                },
                true,
                UiAction::ScriptOpenUrl(primary_url.clone()),
            );
            ax -= 6.0;
        }
        ax -= 50.0;
        ctx.button(
            Rect::new(ax, r1_y, 50.0, r1_h),
            "日志",
            BtnKind::Secondary,
            true,
            UiAction::ScriptOpenLogs(s.id.clone()),
        );
        ax -= 6.0;
        if running {
            ax -= 50.0;
            ctx.button(
                Rect::new(ax, r1_y, 50.0, r1_h),
                "重启",
                BtnKind::Secondary,
                true,
                UiAction::ScriptRestart(s.id.clone()),
            );
            ax -= 6.0;
            ax -= 54.0;
            ctx.button(
                Rect::new(ax, r1_y, 54.0, r1_h),
                "停止",
                BtnKind::Danger,
                true,
                UiAction::ScriptStop(s.id.clone()),
            );
        } else {
            ax -= 64.0;
            ctx.button(
                Rect::new(ax, r1_y, 64.0, r1_h),
                "启动",
                BtnKind::Primary,
                true,
                UiAction::ScriptStart(s.id.clone()),
            );
        }

        // 右侧第二排（y+48..72，高 24px）：原生自启 Toggle 开关 + 分隔线 + 轻量管理工具条
        let mut bx = right_edge;
        let r2_y = cr.y + 48.0;
        let r2_h = 24.0;
        bx -= 38.0;
        ctx.button(
            Rect::new(bx, r2_y, 38.0, r2_h),
            "移除",
            BtnKind::Ghost,
            true,
            UiAction::ScriptDelete(s.id.clone()),
        );
        bx -= 40.0;
        ctx.button(
            Rect::new(bx, r2_y, 38.0, r2_h),
            "编辑",
            BtnKind::Ghost,
            true,
            UiAction::ScriptOpenEdit(s.id.clone()),
        );
        bx -= 40.0;
        ctx.button(
            Rect::new(bx, r2_y, 38.0, r2_h),
            "目录",
            BtnKind::Ghost,
            true,
            UiAction::ScriptOpenExplorer(s.profile.effective_work_dir.clone()),
        );
        bx -= 26.0;
        ctx.button(
            Rect::new(bx, r2_y, 24.0, r2_h),
            "↓",
            BtnKind::Ghost,
            true,
            UiAction::ScriptMoveOrder(s.id.clone(), 1),
        );
        bx -= 26.0;
        ctx.button(
            Rect::new(bx, r2_y, 24.0, r2_h),
            "↑",
            BtnKind::Ghost,
            true,
            UiAction::ScriptMoveOrder(s.id.clone(), -1),
        );

        // 细竖分隔线
        let sep_x = bx - 6.0;
        ctx.painter
            .draw_line(sep_x, r2_y + 5.0, sep_x, r2_y + r2_h - 5.0, ctx.theme.border, 1.0);

        // 原生滑动开关（Toggle Switch）控制自启动模式，避免与绿色按钮视觉冲突
        let sw_w = 66.0;
        let sw_x = sep_x - 6.0 - sw_w;
        let sw_r = Rect::new(sw_x, r2_y, sw_w, r2_h);
        if ctx.is_hovered(sw_r) {
            ctx.painter.fill_rounded_rect(sw_r, 5.0, ctx.theme.hover);
        }
        let track_r = Rect::new(sw_r.x + 4.0, sw_r.y + 4.0, 28.0, 16.0);
        ctx.painter.fill_rounded_rect(
            track_r,
            8.0,
            if s.auto_start {
                ctx.theme.accent
            } else {
                ctx.theme.border_strong
            },
        );
        let knob_cx = if s.auto_start {
            track_r.x + track_r.w - 8.0
        } else {
            track_r.x + 8.0
        };
        ctx.painter.fill_circle(
            knob_cx,
            track_r.y + 8.0,
            5.5,
            if s.auto_start {
                ctx.theme.accent_inv
            } else {
                ctx.theme.card
            },
        );
        ctx.painter.draw_text(
            "自启",
            Rect::new(track_r.x + track_r.w + 5.0, sw_r.y, 28.0, sw_r.h),
            FontStyle::Caption,
            TextAlign::Left,
            if s.auto_start {
                ctx.theme.text_1
            } else {
                ctx.theme.text_3
            },
        );
        ctx.push_hit(
            sw_r,
            UiAction::ScriptToggleAutoStart(s.id.clone()),
            HitCursor::Hand,
        );
        bx = sw_x;

        // 左侧第一排（y+12..34）：状态徽章 + 可选「自启」徽标 + 脚本名称 + 端口与内存元信息
        let (bg, fg) = match s.runtime.state.as_str() {
            "RUNNING" => (ctx.theme.success_soft, ctx.theme.success),
            "STARTING" => (ctx.theme.accent_soft, ctx.theme.accent),
            "DEGRADED" => (ctx.theme.amber_soft, ctx.theme.amber),
            "ERROR" => (ctx.theme.danger_soft, ctx.theme.danger),
            _ => (ctx.theme.subtle, ctx.theme.text_3),
        };
        ctx.badge(
            Rect::new(cr.x + 14.0, cr.y + 13.0, 74.0, 20.0),
            &s.runtime.state_label,
            bg,
            fg,
        );
        let mut hlx = cr.x + 94.0;
        if s.auto_start {
            ctx.badge(
                Rect::new(hlx, cr.y + 13.0, 38.0, 20.0),
                "自启",
                ctx.theme.accent_soft,
                ctx.theme.accent,
            );
            hlx += 44.0;
        }
        let header_right = ax.min(bx) - 12.0;
        let name_w = (cr.w * 0.24)
            .clamp(180.0, 340.0)
            .min((header_right - hlx).max(80.0));
        ctx.painter.draw_text(
            &s.name,
            Rect::new(hlx, cr.y + 12.0, name_w, 22.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );

        let ports_lbl = if !s.runtime.listening_ports.is_empty() {
            format!(
                "监听 {}",
                s.runtime
                    .listening_ports
                    .iter()
                    .map(|p| format!(":{p}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        } else if !s.expected_ports.is_empty() {
            format!(
                "预期 {}",
                s.expected_ports
                    .iter()
                    .map(|p| format!(":{p}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        } else {
            format!("类型: {}", s.profile.service_kind)
        };
        let meta_x = hlx + name_w + 8.0;
        let meta_w = (header_right - meta_x).max(0.0);
        if meta_w >= 80.0 {
            ctx.painter.draw_text(
                &format!(
                    "{} · {} · {:.0} MB · 启动 {} 次",
                    ports_lbl, s.profile.encoding, s.runtime.total_memory_mb, s.launch_count
                ),
                Rect::new(meta_x, cr.y + 14.0, meta_w, 18.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_2,
            );
        }

        // 左侧第二、三行（y+38..72）：脚本路径 + 运行诊断，与右侧两排高度精准对齐
        let body_w = (bx - (cr.x + 14.0) - 12.0).max(120.0);
        ctx.painter.draw_text(
            &s.path,
            Rect::new(cr.x + 14.0, cr.y + 38.0, body_w, 16.0),
            FontStyle::SmallMono,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &s.runtime.diagnosis,
            Rect::new(cr.x + 14.0, cr.y + 56.0, body_w, 17.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );

        // 底部独立通栏（y+78..112）：细分隔线 + 前端访问地址快速打开胶囊
        if has_urls {
            ctx.painter.draw_line(
                cr.x + 14.0,
                cr.y + 78.0,
                cr.x + cr.w - 14.0,
                cr.y + 78.0,
                ctx.theme.border,
                1.0,
            );
            ctx.painter.draw_text(
                "前端地址",
                Rect::new(cr.x + 14.0, cr.y + 84.0, 52.0, 22.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
            let mut ux = cr.x + 70.0;
            let max_ux = cr.x + cr.w - 14.0;
            for url in s.runtime.access_urls.iter().take(4) {
                let lbl = format!("↗ {url}");
                let pw = ((lbl.chars().count() as f32) * 6.8 + 18.0).clamp(124.0, 290.0);
                if ux + pw > max_ux {
                    break;
                }
                let ur = Rect::new(ux, cr.y + 84.0, pw, 22.0);
                let hovered = ctx.is_hovered(ur);
                ctx.painter.fill_rounded_rect(
                    ur,
                    5.0,
                    if hovered {
                        ctx.theme.accent_soft
                    } else {
                        ctx.theme.subtle
                    },
                );
                ctx.painter.stroke_rounded_rect(
                    ur,
                    5.0,
                    if hovered {
                        ctx.theme.accent
                    } else {
                        ctx.theme.border
                    },
                    1.0,
                );
                ctx.painter.draw_text(
                    &lbl,
                    Rect::new(ur.x + 8.0, ur.y, ur.w - 16.0, ur.h),
                    FontStyle::Caption,
                    TextAlign::Left,
                    if hovered {
                        ctx.theme.accent
                    } else {
                        ctx.theme.text_1
                    },
                );
                ctx.push_hit(ur, UiAction::ScriptOpenUrl(url.clone()), HitCursor::Hand);
                ux += pw + 8.0;
            }
        }

        y += card_h + 10.0;
    }

    (y - (area.y - scroll_y)) + 20.0
}
