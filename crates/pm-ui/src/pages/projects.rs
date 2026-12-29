use pm_state::{AppState, InputSlot, ProjCatFilter, ProjViewMode};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染多语言前后端项目启动器页面（目录树 / 按组平铺双视图、工具链摘要、整组与单项操控）
pub fn draw_projects_page(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    scroll_y: f32,
) -> f32 {
    let mut y = area.y - scroll_y;

    // 顶部工具栏卡片
    let tb_r = Rect::new(area.x, y, area.w, 82.0);
    ctx.card(tb_r);

    // 第一行：分类筛选 + 视图切换 + 全展开/收起 + 搜索框
    let mut lx = tb_r.x + 12.0;
    let r1y = tb_r.y + 10.0;
    for (cat, lbl) in [
        (ProjCatFilter::All, "全部项目"),
        (ProjCatFilter::Fav, "星标组合"),
        (ProjCatFilter::Frontend, "前端工程"),
        (ProjCatFilter::Backend, "后端服务"),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 68.0, 26.0),
            lbl,
            state.proj_cat == cat,
            UiAction::ProjSetCat(cat),
        );
        lx += 71.0;
    }
    lx += 8.0;
    ctx.tab_pill(
        Rect::new(lx, r1y, 56.0, 26.0),
        "目录树",
        state.proj_view == ProjViewMode::Tree,
        UiAction::ProjSetView(ProjViewMode::Tree),
    );
    lx += 59.0;
    ctx.tab_pill(
        Rect::new(lx, r1y, 68.0, 26.0),
        "按组平铺",
        state.proj_view == ProjViewMode::Flat,
        UiAction::ProjSetView(ProjViewMode::Flat),
    );
    lx += 74.0;
    ctx.button(
        Rect::new(lx, r1y, 52.0, 26.0),
        "全展开",
        BtnKind::Ghost,
        true,
        UiAction::ProjExpandAll,
    );
    lx += 54.0;
    ctx.button(
        Rect::new(lx, r1y, 52.0, 26.0),
        "全收起",
        BtnKind::Ghost,
        true,
        UiAction::ProjCollapseAll,
    );

    let search_w = 220.0f32.min((tb_r.x + tb_r.w - lx - 70.0).max(120.0));
    ctx.text_input(
        state,
        Rect::new(tb_r.x + tb_r.w - search_w - 12.0, r1y, search_w, 26.0),
        InputSlot::ProjSearch,
        "筛选项目文件夹、服务名或端口...",
        false,
        true,
    );

    // 第二行：统计与工具链 + 全局启停/重扫/手动配置
    let r2y = tb_r.y + 46.0;
    let tc = &state.projects.toolchains;
    let jdk_list: Vec<String> = tc.jdks.keys().map(|k| format!("JDK{k}")).collect();
    let tc_summary = format!(
        "运行就绪 {} · 启动中 {} · 工具链: {}{}{}",
        state.projects.running_count,
        state.projects.starting_count,
        if jdk_list.is_empty() {
            "无JDK".to_owned()
        } else {
            jdk_list.join("/")
        },
        if !tc.node_bin.is_empty() { " · Node" } else { "" },
        if !tc.go_bin.is_empty() { " · Go" } else { "" },
    );
    ctx.painter.draw_text(
        &tc_summary,
        Rect::new(tb_r.x + 14.0, r2y, tb_r.w - 390.0, 26.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    let mut rx = tb_r.x + tb_r.w - 12.0;
    rx -= 76.0;
    ctx.button(
        Rect::new(rx, r2y, 76.0, 26.0),
        "手动配置",
        BtnKind::Secondary,
        true,
        UiAction::ProjOpenManualAdd,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "停止全部",
        BtnKind::Danger,
        state.projects.running_count + state.projects.starting_count > 0,
        UiAction::HomeStopAllProjs,
    );
    rx -= 96.0;
    ctx.button(
        Rect::new(rx, r2y, 90.0, 26.0),
        &format!("启动星标 ({})", state.projects.favorite_count),
        BtnKind::Secondary,
        state.projects.favorite_count > 0,
        UiAction::HomeStartFavProjs,
    );
    rx -= 74.0;
    ctx.button(
        Rect::new(rx, r2y, 68.0, 26.0),
        "重扫环境",
        BtnKind::Ghost,
        true,
        UiAction::RefreshToolchains,
    );

    y += 94.0;

    let groups = state.project_groups();
    if groups.is_empty() {
        let empty_r = Rect::new(area.x, y, area.w, 170.0);
        ctx.card(empty_r);
        ctx.painter.draw_text(
            "尚未添加任何前端或后端项目",
            Rect::new(empty_r.x + 20.0, empty_r.y + 34.0, empty_r.w - 40.0, 24.0),
            FontStyle::Section,
            TextAlign::Center,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            "点击「选择项目文件夹」自动识别 Vue / React / Vite / Spring Boot (自动匹配 JDK 8/17) / Go / Python / .NET",
            Rect::new(empty_r.x + 30.0, empty_r.y + 64.0, empty_r.w - 60.0, 20.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
        let mid = empty_r.x + empty_r.w * 0.5;
        ctx.button(
            Rect::new(mid - 156.0, empty_r.y + 104.0, 150.0, 32.0),
            "选择项目文件夹...",
            BtnKind::Primary,
            true,
            UiAction::ProjPickDir,
        );
        ctx.button(
            Rect::new(mid + 8.0, empty_r.y + 104.0, 140.0, 32.0),
            "手动输入配置",
            BtnKind::Secondary,
            true,
            UiAction::ProjOpenManualAdd,
        );
        return (y - (area.y - scroll_y)) + 190.0;
    }

    for g in groups {
        let show_children = state.proj_view == ProjViewMode::Flat || !g.collapsed;
        let group_h = if show_children {
            46.0 + (g.items.len() as f32) * 66.0 + 10.0
        } else {
            46.0
        };
        let gr = Rect::new(area.x, y, area.w, group_h);
        ctx.card(gr);

        // 组头
        let head_r = Rect::new(gr.x, gr.y, gr.w, 44.0);
        ctx.painter.draw_icon(
            if show_children {
                IconGlyph::ChevronDown
            } else {
                IconGlyph::ChevronRight
            },
            head_r.x + 18.0,
            head_r.y + 22.0,
            10.0,
            ctx.theme.text_2,
        );
        ctx.painter.draw_text(
            &g.group_name,
            Rect::new(head_r.x + 32.0, head_r.y + 6.0, 260.0, 20.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &g.root_dir,
            Rect::new(head_r.x + 32.0, head_r.y + 24.0, head_r.w - 380.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.push_hit(
            Rect::new(head_r.x, head_r.y, head_r.w - 250.0, head_r.h),
            UiAction::ProjToggleGroup(g.root_dir.clone()),
            HitCursor::Hand,
        );

        let mut gx = head_r.x + head_r.w - 12.0;
        gx -= 52.0;
        ctx.button(
            Rect::new(gx, head_r.y + 9.0, 50.0, 26.0),
            "删组",
            BtnKind::Ghost,
            true,
            UiAction::ProjDeleteGroup(g.root_dir.clone()),
        );
        gx -= 62.0;
        ctx.button(
            Rect::new(gx, head_r.y + 9.0, 58.0, 26.0),
            "停整组",
            BtnKind::Danger,
            g.running_count > 0,
            UiAction::ProjStopGroup(g.root_dir.clone()),
        );
        gx -= 64.0;
        ctx.button(
            Rect::new(gx, head_r.y + 9.0, 60.0, 26.0),
            "启整组",
            BtnKind::Secondary,
            true,
            UiAction::ProjStartGroup(g.root_dir.clone()),
        );
        gx -= 78.0;
        ctx.badge(
            Rect::new(gx, head_r.y + 13.0, 72.0, 18.0),
            &format!("{} / {} 运行", g.running_count, g.items.len()),
            if g.running_count > 0 {
                ctx.theme.success_soft
            } else {
                ctx.theme.subtle
            },
            if g.running_count > 0 {
                ctx.theme.success
            } else {
                ctx.theme.text_3
            },
        );

        if show_children {
            ctx.painter
                .draw_line(gr.x, gr.y + 44.0, gr.x + gr.w, gr.y + 44.0, ctx.theme.border, 1.0);
            let mut iy = gr.y + 50.0;
            for p in &g.items {
                let ir = Rect::new(gr.x + 12.0, iy, gr.w - 24.0, 58.0);
                if ctx.is_hovered(ir) {
                    ctx.painter.fill_rounded_rect(ir, 7.0, ctx.theme.hover);
                }

                // 星标
                let sr = Rect::new(ir.x + 4.0, ir.y + 16.0, 24.0, 24.0);
                ctx.painter.draw_icon(
                    if p.favorite {
                        IconGlyph::StarFilled
                    } else {
                        IconGlyph::Star
                    },
                    sr.x + 12.0,
                    sr.y + 12.0,
                    11.0,
                    if p.favorite {
                        ctx.theme.amber
                    } else {
                        ctx.theme.text_3
                    },
                );
                ctx.push_hit(sr, UiAction::ProjToggleFav(p.id.clone()), HitCursor::Hand);

                // 状态圆点 + 名称 + 框架/语言徽标
                let running =
                    matches!(p.runtime.state.as_str(), "RUNNING" | "STARTING" | "INSTALLING");
                let (s_bg, s_fg) = match p.runtime.state.as_str() {
                    "RUNNING" => (ctx.theme.success_soft, ctx.theme.success),
                    "STARTING" | "INSTALLING" => (ctx.theme.accent_soft, ctx.theme.accent),
                    "ERROR" => (ctx.theme.danger_soft, ctx.theme.danger),
                    _ => (ctx.theme.subtle, ctx.theme.text_3),
                };
                ctx.badge(
                    Rect::new(ir.x + 32.0, ir.y + 9.0, 68.0, 18.0),
                    &p.runtime.state_label,
                    s_bg,
                    s_fg,
                );
                ctx.painter.draw_text(
                    &p.name,
                    Rect::new(ir.x + 106.0, ir.y + 7.0, 220.0, 22.0),
                    FontStyle::BodyMedium,
                    TextAlign::Left,
                    ctx.theme.text_1,
                );
                let fw_text = format!(
                    "{}{}",
                    p.framework,
                    if !p.runtime.listening_ports.is_empty() {
                        format!(
                            " · {}",
                            p.runtime
                                .listening_ports
                                .iter()
                                .map(|pt| format!(":{pt}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    } else if !p.expected_ports.is_empty() {
                        format!(" · 预期 :{}", p.expected_ports[0])
                    } else {
                        String::new()
                    }
                );
                ctx.painter.draw_text(
                    &fw_text,
                    Rect::new(ir.x + 332.0, ir.y + 8.0, (ir.w - 690.0).max(80.0), 20.0),
                    FontStyle::Small,
                    TextAlign::Left,
                    ctx.theme.text_2,
                );

                // 第二行诊断/命令
                let diag = if !p.runtime.diagnosis.is_empty() {
                    p.runtime.diagnosis.as_str()
                } else {
                    p.start_command.as_str()
                };
                ctx.painter.draw_text(
                    diag,
                    Rect::new(ir.x + 32.0, ir.y + 32.0, ir.w - 390.0, 18.0),
                    FontStyle::Caption,
                    TextAlign::Left,
                    ctx.theme.text_3,
                );

                // 右侧操作组
                let mut ax = ir.x + ir.w - 6.0;
                ax -= 46.0;
                ctx.button(
                    Rect::new(ax, ir.y + 16.0, 44.0, 26.0),
                    "移除",
                    BtnKind::Ghost,
                    true,
                    UiAction::ProjDelete(p.id.clone()),
                );
                ax -= 48.0;
                ctx.button(
                    Rect::new(ax, ir.y + 16.0, 46.0, 26.0),
                    "编辑",
                    BtnKind::Ghost,
                    true,
                    UiAction::ProjOpenEdit(p.id.clone()),
                );
                ax -= 48.0;
                ctx.button(
                    Rect::new(ax, ir.y + 16.0, 46.0, 26.0),
                    "目录",
                    BtnKind::Ghost,
                    true,
                    UiAction::ProjOpenExplorer(p.work_dir.clone()),
                );
                ax -= 50.0;
                ctx.button(
                    Rect::new(ax, ir.y + 16.0, 48.0, 26.0),
                    "日志",
                    BtnKind::Secondary,
                    true,
                    UiAction::ProjOpenLogs(p.id.clone()),
                );
                if let Some(url) = p.runtime.access_urls.first() {
                    ax -= 54.0;
                    ctx.button(
                        Rect::new(ax, ir.y + 16.0, 50.0, 26.0),
                        "访问",
                        BtnKind::Success,
                        true,
                        UiAction::ProjOpenUrl(url.clone()),
                    );
                }
                if !p.runtime.deps_installed && !p.install_command.is_empty() {
                    ax -= 66.0;
                    ctx.button(
                        Rect::new(ax, ir.y + 16.0, 62.0, 26.0),
                        "装依赖",
                        BtnKind::Secondary,
                        true,
                        UiAction::ProjInstallDeps(p.id.clone()),
                    );
                } else if p.package_manager == "maven" {
                    ax -= 56.0;
                    ctx.button(
                        Rect::new(ax, ir.y + 16.0, 52.0, 26.0),
                        "重编",
                        BtnKind::Secondary,
                        true,
                        UiAction::ProjRebuildStart(p.id.clone()),
                    );
                }
                if running {
                    ax -= 52.0;
                    ctx.button(
                        Rect::new(ax, ir.y + 16.0, 48.0, 26.0),
                        "重启",
                        BtnKind::Secondary,
                        true,
                        UiAction::ProjRestart(p.id.clone()),
                    );
                    ax -= 56.0;
                    ctx.button(
                        Rect::new(ax, ir.y + 16.0, 52.0, 26.0),
                        "停止",
                        BtnKind::Danger,
                        true,
                        UiAction::ProjStop(p.id.clone()),
                    );
                } else {
                    ax -= 58.0;
                    ctx.button(
                        Rect::new(ax, ir.y + 16.0, 54.0, 26.0),
                        "启动",
                        BtnKind::Primary,
                        true,
                        UiAction::ProjStart(p.id.clone()),
                    );
                }

                iy += 66.0;
            }
        }

        y += group_h + 12.0;
    }

    (y - (area.y - scroll_y)) + 20.0
}
