use pm_state::{AppState, InputSlot, ServiceFilter};

use crate::action::{Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 对标 Velt Windows 系统服务管理页（SCM 枚举、启停重启与修改启动类型，内置 30 项系统关键服务保护）
pub fn draw_services_page(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    scroll_y: f32,
) -> f32 {
    let mut y = area.y - scroll_y;

    let tb_r = Rect::new(area.x, y, area.w, 48.0);
    ctx.card(tb_r);
    let r1y = tb_r.y + 11.0;
    let mut lx = tb_r.x + 12.0;
    let running_n = state
        .windows_services
        .iter()
        .filter(|s| s.status == "RUNNING")
        .count();
    let stopped_n = state
        .windows_services
        .iter()
        .filter(|s| s.status == "STOPPED")
        .count();
    for (f, lbl) in [
        (ServiceFilter::All, format!("全部 ({})", state.windows_services.len())),
        (ServiceFilter::Running, format!("运行中 ({running_n})")),
        (ServiceFilter::Stopped, format!("已停止 ({stopped_n})")),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 92.0, 26.0),
            &lbl,
            state.service_filter == f,
            UiAction::ServiceSetFilter(f),
        );
        lx += 96.0;
    }

    let search_w = (tb_r.x + tb_r.w - lx - 18.0).clamp(180.0, 320.0);
    ctx.text_input(
        state,
        Rect::new(tb_r.x + tb_r.w - search_w - 12.0, r1y, search_w, 26.0),
        InputSlot::ServiceSearch,
        "搜索服务名、显示名称、PID 或描述...",
        false,
        true,
    );

    y += 58.0;

    let services = state.filtered_windows_services();
    let max_show = services.len().min(120);
    let row_h = 46.0;
    let list_h = 36.0 + (max_show.max(1) as f32) * row_h + 12.0;
    let lr = Rect::new(area.x, y, area.w, list_h);
    ctx.card(lr);

    ctx.painter.draw_text(
        &format!("Windows 系统服务（当前显示 {max_show} / {} 项）", services.len()),
        Rect::new(lr.x + 14.0, lr.y + 8.0, 360.0, 20.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.painter.draw_text(
        "启动类型与启停控制",
        Rect::new(lr.x + lr.w - 280.0, lr.y + 8.0, 266.0, 20.0),
        FontStyle::Caption,
        TextAlign::Right,
        ctx.theme.text_3,
    );
    ctx.painter
        .draw_line(lr.x, lr.y + 34.0, lr.x + lr.w, lr.y + 34.0, ctx.theme.border, 1.0);

    let mut ry = lr.y + 36.0;
    if services.is_empty() {
        ctx.painter.draw_text(
            "未匹配到 Windows 系统服务",
            Rect::new(lr.x + 20.0, ry + 10.0, lr.w - 40.0, 24.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for s in services.into_iter().take(max_show) {
            let rr = Rect::new(lr.x + 6.0, ry, lr.w - 12.0, row_h);
            if ctx.is_hovered(rr) {
                ctx.painter.fill_rect(rr, ctx.theme.hover);
            }
            ctx.painter
                .draw_line(lr.x + 10.0, ry + row_h, lr.x + lr.w - 10.0, ry + row_h, ctx.theme.border, 1.0);

            let (s_bg, s_fg) = if s.status == "RUNNING" {
                (ctx.theme.success_soft, ctx.theme.success)
            } else if s.status == "PENDING" {
                (ctx.theme.accent_soft, ctx.theme.accent)
            } else {
                (ctx.theme.subtle, ctx.theme.text_3)
            };
            ctx.badge(
                Rect::new(rr.x + 8.0, rr.y + 13.0, 56.0, 18.0),
                &s.status_label,
                s_bg,
                s_fg,
            );

            let pid_str = s
                .pid
                .map(|p| format!(" · PID {p}"))
                .unwrap_or_default();
            ctx.painter.draw_text(
                &format!("{}  ({}){}", s.display_name, s.name, pid_str),
                Rect::new(rr.x + 72.0, rr.y + 5.0, (rr.w - 360.0).max(160.0), 18.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_text(
                if s.description.is_empty() {
                    "-"
                } else {
                    s.description.as_str()
                },
                Rect::new(rr.x + 72.0, rr.y + 24.0, (rr.w - 360.0).max(160.0), 16.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );

            let mut ax = rr.x + rr.w - 8.0;
            if s.is_critical {
                ax -= 82.0;
                ctx.badge(
                    Rect::new(ax, rr.y + 13.0, 80.0, 20.0),
                    "核心受保护",
                    ctx.theme.amber_soft,
                    ctx.theme.amber,
                );
            } else if s.status == "RUNNING" {
                ax -= 52.0;
                ctx.button(
                    Rect::new(ax, rr.y + 10.0, 50.0, 24.0),
                    "停止",
                    BtnKind::Danger,
                    true,
                    UiAction::ServiceStop(s.name.clone()),
                );
                ax -= 54.0;
                ctx.button(
                    Rect::new(ax, rr.y + 10.0, 50.0, 24.0),
                    "重启",
                    BtnKind::Secondary,
                    true,
                    UiAction::ServiceRestart(s.name.clone()),
                );
            } else {
                ax -= 58.0;
                ctx.button(
                    Rect::new(ax, rr.y + 10.0, 56.0, 24.0),
                    "启动",
                    BtnKind::Primary,
                    s.start_type != "DISABLED",
                    UiAction::ServiceStart(s.name.clone()),
                );
            }

            ax -= 84.0;
            ctx.button(
                Rect::new(ax, rr.y + 10.0, 78.0, 24.0),
                &s.start_label,
                BtnKind::Ghost,
                !s.is_critical,
                UiAction::ServiceCycleStartType(s.name.clone(), s.start_type.clone()),
            );

            ry += row_h;
        }
    }

    (y - (area.y - scroll_y)) + list_h + 24.0
}
