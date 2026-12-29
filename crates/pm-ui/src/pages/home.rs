use pm_core::sys_reboot::format_countdown_hms;
use pm_core::win_telemetry::format_uptime_cn;
use pm_state::{AppState, InputSlot, NavTab, ProjCatFilter};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

fn draw_mini_bar(
    ctx: &DrawCtx<'_>,
    r: Rect,
    pct: f64,
    fill_color: D2D1_COLOR_F,
) {
    let rad = (r.h * 0.5).max(1.5);
    ctx.painter.fill_rounded_rect(r, rad, ctx.theme.subtle);
    let ratio = (pct / 100.0).clamp(0.0, 1.0) as f32;
    let fw = (r.w * ratio).max(if ratio > 0.0 { r.h } else { 0.0 });
    if fw > 0.5 {
        ctx.painter
            .fill_rounded_rect(Rect::new(r.x, r.y, fw.min(r.w), r.h), rad, fill_color);
    }
}

/// 渲染首页顶部通栏「本机实时概览」仪表盘卡片（主机/系统/实时开机时长/CPU/内存/磁盘/IP与代理/活跃度）
fn draw_host_overview_card(ctx: &mut DrawCtx<'_>, state: &AppState, rect: Rect) {
    ctx.card(rect);
    let host = &state.telemetry.host;

    // ==================== 顶栏：主机身份 + 实时开机时长 ====================
    let mut rx = rect.x + rect.w - 14.0;
    if !host.boot_time.is_empty() && rect.w >= 880.0 {
        let boot_w = 138.0;
        ctx.painter.draw_text(
            &format!("开机于 {}", host.boot_time),
            Rect::new(rx - boot_w, rect.y + 10.0, boot_w, 22.0),
            FontStyle::Caption,
            TextAlign::Right,
            ctx.theme.text_3,
        );
        rx -= boot_w + 8.0;
    }

    let uptime_str = if host.uptime_seconds > 0 {
        format!("开机时长 {}", format_uptime_cn(host.uptime_seconds))
    } else {
        "开机时长 采样中...".to_owned()
    };
    let up_w = ((uptime_str.chars().count() as f32) * 8.0 + 22.0).clamp(152.0, 238.0);
    let up_r = Rect::new(rx - up_w, rect.y + 10.0, up_w, 22.0);
    let up_hover = ctx.is_hovered(up_r);
    ctx.painter
        .fill_rounded_rect(up_r, 6.0, ctx.theme.accent_soft);
    ctx.painter.stroke_rounded_rect(
        up_r,
        6.0,
        if up_hover {
            ctx.theme.accent
        } else {
            ctx.theme.border
        },
        1.0,
    );
    ctx.painter.draw_text(
        &uptime_str,
        Rect::new(up_r.x + 6.0, up_r.y, up_r.w - 12.0, up_r.h),
        FontStyle::Caption,
        TextAlign::Center,
        ctx.theme.accent,
    );
    ctx.push_hit(up_r, UiAction::SelectTab(NavTab::Performance), HitCursor::Hand);

    // 定时重启快捷入口 / 实时倒计时胶囊（位于开机时长左侧，一键打开设置或取消）
    let rb_r = if let Some(rem) = state.reboot_remaining_secs() {
        let urgent = rem <= 60;
        let rb_txt = format!("重启倒计时 {}", format_countdown_hms(rem));
        let rb_w = ((rb_txt.chars().count() as f32) * 8.0 + 18.0).clamp(132.0, 198.0);
        let r_box = Rect::new(up_r.x - 8.0 - rb_w, rect.y + 10.0, rb_w, 22.0);
        let hov = ctx.is_hovered(r_box);
        let (bg, fg) = if urgent {
            (ctx.theme.danger_soft, ctx.theme.danger)
        } else {
            (ctx.theme.amber_soft, ctx.theme.amber)
        };
        ctx.painter.fill_rounded_rect(r_box, 6.0, bg);
        ctx.painter.stroke_rounded_rect(
            r_box,
            6.0,
            if hov { fg } else { D2D1_COLOR_F { a: 0.35, ..fg } },
            1.0,
        );
        ctx.painter.draw_text(
            &rb_txt,
            Rect::new(r_box.x + 6.0, r_box.y, r_box.w - 12.0, r_box.h),
            FontStyle::Caption,
            TextAlign::Center,
            fg,
        );
        ctx.push_hit(r_box, UiAction::OpenRebootModal, HitCursor::Hand);
        r_box
    } else {
        let rb_w = 68.0;
        let r_box = Rect::new(up_r.x - 8.0 - rb_w, rect.y + 10.0, rb_w, 22.0);
        let hov = ctx.is_hovered(r_box);
        ctx.painter.fill_rounded_rect(
            r_box,
            6.0,
            if hov {
                ctx.theme.control_hover
            } else {
                ctx.theme.control
            },
        );
        ctx.painter.stroke_rounded_rect(
            r_box,
            6.0,
            if hov {
                ctx.theme.border_strong
            } else {
                ctx.theme.border
            },
            1.0,
        );
        ctx.painter.draw_text(
            "定时重启",
            r_box,
            FontStyle::Caption,
            TextAlign::Center,
            if hov {
                ctx.theme.text_1
            } else {
                ctx.theme.text_2
            },
        );
        ctx.push_hit(r_box, UiAction::OpenRebootModal, HitCursor::Hand);
        r_box
    };
    let header_right_limit = rb_r.x - 12.0;

    // 左侧主机名 + 权限徽标 + 系统版本与当前用户
    let host_name = if host.hostname.is_empty() {
        "本机"
    } else {
        host.hostname.as_str()
    };
    ctx.painter
        .fill_circle(rect.x + 18.0, rect.y + 21.0, 3.8, ctx.theme.success);
    let mut lx = rect.x + 28.0;
    let hn_w = ((host_name.chars().count() as f32) * 8.6 + 8.0).clamp(64.0, 176.0);
    ctx.painter.draw_text(
        host_name,
        Rect::new(lx, rect.y + 10.0, hn_w.min((header_right_limit - lx).max(40.0)), 22.0),
        FontStyle::BodySemi,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    lx += hn_w + 6.0;

    if lx + 54.0 < header_right_limit {
        let (p_lbl, p_bg, p_fg) = if state.is_admin {
            ("管理员", ctx.theme.accent_soft, ctx.theme.accent)
        } else {
            ("普通权限", ctx.theme.subtle, ctx.theme.text_3)
        };
        let pw = if state.is_admin { 48.0 } else { 56.0 };
        ctx.badge(Rect::new(lx, rect.y + 12.0, pw, 18.0), p_lbl, p_bg, p_fg);
        lx += pw + 10.0;
    }

    let os_w = (header_right_limit - lx).max(0.0);
    if os_w >= 80.0 && !host.os_version.is_empty() {
        let os_meta = format!("{}  ·  {}  ·  {}", host.os_version, host.username, host.arch);
        ctx.painter.draw_text(
            &os_meta,
            Rect::new(lx, rect.y + 11.0, os_w, 20.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
    }

    // 分割线
    ctx.painter.draw_line(
        rect.x + 14.0,
        rect.y + 39.0,
        rect.x + rect.w - 14.0,
        rect.y + 39.0,
        ctx.theme.border,
        1.0,
    );

    // ==================== 底部多列硬件与网络摘要格 ====================
    let cols = if rect.w >= 860.0 { 5usize } else { 4usize };
    let inner_x = rect.x + 10.0;
    let inner_w = rect.w - 20.0;
    let col_w = inner_w / cols as f32;
    let cell_y = rect.y + 44.0;
    let cell_h = 58.0;

    let cell_rect = |idx: usize| -> Rect {
        Rect::new(inner_x + idx as f32 * col_w + 4.0, cell_y, col_w - 8.0, cell_h)
    };

    for i in 1..cols {
        let sx = inner_x + i as f32 * col_w;
        ctx.painter
            .draw_line(sx, cell_y + 6.0, sx, cell_y + cell_h - 6.0, ctx.theme.border, 1.0);
    }

    // 1. 处理器
    {
        let c = cell_rect(0);
        if ctx.is_hovered(c) {
            ctx.painter.fill_rounded_rect(c, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            "处理器",
            Rect::new(c.x + 8.0, c.y + 4.0, 54.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &format!(
                "{} 核 · {:.1}%",
                state.telemetry.logical_cores, state.telemetry.cpu_percent
            ),
            Rect::new(c.x + 58.0, c.y + 4.0, c.w - 66.0, 15.0),
            FontStyle::Caption,
            TextAlign::Right,
            ctx.theme.text_1,
        );
        let cpu_name = if host.cpu_model.is_empty() {
            "采集处理器型号..."
        } else {
            host.cpu_model.as_str()
        };
        ctx.painter.draw_text(
            cpu_name,
            Rect::new(c.x + 8.0, c.y + 22.0, c.w - 16.0, 18.0),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let cpu_col = if state.telemetry.cpu_percent >= 85.0 {
            ctx.theme.danger
        } else if state.telemetry.cpu_percent >= 65.0 {
            ctx.theme.amber
        } else {
            ctx.theme.cpu_line
        };
        draw_mini_bar(
            ctx,
            Rect::new(c.x + 8.0, c.y + 46.0, c.w - 16.0, 4.5),
            state.telemetry.cpu_percent,
            cpu_col,
        );
        ctx.push_hit(c, UiAction::SelectTab(NavTab::Performance), HitCursor::Hand);
    }

    // 2. 物理内存
    {
        let c = cell_rect(1);
        if ctx.is_hovered(c) {
            ctx.painter.fill_rounded_rect(c, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            "物理内存",
            Rect::new(c.x + 8.0, c.y + 4.0, 62.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &format!("{:.0}%", state.telemetry.memory_percent),
            Rect::new(c.x + 68.0, c.y + 4.0, c.w - 76.0, 15.0),
            FontStyle::Caption,
            TextAlign::Right,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &format!(
                "{:.1} / {:.1} GB",
                state.telemetry.memory_used_gb, state.telemetry.memory_total_gb
            ),
            Rect::new(c.x + 8.0, c.y + 22.0, c.w - 16.0, 18.0),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let mem_col = if state.telemetry.memory_percent >= 88.0 {
            ctx.theme.danger
        } else if state.telemetry.memory_percent >= 75.0 {
            ctx.theme.amber
        } else {
            ctx.theme.mem_line
        };
        draw_mini_bar(
            ctx,
            Rect::new(c.x + 8.0, c.y + 46.0, c.w - 16.0, 4.5),
            state.telemetry.memory_percent,
            mem_col,
        );
        ctx.push_hit(c, UiAction::SelectTab(NavTab::Memory), HitCursor::Hand);
    }

    // 3. 本地磁盘（固定盘前两分区空间余量）
    {
        let c = cell_rect(2);
        if ctx.is_hovered(c) {
            ctx.painter.fill_rounded_rect(c, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            "本地磁盘",
            Rect::new(c.x + 8.0, c.y + 4.0, 62.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &format!("{} 分区", host.disks.len()),
            Rect::new(c.x + 68.0, c.y + 4.0, c.w - 76.0, 15.0),
            FontStyle::Caption,
            TextAlign::Right,
            ctx.theme.text_3,
        );
        if host.disks.is_empty() {
            ctx.painter.draw_text(
                "正在读取磁盘空间...",
                Rect::new(c.x + 8.0, c.y + 24.0, c.w - 16.0, 18.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
        } else {
            for (k, d) in host.disks.iter().take(2).enumerate() {
                let dy = c.y + 20.0 + (k as f32) * 18.0;
                ctx.painter.draw_text(
                    &format!("{} 剩 {:.0}G / {:.0}G", d.mount, d.free_gb, d.total_gb),
                    Rect::new(c.x + 8.0, dy, c.w - 46.0, 13.0),
                    FontStyle::Caption,
                    TextAlign::Left,
                    ctx.theme.text_2,
                );
                ctx.painter.draw_text(
                    &format!("{:.0}%", d.used_percent),
                    Rect::new(c.x + c.w - 40.0, dy, 32.0, 13.0),
                    FontStyle::Caption,
                    TextAlign::Right,
                    ctx.theme.text_3,
                );
                let dcol = if d.used_percent >= 90.0 {
                    ctx.theme.danger
                } else if d.used_percent >= 80.0 {
                    ctx.theme.amber
                } else {
                    ctx.theme.success
                };
                draw_mini_bar(
                    ctx,
                    Rect::new(c.x + 8.0, dy + 13.5, c.w - 16.0, 3.0),
                    d.used_percent,
                    dcol,
                );
            }
        }
        ctx.push_hit(c, UiAction::SelectTab(NavTab::Performance), HitCursor::Hand);
    }

    // 4. 局域网 IP & 系统代理（点击一键复制局域网 IP）
    {
        let c = cell_rect(3);
        let hovered = ctx.is_hovered(c);
        if hovered {
            ctx.painter.fill_rounded_rect(c, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            "局域网 IP",
            Rect::new(c.x + 8.0, c.y + 4.0, 62.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            "点击复制",
            Rect::new(c.x + 68.0, c.y + 4.0, c.w - 76.0, 15.0),
            FontStyle::Caption,
            TextAlign::Right,
            if hovered {
                ctx.theme.accent
            } else {
                ctx.theme.text_3
            },
        );
        let ip_display = if host.lan_ip.is_empty() {
            "127.0.0.1"
        } else {
            host.lan_ip.as_str()
        };
        ctx.painter.draw_text(
            ip_display,
            Rect::new(c.x + 8.0, c.y + 21.0, c.w - 16.0, 18.0),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let proxy_lbl = if host.proxy_summary.is_empty() {
            "代理: 检测中".to_owned()
        } else {
            format!("代理: {}", host.proxy_summary)
        };
        ctx.painter.draw_text(
            &proxy_lbl,
            Rect::new(c.x + 8.0, c.y + 40.0, c.w - 16.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            if host.proxy_enabled {
                ctx.theme.amber
            } else {
                ctx.theme.text_3
            },
        );
        ctx.push_hit(
            c,
            UiAction::HomeCopyText("局域网 IP".to_owned(), ip_display.to_owned()),
            HitCursor::Hand,
        );
    }

    // 5. 系统活跃度（宽屏显示第 5 列：进程 / 线程 / 句柄 / 监听端口）
    if cols >= 5 {
        let c = cell_rect(4);
        if ctx.is_hovered(c) {
            ctx.painter.fill_rounded_rect(c, 6.0, ctx.theme.hover);
        }
        ctx.painter.draw_text(
            "系统活跃度",
            Rect::new(c.x + 8.0, c.y + 4.0, 72.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            &format!("监听 {}", state.ports.listening_count),
            Rect::new(c.x + 76.0, c.y + 4.0, c.w - 84.0, 15.0),
            FontStyle::Caption,
            TextAlign::Right,
            ctx.theme.text_2,
        );
        ctx.painter.draw_text(
            &format!("{} 进程 · {} 线程", host.process_count, host.thread_count),
            Rect::new(c.x + 8.0, c.y + 21.0, c.w - 16.0, 18.0),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &format!(
                "句柄 {} · 托管 {}",
                host.handle_count,
                state.projects.running_count + state.scripts.running_count
            ),
            Rect::new(c.x + 8.0, c.y + 40.0, c.w - 16.0, 15.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.push_hit(c, UiAction::SelectTab(NavTab::Processes), HitCursor::Hand);
    }
}

/// 渲染首页快捷启动台：顶部本机实时概览 + 下方双栏（左项目 Top 10 / 右 2×2 实时概览与脚本 Top 3）
pub fn draw_home_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let gap = 14.0;
    let host_h = 108.0;
    let top_y = area.y - scroll_y;
    draw_host_overview_card(ctx, state, Rect::new(area.x, top_y, area.w, host_h));

    let body_y = top_y + host_h + 12.0;
    let right_w = (area.w * 0.34).clamp(290.0, 520.0);
    let left_w = (area.w - right_w - gap).max(320.0);

    // ==================== 左侧主面板：项目启动排行 Top 10 ====================
    let top_projs = state.home_project_rank_top10();
    let left_h = (116.0 + (top_projs.len().max(1) as f32) * 56.0 + 18.0)
        .max((area.h - host_h - 16.0).max(260.0));
    let left_r = Rect::new(area.x, body_y, left_w, left_h);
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
    let mut ry = body_y;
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
            let has_url = s.runtime.access_urls.first().is_some();
            let text_w = (sr.w - if has_url { 162.0 } else { 110.0 }).max(60.0);
            ctx.painter.draw_text(
                &s.name,
                Rect::new(sr.x + 42.0, sr.y + 6.0, text_w, 20.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            let sub_lbl = if s.auto_start {
                format!("{} · 自启 · 启动 {} 次", s.runtime.state_label, s.launch_count)
            } else {
                format!("{} · 启动 {} 次", s.runtime.state_label, s.launch_count)
            };
            ctx.painter.draw_text(
                &sub_lbl,
                Rect::new(sr.x + 42.0, sr.y + 26.0, text_w, 16.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
            if let Some(url) = s.runtime.access_urls.first() {
                ctx.button(
                    Rect::new(sr.x + sr.w - 110.0, sr.y + 12.0, 48.0, 26.0),
                    "打开",
                    BtnKind::Secondary,
                    true,
                    UiAction::ScriptOpenUrl(url.clone()),
                );
            }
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

    let left_bottom = (body_y - top_y) + left_h;
    let right_bottom = (ry - top_y) + bat_card_h;
    left_bottom.max(right_bottom) + 20.0
}
