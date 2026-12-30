use pm_core::ScriptItemVO;
use pm_state::{AppState, InputSlot, ScriptFilter};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

const SCRIPT_ROW_H: f32 = 56.0;

/// 渲染托管脚本工作台（单卡片紧凑列表、固定右对齐操作列与 ··· / 右键弹出菜单）
pub fn draw_scripts_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let mut y = area.y - scroll_y;

    let tb_r = Rect::new(area.x, y, area.w, 82.0);
    ctx.card(tb_r);

    // 第一行：状态筛选 + 搜索框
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

    // 第二行：精简统计 + 全局操作（弱化零运行态危险色与重复主色）
    let r2y = tb_r.y + 46.0;
    let summary = if state.scripts.error_count > 0 {
        format!(
            "共 {} 项 · 运行 {} · 自启 {} · 异常 {}",
            state.scripts.total,
            state.scripts.running_count,
            state.scripts.auto_start_count,
            state.scripts.error_count
        )
    } else {
        format!(
            "共 {} 项 · 运行 {} · 自启 {}",
            state.scripts.total, state.scripts.running_count, state.scripts.auto_start_count
        )
    };
    ctx.painter.draw_text(
        &summary,
        Rect::new(tb_r.x + 14.0, r2y, (tb_r.w - 348.0).max(140.0), 26.0),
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
        "停止全部",
        BtnKind::Danger,
        state.scripts.running_count + state.scripts.starting_count > 0,
        UiAction::ScriptStopAll,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "启动全部",
        BtnKind::Secondary,
        state.scripts.total > 0,
        UiAction::ScriptStartAll,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "启动自启",
        BtnKind::Ghost,
        state.scripts.auto_start_count > 0,
        UiAction::ScriptStartAutoStarts,
    );

    y += 94.0;

    let scripts = state.filtered_scripts();
    if scripts.is_empty() {
        let er = Rect::new(area.x, y, area.w, 164.0);
        ctx.card(er);
        ctx.painter.draw_text(
            "尚未添加或筛选到匹配的托管脚本",
            Rect::new(er.x + 20.0, er.y + 34.0, er.w - 40.0, 24.0),
            FontStyle::Section,
            TextAlign::Center,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            "支持纳管 .bat / .cmd / .lnk（支持随软件自启与访问地址直达），JobObject 静默无黑框托管",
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

    // 单卡片统一紧凑容器（与本地工程目录树视觉一致）
    let total_h = 12.0 + (scripts.len() as f32) * SCRIPT_ROW_H;
    let surface_r = Rect::new(area.x, y, area.w, total_h);
    ctx.card(surface_r);

    let mut cur_y = surface_r.y + 6.0;
    for (idx, s) in scripts.iter().enumerate() {
        if idx > 0 {
            ctx.painter.draw_line(
                surface_r.x + 14.0,
                cur_y,
                surface_r.x + surface_r.w - 14.0,
                cur_y,
                D2D1_COLOR_F {
                    a: 0.45,
                    ..ctx.theme.border
                },
                1.0,
            );
        }
        draw_script_row(
            ctx,
            s,
            Rect::new(surface_r.x + 10.0, cur_y + 1.0, surface_r.w - 20.0, SCRIPT_ROW_H - 2.0),
        );
        cur_y += SCRIPT_ROW_H;
    }

    (y + total_h - (area.y - scroll_y)) + 20.0
}

fn draw_script_row(ctx: &mut DrawCtx<'_>, s: &ScriptItemVO, ir: Rect) {
    if ctx.is_hovered(ir) {
        ctx.painter.fill_rounded_rect(ir, 6.0, ctx.theme.hover);
    }

    // 底层行热区：右键任意空白处弹出脚本菜单，左键由上方按钮优先命中
    ctx.push_hit(
        ir,
        UiAction::ScriptSelect(s.id.clone()),
        HitCursor::Arrow,
    );

    // 右侧固定对齐操作列（与本地工程服务行保持同宽同边距）
    let running = matches!(
        s.runtime.state.as_str(),
        "RUNNING" | "STARTING" | "DEGRADED"
    );
    let btn_y = ir.y + (ir.h - 24.0) * 0.5;
    let mut ax = ir.x + ir.w - 4.0;

    ax -= 26.0;
    ctx.icon_button(
        Rect::new(ax, btn_y, 26.0, 24.0),
        IconGlyph::MoreHorizontal,
        12.0,
        true,
        UiAction::ScriptOpenMenu(s.id.clone()),
    );
    ax -= 4.0;

    ax -= 44.0;
    ctx.button(
        Rect::new(ax, btn_y, 42.0, 24.0),
        "日志",
        BtnKind::Ghost,
        true,
        UiAction::ScriptOpenLogs(s.id.clone()),
    );

    if let Some(primary_url) = s.runtime.access_urls.first() {
        ax -= 48.0;
        ctx.button(
            Rect::new(ax, btn_y, 46.0, 24.0),
            "访问",
            if running {
                BtnKind::Success
            } else {
                BtnKind::Secondary
            },
            true,
            UiAction::ScriptOpenUrl(primary_url.clone()),
        );
    }

    if running {
        ax -= 50.0;
        ctx.button(
            Rect::new(ax, btn_y, 46.0, 24.0),
            "重启",
            BtnKind::Secondary,
            true,
            UiAction::ScriptRestart(s.id.clone()),
        );
        ax -= 58.0;
        ctx.button(
            Rect::new(ax, btn_y, 54.0, 24.0),
            "停止",
            BtnKind::Danger,
            true,
            UiAction::ScriptStop(s.id.clone()),
        );
    } else {
        ax -= 58.0;
        ctx.button(
            Rect::new(ax, btn_y, 54.0, 24.0),
            "启动",
            BtnKind::Primary,
            true,
            UiAction::ScriptStart(s.id.clone()),
        );
    }

    // 左侧第一行：极简状态圆点（运行/异常态显示徽标） + 脚本名 + 可选自启微标 + 浅灰元信息
    let mut left_x = ir.x + 12.0;
    let st = s.runtime.state.as_str();
    if st == "STOPPED" {
        ctx.painter.fill_circle(
            left_x + 4.0,
            ir.y + 16.5,
            3.2,
            D2D1_COLOR_F {
                a: 0.42,
                ..ctx.theme.text_3
            },
        );
        left_x += 15.0;
    } else {
        let (bg, fg) = match st {
            "RUNNING" => (ctx.theme.success_soft, ctx.theme.success),
            "STARTING" => (ctx.theme.accent_soft, ctx.theme.accent),
            "DEGRADED" => (ctx.theme.amber_soft, ctx.theme.amber),
            _ => (ctx.theme.danger_soft, ctx.theme.danger),
        };
        ctx.badge(
            Rect::new(left_x, ir.y + 7.5, 62.0, 18.0),
            &s.runtime.state_label,
            bg,
            fg,
        );
        left_x += 68.0;
    }

    let max_line1_w = (ax - left_x - 10.0).max(100.0);
    let name_measured = ctx.painter.measure_text_width(&s.name, FontStyle::BodyMedium).ceil() + 4.0;
    let reserve_auto = if s.auto_start { 42.0 } else { 0.0 };
    let name_w = name_measured.min((max_line1_w - reserve_auto).max(60.0));
    ctx.painter.draw_text(
        &s.name,
        Rect::new(left_x, ir.y + 6.5, name_w, 20.0),
        FontStyle::BodyMedium,
        TextAlign::Left,
        ctx.theme.text_1,
    );

    let mut cur_x = left_x + name_w + 6.0;
    if s.auto_start && cur_x + 36.0 < ax - 8.0 {
        ctx.badge(
            Rect::new(cur_x, ir.y + 8.0, 34.0, 17.0),
            "自启",
            ctx.theme.accent_soft,
            ctx.theme.accent,
        );
        cur_x += 40.0;
    }

    let mut meta_parts: Vec<String> = Vec::new();
    if !s.runtime.listening_ports.is_empty() {
        meta_parts.push(
            s.runtime
                .listening_ports
                .iter()
                .map(|p| format!(":{p}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    } else if !s.expected_ports.is_empty() {
        meta_parts.push(
            s.expected_ports
                .iter()
                .map(|p| format!(":{p}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if s.runtime.total_memory_mb >= 1.0 {
        meta_parts.push(format!("{:.0} MB", s.runtime.total_memory_mb));
    }
    if s.launch_count > 0 {
        meta_parts.push(format!("启动 {} 次", s.launch_count));
    }
    let meta_w = ax - cur_x - 10.0;
    if !meta_parts.is_empty() && meta_w > 40.0 {
        ctx.painter.draw_text(
            &meta_parts.join(" · "),
            Rect::new(cur_x + 4.0, ir.y + 7.0, meta_w - 4.0, 20.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
    }

    // 左侧第二行：异常时优先显示诊断，否则展示主访问地址 + 路径
    let sub_line = if matches!(st, "ERROR" | "DEGRADED") && !s.runtime.diagnosis.is_empty() {
        s.runtime.diagnosis.clone()
    } else if let Some(u0) = s.runtime.access_urls.first() {
        let extra = if s.runtime.access_urls.len() > 1 {
            format!(" (+{} 地址)", s.runtime.access_urls.len() - 1)
        } else {
            String::new()
        };
        format!("{u0}{extra}  ·  {}", s.path)
    } else if !s.path.is_empty() {
        s.path.clone()
    } else {
        s.runtime.diagnosis.clone()
    };
    let sub_col = if st == "ERROR" {
        ctx.theme.danger
    } else if st == "DEGRADED" {
        ctx.theme.amber
    } else {
        ctx.theme.text_3
    };
    ctx.painter.draw_text(
        &sub_line,
        Rect::new(
            ir.x + 27.0,
            ir.y + 30.0,
            (ax - (ir.x + 27.0) - 10.0).max(80.0),
            18.0,
        ),
        FontStyle::Caption,
        TextAlign::Left,
        sub_col,
    );
}
