use pm_state::{AppState, InputSlot, PortSortCol, PortViewMode};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染端口与进程实时遥测监控页（60s Direct2D CPU/内存流动曲线、高负载芯片、极速端口探测、多选与分页表格）
pub fn draw_ports_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let mut y = area.y - scroll_y;
    let gap = 12.0;

    // ==================== 1. 顶部四联 KPI + 60s 原生曲线卡片 ====================
    let card_w = (area.w - gap * 3.0) / 4.0;
    let card_h = 116.0;

    // Card 1: 整机 CPU 60s 曲线
    let c1 = Rect::new(area.x, y, card_w, card_h);
    ctx.card(c1);
    ctx.painter.draw_text(
        "整机 CPU 负载 (60s)",
        Rect::new(c1.x + 12.0, c1.y + 8.0, c1.w - 72.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.badge(
        Rect::new(c1.x + c1.w - 56.0, c1.y + 8.0, 44.0, 16.0),
        &format!("{} 核", state.telemetry.logical_cores),
        ctx.theme.subtle,
        ctx.theme.text_2,
    );
    ctx.painter.draw_text(
        &format!("{:.1}%", state.telemetry.cpu_percent),
        Rect::new(c1.x + 12.0, c1.y + 26.0, c1.w - 24.0, 26.0),
        FontStyle::KpiValue,
        TextAlign::Left,
        ctx.theme.cpu_line,
    );
    ctx.painter.draw_sparkline_area(
        Rect::new(c1.x + 10.0, c1.y + 56.0, c1.w - 20.0, 50.0),
        &state.telemetry.cpu_history,
        ctx.theme.cpu_line,
        ctx.theme.cpu_fill,
        ctx.theme.border,
    );

    // Card 2: 物理内存 60s 曲线
    let c2 = Rect::new(area.x + card_w + gap, y, card_w, card_h);
    ctx.card(c2);
    ctx.painter.draw_text(
        "物理内存占用 (60s)",
        Rect::new(c2.x + 12.0, c2.y + 8.0, c2.w - 94.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.badge(
        Rect::new(c2.x + c2.w - 86.0, c2.y + 8.0, 74.0, 16.0),
        &format!(
            "{:.1}/{:.0} GB",
            state.telemetry.memory_used_gb, state.telemetry.memory_total_gb
        ),
        ctx.theme.subtle,
        ctx.theme.text_2,
    );
    ctx.painter.draw_text(
        &format!("{:.1}%", state.telemetry.memory_percent),
        Rect::new(c2.x + 12.0, c2.y + 26.0, c2.w - 24.0, 26.0),
        FontStyle::KpiValue,
        TextAlign::Left,
        ctx.theme.mem_line,
    );
    ctx.painter.draw_sparkline_area(
        Rect::new(c2.x + 10.0, c2.y + 56.0, c2.w - 20.0, 50.0),
        &state.telemetry.memory_history,
        ctx.theme.mem_line,
        ctx.theme.mem_fill,
        ctx.theme.border,
    );

    // Card 3: 端口与关联进程概览
    let c3 = Rect::new(area.x + (card_w + gap) * 2.0, y, card_w, card_h);
    ctx.card(c3);
    ctx.painter.draw_text(
        "端口与关联进程概览",
        Rect::new(c3.x + 12.0, c3.y + 8.0, c3.w - 24.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    let col3 = (c3.w - 24.0) / 3.0;
    for (i, (num, lbl)) in [
        (state.ports.listening_count.to_string(), "监听服务"),
        (state.ports.unique_ports.to_string(), "唯一端口"),
        (state.ports.unique_pids.to_string(), "关联进程"),
    ]
    .iter()
    .enumerate()
    {
        let sx = c3.x + 12.0 + i as f32 * col3;
        ctx.painter.draw_text(
            num,
            Rect::new(sx, c3.y + 34.0, col3, 28.0),
            FontStyle::KpiValue,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            lbl,
            Rect::new(sx, c3.y + 66.0, col3, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
    }
    ctx.painter.draw_text(
        &format!("总计 {} 条记录 · 耗时 {:.1} ms", state.ports.total, state.ports.elapsed_ms),
        Rect::new(c3.x + 12.0, c3.y + 90.0, c3.w - 24.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    // Card 4: 高负载端口进程快筛
    let c4 = Rect::new(area.x + (card_w + gap) * 3.0, y, card_w, card_h);
    ctx.card(c4);
    ctx.painter.draw_text(
        "高负载端口进程 (点击筛选)",
        Rect::new(c4.x + 12.0, c4.y + 8.0, c4.w - 24.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    let chips = state.top_load_processes();
    let mut chy = c4.y + 28.0;
    for ch in chips.iter().take(3) {
        let cr = Rect::new(c4.x + 10.0, chy, c4.w - 20.0, 24.0);
        if ctx.is_hovered(cr) {
            ctx.painter.fill_rounded_rect(cr, 5.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            &format!("{} (: {})", ch.name, ch.primary_port),
            Rect::new(cr.x + 6.0, cr.y, cr.w - 86.0, cr.h),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &format!("{:.0}M", ch.memory_mb),
            Rect::new(cr.x + cr.w - 78.0, cr.y, 72.0, cr.h),
            FontStyle::SmallMono,
            TextAlign::Right,
            ctx.theme.accent,
        );
        ctx.push_hit(cr, UiAction::PortFilterKeyword(ch.name.clone()), HitCursor::Hand);
        chy += 27.0;
    }

    y += card_h + 12.0;

    // ==================== 2. 筛选控制条 + 指定端口极速探活条 ====================
    let ctrl_r = Rect::new(area.x, y, area.w, 86.0);
    ctx.card(ctrl_r);

    let r1y = ctrl_r.y + 10.0;
    let mut fx = ctrl_r.x + 12.0;
    ctx.tab_pill(
        Rect::new(fx, r1y, 74.0, 26.0),
        "按端口平铺",
        state.port_view == PortViewMode::Flat,
        UiAction::PortSetView(PortViewMode::Flat),
    );
    fx += 77.0;
    ctx.tab_pill(
        Rect::new(fx, r1y, 74.0, 26.0),
        "按进程聚合",
        state.port_view == PortViewMode::ProcessGroup,
        UiAction::PortSetView(PortViewMode::ProcessGroup),
    );
    fx += 82.0;
    ctx.tab_pill(
        Rect::new(fx, r1y, 60.0, 26.0),
        "监听服务",
        state.port_listen_only,
        UiAction::PortSetListenOnly(true),
    );
    fx += 63.0;
    ctx.tab_pill(
        Rect::new(fx, r1y, 60.0, 26.0),
        "全部连接",
        !state.port_listen_only,
        UiAction::PortSetListenOnly(false),
    );
    fx += 68.0;
    for proto in ["ALL", "TCP", "UDP"] {
        ctx.tab_pill(
            Rect::new(fx, r1y, 44.0, 26.0),
            if proto == "ALL" { "全部" } else { proto },
            state.port_proto == proto,
            UiAction::PortSetProto(proto.to_owned()),
        );
        fx += 47.0;
    }
    fx += 6.0;
    ctx.button(
        Rect::new(fx, r1y, 88.0, 26.0),
        &format!("状态: {}", state.port_status_filter),
        BtnKind::Secondary,
        true,
        UiAction::PortCycleStatusFilter,
    );
    fx += 94.0;

    let search_w = (ctrl_r.x + ctrl_r.w - fx - 14.0).max(120.0);
    ctx.text_input(
        state,
        Rect::new(fx, r1y, search_w, 26.0),
        InputSlot::PortSearch,
        "搜索端口、PID、进程名或命令行...",
        false,
        true,
    );

    // 第二行：指定端口极速操作（输入 + 收藏 + 收藏芯片 + 连通测试/详情/释放）
    let r2y = ctrl_r.y + 48.0;
    ctx.painter
        .draw_line(ctrl_r.x, r2y - 6.0, ctrl_r.x + ctrl_r.w, r2y - 6.0, ctx.theme.border, 1.0);
    let mut qx = ctrl_r.x + 12.0;
    ctx.painter.draw_text(
        "极速端口",
        Rect::new(qx, r2y, 56.0, 26.0),
        FontStyle::SmallMedium,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    qx += 60.0;
    ctx.text_input(
        state,
        Rect::new(qx, r2y, 92.0, 26.0),
        InputSlot::QuickPort,
        "如 8080",
        false,
        false,
    );
    qx += 98.0;
    ctx.button(
        Rect::new(qx, r2y, 46.0, 26.0),
        "收藏",
        BtnKind::Ghost,
        true,
        UiAction::PortToggleFavoriteQuick,
    );
    qx += 52.0;

    for &fp in state.favorite_ports.iter().take(7) {
        if qx > ctrl_r.x + ctrl_r.w - 300.0 {
            break;
        }
        ctx.button(
            Rect::new(qx, r2y + 2.0, 48.0, 22.0),
            &format!(":{fp}"),
            BtnKind::Secondary,
            true,
            UiAction::PortQuickFill(fp),
        );
        qx += 52.0;
    }

    if let Some(ref pr) = state.last_probe_result
        && qx + 90.0 < ctrl_r.x + ctrl_r.w - 230.0
    {
        ctx.painter.draw_text(
            &pr.summary,
            Rect::new(qx + 6.0, r2y, (ctrl_r.x + ctrl_r.w - 236.0 - qx).max(60.0), 26.0),
            FontStyle::Caption,
            TextAlign::Left,
            if pr.tcp_reachable {
                ctx.theme.success
            } else {
                ctx.theme.danger
            },
        );
    }

    let mut qrx = ctrl_r.x + ctrl_r.w - 12.0;
    qrx -= 82.0;
    ctx.button(
        Rect::new(qrx, r2y, 82.0, 26.0),
        "释放端口",
        BtnKind::Danger,
        true,
        UiAction::PortQuickKill,
    );
    qrx -= 70.0;
    ctx.button(
        Rect::new(qrx, r2y, 64.0, 26.0),
        "诊断详情",
        BtnKind::Secondary,
        true,
        UiAction::PortQuickDetail,
    );
    qrx -= 70.0;
    ctx.button(
        Rect::new(qrx, r2y, 64.0, 26.0),
        "连通测试",
        BtnKind::Secondary,
        true,
        UiAction::PortQuickProbe,
    );

    y += 98.0;

    // 批量操作条（存在多选 PID 时出现）
    if !state.port_selected_pids.is_empty() {
        let br = Rect::new(area.x, y, area.w, 38.0);
        ctx.painter
            .fill_rounded_rect(br, ctx.theme.card_radius, ctx.theme.accent_soft);
        ctx.painter
            .stroke_rounded_rect(br, ctx.theme.card_radius, ctx.theme.accent, 1.0);
        ctx.painter.draw_text(
            &format!("已勾选 {} 个进程 PID，可执行批量效率模式或一键清理", state.port_selected_pids.len()),
            Rect::new(br.x + 14.0, br.y, br.w - 320.0, br.h),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let mut bx = br.x + br.w - 10.0;
        bx -= 66.0;
        ctx.button(
            Rect::new(bx, br.y + 6.0, 64.0, 26.0),
            "清空勾选",
            BtnKind::Ghost,
            true,
            UiAction::PortClearBatchSel,
        );
        bx -= 98.0;
        ctx.button(
            Rect::new(bx, br.y + 6.0, 94.0, 26.0),
            "批量终止进程",
            BtnKind::Danger,
            true,
            UiAction::PortBatchKill,
        );
        bx -= 106.0;
        ctx.button(
            Rect::new(bx, br.y + 6.0, 102.0, 26.0),
            "批量开启效率模式",
            BtnKind::Secondary,
            true,
            UiAction::PortBatchEco,
        );
        y += 48.0;
    }

    // ==================== 3. 分页数据表格卡片 ====================
    let (rows, total_rows, total_pages) = state.visible_port_rows_paged();
    let row_h = 40.0;
    let table_h = 38.0 + (rows.len().max(1) as f32) * row_h + 44.0;
    let tr = Rect::new(area.x, y, area.w, table_h);
    ctx.card(tr);

    // 列宽布局
    let x_chk = tr.x + 8.0;
    let x_port = x_chk + 30.0;
    let x_proto = x_port + 110.0;
    let x_addr = x_proto + 62.0;
    let x_status = x_addr + 172.0;
    let x_proc = x_status + 96.0;
    let x_act = tr.x + tr.w - 158.0;
    let x_mem = x_act - 76.0;
    let x_cpu = x_mem - 62.0;
    let w_proc = (x_cpu - x_proc - 8.0).max(110.0);

    // 表头
    let th_y = tr.y + 4.0;
    ctx.checkbox(
        Rect::new(x_chk, th_y + 4.0, 24.0, 24.0),
        !rows.is_empty()
            && rows
                .iter()
                .filter_map(|r| r.pid)
                .all(|p| state.port_selected_pids.contains(&p)),
        UiAction::PortToggleSelectAllVisible,
    );

    let sort_mark = |col: PortSortCol| -> &str {
        if state.port_sort_col == col {
            if state.port_sort_asc { " ↑" } else { " ↓" }
        } else {
            ""
        }
    };
    let headers = [
        (x_port, 106.0, format!("端口{}", sort_mark(PortSortCol::LocalPort)), PortSortCol::LocalPort, TextAlign::Left),
        (x_proto, 58.0, format!("协议{}", sort_mark(PortSortCol::Protocol)), PortSortCol::Protocol, TextAlign::Left),
        (x_addr, 168.0, format!("本地/远端地址{}", sort_mark(PortSortCol::LocalAddr)), PortSortCol::LocalAddr, TextAlign::Left),
        (x_status, 92.0, format!("状态{}", sort_mark(PortSortCol::Status)), PortSortCol::Status, TextAlign::Left),
        (x_proc, w_proc, format!("关联进程与命令行{}", sort_mark(PortSortCol::ProcName)), PortSortCol::ProcName, TextAlign::Left),
        (x_cpu, 58.0, format!("CPU{}", sort_mark(PortSortCol::Cpu)), PortSortCol::Cpu, TextAlign::Right),
        (x_mem, 70.0, format!("内存{}", sort_mark(PortSortCol::Memory)), PortSortCol::Memory, TextAlign::Right),
    ];
    for (hx, hw, hlabel, col, align) in headers {
        let hr = Rect::new(hx, th_y, hw, 30.0);
        ctx.painter.draw_text(
            &hlabel,
            hr,
            FontStyle::Caption,
            align,
            if state.port_sort_col == col {
                ctx.theme.accent
            } else {
                ctx.theme.text_3
            },
        );
        ctx.push_hit(hr, UiAction::PortSort(col), HitCursor::Hand);
    }
    ctx.painter.draw_text(
        "操作（右键更多）",
        Rect::new(x_act, th_y, 148.0, 30.0),
        FontStyle::Caption,
        TextAlign::Right,
        ctx.theme.text_3,
    );
    ctx.painter
        .draw_line(tr.x, tr.y + 36.0, tr.x + tr.w, tr.y + 36.0, ctx.theme.border, 1.0);

    let mut ry = tr.y + 38.0;
    if rows.is_empty() {
        ctx.painter.draw_text(
            "未检索到匹配的可管理端口记录（已自动保护系统关键进程）",
            Rect::new(tr.x + 20.0, ry + 8.0, tr.w - 40.0, 24.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for r in &rows {
            let rr = Rect::new(tr.x + 2.0, ry, tr.w - 4.0, row_h);
            let is_sel = state.port_selected_row_key.as_deref() == Some(r.row_key.as_str());
            if is_sel {
                ctx.painter.fill_rect(rr, ctx.theme.selected);
            } else if ctx.is_hovered(rr) {
                ctx.painter.fill_rect(rr, ctx.theme.hover);
            }
            ctx.painter
                .draw_line(tr.x + 8.0, ry + row_h, tr.x + tr.w - 8.0, ry + row_h, ctx.theme.border, 1.0);

            if let Some(pid) = r.pid {
                ctx.checkbox(
                    Rect::new(x_chk, ry + 8.0, 24.0, 24.0),
                    state.port_selected_pids.contains(&pid),
                    UiAction::PortToggleSelectPid(pid),
                );
            }
            ctx.painter.draw_text(
                &r.ports_summary,
                Rect::new(x_port, ry, 106.0, row_h),
                FontStyle::Mono,
                TextAlign::Left,
                ctx.theme.accent,
            );
            ctx.badge(
                Rect::new(x_proto, ry + 11.0, 50.0, 18.0),
                &r.protocol,
                ctx.theme.subtle,
                ctx.theme.text_2,
            );
            ctx.painter.draw_text(
                &r.addr_summary,
                Rect::new(x_addr, ry, 166.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Left,
                ctx.theme.text_2,
            );
            let (st_bg, st_fg) = if r.is_listening {
                (ctx.theme.success_soft, ctx.theme.success)
            } else if r.status == "ESTABLISHED" {
                (ctx.theme.accent_soft, ctx.theme.accent)
            } else {
                (ctx.theme.subtle, ctx.theme.text_3)
            };
            ctx.badge(
                Rect::new(x_status, ry + 11.0, 84.0, 18.0),
                &r.status,
                st_bg,
                st_fg,
            );

            // 进程名 + PID + 效率模式/归属标识 + 命令行摘要
            let pid_lbl = r.pid.map(|p| format!("PID {p}")).unwrap_or_default();
            let eco_tag = if r.efficiency_mode { " [效率]" } else { "" };
            let owner_tag = if !r.owner_tag.is_empty() {
                format!(" [{}]", r.owner_tag)
            } else {
                String::new()
            };
            ctx.painter.draw_text(
                &format!("{}  {}{}{}", r.proc_name, pid_lbl, eco_tag, owner_tag),
                Rect::new(x_proc, ry + 4.0, w_proc, 18.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            let sub_cmd = if !r.cmdline.is_empty() {
                r.cmdline.as_str()
            } else {
                r.exe.as_str()
            };
            ctx.painter.draw_text(
                sub_cmd,
                Rect::new(x_proc, ry + 22.0, w_proc, 15.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );

            ctx.painter.draw_text(
                &format!("{:.1}%", r.cpu_percent),
                Rect::new(x_cpu, ry, 58.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Right,
                if r.cpu_percent >= 15.0 {
                    ctx.theme.amber
                } else {
                    ctx.theme.text_2
                },
            );
            ctx.painter.draw_text(
                &format!("{:.1}M", r.memory_mb),
                Rect::new(x_mem, ry, 70.0, row_h),
                FontStyle::SmallMono,
                TextAlign::Right,
                ctx.theme.text_2,
            );

            // 行点击选中
            ctx.push_hit(
                Rect::new(x_port, ry, x_act - x_port - 4.0, row_h),
                UiAction::PortSelectRow(r.row_key.clone()),
                HitCursor::Hand,
            );

            // 行末操作按钮
            ctx.button(
                Rect::new(x_act, ry + 8.0, 44.0, 24.0),
                "详情",
                BtnKind::Ghost,
                true,
                UiAction::PortOpenDetail(r.local_port),
            );
            if r.status == "ESTABLISHED"
                && r.protocol == "TCP"
                && let Some(rp) = r.remote_port
            {
                ctx.button(
                    Rect::new(x_act + 46.0, ry + 8.0, 46.0, 24.0),
                    "断开",
                    BtnKind::Secondary,
                    true,
                    UiAction::PortCloseTcp(
                        r.local_ip.clone(),
                        r.local_port,
                        r.remote_ip.clone(),
                        rp,
                        r.pid.unwrap_or(0),
                    ),
                );
            } else {
                ctx.button(
                    Rect::new(x_act + 46.0, ry + 8.0, 46.0, 24.0),
                    "菜单",
                    BtnKind::Ghost,
                    true,
                    UiAction::PortOpenContextMenu(r.row_key.clone()),
                );
            }
            if let Some(pid) = r.pid {
                ctx.button(
                    Rect::new(x_act + 96.0, ry + 8.0, 52.0, 24.0),
                    "终止",
                    BtnKind::Danger,
                    true,
                    UiAction::PortRequestKillPid(pid, r.proc_name.clone()),
                );
            }
            ry += row_h;
        }
    }

    // 分页底栏
    let py = tr.y + tr.h - 36.0;
    ctx.painter.draw_text(
        &format!("共 {total_rows} 条记录 · 第 {} / {total_pages} 页", state.port_page.clamp(1, total_pages)),
        Rect::new(tr.x + 14.0, py, 240.0, 26.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    let mut px = tr.x + tr.w - 14.0;
    px -= 58.0;
    ctx.button(
        Rect::new(px, py, 56.0, 24.0),
        "下一页",
        BtnKind::Secondary,
        state.port_page < total_pages,
        UiAction::PortPageNext,
    );
    px -= 62.0;
    ctx.button(
        Rect::new(px, py, 56.0, 24.0),
        "上一页",
        BtnKind::Secondary,
        state.port_page > 1,
        UiAction::PortPagePrev,
    );
    for &sz in &[120usize, 60, 30] {
        px -= 40.0;
        ctx.tab_pill(
            Rect::new(px, py, 36.0, 24.0),
            &sz.to_string(),
            state.port_page_size == sz,
            UiAction::PortSetPageSize(sz),
        );
    }

    (y - (area.y - scroll_y)) + table_h + 24.0
}
