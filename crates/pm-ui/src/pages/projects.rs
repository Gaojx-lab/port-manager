use pm_core::ProjectItemVO;
use pm_state::{
    AppState, InputSlot, ProjCatFilter, ProjViewMode, ProjectTreeNode, ProjectTreeNodeKind,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

const TREE_INDENT_STEP: f32 = 20.0;
const TREE_MAX_VISUAL_DEPTH: usize = 4;
const TREE_ROOT_HEAD_H: f32 = 40.0;
const TREE_SUB_HEAD_H: f32 = 36.0;
const SERVICE_ROW_H: f32 = 54.0;
const ROOT_SECTION_GAP: f32 = 6.0;

/// 渲染多语言前后端项目启动器页面（单卡片紧凑多级目录树 / 按组平铺双视图、工具链摘要、整组与单项操控）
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

    // 第一行：分类筛选 | 视图切换 | 全展开/收起 + 搜索框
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

    // 语义分组竖分隔线 1
    lx += 4.0;
    ctx.painter
        .draw_line(lx, r1y + 5.0, lx, r1y + 21.0, ctx.theme.border, 1.0);
    lx += 9.0;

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
    lx += 72.0;

    // 语义分组竖分隔线 2
    ctx.painter
        .draw_line(lx, r1y + 5.0, lx, r1y + 21.0, ctx.theme.border, 1.0);
    lx += 8.0;

    ctx.button(
        Rect::new(lx, r1y, 50.0, 26.0),
        "全展开",
        BtnKind::Ghost,
        true,
        UiAction::ProjExpandAll,
    );
    lx += 52.0;
    ctx.button(
        Rect::new(lx, r1y, 50.0, 26.0),
        "全收起",
        BtnKind::Ghost,
        true,
        UiAction::ProjCollapseAll,
    );

    let search_w = 220.0f32.min((tb_r.x + tb_r.w - lx - 72.0).max(120.0));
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
    let mut tc_parts: Vec<String> = Vec::with_capacity(6);
    if !tc.jdks.is_empty() {
        let jdk_list: Vec<String> = tc.jdks.keys().map(|k| format!("JDK{k}")).collect();
        tc_parts.push(jdk_list.join("/"));
    }
    if !tc.node_bin.is_empty() {
        tc_parts.push("Node".to_owned());
    }
    if !tc.go_bin.is_empty() {
        tc_parts.push("Go".to_owned());
    }
    if !tc.cargo_bin.is_empty() || !tc.rustc_bin.is_empty() {
        tc_parts.push("Rust".to_owned());
    }
    if !tc.python_bin.is_empty() {
        let mut py_tools = Vec::new();
        if !tc.uv_bin.is_empty() {
            py_tools.push("uv");
        }
        if !tc.poetry_bin.is_empty() {
            py_tools.push("Poetry");
        }
        if py_tools.is_empty() {
            tc_parts.push("Python".to_owned());
        } else {
            tc_parts.push(format!("Python({})", py_tools.join("/")));
        }
    } else if !tc.uv_bin.is_empty() {
        tc_parts.push("uv".to_owned());
    }
    if !tc.dotnet_bin.is_empty() {
        tc_parts.push(".NET".to_owned());
    }
    let tc_text = if tc_parts.is_empty() {
        "未检测到工具链".to_owned()
    } else {
        tc_parts.join(" · ")
    };
    let tc_summary = format!(
        "运行就绪 {} · 启动中 {} · 工具链: {}",
        state.projects.running_count, state.projects.starting_count, tc_text,
    );
    ctx.painter.draw_text(
        &tc_summary,
        Rect::new(tb_r.x + 14.0, r2y, (tb_r.w - 362.0).max(120.0), 26.0),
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
    let any_active = state.projects.running_count + state.projects.starting_count > 0;
    ctx.button(
        Rect::new(rx, r2y, 74.0, 26.0),
        "停止全部",
        BtnKind::Danger,
        any_active,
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

    // 视图一：单卡片紧凑多级目录树（默认）
    if state.proj_view == ProjViewMode::Tree {
        let tree = state.project_tree();
        if tree.roots.is_empty() {
            return draw_empty_projects_card(ctx, area, scroll_y, y);
        }

        let mut total_h = 12.0;
        for (idx, root) in tree.roots.iter().enumerate() {
            if idx > 0 {
                total_h += ROOT_SECTION_GAP;
            }
            total_h += measure_tree_node_height(state, root, 0);
        }

        let surface_r = Rect::new(area.x, y, area.w, total_h);
        ctx.card(surface_r);

        let mut cur_y = surface_r.y + 6.0;
        for (idx, root) in tree.roots.iter().enumerate() {
            if idx > 0 {
                let div_y = cur_y + ROOT_SECTION_GAP * 0.5;
                ctx.painter.draw_line(
                    surface_r.x + 12.0,
                    div_y,
                    surface_r.x + surface_r.w - 12.0,
                    div_y,
                    D2D1_COLOR_F {
                        a: 0.6,
                        ..ctx.theme.border
                    },
                    1.0,
                );
                cur_y += ROOT_SECTION_GAP;
            }
            cur_y = draw_tree_node(ctx, state, root, surface_r.x, surface_r.w, cur_y, 0);
        }

        return (y + total_h - (area.y - scroll_y)) + 20.0;
    }

    // 视图二：按组平铺（按 root_dir 两层卡片分组，同步统一右侧列对齐与 ··· 菜单）
    let groups = state.project_groups();
    if groups.is_empty() {
        return draw_empty_projects_card(ctx, area, scroll_y, y);
    }

    for g in groups {
        let show_children = !g.collapsed;
        let group_h = if show_children {
            TREE_ROOT_HEAD_H + (g.items.len() as f32) * SERVICE_ROW_H + 8.0
        } else {
            TREE_ROOT_HEAD_H
        };
        let gr = Rect::new(area.x, y, area.w, group_h);
        ctx.card(gr);

        let head_r = Rect::new(gr.x, gr.y, gr.w, TREE_ROOT_HEAD_H);
        let active = g.running_count;
        let total = g.items.len();
        let inactive = total.saturating_sub(active);

        let right_edge = head_r.x + head_r.w - 12.0;
        let btn_y = head_r.y + (head_r.h - 24.0) * 0.5;
        let mut rx = right_edge;

        rx -= 26.0;
        ctx.icon_button(
            Rect::new(rx, btn_y, 26.0, 24.0),
            IconGlyph::MoreHorizontal,
            12.0,
            true,
            UiAction::ProjOpenNodeMenu(g.root_dir.clone()),
        );
        rx -= 6.0;

        if active > 0 {
            rx -= 54.0;
            ctx.button(
                Rect::new(rx, btn_y, 54.0, 24.0),
                "停止",
                BtnKind::Danger,
                true,
                UiAction::ProjStopGroup(g.root_dir.clone()),
            );
            if inactive > 0 {
                rx -= 58.0;
                ctx.button(
                    Rect::new(rx, btn_y, 54.0, 24.0),
                    "启动",
                    BtnKind::Secondary,
                    true,
                    UiAction::ProjStartGroup(g.root_dir.clone()),
                );
            }
        } else {
            rx -= 54.0;
            ctx.button(
                Rect::new(rx, btn_y, 54.0, 24.0),
                "启动",
                BtnKind::Secondary,
                inactive > 0,
                UiAction::ProjStartGroup(g.root_dir.clone()),
            );
        }

        rx -= 10.0;
        let count_left = draw_count_indicator(ctx, rx, head_r.y, head_r.h, active, total);

        let chevron_x = head_r.x + 18.0;
        ctx.painter.draw_icon(
            if show_children {
                IconGlyph::ChevronDown
            } else {
                IconGlyph::ChevronRight
            },
            chevron_x,
            head_r.y + head_r.h * 0.5,
            9.5,
            ctx.theme.text_2,
        );
        ctx.painter.draw_icon(
            IconGlyph::Repo,
            chevron_x + 18.0,
            head_r.y + head_r.h * 0.5,
            12.5,
            ctx.theme.text_2,
        );

        let name_x = chevron_x + 34.0;
        let max_text_w = (count_left - name_x - 10.0).max(80.0);
        draw_title_and_muted_sub(
            ctx,
            &g.group_name,
            &g.root_dir,
            name_x,
            head_r.y,
            max_text_w,
            head_r.h,
            FontStyle::BodySemi,
        );

        ctx.push_hit(
            Rect::new(
                head_r.x,
                head_r.y,
                (count_left - head_r.x - 4.0).max(80.0),
                head_r.h,
            ),
            UiAction::ProjToggleGroup(g.root_dir.clone()),
            HitCursor::Hand,
        );

        if show_children {
            ctx.painter.draw_line(
                gr.x + 12.0,
                gr.y + TREE_ROOT_HEAD_H,
                gr.x + gr.w - 12.0,
                gr.y + TREE_ROOT_HEAD_H,
                D2D1_COLOR_F {
                    a: 0.55,
                    ..ctx.theme.border
                },
                1.0,
            );
            let mut iy = gr.y + TREE_ROOT_HEAD_H + 4.0;
            for p in &g.items {
                draw_service_row(
                    ctx,
                    p,
                    Rect::new(gr.x + 10.0, iy, gr.w - 20.0, SERVICE_ROW_H - 2.0),
                    "",
                );
                iy += SERVICE_ROW_H;
            }
        }

        y += group_h + 10.0;
    }

    (y - (area.y - scroll_y)) + 20.0
}

fn draw_empty_projects_card(ctx: &mut DrawCtx<'_>, area: Rect, scroll_y: f32, y: f32) -> f32 {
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
        "点击「选择项目文件夹」自动识别 Vue / React / Vite / Spring Boot (自动匹配 JDK 8/17) / Go / Rust / Python / .NET",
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
    (y - (area.y - scroll_y)) + 190.0
}

fn measure_tree_node_height(state: &AppState, node: &ProjectTreeNode, depth: usize) -> f32 {
    if node.kind == ProjectTreeNodeKind::Service {
        return SERVICE_ROW_H;
    }
    let head_h = if depth == 0 {
        TREE_ROOT_HEAD_H
    } else {
        TREE_SUB_HEAD_H
    };
    if state.is_tree_node_collapsed(node) {
        return head_h;
    }
    let mut h = head_h;
    for ch in &node.children {
        h += measure_tree_node_height(state, ch, depth + 1);
    }
    if depth == 0 && !node.children.is_empty() {
        h += 4.0;
    }
    h
}

/// 仅绘制极淡垂直层级参考线，去除杂乱横折短线
fn draw_tree_guides(ctx: &mut DrawCtx<'_>, card_x: f32, row_y: f32, row_h: f32, depth: usize) {
    let vis_depth = depth.min(TREE_MAX_VISUAL_DEPTH);
    if vis_depth == 0 {
        return;
    }
    let guide_col = D2D1_COLOR_F {
        a: 0.48,
        ..ctx.theme.border
    };
    for d in 0..vis_depth {
        let gx = card_x + 20.0 + (d as f32) * TREE_INDENT_STEP;
        ctx.painter
            .draw_line(gx, row_y, gx, row_y + row_h, guide_col, 1.0);
    }
}

/// 绘制主名称（深色突出）+ 浅灰副标签（技术栈/路径），精准拉开视觉层次
#[allow(clippy::too_many_arguments)]
fn draw_title_and_muted_sub(
    ctx: &mut DrawCtx<'_>,
    title: &str,
    sub: &str,
    x: f32,
    y: f32,
    max_w: f32,
    h: f32,
    title_style: FontStyle,
) {
    if sub.is_empty() {
        ctx.painter.draw_text(
            title,
            Rect::new(x, y, max_w, h),
            title_style,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        return;
    }

    let measured = ctx.painter.measure_text_width(title, title_style).ceil() + 4.0;
    let title_w = measured.min(max_w);
    ctx.painter.draw_text(
        title,
        Rect::new(x, y, title_w, h),
        title_style,
        TextAlign::Left,
        ctx.theme.text_1,
    );

    let sub_x = x + title_w + 10.0;
    let sub_w = max_w - title_w - 10.0;
    if sub_w > 36.0 {
        ctx.painter.draw_text(
            sub,
            Rect::new(sub_x, y + 0.5, sub_w, h),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
    }
}

/// 绘制固定右对齐的运行态计数，返回占据区域左边界 X
fn draw_count_indicator(
    ctx: &mut DrawCtx<'_>,
    right_x: f32,
    row_y: f32,
    row_h: f32,
    active: usize,
    total: usize,
) -> f32 {
    if active > 0 {
        let w = 74.0;
        let x = right_x - w;
        ctx.badge(
            Rect::new(x, row_y + (row_h - 19.0) * 0.5, w, 19.0),
            &format!("{active} / {total} 运行"),
            ctx.theme.success_soft,
            ctx.theme.success,
        );
        x
    } else {
        let w = 52.0;
        let x = right_x - w;
        ctx.painter.draw_text(
            &format!("0 / {total}"),
            Rect::new(x, row_y, w, row_h),
            FontStyle::SmallMono,
            TextAlign::Right,
            ctx.theme.text_3,
        );
        x
    }
}

fn draw_tree_node(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    node: &ProjectTreeNode,
    card_x: f32,
    card_w: f32,
    y: f32,
    depth: usize,
) -> f32 {
    let vis_depth = depth.min(TREE_MAX_VISUAL_DEPTH);
    let indent = (vis_depth as f32) * TREE_INDENT_STEP;

    if node.kind == ProjectTreeNodeKind::Service {
        draw_tree_guides(ctx, card_x, y, SERVICE_ROW_H, depth);
        if let Some(item) = &node.item {
            let row_x = card_x + 12.0 + indent;
            let row_w = (card_w - 22.0 - indent).max(260.0);
            draw_service_row(
                ctx,
                item,
                Rect::new(row_x, y + 1.0, row_w, SERVICE_ROW_H - 2.0),
                &node.path_prefix,
            );
        }
        return y + SERVICE_ROW_H;
    }

    let head_h = if depth == 0 {
        TREE_ROOT_HEAD_H
    } else {
        TREE_SUB_HEAD_H
    };
    let collapsed = state.is_tree_node_collapsed(node);

    draw_tree_guides(ctx, card_x, y, head_h, depth);

    let bg_rect = Rect::new(
        card_x + 6.0 + indent,
        y + 2.0,
        (card_w - 12.0 - indent).max(220.0),
        head_h - 4.0,
    );
    if ctx.is_hovered(bg_rect) {
        ctx.painter
            .fill_rounded_rect(bg_rect, 6.0, ctx.theme.hover);
    } else if depth == 0 {
        ctx.painter.fill_rounded_rect(
            bg_rect,
            6.0,
            D2D1_COLOR_F {
                a: 0.42,
                ..ctx.theme.subtle
            },
        );
    }

    // 右侧严格对齐三列：运行计数 | 主启停钮（0 运行时隐藏停止） | 固定 ··· 菜单
    let btn_y = y + (head_h - 24.0) * 0.5;
    let right_edge = card_x + card_w - 14.0;
    let mut rx = right_edge;

    rx -= 26.0;
    ctx.icon_button(
        Rect::new(rx, btn_y, 26.0, 24.0),
        IconGlyph::MoreHorizontal,
        12.0,
        true,
        UiAction::ProjOpenNodeMenu(node.id.clone()),
    );
    rx -= 6.0;

    if node.stats.active > 0 {
        rx -= 54.0;
        ctx.button(
            Rect::new(rx, btn_y, 54.0, 24.0),
            "停止",
            BtnKind::Danger,
            true,
            UiAction::ProjBatchStopIds(node.active_ids.clone()),
        );
        if node.stats.inactive > 0 {
            rx -= 58.0;
            ctx.button(
                Rect::new(rx, btn_y, 54.0, 24.0),
                "启动",
                BtnKind::Secondary,
                true,
                UiAction::ProjBatchStartIds(node.idle_ids.clone()),
            );
        }
    } else {
        rx -= 54.0;
        ctx.button(
            Rect::new(rx, btn_y, 54.0, 24.0),
            "启动",
            BtnKind::Secondary,
            node.stats.inactive > 0,
            UiAction::ProjBatchStartIds(node.idle_ids.clone()),
        );
    }

    rx -= 10.0;
    let count_left = draw_count_indicator(ctx, rx, y, head_h, node.stats.active, node.stats.total);

    // 左侧：折叠箭头 + 极简线性图标 + 深色主名 + 浅灰技术栈
    let chevron_x = card_x + 20.0 + indent;
    let mid_y = y + head_h * 0.5;
    ctx.painter.draw_icon(
        if collapsed {
            IconGlyph::ChevronRight
        } else {
            IconGlyph::ChevronDown
        },
        chevron_x,
        mid_y,
        9.0,
        ctx.theme.text_3,
    );

    let (glyph, icon_col) = if depth == 0 {
        (IconGlyph::Folder, ctx.theme.accent)
    } else {
        match node.kind {
            ProjectTreeNodeKind::Workspace => (IconGlyph::Folder, ctx.theme.accent),
            ProjectTreeNodeKind::Project => (IconGlyph::Repo, ctx.theme.text_2),
            ProjectTreeNodeKind::Submodule => (IconGlyph::Module, ctx.theme.amber),
            ProjectTreeNodeKind::Service => (IconGlyph::Repo, ctx.theme.text_3),
        }
    };
    let icon_x = chevron_x + 17.0;
    ctx.painter.draw_icon(
        glyph,
        icon_x,
        mid_y,
        if depth == 0 { 13.0 } else { 12.0 },
        icon_col,
    );

    let text_x = icon_x + 16.0;
    let text_w = (count_left - text_x - 10.0).max(80.0);
    let sub_text = if depth == 0
        && !node.dir_path.is_empty()
        && !node.name.eq_ignore_ascii_case(&node.dir_path)
    {
        if node.stats.stack_tag.is_empty() {
            node.dir_path.clone()
        } else {
            format!("{}  ·  {}", node.stats.stack_tag, node.dir_path)
        }
    } else {
        node.stats.stack_tag.clone()
    };

    draw_title_and_muted_sub(
        ctx,
        &node.name,
        &sub_text,
        text_x,
        y,
        text_w,
        head_h,
        if depth == 0 {
            FontStyle::BodySemi
        } else {
            FontStyle::BodyMedium
        },
    );

    ctx.push_hit(
        Rect::new(
            card_x + indent,
            y,
            (count_left - (card_x + indent) - 4.0).max(80.0),
            head_h,
        ),
        UiAction::ProjToggleGroup(node.id.clone()),
        HitCursor::Hand,
    );

    let mut cur_y = y + head_h;
    if !collapsed {
        for ch in &node.children {
            cur_y = draw_tree_node(ctx, state, ch, card_x, card_w, cur_y, depth + 1);
        }
        if depth == 0 && !node.children.is_empty() {
            cur_y += 4.0;
        }
    }
    cur_y
}

fn draw_service_row(ctx: &mut DrawCtx<'_>, p: &ProjectItemVO, ir: Rect, path_prefix: &str) {
    if ctx.is_hovered(ir) {
        ctx.painter.fill_rounded_rect(ir, 6.0, ctx.theme.hover);
    }

    // 底层服务行热区：确保右键服务行任意空白处可弹出服务菜单，左键由上方按钮优先命中
    ctx.push_hit(
        ir,
        UiAction::ProjSelectService(p.id.clone()),
        HitCursor::Arrow,
    );

    // 右侧精简操作列：核心启停 + 必要高频（访问/装依赖/日志） + 固定 ··· 菜单
    let running = matches!(
        p.runtime.state.as_str(),
        "RUNNING" | "STARTING" | "INSTALLING"
    );
    let btn_y = ir.y + (ir.h - 24.0) * 0.5;
    let mut ax = ir.x + ir.w - 4.0;

    ax -= 26.0;
    ctx.icon_button(
        Rect::new(ax, btn_y, 26.0, 24.0),
        IconGlyph::MoreHorizontal,
        12.0,
        true,
        UiAction::ProjOpenServiceMenu(p.id.clone()),
    );
    ax -= 4.0;

    ax -= 44.0;
    ctx.button(
        Rect::new(ax, btn_y, 42.0, 24.0),
        "日志",
        BtnKind::Ghost,
        true,
        UiAction::ProjOpenLogs(p.id.clone()),
    );

    if let Some(url) = p.runtime.access_urls.first() {
        ax -= 48.0;
        ctx.button(
            Rect::new(ax, btn_y, 46.0, 24.0),
            "访问",
            BtnKind::Success,
            true,
            UiAction::ProjOpenUrl(url.clone()),
        );
    }
    if !p.runtime.deps_installed && !p.install_command.is_empty() {
        ax -= 60.0;
        ctx.button(
            Rect::new(ax, btn_y, 58.0, 24.0),
            "装依赖",
            BtnKind::Secondary,
            true,
            UiAction::ProjInstallDeps(p.id.clone()),
        );
    }

    if running {
        ax -= 50.0;
        ctx.button(
            Rect::new(ax, btn_y, 46.0, 24.0),
            "重启",
            BtnKind::Secondary,
            true,
            UiAction::ProjRestart(p.id.clone()),
        );
        ax -= 58.0;
        ctx.button(
            Rect::new(ax, btn_y, 54.0, 24.0),
            "停止",
            BtnKind::Danger,
            true,
            UiAction::ProjStop(p.id.clone()),
        );
    } else {
        ax -= 58.0;
        ctx.button(
            Rect::new(ax, btn_y, 54.0, 24.0),
            "启动",
            BtnKind::Primary,
            true,
            UiAction::ProjStart(p.id.clone()),
        );
    }

    // 星标
    let sr = Rect::new(ir.x + 4.0, ir.y + (ir.h - 24.0) * 0.5, 22.0, 24.0);
    ctx.painter.draw_icon(
        if p.favorite {
            IconGlyph::StarFilled
        } else {
            IconGlyph::Star
        },
        sr.x + 11.0,
        sr.y + 12.0,
        10.5,
        if p.favorite {
            ctx.theme.amber
        } else {
            D2D1_COLOR_F {
                a: 0.48,
                ..ctx.theme.text_3
            }
        },
    );
    ctx.push_hit(sr, UiAction::ProjToggleFav(p.id.clone()), HitCursor::Hand);

    // 状态指示：运行/启动/错误态展示醒目徽标；未启动态用极简圆点降噪
    let mut left_x = ir.x + 30.0;
    let st = p.runtime.state.as_str();
    if st == "STOPPED" {
        ctx.painter.fill_circle(
            left_x + 4.0,
            ir.y + 16.0,
            3.2,
            D2D1_COLOR_F {
                a: 0.42,
                ..ctx.theme.text_3
            },
        );
        left_x += 14.0;
    } else {
        let (s_bg, s_fg) = match st {
            "RUNNING" => (ctx.theme.success_soft, ctx.theme.success),
            "STARTING" | "INSTALLING" => (ctx.theme.accent_soft, ctx.theme.accent),
            _ => (ctx.theme.danger_soft, ctx.theme.danger),
        };
        ctx.badge(
            Rect::new(left_x, ir.y + 7.0, 62.0, 18.0),
            &p.runtime.state_label,
            s_bg,
            s_fg,
        );
        left_x += 68.0;
    }

    // 第一行：浅灰路径前缀 + 深色服务名 + 浅灰框架与端口
    let max_line1_w = (ax - left_x - 10.0).max(100.0);
    let mut cur_x = left_x;
    if !path_prefix.is_empty() {
        let pref_txt = format!("{path_prefix} / ");
        let pref_w = (ctx.painter.measure_text_width(&pref_txt, FontStyle::Small).ceil() + 2.0)
            .min(max_line1_w * 0.45);
        ctx.painter.draw_text(
            &pref_txt,
            Rect::new(cur_x, ir.y + 6.0, pref_w, 20.0),
            FontStyle::Small,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        cur_x += pref_w;
    }

    let rem_after_pref = (ax - cur_x - 10.0).max(60.0);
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
            format!(" · :{}", p.expected_ports[0])
        } else {
            String::new()
        }
    );
    draw_title_and_muted_sub(
        ctx,
        &p.name,
        &fw_text,
        cur_x,
        ir.y + 6.0,
        rem_after_pref,
        20.0,
        FontStyle::BodyMedium,
    );

    // 第二行：诊断或启动命令（柔和浅灰）
    let diag = if !p.runtime.diagnosis.is_empty() {
        p.runtime.diagnosis.as_str()
    } else {
        p.start_command.as_str()
    };
    ctx.painter.draw_text(
        diag,
        Rect::new(
            ir.x + 30.0,
            ir.y + 29.0,
            (ax - (ir.x + 30.0) - 10.0).max(80.0),
            18.0,
        ),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
}
