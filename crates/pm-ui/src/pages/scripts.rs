use pm_state::{AppState, InputSlot, ScriptFilter};

use crate::action::{Rect, UiAction};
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
        (ScriptFilter::Stopped, "未运行"),
        (ScriptFilter::Error, "异常"),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 58.0, 26.0),
            lbl,
            state.script_filter == f,
            UiAction::ScriptSetFilter(f),
        );
        lx += 62.0;
    }

    let search_w = 240.0f32.min((tb_r.w - 300.0).max(120.0));
    ctx.text_input(
        state,
        Rect::new(tb_r.x + tb_r.w - search_w - 12.0, r1y, search_w, 26.0),
        InputSlot::ScriptSearch,
        "搜索脚本名称、路径或端口...",
        false,
        true,
    );

    let r2y = tb_r.y + 46.0;
    ctx.painter.draw_text(
        &format!(
            "总计 {} · 运行 {} · 启动中 {} · 异常 {}",
            state.scripts.total,
            state.scripts.running_count,
            state.scripts.starting_count,
            state.scripts.error_count
        ),
        Rect::new(tb_r.x + 14.0, r2y, tb_r.w - 360.0, 26.0),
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

    y += 94.0;

    let scripts = state.filtered_scripts();
    if scripts.is_empty() {
        let er = Rect::new(area.x, y, area.w, 164.0);
        ctx.card(er);
        ctx.painter.draw_text(
            "尚未添加任何 BAT 脚本服务",
            Rect::new(er.x + 20.0, er.y + 34.0, er.w - 40.0, 24.0),
            FontStyle::Section,
            TextAlign::Center,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            "支持纳管 .bat / .cmd / .lnk（如 Redis / Nacos / ES / Kafka / FRP），JobObject 静默无黑框托管且随软件关闭 100% 回收",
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
        let cr = Rect::new(area.x, y, area.w, 92.0);
        ctx.card(cr);

        let (bg, fg) = match s.runtime.state.as_str() {
            "RUNNING" => (ctx.theme.success_soft, ctx.theme.success),
            "STARTING" => (ctx.theme.accent_soft, ctx.theme.accent),
            "DEGRADED" => (ctx.theme.amber_soft, ctx.theme.amber),
            "ERROR" => (ctx.theme.danger_soft, ctx.theme.danger),
            _ => (ctx.theme.subtle, ctx.theme.text_3),
        };
        ctx.badge(
            Rect::new(cr.x + 14.0, cr.y + 14.0, 74.0, 20.0),
            &s.runtime.state_label,
            bg,
            fg,
        );
        ctx.painter.draw_text(
            &s.name,
            Rect::new(cr.x + 96.0, cr.y + 12.0, 260.0, 22.0),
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
        ctx.painter.draw_text(
            &format!(
                "{} · {} · {:.0} MB · 启动 {} 次",
                ports_lbl, s.profile.encoding, s.runtime.total_memory_mb, s.launch_count
            ),
            Rect::new(cr.x + 360.0, cr.y + 14.0, (cr.w - 720.0).max(80.0), 18.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );

        ctx.painter.draw_text(
            &s.path,
            Rect::new(cr.x + 14.0, cr.y + 40.0, cr.w - 360.0, 17.0),
            FontStyle::SmallMono,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &s.runtime.diagnosis,
            Rect::new(cr.x + 14.0, cr.y + 62.0, cr.w - 360.0, 18.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );

        // 右侧控制按钮
        let mut ax = cr.x + cr.w - 12.0;
        let running = matches!(s.runtime.state.as_str(), "RUNNING" | "STARTING" | "DEGRADED");

        ax -= 44.0;
        ctx.button(
            Rect::new(ax, cr.y + 14.0, 42.0, 26.0),
            "移除",
            BtnKind::Ghost,
            true,
            UiAction::ScriptDelete(s.id.clone()),
        );
        ax -= 46.0;
        ctx.button(
            Rect::new(ax, cr.y + 14.0, 44.0, 26.0),
            "编辑",
            BtnKind::Ghost,
            true,
            UiAction::ScriptOpenEdit(s.id.clone()),
        );
        ax -= 48.0;
        ctx.button(
            Rect::new(ax, cr.y + 14.0, 46.0, 26.0),
            "日志",
            BtnKind::Secondary,
            true,
            UiAction::ScriptOpenLogs(s.id.clone()),
        );
        if running {
            ax -= 50.0;
            ctx.button(
                Rect::new(ax, cr.y + 14.0, 46.0, 26.0),
                "重启",
                BtnKind::Secondary,
                true,
                UiAction::ScriptRestart(s.id.clone()),
            );
            ax -= 56.0;
            ctx.button(
                Rect::new(ax, cr.y + 14.0, 52.0, 26.0),
                "停止",
                BtnKind::Danger,
                true,
                UiAction::ScriptStop(s.id.clone()),
            );
        } else {
            ax -= 58.0;
            ctx.button(
                Rect::new(ax, cr.y + 14.0, 54.0, 26.0),
                "启动",
                BtnKind::Primary,
                true,
                UiAction::ScriptStart(s.id.clone()),
            );
        }

        // 第二排微操作：上移 / 下移 / 定位目录
        let mut bx = cr.x + cr.w - 12.0;
        bx -= 66.0;
        ctx.button(
            Rect::new(bx, cr.y + 52.0, 64.0, 24.0),
            "定位目录",
            BtnKind::Ghost,
            true,
            UiAction::ScriptOpenExplorer(s.profile.effective_work_dir.clone()),
        );
        bx -= 34.0;
        ctx.button(
            Rect::new(bx, cr.y + 52.0, 30.0, 24.0),
            "↓",
            BtnKind::Ghost,
            true,
            UiAction::ScriptMoveOrder(s.id.clone(), 1),
        );
        bx -= 34.0;
        ctx.button(
            Rect::new(bx, cr.y + 52.0, 30.0, 24.0),
            "↑",
            BtnKind::Ghost,
            true,
            UiAction::ScriptMoveOrder(s.id.clone(), -1),
        );

        y += 102.0;
    }

    (y - (area.y - scroll_y)) + 20.0
}
