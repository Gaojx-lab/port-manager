use pm_state::{AppState, InputSlot, NavTab, ProjCatFilter};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染首页双栏快捷启动台：左侧项目启动排行 Top 10 + 右侧 2×2 实时概览与脚本启动前三 Top 3
pub fn draw_home_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let gap = 14.0;
    let right_w = 340.0f32.min(area.w * 0.34).max(270.0);
    let left_w = (area.w - right_w - gap).max(320.0);

    // ==================== 左侧主面板：项目启动排行 Top 10 ====================
    let top_projs = state.home_project_rank_top10();
    let left_h = (116.0 + (top_projs.len().max(1) as f32) * 56.0 + 18.0).max(area.h - 4.0);
    let left_r = Rect::new(area.x, area.y - scroll_y, left_w, left_h);
    ctx.card(left_r);

    // 面板头部
    let mut y = left_r.y + 14.0;
    ctx.painter.draw_text(
        "项目启动排行 Top 10",
        Rect::new(left_r.x + 16.0, y, 160.0, 26.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.badge(
        Rect::new(left_r.x + 178.0, y + 4.0, 56.0, 18.0),
        &format!("Top {}", top_projs.len()),
        ctx.theme.accent_soft,
        ctx.theme.accent,
    );

    // 分类标签
    let cats = [
        (ProjCatFilter::All, "全部"),
        (ProjCatFilter::Fav, "星标"),
        (ProjCatFilter::Frontend, "前端"),
        (ProjCatFilter::Backend, "后端"),
    ];
    let search_w = 178.0;
    let search_r = Rect::new(left_r.x + left_r.w - search_w - 14.0, y, search_w, 26.0);
    ctx.text_input(state, search_r, InputSlot::HomeSearch, "搜索项目/端口...", false, true);

    let mut cx = search_r.x - 196.0;
    for (cat, lbl) in cats {
        ctx.tab_pill(
            Rect::new(cx, y, 44.0, 26.0),
            lbl,
            state.home_cat == cat,
            UiAction::HomeSetCat(cat),
        );
        cx += 47.0;
    }

    // 二级快捷多选操作条
    y += 36.0;
    ctx.painter
        .draw_line(left_r.x, y, left_r.x + left_r.w, y, ctx.theme.border, 1.0);
    y += 8.0;
    let sel_cnt = state.home_selected_projs.len();
    let mut bx = left_r.x + 14.0;
    ctx.button(
        Rect::new(bx, y, 88.0, 26.0),
        &format!("启动星标 ({})", state.projects.favorite_count),
        BtnKind::Secondary,
        state.projects.favorite_count > 0,
        UiAction::HomeStartFavProjs,
    );
    bx += 94.0;
    if state.projects.running_count > 0 {
        ctx.button(
            Rect::new(bx, y, 74.0, 26.0),
            "停止全部",
            BtnKind::Danger,
            true,
            UiAction::HomeStopAllProjs,
        );
    }

    let mut rx = left_r.x + left_r.w - 14.0;
    let start_w = 96.0;
    rx -= start_w;
    ctx.button(
        Rect::new(rx, y, start_w, 26.0),
        &format!("多选启动 ({sel_cnt})"),
        BtnKind::Primary,
        sel_cnt > 0,
        UiAction::HomeBatchStartProjs,
    );
    if sel_cnt > 0 {
        rx -= 82.0;
        ctx.button(
            Rect::new(rx, y, 76.0, 26.0),
            &format!("多选停止 ({sel_cnt})"),
            BtnKind::Danger,
            true,
            UiAction::HomeBatchStopProjs,
        );
        rx -= 52.0;
        ctx.button(
            Rect::new(rx, y, 46.0, 26.0),
            "清空",
            BtnKind::Ghost,
            true,
            UiAction::HomeClearProjSel,
        );
    }
    rx -= 86.0;
    ctx.button(
        Rect::new(rx, y, 80.0, 26.0),
        "全选未运行",
        BtnKind::Ghost,
        !top_projs.is_empty(),
        UiAction::HomeSelectIdleProjs,
    );

    y += 34.0;
    ctx.painter
        .draw_line(left_r.x, y, left_r.x + left_r.w, y, ctx.theme.border, 1.0);
    y += 6.0;

    if top_projs.is_empty() {
        ctx.painter.draw_text(
            "尚未添加任何前端或后端项目，点击右上角「+ 添加项目」选择目录自动识别",
            Rect::new(left_r.x + 20.0, y + 36.0, left_r.w - 40.0, 24.0),
            FontStyle::Body,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for (idx, p) in top_projs.iter().enumerate() {
            let row_r = Rect::new(left_r.x + 8.0, y, left_r.w - 16.0, 50.0);
            if ctx.is_hovered(row_r) {
                ctx.painter.fill_rounded_rect(row_r, 7.0, ctx.theme.hover);
            }
            let checked = state.home_selected_projs.contains(&p.id);
            ctx.checkbox(
                Rect::new(row_r.x + 4.0, row_r.y + 12.0, 24.0, 26.0),
                checked,
                UiAction::HomeToggleSelectProj(p.id.clone()),
            );

            // 排名编号
            let rank_bg = if idx < 3 {
                ctx.theme.accent_soft
            } else {
                ctx.theme.subtle
            };
            let rank_fg = if idx < 3 {
                ctx.theme.accent
            } else {
                ctx.theme.text_3
            };
            ctx.badge(
                Rect::new(row_r.x + 32.0, row_r.y + 15.0, 22.0, 20.0),
                &(idx + 1).to_string(),
                rank_bg,
                rank_fg,
            );

            // 名称 + 星标 + 运行状态
            let running = matches!(p.runtime.state.as_str(), "RUNNING" | "STARTING" | "INSTALLING");
            let dot_col = match p.runtime.state.as_str() {
                "RUNNING" => ctx.theme.success,
                "STARTING" | "INSTALLING" => ctx.theme.accent,
                "ERROR" => ctx.theme.danger,
                _ => ctx.theme.text_3,
            };
            ctx.painter
                .fill_circle(row_r.x + 64.0, row_r.y + 17.0, 3.8, dot_col);
            ctx.painter.draw_text(
                &p.name,
                Rect::new(row_r.x + 74.0, row_r.y + 6.0, row_r.w - 310.0, 20.0),
                FontStyle::BodyMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            let port_str = if !p.runtime.listening_ports.is_empty() {
                p.runtime
                    .listening_ports
                    .iter()
                    .map(|pt| format!(":{pt}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else if !p.expected_ports.is_empty() {
                format!(":{}", p.expected_ports[0])
            } else {
                "-".to_owned()
            };
            let sub_info = format!(
                "{} · 端口 {} · 启动 {} 次",
                p.framework, port_str, p.launch_count
            );
            ctx.painter.draw_text(
                &sub_info,
                Rect::new(row_r.x + 74.0, row_r.y + 27.0, row_r.w - 310.0, 17.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );

            // 右侧操作按钮
            let mut arx = row_r.x + row_r.w - 8.0;
            arx -= 52.0;
            ctx.button(
                Rect::new(arx, row_r.y + 12.0, 50.0, 26.0),
                "日志",
                BtnKind::Ghost,
                true,
                UiAction::ProjOpenLogs(p.id.clone()),
            );
            if let Some(url) = p.runtime.access_urls.first() {
                arx -= 56.0;
                ctx.button(
                    Rect::new(arx, row_r.y + 12.0, 52.0, 26.0),
                    "打开",
                    BtnKind::Secondary,
                    true,
                    UiAction::ProjOpenUrl(url.clone()),
                );
            }
            arx -= 60.0;
            if running {
                ctx.button(
                    Rect::new(arx, row_r.y + 12.0, 56.0, 26.0),
                    "停止",
                    BtnKind::Danger,
                    true,
                    UiAction::ProjStop(p.id.clone()),
                );
            } else {
                ctx.button(
                    Rect::new(arx, row_r.y + 12.0, 56.0, 26.0),
                    "启动",
                    BtnKind::Primary,
                    true,
                    UiAction::ProjStart(p.id.clone()),
                );
            }
            arx -= 28.0;
            let star_r = Rect::new(arx, row_r.y + 13.0, 24.0, 24.0);
            ctx.painter.draw_icon(
                if p.favorite {
                    IconGlyph::StarFilled
                } else {
                    IconGlyph::Star
                },
                star_r.x + 12.0,
                star_r.y + 12.0,
                11.0,
                if p.favorite {
                    ctx.theme.amber
                } else {
                    ctx.theme.text_3
                },
            );
            ctx.push_hit(star_r, UiAction::ProjToggleFav(p.id.clone()), HitCursor::Hand);

            y += 56.0;
        }
    }

    // ==================== 右侧轨：2×2 状态概览 + 脚本启动前三 Top 3 ====================
    let rx0 = area.x + left_w + gap;
    let mut ry = area.y - scroll_y;
    let tile_w = (right_w - 10.0) * 0.5;
    let tile_h = 84.0;

    let tiles = [
        (
            "运行项目",
            format!("{} / {}", state.projects.running_count, state.projects.total),
            "前往项目启动器".to_owned(),
            NavTab::Projects,
            ctx.theme.accent,
        ),
        (
            "运行脚本",
            format!("{} / {}", state.scripts.running_count, state.scripts.total),
            "前往脚本服务".to_owned(),
            NavTab::Scripts,
            ctx.theme.success,
        ),
        (
            "监听端口",
            format!("{}", state.ports.listening_count),
            format!("{} 个进程占用", state.ports.unique_pids),
            NavTab::Ports,
            ctx.theme.amber,
        ),
        (
            "CPU / 内存",
            format!(
                "{:.0}% / {:.0}%",
                state.telemetry.cpu_percent, state.telemetry.memory_percent
            ),
            "实时系统遥测".to_owned(),
            NavTab::Ports,
            ctx.theme.cpu_line,
        ),
    ];

    for (i, (title, val, sub, nav, accent)) in tiles.iter().enumerate() {
        let col = (i % 2) as f32;
        let row = (i / 2) as f32;
        let tr = Rect::new(rx0 + col * (tile_w + 10.0), ry + row * (tile_h + 10.0), tile_w, tile_h);
        ctx.card(tr);
        if ctx.is_hovered(tr) {
            ctx.painter
                .stroke_rounded_rect(tr, ctx.theme.card_radius, *accent, 1.2);
        }
        ctx.painter.draw_text(
            title,
            Rect::new(tr.x + 12.0, tr.y + 10.0, tr.w - 24.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            val,
            Rect::new(tr.x + 12.0, tr.y + 30.0, tr.w - 24.0, 26.0),
            FontStyle::KpiValue,
            TextAlign::Left,
            *accent,
        );
        ctx.painter.draw_text(
            sub,
            Rect::new(tr.x + 12.0, tr.y + 60.0, tr.w - 24.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.push_hit(tr, UiAction::SelectTab(*nav), HitCursor::Hand);
    }

    ry += tile_h * 2.0 + 24.0;

    // 右侧下卡片：脚本启动前三 Top 3
    let top_scripts = state.home_script_rank_top3();
    let bat_card_h = 96.0 + (top_scripts.len().max(1) as f32) * 58.0 + 16.0;
    let bat_r = Rect::new(rx0, ry, right_w, bat_card_h);
    ctx.card(bat_r);

    let mut by = bat_r.y + 12.0;
    ctx.painter.draw_text(
        "脚本启动前三",
        Rect::new(bat_r.x + 14.0, by, 130.0, 24.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.button(
        Rect::new(bat_r.x + bat_r.w - 64.0, by, 52.0, 24.0),
        "全部 ↗",
        BtnKind::Ghost,
        true,
        UiAction::SelectTab(NavTab::Scripts),
    );

    by += 32.0;
    let bsel = state.home_selected_scripts.len();
    ctx.button(
        Rect::new(bat_r.x + 12.0, by, 76.0, 24.0),
        "全选未运行",
        BtnKind::Ghost,
        !top_scripts.is_empty(),
        UiAction::HomeSelectIdleScripts,
    );
    ctx.button(
        Rect::new(bat_r.x + bat_r.w - 98.0, by, 86.0, 24.0),
        &format!("多选启动 ({bsel})"),
        BtnKind::Primary,
        bsel > 0,
        UiAction::HomeBatchStartScripts,
    );
    if bsel > 0 {
        ctx.button(
            Rect::new(bat_r.x + bat_r.w - 156.0, by, 54.0, 24.0),
            "停止",
            BtnKind::Danger,
            true,
            UiAction::HomeBatchStopScripts,
        );
    }

    by += 32.0;
    ctx.painter
        .draw_line(bat_r.x, by, bat_r.x + bat_r.w, by, ctx.theme.border, 1.0);
    by += 8.0;

    if top_scripts.is_empty() {
        ctx.painter.draw_text(
            "尚未纳管常用 .bat / .lnk 脚本",
            Rect::new(bat_r.x + 14.0, by + 10.0, bat_r.w - 28.0, 22.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for s in top_scripts {
            let sr = Rect::new(bat_r.x + 8.0, by, bat_r.w - 16.0, 50.0);
            if ctx.is_hovered(sr) {
                ctx.painter.fill_rounded_rect(sr, 7.0, ctx.theme.hover);
            }
            ctx.checkbox(
                Rect::new(sr.x + 2.0, sr.y + 12.0, 22.0, 26.0),
                state.home_selected_scripts.contains(&s.id),
                UiAction::HomeToggleSelectScript(s.id.clone()),
            );
            let running = matches!(s.runtime.state.as_str(), "RUNNING" | "STARTING");
            let dc = if running {
                ctx.theme.success
            } else if s.runtime.state == "ERROR" {
                ctx.theme.danger
            } else {
                ctx.theme.text_3
            };
            ctx.painter.fill_circle(sr.x + 32.0, sr.y + 17.0, 3.5, dc);
            ctx.painter.draw_text(
                &s.name,
                Rect::new(sr.x + 42.0, sr.y + 6.0, sr.w - 110.0, 20.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_text(
                &format!("{} · 启动 {} 次", s.runtime.state_label, s.launch_count),
                Rect::new(sr.x + 42.0, sr.y + 26.0, sr.w - 110.0, 16.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
            if running {
                ctx.button(
                    Rect::new(sr.x + sr.w - 58.0, sr.y + 12.0, 52.0, 26.0),
                    "停止",
                    BtnKind::Danger,
                    true,
                    UiAction::ScriptStop(s.id.clone()),
                );
            } else {
                ctx.button(
                    Rect::new(sr.x + sr.w - 58.0, sr.y + 12.0, 52.0, 26.0),
                    "启动",
                    BtnKind::Primary,
                    true,
                    UiAction::ScriptStart(s.id.clone()),
                );
            }
            by += 56.0;
        }
    }

    left_h.max((ry - (area.y - scroll_y)) + bat_card_h) + 20.0
}
