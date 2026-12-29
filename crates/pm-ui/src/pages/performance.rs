use pm_core::sys_memory::format_bytes_human;
use pm_state::{AppState, PerfSubTab};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::DrawCtx;

/// 对标 Velt 性能监控页：CPU 多核矩阵、内存组成明细、物理磁盘读写与活跃网卡 60s 实时吞吐
pub fn draw_performance_page(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    scroll_y: f32,
) -> f32 {
    let mut y = area.y - scroll_y;
    let p = &state.perf;
    let gap = 12.0;
    let cw = (area.w - gap * 3.0) / 4.0;
    let ch = 92.0;

    // 顶部四张硬件切换 KPI 卡片（点击直接切换下方主视图）
    let cards = [
        (
            PerfSubTab::Cpu,
            "CPU 处理器",
            format!("{:.1}%", p.cpu_total_percent),
            format!("{} 个逻辑核心", p.per_core_cpu.len().max(state.telemetry.logical_cores)),
            ctx.theme.cpu_line,
            &p.cpu_history,
            ctx.theme.cpu_fill,
        ),
        (
            PerfSubTab::Memory,
            "物理内存",
            format!("{:.1}%", p.mem_percent),
            format!(
                "{} / {}",
                format_bytes_human(p.mem_used_bytes),
                format_bytes_human(p.mem_total_bytes)
            ),
            ctx.theme.mem_line,
            &p.mem_history,
            ctx.theme.mem_fill,
        ),
        (
            PerfSubTab::Disk,
            "物理磁盘 I/O",
            format!("{:.0}%", p.disk_active_percent),
            format!(
                "读 {}/s · 写 {}/s",
                format_bytes_human(p.disk_read_bps),
                format_bytes_human(p.disk_write_bps)
            ),
            ctx.theme.amber,
            &p.disk_history,
            ctx.theme.amber_soft,
        ),
        (
            PerfSubTab::Network,
            "网络吞吐",
            format!("↓ {}/s", format_bytes_human(p.net_rx_bps)),
            format!("↑ {}/s · {} 网卡", format_bytes_human(p.net_tx_bps), p.adapters.len()),
            ctx.theme.success,
            &p.net_history_kbps,
            ctx.theme.success_soft,
        ),
    ];

    for (i, (sub, title, val, detail, col, hist, fill)) in cards.into_iter().enumerate() {
        let cr = Rect::new(area.x + i as f32 * (cw + gap), y, cw, ch);
        ctx.card(cr);
        if state.perf_sub_tab == sub {
            ctx.painter
                .stroke_rounded_rect(cr, ctx.theme.card_radius, col, 1.8);
        }
        ctx.painter.draw_text(
            title,
            Rect::new(cr.x + 12.0, cr.y + 8.0, cr.w - 24.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &val,
            Rect::new(cr.x + 12.0, cr.y + 26.0, cr.w * 0.58, 26.0),
            FontStyle::KpiValue,
            TextAlign::Left,
            col,
        );
        ctx.painter.draw_sparkline_area(
            Rect::new(cr.x + cr.w * 0.56, cr.y + 24.0, cr.w * 0.40, 34.0),
            hist,
            col,
            fill,
            ctx.theme.border,
        );
        ctx.painter.draw_text(
            &detail,
            Rect::new(cr.x + 12.0, cr.y + 64.0, cr.w - 24.0, 18.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.push_hit(cr, UiAction::PerfSetSubTab(sub), HitCursor::Hand);
    }

    y += ch + 14.0;

    // 主详情面板
    match state.perf_sub_tab {
        PerfSubTab::Cpu => {
            let main_r = Rect::new(area.x, y, area.w, 210.0);
            ctx.card(main_r);
            ctx.painter.draw_text(
                &format!("CPU 总体利用率 60 秒实时走势（当前 {:.1}%）", p.cpu_total_percent),
                Rect::new(main_r.x + 16.0, main_r.y + 12.0, main_r.w - 32.0, 22.0),
                FontStyle::Section,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_sparkline_area(
                Rect::new(main_r.x + 16.0, main_r.y + 44.0, main_r.w - 32.0, 148.0),
                &p.cpu_history,
                ctx.theme.cpu_line,
                ctx.theme.cpu_fill,
                ctx.theme.border,
            );
            y += 222.0;

            // 每逻辑核心矩阵（对标 Velt 逻辑处理器矩阵）
            let cores = &p.per_core_cpu;
            let cols = if cores.len() >= 16 { 8 } else if cores.len() >= 8 { 4 } else { 4 };
            let rows_n = cores.len().max(1).div_ceil(cols);
            let mat_h = 46.0 + (rows_n as f32) * 58.0 + 14.0;
            let mr = Rect::new(area.x, y, area.w, mat_h);
            ctx.card(mr);
            ctx.painter.draw_text(
                &format!("逻辑处理器核心矩阵 ({} 核实时负载)", cores.len()),
                Rect::new(mr.x + 16.0, mr.y + 12.0, 320.0, 22.0),
                FontStyle::BodySemi,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            let cell_gap = 8.0;
            let cell_w = (mr.w - 32.0 - cell_gap * (cols as f32 - 1.0)) / cols as f32;
            for (idx, &pct) in cores.iter().enumerate() {
                let c = idx % cols;
                let r = idx / cols;
                let cell_r = Rect::new(
                    mr.x + 16.0 + c as f32 * (cell_w + cell_gap),
                    mr.y + 44.0 + r as f32 * 58.0,
                    cell_w,
                    50.0,
                );
                ctx.painter.fill_rounded_rect(cell_r, 6.0, ctx.theme.subtle);
                let bar_col = if pct >= 80.0 {
                    ctx.theme.danger
                } else if pct >= 50.0 {
                    ctx.theme.amber
                } else {
                    ctx.theme.cpu_line
                };
                ctx.painter.draw_text(
                    &format!("CPU {idx}"),
                    Rect::new(cell_r.x + 8.0, cell_r.y + 5.0, cell_r.w - 50.0, 16.0),
                    FontStyle::Caption,
                    TextAlign::Left,
                    ctx.theme.text_3,
                );
                ctx.painter.draw_text(
                    &format!("{pct:.0}%"),
                    Rect::new(cell_r.x + cell_r.w - 46.0, cell_r.y + 5.0, 38.0, 16.0),
                    FontStyle::SmallMono,
                    TextAlign::Right,
                    bar_col,
                );
                ctx.progress_bar(
                    Rect::new(cell_r.x + 8.0, cell_r.y + 30.0, cell_r.w - 16.0, 8.0),
                    (pct / 100.0) as f32,
                    bar_col,
                );
            }
            y += mat_h + 20.0;
        }
        PerfSubTab::Memory => {
            let mr = Rect::new(area.x, y, area.w, 330.0);
            ctx.card(mr);
            ctx.painter.draw_text(
                &format!(
                    "物理内存占用走势（已用 {} / 总计 {}）",
                    format_bytes_human(p.mem_used_bytes),
                    format_bytes_human(p.mem_total_bytes)
                ),
                Rect::new(mr.x + 16.0, mr.y + 12.0, mr.w - 32.0, 22.0),
                FontStyle::Section,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_sparkline_area(
                Rect::new(mr.x + 16.0, mr.y + 44.0, mr.w - 32.0, 150.0),
                &p.mem_history,
                ctx.theme.mem_line,
                ctx.theme.mem_fill,
                ctx.theme.border,
            );

            let items = [
                ("物理已用", format_bytes_human(p.mem_used_bytes)),
                ("物理可用", format_bytes_human(p.mem_avail_bytes)),
                (
                    "提交内存",
                    format!(
                        "{} / {}",
                        format_bytes_human(p.commit_total_bytes),
                        format_bytes_human(p.commit_limit_bytes)
                    ),
                ),
                ("系统文件缓存", format_bytes_human(p.system_cache_bytes)),
                ("内核分页池", format_bytes_human(p.kernel_paged_bytes)),
                ("内核非分页池", format_bytes_human(p.kernel_nonpaged_bytes)),
            ];
            let kw = (mr.w - 48.0) / 3.0;
            for (i, (k, v)) in items.iter().enumerate() {
                let col = i % 3;
                let row = i / 3;
                let bx = mr.x + 16.0 + col as f32 * (kw + 8.0);
                let by = mr.y + 210.0 + row as f32 * 54.0;
                let br = Rect::new(bx, by, kw, 46.0);
                ctx.painter.fill_rounded_rect(br, 7.0, ctx.theme.subtle);
                ctx.painter.draw_text(
                    k,
                    Rect::new(br.x + 10.0, br.y + 4.0, br.w - 20.0, 16.0),
                    FontStyle::Caption,
                    TextAlign::Left,
                    ctx.theme.text_3,
                );
                ctx.painter.draw_text(
                    v,
                    Rect::new(br.x + 10.0, br.y + 22.0, br.w - 20.0, 20.0),
                    FontStyle::SmallMono,
                    TextAlign::Left,
                    ctx.theme.text_1,
                );
            }
            y += 346.0;
        }
        PerfSubTab::Disk => {
            let dr = Rect::new(area.x, y, area.w, 290.0);
            ctx.card(dr);
            ctx.painter.draw_text(
                &format!(
                    "物理磁盘综合活动时间 60s 曲线（当前 {:.1}%）",
                    p.disk_active_percent
                ),
                Rect::new(dr.x + 16.0, dr.y + 12.0, dr.w - 32.0, 22.0),
                FontStyle::Section,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_sparkline_area(
                Rect::new(dr.x + 16.0, dr.y + 44.0, dr.w - 32.0, 150.0),
                &p.disk_history,
                ctx.theme.amber,
                ctx.theme.amber_soft,
                ctx.theme.border,
            );
            let half = (dr.w - 44.0) * 0.5;
            for (idx, (lbl, val, col)) in [
                ("磁盘读取速度", format!("{}/s", format_bytes_human(p.disk_read_bps)), ctx.theme.accent),
                ("磁盘写入速度", format!("{}/s", format_bytes_human(p.disk_write_bps)), ctx.theme.amber),
            ]
            .into_iter()
            .enumerate()
            {
                let sr = Rect::new(dr.x + 16.0 + idx as f32 * (half + 12.0), dr.y + 212.0, half, 60.0);
                ctx.painter.fill_rounded_rect(sr, 7.0, ctx.theme.subtle);
                ctx.painter.draw_text(lbl, Rect::new(sr.x + 12.0, sr.y + 8.0, sr.w - 24.0, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_3);
                ctx.painter.draw_text(&val, Rect::new(sr.x + 12.0, sr.y + 28.0, sr.w - 24.0, 24.0), FontStyle::KpiValue, TextAlign::Left, col);
            }
            y += 306.0;
        }
        PerfSubTab::Network => {
            let nr = Rect::new(area.x, y, area.w, 210.0);
            ctx.card(nr);
            ctx.painter.draw_text(
                &format!(
                    "实时网络总吞吐（下载 {}/s · 上传 {}/s）",
                    format_bytes_human(p.net_rx_bps),
                    format_bytes_human(p.net_tx_bps)
                ),
                Rect::new(nr.x + 16.0, nr.y + 12.0, nr.w - 32.0, 22.0),
                FontStyle::Section,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_sparkline_area(
                Rect::new(nr.x + 16.0, nr.y + 44.0, nr.w - 32.0, 148.0),
                &p.net_history_kbps,
                ctx.theme.success,
                ctx.theme.success_soft,
                ctx.theme.border,
            );
            y += 222.0;

            let ah = 42.0 + (p.adapters.len().max(1) as f32) * 44.0 + 10.0;
            let ar = Rect::new(area.x, y, area.w, ah);
            ctx.card(ar);
            ctx.painter.draw_text(
                &format!("活跃网络适配器列表 ({})", p.adapters.len()),
                Rect::new(ar.x + 16.0, ar.y + 10.0, 300.0, 22.0),
                FontStyle::BodySemi,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            let mut ay = ar.y + 40.0;
            for ad in &p.adapters {
                let rr = Rect::new(ar.x + 12.0, ay, ar.w - 24.0, 38.0);
                ctx.painter.fill_rounded_rect(rr, 6.0, ctx.theme.subtle);
                let title = if ad.is_default_egress {
                    format!("★ {}  ({})", ad.name, ad.description)
                } else {
                    format!("{}  ({})", ad.name, ad.description)
                };
                ctx.painter.draw_text(
                    &title,
                    Rect::new(rr.x + 10.0, rr.y, rr.w - 290.0, 38.0),
                    FontStyle::SmallMedium,
                    TextAlign::Left,
                    ctx.theme.text_1,
                );
                ctx.painter.draw_text(
                    &format!(
                        "↓ {}/s  ↑ {}/s  ({} Mbps)",
                        format_bytes_human(ad.rx_bytes_per_sec),
                        format_bytes_human(ad.tx_bytes_per_sec),
                        ad.link_speed_mbps
                    ),
                    Rect::new(rr.x + rr.w - 280.0, rr.y, 270.0, 38.0),
                    FontStyle::SmallMono,
                    TextAlign::Right,
                    ctx.theme.success,
                );
                ay += 44.0;
            }
            y += ah + 20.0;
        }
    }

    y - (area.y - scroll_y)
}
