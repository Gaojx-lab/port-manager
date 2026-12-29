use pm_state::{AppState, InputSlot, PurityMode, PurityTab};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染代理节点纯度检测与 v2rayN 全量节点隔离评测页
pub fn draw_purity_page(ctx: &mut DrawCtx<'_>, state: &AppState, area: Rect, scroll_y: f32) -> f32 {
    let mut y = area.y - scroll_y;

    // 顶部控制栏：子页签（深度报告 / v2rayN 节点库）+ 模式切换 + 设置/复制/一键检测
    let top_h = if state.purity_mode == PurityMode::Custom { 88.0 } else { 48.0 };
    let top_r = Rect::new(area.x, y, area.w, top_h);
    ctx.card(top_r);

    let r1y = top_r.y + 10.0;
    let mut lx = top_r.x + 12.0;
    ctx.tab_pill(
        Rect::new(lx, r1y, 114.0, 28.0),
        "单节点深度报告",
        state.purity_tab == PurityTab::Report,
        UiAction::PuritySetTab(PurityTab::Report),
    );
    lx += 118.0;
    ctx.tab_pill(
        Rect::new(lx, r1y, 134.0, 28.0),
        &format!("v2rayN 节点库 ({})", state.purity_inventory.nodes.len()),
        state.purity_tab == PurityTab::V2RayN,
        UiAction::PuritySetTab(PurityTab::V2RayN),
    );
    lx += 148.0;

    for (m, lbl) in [
        (PurityMode::System, "系统代理"),
        (PurityMode::Custom, "自定义代理"),
        (PurityMode::Direct, "直连基准"),
    ] {
        ctx.tab_pill(
            Rect::new(lx, r1y, 76.0, 28.0),
            lbl,
            state.purity_mode == m,
            UiAction::PuritySetMode(m),
        );
        lx += 79.0;
    }

    let mut rx = top_r.x + top_r.w - 12.0;
    rx -= 112.0;
    ctx.button(
        Rect::new(rx, r1y, 112.0, 28.0),
        if state.purity_checking { "检测中..." } else { "一键检测出口" },
        BtnKind::Primary,
        !state.purity_checking,
        UiAction::PurityRunCheck,
    );
    rx -= 80.0;
    ctx.button(
        Rect::new(rx, r1y, 74.0, 28.0),
        "复制报告",
        BtnKind::Secondary,
        state.purity_current_report.is_some(),
        UiAction::PurityCopyReport,
    );
    rx -= 104.0;
    ctx.button(
        Rect::new(rx, r1y, 98.0, 28.0),
        "目录/Key设置",
        if state.purity_show_settings {
            BtnKind::Primary
        } else {
            BtnKind::Secondary
        },
        true,
        UiAction::PurityToggleSettings,
    );

    // 自定义代理输入行 + 探测到的本机监听代理快捷芯片
    if state.purity_mode == PurityMode::Custom {
        let r2y = top_r.y + 48.0;
        ctx.text_input(
            state,
            Rect::new(top_r.x + 12.0, r2y, 290.0, 28.0),
            InputSlot::PurityCustomProxy,
            "如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808",
            false,
            false,
        );
        let mut cx = top_r.x + 312.0;
        for p in state.purity_inventory.detected_proxies.iter().take(4) {
            if cx + 148.0 > top_r.x + top_r.w - 12.0 {
                break;
            }
            ctx.button(
                Rect::new(cx, r2y + 2.0, 144.0, 24.0),
                p,
                BtnKind::Secondary,
                true,
                UiAction::PurityUseDetectedProxy(p.clone()),
            );
            cx += 150.0;
        }
    }

    y += top_h + 12.0;

    // 可折叠 DPAPI Key 与 v2rayN 目录设置面板
    if state.purity_show_settings {
        let sr = Rect::new(area.x, y, area.w, 122.0);
        ctx.card(sr);
        let col_w = (sr.w - 48.0) / 3.0;

        ctx.painter.draw_text(
            "v2rayN 安装目录（留空自动探测）",
            Rect::new(sr.x + 14.0, sr.y + 10.0, col_w, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.text_input(
            state,
            Rect::new(sr.x + 14.0, sr.y + 30.0, col_w - 66.0, 28.0),
            InputSlot::PurityV2Dir,
            r"如 D:\v2rayN",
            false,
            false,
        );
        ctx.button(
            Rect::new(sr.x + 14.0 + col_w - 60.0, sr.y + 30.0, 60.0, 28.0),
            "浏览...",
            BtnKind::Secondary,
            true,
            UiAction::PurityPickV2Dir,
        );

        let x2 = sr.x + 24.0 + col_w;
        ctx.painter.draw_text(
            &format!(
                "AbuseIPDB Key（DPAPI 加密 {}）",
                if state.purity_config.has_abuseipdb_key {
                    &state.purity_config.abuseipdb_key_masked
                } else {
                    "未配置"
                }
            ),
            Rect::new(x2, sr.y + 10.0, col_w, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.text_input(
            state,
            Rect::new(x2, sr.y + 30.0, col_w, 28.0),
            InputSlot::PurityAbuseKey,
            "留空使用免 Key 多源检测",
            true,
            false,
        );

        let x3 = sr.x + 34.0 + col_w * 2.0;
        ctx.painter.draw_text(
            &format!(
                "IPQS Key（DPAPI 加密 {}）",
                if state.purity_config.has_ipqs_key {
                    &state.purity_config.ipqs_key_masked
                } else {
                    "未配置"
                }
            ),
            Rect::new(x3, sr.y + 10.0, col_w, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.text_input(
            state,
            Rect::new(x3, sr.y + 30.0, col_w, 28.0),
            InputSlot::PurityIpqsKey,
            "留空使用免 Key 多源检测",
            true,
            false,
        );

        ctx.painter.draw_text(
            "所有 API Key 均经当前 Windows 账户 DPAPI 加密落盘，兼容旧 Go 版配置",
            Rect::new(sr.x + 14.0, sr.y + 78.0, sr.w - 220.0, 26.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.button(
            Rect::new(sr.x + sr.w - 188.0, sr.y + 76.0, 88.0, 28.0),
            "清除已存 Key",
            BtnKind::Danger,
            true,
            UiAction::PurityClearKeys,
        );
        ctx.button(
            Rect::new(sr.x + sr.w - 94.0, sr.y + 76.0, 80.0, 28.0),
            "保存配置",
            BtnKind::Primary,
            true,
            UiAction::PuritySaveConfig,
        );

        y += 134.0;
    }

    match state.purity_tab {
        PurityTab::Report => draw_report_tab(ctx, state, area, y, scroll_y),
        PurityTab::V2RayN => draw_v2rayn_tab(ctx, state, area, y, scroll_y),
    }
}

fn draw_report_tab(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    mut y: f32,
    scroll_y: f32,
) -> f32 {
    let Some(ref rep) = state.purity_current_report else {
        let er = Rect::new(area.x, y, area.w, 160.0);
        ctx.card(er);
        let sys_info = if state.purity_inventory.system_proxy_on {
            format!("当前 Windows 系统代理：{}", state.purity_inventory.system_proxy_url)
        } else {
            "当前未开启 Windows 系统代理（可切至「自定义代理」或进入「v2rayN 节点库」隔离评测）".to_owned()
        };
        ctx.painter.draw_text(
            "点击右上角「一键检测出口」开始多源 IP 纯净度与 12 项平台风控评测",
            Rect::new(er.x + 20.0, er.y + 42.0, er.w - 40.0, 24.0),
            FontStyle::Section,
            TextAlign::Center,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &sys_info,
            Rect::new(er.x + 20.0, er.y + 74.0, er.w - 40.0, 20.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
        return (y - (area.y - scroll_y)) + 180.0;
    };

    // 1. 评分总览卡片
    let hero_r = Rect::new(area.x, y, area.w, 134.0);
    ctx.card(hero_r);
    let score_col = match rep.score {
        80..=100 => ctx.theme.success,
        65..=79 => ctx.theme.accent,
        45..=64 => ctx.theme.amber,
        _ => ctx.theme.danger,
    };
    let badge_r = Rect::new(hero_r.x + 18.0, hero_r.y + 18.0, 96.0, 96.0);
    ctx.painter
        .fill_rounded_rect(badge_r, 14.0, windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: 0.14, ..score_col });
    ctx.painter
        .stroke_rounded_rect(badge_r, 14.0, score_col, 1.5);
    ctx.painter.draw_text(
        &rep.grade,
        Rect::new(badge_r.x, badge_r.y + 14.0, badge_r.w, 34.0),
        FontStyle::KpiValue,
        TextAlign::Center,
        score_col,
    );
    ctx.painter.draw_text(
        &format!("{} / 100", rep.score),
        Rect::new(badge_r.x, badge_r.y + 56.0, badge_r.w, 22.0),
        FontStyle::SmallMedium,
        TextAlign::Center,
        score_col,
    );

    let ix = hero_r.x + 130.0;
    let iw = hero_r.w - 146.0;
    ctx.painter.draw_text(
        &format!("{}  ·  {}", rep.target_label, rep.verdict),
        Rect::new(ix, hero_r.y + 14.0, iw, 24.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        &format!(
            "出口 IPv4: {}  |  IPv6: {}  |  国家/地区: {} ({})  |  耗时 {} ms",
            non_empty(&rep.exit_ipv4, "-"),
            non_empty(&rep.exit_ipv6, "无"),
            non_empty(&rep.country, "-"),
            non_empty(&rep.country_code, "-"),
            rep.elapsed_ms
        ),
        Rect::new(ix, hero_r.y + 44.0, iw, 20.0),
        FontStyle::SmallMono,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    ctx.painter.draw_text(
        &format!(
            "ASN/ISP: {} {}  |  网络类型: {}  |  属性: {}",
            non_empty(&rep.asn, "-"),
            non_empty(&rep.org, "-"),
            non_empty(&rep.network_type_label, "-"),
            non_empty(&rep.native_label, "-")
        ),
        Rect::new(ix, hero_r.y + 68.0, iw, 20.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    let dns_col = if rep.dns_check.leak_suspect || rep.ipv6_leak_suspect {
        ctx.theme.danger
    } else {
        ctx.theme.success
    };
    ctx.painter.draw_text(
        &format!(
            "DNS 检测: {}  |  IPv6 泄漏: {}  |  CF Colo: {}",
            non_empty(&rep.dns_check.summary, "-"),
            if rep.ipv6_leak_suspect { "疑似泄漏" } else { "正常" },
            non_empty(&rep.cloudflare_colo, "-")
        ),
        Rect::new(ix, hero_r.y + 94.0, iw, 20.0),
        FontStyle::Small,
        TextAlign::Left,
        dns_col,
    );

    y += 146.0;

    // 2. 扣分明细卡片（若有）
    if !rep.deductions.is_empty() {
        let dh = 38.0 + (rep.deductions.len() as f32) * 24.0 + 10.0;
        let dr = Rect::new(area.x, y, area.w, dh);
        ctx.card(dr);
        ctx.painter.draw_text(
            "纯度评分扣分明细",
            Rect::new(dr.x + 14.0, dr.y + 10.0, 200.0, 20.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let mut dy = dr.y + 36.0;
        for d in &rep.deductions {
            let col = if d.level == "high" {
                ctx.theme.danger
            } else if d.level == "medium" {
                ctx.theme.amber
            } else {
                ctx.theme.text_2
            };
            ctx.painter.draw_text(
                &format!("{} 分", d.points),
                Rect::new(dr.x + 14.0, dy, 54.0, 20.0),
                FontStyle::SmallMono,
                TextAlign::Left,
                col,
            );
            ctx.painter.draw_text(
                &d.reason,
                Rect::new(dr.x + 72.0, dy, dr.w - 86.0, 20.0),
                FontStyle::Small,
                TextAlign::Left,
                ctx.theme.text_2,
            );
            dy += 24.0;
        }
        y += dh + 12.0;
    }

    // 3. 12 项平台解锁状态网格（AI / 流媒体 / 电商支付）
    if !rep.services.is_empty() {
        let cols = 4usize;
        let rows_n = rep.services.len().div_ceil(cols);
        let sh = 42.0 + (rows_n as f32) * 66.0 + 12.0;
        let sr = Rect::new(area.x, y, area.w, sh);
        ctx.card(sr);
        ctx.painter.draw_text(
            "全场景平台解锁与风控检测 (AI / 流媒体 / 电商支付)",
            Rect::new(sr.x + 14.0, sr.y + 10.0, 420.0, 22.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let cell_gap = 10.0;
        let cw = (sr.w - 28.0 - cell_gap * (cols as f32 - 1.0)) / cols as f32;
        for (idx, s) in rep.services.iter().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let cr = Rect::new(
                sr.x + 14.0 + col as f32 * (cw + cell_gap),
                sr.y + 40.0 + row as f32 * 66.0,
                cw,
                56.0,
            );
            ctx.painter.fill_rounded_rect(cr, 7.0, ctx.theme.subtle);
            let (bg, fg) = match s.status.as_str() {
                "ok" => (ctx.theme.success_soft, ctx.theme.success),
                "limited" => (ctx.theme.amber_soft, ctx.theme.amber),
                "blocked" => (ctx.theme.danger_soft, ctx.theme.danger),
                _ => (ctx.theme.control, ctx.theme.text_3),
            };
            ctx.painter.draw_text(
                &s.name,
                Rect::new(cr.x + 10.0, cr.y + 6.0, cr.w - 86.0, 20.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.badge(
                Rect::new(cr.x + cr.w - 74.0, cr.y + 7.0, 66.0, 18.0),
                &s.label,
                bg,
                fg,
            );
            ctx.painter.draw_text(
                &format!("{} · {}ms", s.detail, s.latency_ms),
                Rect::new(cr.x + 10.0, cr.y + 30.0, cr.w - 20.0, 18.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
        }
        y += sh + 12.0;
    }

    // 4. 会话检测历史（点击切换回看）
    if state.purity_history.len() > 1 {
        let hh = 38.0 + (state.purity_history.len().min(6) as f32) * 32.0 + 10.0;
        let hr = Rect::new(area.x, y, area.w, hh);
        ctx.card(hr);
        ctx.painter.draw_text(
            "本次会话检测历史（点击行切换回看）",
            Rect::new(hr.x + 14.0, hr.y + 10.0, 300.0, 20.0),
            FontStyle::BodySemi,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        let mut hy = hr.y + 36.0;
        for (idx, h) in state.purity_history.iter().take(6).enumerate() {
            let row_r = Rect::new(hr.x + 8.0, hy, hr.w - 16.0, 28.0);
            if ctx.is_hovered(row_r) {
                ctx.painter.fill_rounded_rect(row_r, 5.0, ctx.theme.hover);
            }
            ctx.painter.draw_text(
                &format!(
                    "{}  |  {}  |  {} ({})  |  {} 分 [{}]",
                    h.checked_at,
                    h.target_label,
                    non_empty(&h.exit_ipv4, "-"),
                    non_empty(&h.country_code, "-"),
                    h.score,
                    h.grade
                ),
                Rect::new(row_r.x + 8.0, row_r.y, row_r.w - 16.0, row_r.h),
                FontStyle::Small,
                TextAlign::Left,
                ctx.theme.text_2,
            );
            ctx.push_hit(row_r, UiAction::PuritySelectHistory(idx), HitCursor::Hand);
            hy += 32.0;
        }
        y += hh + 12.0;
    }

    (y - (area.y - scroll_y)) + 20.0
}

fn draw_v2rayn_tab(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    mut y: f32,
    scroll_y: f32,
) -> f32 {
    let inv = &state.purity_inventory;

    // 环境状态与批量评测工具栏
    let bar_r = Rect::new(area.x, y, area.w, 86.0);
    ctx.card(bar_r);
    let env_txt = if inv.detected {
        format!(
            "v2rayN 已识别: {}  ·  sing-box: {}  ·  当前活动节点: {}",
            inv.install_dir,
            if inv.singbox_ready { "就绪" } else { "缺失" },
            non_empty(&inv.active_remarks, "无")
        )
    } else {
        "未自动检测到本机 v2rayN (guiNDB.db)，请点击「更换目录」手动定位".to_owned()
    };
    ctx.painter.draw_text(
        &env_txt,
        Rect::new(bar_r.x + 14.0, bar_r.y + 10.0, bar_r.w - 220.0, 22.0),
        FontStyle::Small,
        TextAlign::Left,
        if inv.detected {
            ctx.theme.text_2
        } else {
            ctx.theme.amber
        },
    );
    ctx.button(
        Rect::new(bar_r.x + bar_r.w - 178.0, bar_r.y + 8.0, 80.0, 26.0),
        "刷新节点",
        BtnKind::Secondary,
        true,
        UiAction::PurityRefreshV2,
    );
    ctx.button(
        Rect::new(bar_r.x + bar_r.w - 92.0, bar_r.y + 8.0, 80.0, 26.0),
        "更换目录",
        BtnKind::Ghost,
        true,
        UiAction::PurityPickV2Dir,
    );

    let r2y = bar_r.y + 46.0;
    let mut fx = bar_r.x + 12.0;
    ctx.button(
        Rect::new(fx, r2y, 118.0, 28.0),
        &format!(
            "订阅: {}",
            if state.purity_sub_filter == "ALL" {
                "全部"
            } else {
                inv.subscriptions
                    .iter()
                    .find(|s| s.id == state.purity_sub_filter)
                    .map(|s| s.remarks.as_str())
                    .unwrap_or("已选")
            }
        ),
        BtnKind::Secondary,
        true,
        UiAction::PurityCycleSubFilter,
    );
    fx += 124.0;
    ctx.button(
        Rect::new(fx, r2y, 92.0, 28.0),
        &format!("协议: {}", state.purity_proto_filter),
        BtnKind::Secondary,
        true,
        UiAction::PurityCycleProtoFilter,
    );
    fx += 98.0;
    ctx.text_input(
        state,
        Rect::new(fx, r2y, 180.0, 28.0),
        InputSlot::PurityV2Search,
        "筛选备注或地址...",
        false,
        true,
    );

    let mut rx = bar_r.x + bar_r.w - 12.0;
    let batch_running = state
        .purity_batch_progress
        .as_ref()
        .is_some_and(|p| !p.done);
    if batch_running {
        rx -= 74.0;
        ctx.button(
            Rect::new(rx, r2y, 74.0, 28.0),
            "停止批量",
            BtnKind::Danger,
            true,
            UiAction::PurityCancelBatch,
        );
    } else {
        rx -= 126.0;
        ctx.button(
            Rect::new(rx, r2y, 126.0, 28.0),
            &format!("批量隔离测纯度 ({})", state.purity_selected_nodes.len()),
            BtnKind::Primary,
            !state.purity_selected_nodes.is_empty(),
            UiAction::PurityStartBatch,
        );
    }
    rx -= 94.0;
    ctx.button(
        Rect::new(rx, r2y, 88.0, 28.0),
        if state.purity_sort_by_score {
            "按分排序 ✓"
        } else {
            "按纯度排序"
        },
        BtnKind::Secondary,
        true,
        UiAction::PurityToggleSortScore,
    );
    rx -= 78.0;
    ctx.button(
        Rect::new(rx, r2y, 72.0, 28.0),
        if state.purity_fast_batch {
            "极速 ✓"
        } else {
            "极速模式"
        },
        BtnKind::Ghost,
        true,
        UiAction::PurityToggleFastBatch,
    );
    rx -= 58.0;
    ctx.button(
        Rect::new(rx, r2y, 52.0, 28.0),
        "全选",
        BtnKind::Ghost,
        !inv.nodes.is_empty(),
        UiAction::PurityToggleSelectAllV2,
    );

    y += 98.0;

    // 批量进度条
    if let Some(ref prog) = state.purity_batch_progress
        && prog.total > 0
    {
        let pr = Rect::new(area.x, y, area.w, 46.0);
        ctx.card(pr);
        let pct = prog.completed as f32 / prog.total as f32;
        ctx.painter.draw_text(
            &format!(
                "隔离批量评测进度：{} / {}  ·  {}",
                prog.completed,
                prog.total,
                if prog.done {
                    if prog.canceled { "已停止" } else { "全部完成" }
                } else {
                    prog.current.as_str()
                }
            ),
            Rect::new(pr.x + 14.0, pr.y + 6.0, pr.w - 28.0, 18.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.progress_bar(
            Rect::new(pr.x + 14.0, pr.y + 28.0, pr.w - 28.0, 8.0),
            pct,
            ctx.theme.accent,
        );
        y += 56.0;
    }

    let nodes = state.filtered_v2rayn_nodes();
    let max_show = nodes.len().min(80);
    let list_h = 36.0 + (max_show.max(1) as f32) * 38.0 + 12.0;
    let lr = Rect::new(area.x, y, area.w, list_h);
    ctx.card(lr);

    ctx.painter.draw_text(
        &format!("节点列表（显示 {max_show} / {} 项）", nodes.len()),
        Rect::new(lr.x + 14.0, lr.y + 8.0, 240.0, 20.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    let mut ny = lr.y + 34.0;
    ctx.painter
        .draw_line(lr.x, ny, lr.x + lr.w, ny, ctx.theme.border, 1.0);

    if nodes.is_empty() {
        ctx.painter.draw_text(
            "暂无匹配的 v2rayN 节点",
            Rect::new(lr.x + 20.0, ny + 8.0, lr.w - 40.0, 22.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for n in nodes.into_iter().take(max_show) {
            let rr = Rect::new(lr.x + 4.0, ny, lr.w - 8.0, 38.0);
            if ctx.is_hovered(rr) {
                ctx.painter.fill_rect(rr, ctx.theme.hover);
            }
            ctx.painter
                .draw_line(lr.x + 8.0, ny + 38.0, lr.x + lr.w - 8.0, ny + 38.0, ctx.theme.border, 1.0);
            ctx.checkbox(
                Rect::new(rr.x + 6.0, rr.y + 7.0, 24.0, 24.0),
                state.purity_selected_nodes.contains(&n.index_id),
                UiAction::PurityToggleSelectV2Node(n.index_id.clone()),
            );
            let title = if n.is_active {
                format!("★ {}", n.remarks)
            } else {
                n.remarks.clone()
            };
            ctx.painter.draw_text(
                &title,
                Rect::new(rr.x + 34.0, rr.y, 240.0, 38.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                if n.is_active {
                    ctx.theme.accent
                } else {
                    ctx.theme.text_1
                },
            );
            ctx.painter.draw_text(
                &format!("{} · {}", n.protocol, n.sub_name),
                Rect::new(rr.x + 280.0, rr.y, 170.0, 38.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_2,
            );
            if let Some(rep) = state.purity_node_reports.get(&n.index_id) {
                let sc_col = match rep.score {
                    80..=100 => ctx.theme.success,
                    65..=79 => ctx.theme.accent,
                    45..=64 => ctx.theme.amber,
                    _ => ctx.theme.danger,
                };
                ctx.badge(
                    Rect::new(rr.x + 458.0, rr.y + 9.0, 72.0, 20.0),
                    &format!("{} ({})", rep.score, rep.grade),
                    ctx.theme.subtle,
                    sc_col,
                );
                ctx.painter.draw_text(
                    &format!(
                        "{} · {}",
                        non_empty(&rep.exit_ipv4, "-"),
                        non_empty(&rep.network_type_label, "-")
                    ),
                    Rect::new(rr.x + 538.0, rr.y, (rr.w - 640.0).max(80.0), 38.0),
                    FontStyle::Caption,
                    TextAlign::Left,
                    ctx.theme.text_2,
                );
            } else {
                ctx.painter.draw_text(
                    &format!("{}:{}", n.address, n.port),
                    Rect::new(rr.x + 458.0, rr.y, (rr.w - 560.0).max(80.0), 38.0),
                    FontStyle::SmallMono,
                    TextAlign::Left,
                    ctx.theme.text_3,
                );
            }
            ctx.button(
                Rect::new(rr.x + rr.w - 86.0, rr.y + 7.0, 78.0, 24.0),
                if n.can_isolate_test { "隔离测纯度" } else { "不支持" },
                BtnKind::Secondary,
                n.can_isolate_test && !state.purity_checking,
                UiAction::PurityRunV2Node(n.index_id.clone()),
            );
            ny += 38.0;
        }
    }

    (y - (area.y - scroll_y)) + list_h + 24.0
}

fn non_empty<'a>(s: &'a str, fallback: &'a str) -> &'a str {
    if s.trim().is_empty() { fallback } else { s }
}
