use pm_state::{AppState, InputSlot};

use crate::action::{Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 对标 Velt 开机启动应用管理页（HKCU / HKLM Run 与用户启动文件夹）
pub fn draw_startup_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let mut y = area.y - scroll_y;

    let tb_r = Rect::new(area.x, y, area.w, 48.0);
    ctx.card(tb_r);
    let enabled_n = state.startup_items.iter().filter(|i| i.enabled).count();
    ctx.painter.draw_text(
        &format!(
            "共识别 {} 个开机启动项 · 已启用 {} · 已禁用 {}",
            state.startup_items.len(),
            enabled_n,
            state.startup_items.len().saturating_sub(enabled_n)
        ),
        Rect::new(tb_r.x + 14.0, tb_r.y + 11.0, tb_r.w - 380.0, 26.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    ctx.text_input(
        state,
        Rect::new(tb_r.x + tb_r.w - 356.0, tb_r.y + 11.0, 224.0, 26.0),
        InputSlot::StartupSearch,
        "搜索启动项名称或命令路径...",
        false,
        true,
    );
    ctx.button(
        Rect::new(tb_r.x + tb_r.w - 124.0, tb_r.y + 11.0, 112.0, 26.0),
        "+ 添加启动程序",
        BtnKind::Primary,
        true,
        UiAction::StartupAddBrowse,
    );

    y += 58.0;

    let items = state.filtered_startup_items();
    let list_h = 38.0 + (items.len().max(1) as f32) * 56.0 + 12.0;
    let lr = Rect::new(area.x, y, area.w, list_h);
    ctx.card(lr);

    ctx.painter.draw_text(
        "启动项名称 / 来源 / 启动命令",
        Rect::new(lr.x + 14.0, lr.y + 8.0, 320.0, 20.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.painter.draw_text(
        "状态与操作",
        Rect::new(lr.x + lr.w - 220.0, lr.y + 8.0, 206.0, 20.0),
        FontStyle::Caption,
        TextAlign::Right,
        ctx.theme.text_3,
    );
    ctx.painter
        .draw_line(lr.x, lr.y + 34.0, lr.x + lr.w, lr.y + 34.0, ctx.theme.border, 1.0);

    let mut ry = lr.y + 38.0;
    if items.is_empty() {
        ctx.painter.draw_text(
            "未发现匹配的开机启动项",
            Rect::new(lr.x + 20.0, ry + 12.0, lr.w - 40.0, 24.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for it in items {
            let rr = Rect::new(lr.x + 8.0, ry, lr.w - 16.0, 50.0);
            if ctx.is_hovered(rr) {
                ctx.painter.fill_rounded_rect(rr, 7.0, ctx.theme.hover);
            }
            let (s_bg, s_fg, s_lbl) = if it.enabled {
                (ctx.theme.success_soft, ctx.theme.success, "已启用")
            } else {
                (ctx.theme.subtle, ctx.theme.text_3, "已禁用")
            };
            ctx.badge(Rect::new(rr.x + 8.0, rr.y + 15.0, 54.0, 20.0), s_lbl, s_bg, s_fg);
            ctx.painter.draw_text(
                &it.name,
                Rect::new(rr.x + 70.0, rr.y + 6.0, 220.0, 20.0),
                FontStyle::BodyMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.badge(
                Rect::new(rr.x + 296.0, rr.y + 7.0, 102.0, 18.0),
                &it.source_label,
                ctx.theme.subtle,
                ctx.theme.text_2,
            );
            ctx.painter.draw_text(
                &it.command,
                Rect::new(rr.x + 70.0, rr.y + 27.0, rr.w - 290.0, 17.0),
                FontStyle::SmallMono,
                TextAlign::Left,
                ctx.theme.text_3,
            );

            let mut ax = rr.x + rr.w - 8.0;
            if it.is_protected {
                ax -= 72.0;
                ctx.badge(
                    Rect::new(ax, rr.y + 16.0, 70.0, 18.0),
                    "系统保护",
                    ctx.theme.amber_soft,
                    ctx.theme.amber,
                );
            } else {
                ax -= 54.0;
                ctx.button(
                    Rect::new(ax, rr.y + 12.0, 52.0, 26.0),
                    "移除",
                    BtnKind::Danger,
                    true,
                    UiAction::StartupRemove(it.id.clone()),
                );
            }
            ax -= 54.0;
            ctx.button(
                Rect::new(ax, rr.y + 12.0, 50.0, 26.0),
                "定位",
                BtnKind::Ghost,
                true,
                UiAction::StartupOpenExplorer(it.command.clone()),
            );
            ax -= 64.0;
            ctx.button(
                Rect::new(ax, rr.y + 12.0, 60.0, 26.0),
                if it.enabled { "禁用" } else { "启用" },
                if it.enabled {
                    BtnKind::Secondary
                } else {
                    BtnKind::Primary
                },
                true,
                UiAction::StartupToggleEnabled(it.id.clone(), !it.enabled),
            );
            ry += 56.0;
        }
    }

    (y - (area.y - scroll_y)) + list_h + 24.0
}
