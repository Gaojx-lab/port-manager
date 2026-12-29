use pm_core::sys_memory::format_bytes_human;
use pm_state::AppState;

use crate::action::{Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 对标 Velt 内存清理页：物理/提交/缓存/内核池明细 + 温和/深度清理预设 + 自动阈值/定时策略 + 清理历史
pub fn draw_memory_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let mut y = area.y - scroll_y;
    let m = &state.memory_overview;

    // 1. 顶部内存组成总览卡片
    let ov_r = Rect::new(area.x, y, area.w, 166.0);
    ctx.card(ov_r);
    ctx.painter.draw_text(
        &format!(
            "物理内存使用率 {}%  （已用 {} / 总计 {}，可用 {}）",
            m.phys_percent,
            format_bytes_human(m.phys_used_bytes),
            format_bytes_human(m.phys_total_bytes),
            format_bytes_human(m.phys_avail_bytes)
        ),
        Rect::new(ov_r.x + 16.0, ov_r.y + 14.0, ov_r.w - 32.0, 24.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    let bar_col = if m.phys_percent >= 85 {
        ctx.theme.danger
    } else if m.phys_percent >= 70 {
        ctx.theme.amber
    } else {
        ctx.theme.mem_line
    };
    ctx.progress_bar(
        Rect::new(ov_r.x + 16.0, ov_r.y + 48.0, ov_r.w - 32.0, 14.0),
        m.phys_percent as f32 / 100.0,
        bar_col,
    );

    let tiles = [
        (
            "提交内存 (Commit)",
            format!(
                "{} / {}",
                format_bytes_human(m.commit_total_bytes),
                format_bytes_human(m.commit_limit_bytes)
            ),
        ),
        ("系统文件缓存", format_bytes_human(m.system_cache_bytes)),
        ("内核分页池", format_bytes_human(m.kernel_paged_bytes)),
        ("内核非分页池", format_bytes_human(m.kernel_nonpaged_bytes)),
    ];
    let tw = (ov_r.w - 62.0) / 4.0;
    for (i, (lbl, val)) in tiles.iter().enumerate() {
        let tr = Rect::new(ov_r.x + 16.0 + i as f32 * (tw + 10.0), ov_r.y + 78.0, tw, 70.0);
        ctx.painter.fill_rounded_rect(tr, 8.0, ctx.theme.subtle);
        ctx.painter.draw_text(
            lbl,
            Rect::new(tr.x + 12.0, tr.y + 10.0, tr.w - 24.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            val,
            Rect::new(tr.x + 12.0, tr.y + 32.0, tr.w - 24.0, 24.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );
    }

    y += 178.0;

    // 2. 双清理模式操作卡片（温和清理 / 深度清理）
    let half = (area.w - 14.0) * 0.5;
    let c1 = Rect::new(area.x, y, half, 120.0);
    ctx.card(c1);
    ctx.painter.draw_text(
        "温和清理（日常推荐 · 零卡顿）",
        Rect::new(c1.x + 16.0, c1.y + 14.0, c1.w - 32.0, 22.0),
        FontStyle::BodySemi,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        "安全修剪非受保护用户进程工作集、清理低优先级待机缓存并合并重复物理页，跳过自身与内核进程",
        Rect::new(c1.x + 16.0, c1.y + 40.0, c1.w - 32.0, 28.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.button(
        Rect::new(c1.x + 16.0, c1.y + 76.0, 136.0, 30.0),
        if state.memory_cleaning { "清理中..." } else { "立即温和清理" },
        BtnKind::Primary,
        !state.memory_cleaning,
        UiAction::MemoryCleanGentle,
    );

    let c2 = Rect::new(area.x + half + 14.0, y, half, 120.0);
    ctx.card(c2);
    ctx.painter.draw_text(
        "深度清理（高负载 / 释放全部缓存）",
        Rect::new(c2.x + 16.0, c2.y + 14.0, c2.w - 32.0, 22.0),
        FontStyle::BodySemi,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        "全量释放进程工作集 + 清空完整待机列表 + 刷回修改页 + 刷新系统文件缓存（需管理员权限发挥全部效果）",
        Rect::new(c2.x + 16.0, c2.y + 40.0, c2.w - 32.0, 28.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.button(
        Rect::new(c2.x + 16.0, c2.y + 76.0, 136.0, 30.0),
        if state.memory_cleaning { "清理中..." } else { "立即深度清理" },
        BtnKind::Secondary,
        !state.memory_cleaning,
        UiAction::MemoryCleanDeep,
    );

    y += 132.0;

    // 3. 自动清理策略卡片（阈值触发 + 定时周期）
    let auto_r = Rect::new(area.x, y, area.w, 104.0);
    ctx.card(auto_r);
    ctx.painter.draw_text(
        "自动温和清理策略",
        Rect::new(auto_r.x + 16.0, auto_r.y + 12.0, 220.0, 20.0),
        FontStyle::BodySemi,
        TextAlign::Left,
        ctx.theme.text_1,
    );

    // 阈值行
    let r1y = auto_r.y + 40.0;
    ctx.painter.draw_text(
        "内存占用超过阈值时自动清理：",
        Rect::new(auto_r.x + 16.0, r1y, 210.0, 24.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    let mut tx = auto_r.x + 226.0;
    for (pct, lbl) in [(0u8, "关闭"), (75, "75%"), (80, "80%"), (85, "85%"), (90, "90%")] {
        ctx.tab_pill(
            Rect::new(tx, r1y, 52.0, 24.0),
            lbl,
            state.auto_clean_threshold_pct == pct,
            UiAction::MemorySetAutoThreshold(pct),
        );
        tx += 56.0;
    }

    // 定时行
    let r2y = auto_r.y + 70.0;
    ctx.painter.draw_text(
        "按固定周期自动定时清理：",
        Rect::new(auto_r.x + 16.0, r2y, 210.0, 24.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    let mut ix = auto_r.x + 226.0;
    for (min, lbl) in [(0u32, "关闭"), (15, "15 分钟"), (30, "30 分钟"), (60, "60 分钟")] {
        ctx.tab_pill(
            Rect::new(ix, r2y, 68.0, 24.0),
            lbl,
            state.auto_clean_interval_min == min,
            UiAction::MemorySetAutoInterval(min),
        );
        ix += 72.0;
    }

    y += 116.0;

    // 4. 清理历史记录卡片
    let hist_show = m.history.len().min(12);
    let hh = 40.0 + (hist_show.max(1) as f32) * 32.0 + 10.0;
    let hr = Rect::new(area.x, y, area.w, hh);
    ctx.card(hr);
    ctx.painter.draw_text(
        &format!("最近内存清理记录 ({})", m.history.len()),
        Rect::new(hr.x + 16.0, hr.y + 10.0, 240.0, 20.0),
        FontStyle::BodySemi,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    let mut hy = hr.y + 38.0;
    if m.history.is_empty() {
        ctx.painter.draw_text(
            "尚无清理记录，点击上方「立即温和清理」或「立即深度清理」开始首次清理",
            Rect::new(hr.x + 16.0, hy + 4.0, hr.w - 32.0, 22.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for rec in m.history.iter().take(hist_show) {
            ctx.painter.draw_text(
                &format!(
                    "[{}]  {} ({})  ·  {}% -> {}%  ·  释放 {}  ·  修剪 {} 进程",
                    rec.timestamp,
                    rec.mode_label,
                    rec.trigger,
                    rec.before_pct,
                    rec.after_pct,
                    format_bytes_human(rec.freed_bytes),
                    rec.trimmed_processes
                ),
                Rect::new(hr.x + 16.0, hy, hr.w - 32.0, 26.0),
                FontStyle::SmallMono,
                TextAlign::Left,
                ctx.theme.text_2,
            );
            hy += 32.0;
        }
    }

    (y - (area.y - scroll_y)) + hh + 24.0
}
