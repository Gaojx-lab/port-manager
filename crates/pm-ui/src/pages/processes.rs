use pm_state::{AppState, InputSlot, ProcCatFilter, ProcSortCol, ProcViewMode};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 对标 Velt 进程管理页：顶部 Velt 风格摘要头 + 三视图（应用聚合 / 平铺 / 进程树）+ 通配符搜索 + 深度检查器入口
pub fn draw_processes_page(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    scroll_y: f32,
) -> f32 {
    let mut y = area.y - scroll_y;
    let sp = &state.sys_processes;

    // 1. Velt 风格摘要头部卡片（此刻占内存最多的是 xxx + 进程/线程/CPU/内存摘要）
    let hero_r = Rect::new(area.x, y, area.w, 86.0);
    ctx.card(hero_r);
    let top_name = if sp.top_memory_proc.is_empty() {
        "正在采样...".to_owned()
    } else {
        format!("此刻占内存最多的是 {}", sp.top_memory_proc)
    };
    ctx.painter.draw_text(
        &top_name,
        Rect::new(hero_r.x + 16.0, hero_r.y + 12.0, hero_r.w - 360.0, 26.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        &format!(
            "{} 进程 · {} 线程 · 应用 {} · 后台 {} · 系统 {} · 扫描 {:.1}ms",
            sp.total_processes,
            sp.total_threads,
            sp.app_count,
            sp.background_count,
            sp.system_count,
            sp.elapsed_ms
        ),
        Rect::new(hero_r.x + 16.0, hero_r.y + 42.0, hero_r.w - 360.0, 20.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    // 右侧实时 CPU / 内存大数字
    let rx = hero_r.x + hero_r.w - 320.0;
    ctx.painter.draw_text(
        &format!("{:.1}%", state.telemetry.cpu_percent),
        Rect::new(rx, hero_r.y + 14.0, 110.0, 28.0),
        FontStyle::KpiValue,
        TextAlign::Right,
        ctx.theme.cpu_line,
    );
    ctx.painter.draw_text(
        "CPU 总占用",
        Rect::new(rx, hero_r.y + 46.0, 110.0, 18.0),
        FontStyle::Caption,
        TextAlign::Right,
        ctx.theme.text_3,
    );
    ctx.painter.draw_text(
        &format!("{:.1} GB", state.telemetry.memory_used_gb),
        Rect::new(rx + 126.0, hero_r.y + 14.0, 174.0, 28.0),
        FontStyle::KpiValue,
        TextAlign::Right,
        ctx.theme.mem_line,
    );
    ctx.painter.draw_text(
        &format!(
            "内存 / {:.0} GB ({:.0}%)",
            state.telemetry.memory_total_gb, state.telemetry.memory_percent
        ),
        Rect::new(rx + 126.0, hero_r.y + 46.0, 174.0, 18.0),
        FontStyle::Caption,
        TextAlign::Right,
        ctx.theme.text_3,
    );

    y += 98.0;

    // 2. 筛选、三视图切换与通配符搜索条
    let bar_r = Rect::new(area.x, y, area.w, 48.0);
    ctx.card(bar_r);
    let r1y = bar_r.y + 11.0;
    let mut lx = bar_r.x + 12.0;
    for (cat, lbl) in [
        (ProcCatFilter::All, "全部"),
        (ProcCatFilter::App, "应用"),
        (ProcCatFilter::Background, "后台"),
        (ProcCatFilter::System, "系统"),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 54.0, 26.0),
            lbl,
            state.proc_cat == cat,
            UiAction::ProcSetCat(cat),
        );
        lx += 57.0;
    }
    lx += 10.0;
    for (vm, lbl) in [
        (ProcViewMode::Grouped, "应用聚合"),
        (ProcViewMode::Flat, "平铺"),
        (ProcViewMode::Tree, "进程树"),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 64.0, 26.0),
            lbl,
            state.proc_view == vm,
            UiAction::ProcSetView(vm),
        );
        lx += 67.0;
    }

    let search_w = (bar_r.x + bar_r.w - lx - 18.0).clamp(150.0, 320.0);
    ctx.text_input(
        state,
        Rect::new(bar_r.x + bar_r.w - search_w - 12.0, r1y, search_w, 26.0),
        InputSlot::ProcSearch,
        "搜索进程名/PID/标签（支持 * ? 通配符）...",
        false,
        true,
    );

    y += 58.0;

    // 3. 进程列表卡片（最多渲染前 140 项保持 60FPS 高流畅度）
    let rows = state.visible_process_rows();
    let max_show = rows.len().min(140);
    let row_h = 36.0;
    let table_h = 36.0 + (max_show.max(1) as f32) * row_h + 12.0;
    let tr = Rect::new(area.x, y, area.w, table_h);
    ctx.card(tr);

    let x_name = tr.x + 14.0;
    let x_act = tr.x + tr.w - 168.0;
    let x_mem = x_act - 88.0;
    let x_cpu = x_mem - 66.0;
    let x_thr = x_cpu - 56.0;
    let x_pid = x_thr - 72.0;
    let x_tag = x_pid - 86.0;
    let w_name = (x_tag - x_name - 8.0).max(140.0);

    let sm = |c: ProcSortCol| -> &str {
        if state.proc_sort_col == c {
            if state.proc_sort_asc { " ↑" } else { " ↓" }
        } else {
            ""
        }
    };
    let th_y = tr.y + 4.0;
    for (hx, hw, lbl, col, align) in [
        (x_name, w_name, format!("进程名称{}", sm(ProcSortCol::Name)), ProcSortCol::Name, TextAlign::Left),
        (x_pid, 68.0, format!("PID{}", sm(ProcSortCol::Pid)), ProcSortCol::Pid, TextAlign::Right),
        (x_thr, 52.0, format!("线程{}", sm(ProcSortCol::Threads)), ProcSortCol::Threads, TextAlign::Right),
        (x_cpu, 62.0, format!("CPU{}", sm(ProcSortCol::Cpu)), ProcSortCol::Cpu, TextAlign::Right),
        (x_mem, 82.0, format!("内存{}", sm(ProcSortCol::Memory)), ProcSortCol::Memory, TextAlign::Right),
    ] {
        let hr = Rect::new(hx, th_y, hw, 28.0);
        ctx.painter.draw_text(
            &lbl,
            hr,
            FontStyle::Caption,
            align,
            if state.proc_sort_col == col {
                ctx.theme.accent
            } else {
                ctx.theme.text_3
            },
        );
        ctx.push_hit(hr, UiAction::ProcSort(col), HitCursor::Hand);
    }
    ctx.painter.draw_text(
        "操作",
        Rect::new(x_act, th_y, 156.0, 28.0),
        FontStyle::Caption,
        TextAlign::Right,
        ctx.theme.text_3,
    );
    ctx.painter
        .draw_line(tr.x, tr.y + 34.0, tr.x + tr.w, tr.y + 34.0, ctx.theme.border, 1.0);

    let mut ry = tr.y + 36.0;
    if rows.is_empty() {
        ctx.painter.draw_text(
            "未匹配到系统进程",
            Rect::new(tr.x + 20.0, ry + 6.0, tr.w - 40.0, 24.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for r in rows.iter().take(max_show) {
            let rr = Rect::new(tr.x + 4.0, ry, tr.w - 8.0, row_h);
            let is_sel = !r.is_group_header && state.proc_selected_pid == Some(r.pid);
            if is_sel {
                ctx.painter.fill_rect(rr, ctx.theme.selected);
            } else if ctx.is_hovered(rr) {
                ctx.painter.fill_rect(rr, ctx.theme.hover);
            }
            ctx.painter
                .draw_line(tr.x + 10.0, ry + row_h, tr.x + tr.w - 10.0, ry + row_h, ctx.theme.border, 1.0);

            let indent_px = (r.indent as f32) * 16.0;
            let mut label_x = x_name + indent_px;
            if r.is_group_header {
                ctx.painter.draw_icon(
                    if r.expanded {
                        IconGlyph::ChevronDown
                    } else {
                        IconGlyph::ChevronRight
                    },
                    label_x + 6.0,
                    ry + row_h * 0.5,
                    9.0,
                    ctx.theme.text_2,
                );
                label_x += 16.0;
            }
            let title = if r.is_group_header {
                format!("{} ({})", r.name, r.group_count)
            } else if r.indent > 0 && state.proc_view == ProcViewMode::Tree {
                format!("└ {}", r.name)
            } else {
                r.name.clone()
            };
            ctx.painter.draw_text(
                &title,
                Rect::new(label_x, ry, (x_tag - label_x - 6.0).max(60.0), row_h),
                if r.is_group_header {
                    FontStyle::SmallMedium
                } else {
                    FontStyle::Small
                },
                TextAlign::Left,
                ctx.theme.text_1,
            );

            if !r.runtime_tag.is_empty() {
                ctx.badge(
                    Rect::new(x_tag, ry + 9.0, 74.0, 18.0),
                    &r.runtime_tag,
                    ctx.theme.accent_soft,
                    ctx.theme.accent,
                );
            } else if r.efficiency_mode {
                ctx.badge(
                    Rect::new(x_tag, ry + 9.0, 56.0, 18.0),
                    "效率模式",
                    ctx.theme.success_soft,
                    ctx.theme.success,
                );
            }

            let pid_str = if r.is_group_header {
                "-".to_owned()
            } else {
                r.pid.to_string()
            };
            ctx.painter.draw_text(
                &pid_str,
                Rect::new(x_pid, ry, 68.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Right,
                ctx.theme.text_3,
            );
            ctx.painter.draw_text(
                &r.thread_count.to_string(),
                Rect::new(x_thr, ry, 52.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Right,
                ctx.theme.text_3,
            );
            ctx.painter.draw_text(
                &format!("{:.1}%", r.cpu_percent),
                Rect::new(x_cpu, ry, 62.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Right,
                if r.cpu_percent >= 15.0 {
                    ctx.theme.amber
                } else {
                    ctx.theme.text_2
                },
            );
            ctx.painter.draw_text(
                &format!("{:.1} MB", r.memory_mb),
                Rect::new(x_mem, ry, 82.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Right,
                ctx.theme.text_1,
            );

            if r.is_group_header {
                ctx.push_hit(
                    Rect::new(x_name, ry, x_act - x_name, row_h),
                    UiAction::ProcToggleGroup(r.group_key.clone()),
                    HitCursor::Hand,
                );
            } else {
                ctx.push_hit(
                    Rect::new(x_name, ry, x_act - x_name, row_h),
                    UiAction::ProcSelectPid(r.pid),
                    HitCursor::Hand,
                );
                ctx.button(
                    Rect::new(x_act, ry + 6.0, 48.0, 24.0),
                    "检查",
                    BtnKind::Secondary,
                    true,
                    UiAction::ProcOpenDetail(r.pid),
                );
                if !r.is_protected {
                    ctx.button(
                        Rect::new(x_act + 52.0, ry + 6.0, 48.0, 24.0),
                        if r.efficiency_mode { "恢复" } else { "效率" },
                        BtnKind::Ghost,
                        true,
                        UiAction::ProcToggleEco(r.pid, r.create_time_ns, !r.efficiency_mode),
                    );
                    ctx.button(
                        Rect::new(x_act + 104.0, ry + 6.0, 52.0, 24.0),
                        "结束",
                        BtnKind::Danger,
                        true,
                        UiAction::ProcKillPid(r.pid, r.name.clone()),
                    );
                } else {
                    ctx.badge(
                        Rect::new(x_act + 62.0, ry + 9.0, 82.0, 18.0),
                        "系统受保护",
                        ctx.theme.subtle,
                        ctx.theme.text_3,
                    );
                }
            }
            ry += row_h;
        }
    }

    (y - (area.y - scroll_y)) + table_h + 24.0
}
