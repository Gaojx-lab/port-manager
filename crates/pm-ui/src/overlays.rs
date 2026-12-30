//! 全套 Direct2D 自绘模态框、指令面板 (Ctrl+K)、实时日志终端与自绘弹出菜单。

use pm_state::{ActiveOverlay, AppState, InputSlot};

use crate::action::{HitCursor, Rect, UiAction};
use crate::painter::{FontStyle, Painter, TextAlign};
use crate::theme::Theme;
use crate::widgets::{BtnKind, DrawCtx};

pub fn draw_active_overlay(ctx: &mut DrawCtx<'_>, state: &AppState, win_w: f32, win_h: f32) {
    if matches!(state.overlay, ActiveOverlay::None) {
        return;
    }

    // 半透明遮罩（点击空白区域关闭模态框，关闭守卫除外）
    let full = Rect::new(0.0, 0.0, win_w, win_h);
    ctx.painter.fill_rect(full, ctx.theme.modal_backdrop);
    if !matches!(state.overlay, ActiveOverlay::CloseGuard { .. }) {
        ctx.push_hit(full, UiAction::CloseOverlay, HitCursor::Arrow);
    }

    match &state.overlay {
        ActiveOverlay::None => {}
        ActiveOverlay::CommandPalette { selected_idx } => {
            draw_command_palette(ctx, state, *selected_idx, win_w, win_h);
        }
        ActiveOverlay::PortDetail(detail) => {
            draw_port_detail_modal(ctx, detail, win_w, win_h);
        }
        ActiveOverlay::ProcessDetail(detail) => {
            draw_process_detail_modal(ctx, detail, win_w, win_h);
        }
        ActiveOverlay::KillConfirm(kc) => {
            draw_kill_confirm_modal(ctx, kc, win_w, win_h);
        }
        ActiveOverlay::LogViewer(lv) => {
            draw_log_viewer_modal(ctx, state, lv, win_w, win_h);
        }
        ActiveOverlay::ProjectCandidates(pc) => {
            draw_candidates_modal(ctx, pc, win_w, win_h);
        }
        ActiveOverlay::ProjectForm(pf) => {
            draw_project_form_modal(ctx, state, pf, win_w, win_h);
        }
        ActiveOverlay::ScriptForm(sf) => {
            draw_script_form_modal(ctx, state, sf, win_w, win_h);
        }
        ActiveOverlay::RebootModal(rm) => {
            draw_reboot_modal(ctx, state, rm, win_w, win_h);
        }
        ActiveOverlay::CloseGuard {
            running_projects,
            running_scripts,
        } => {
            draw_close_guard_modal(ctx, *running_projects, *running_scripts, win_w, win_h);
        }
    }
}

fn draw_modal_shell(ctx: &mut DrawCtx<'_>, rect: Rect, title: &str, subtitle: &str) {
    ctx.painter.fill_rounded_rect(rect, 12.0, ctx.theme.panel);
    ctx.painter
        .stroke_rounded_rect(rect, 12.0, ctx.theme.border_strong, 1.2);
    // 吞掉模态框内部空白区域点击，防止穿透到半透明遮罩误关弹窗
    ctx.push_hit(rect, UiAction::Noop, HitCursor::Arrow);

    ctx.painter.draw_text(
        title,
        Rect::new(rect.x + 18.0, rect.y + 14.0, rect.w - 64.0, 22.0),
        FontStyle::Section,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        subtitle,
        Rect::new(rect.x + 18.0, rect.y + 36.0, rect.w - 64.0, 16.0),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_3,
    );
    ctx.button(
        Rect::new(rect.x + rect.w - 40.0, rect.y + 14.0, 26.0, 26.0),
        "×",
        BtnKind::Ghost,
        true,
        UiAction::CloseOverlay,
    );
    ctx.painter
        .draw_line(rect.x, rect.y + 58.0, rect.x + rect.w, rect.y + 58.0, ctx.theme.border, 1.0);
}

fn draw_command_palette(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    selected_idx: usize,
    win_w: f32,
    win_h: f32,
) {
    let w = 560.0f32.min(win_w - 40.0);
    let items = state.command_palette_items();
    let max_show = items.len().min(9);
    let h = 66.0 + (max_show.max(1) as f32) * 44.0 + 16.0;
    let r = Rect::new((win_w - w) * 0.5, (win_h * 0.14).max(48.0), w, h);

    ctx.painter.fill_rounded_rect(r, 12.0, ctx.theme.panel);
    ctx.painter
        .stroke_rounded_rect(r, 12.0, ctx.theme.accent, 1.3);
    ctx.push_hit(r, UiAction::Noop, HitCursor::Arrow);

    ctx.text_input(
        state,
        Rect::new(r.x + 14.0, r.y + 14.0, r.w - 28.0, 34.0),
        InputSlot::Palette,
        "输入指令、页面名称或项目名快速执行...（↑↓ 选行，Enter 执行，Esc 关闭）",
        false,
        true,
    );
    ctx.painter
        .draw_line(r.x, r.y + 56.0, r.x + r.w, r.y + 56.0, ctx.theme.border, 1.0);

    let mut y = r.y + 62.0;
    if items.is_empty() {
        ctx.painter.draw_text(
            "未匹配到相关指令",
            Rect::new(r.x + 16.0, y + 8.0, r.w - 32.0, 24.0),
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        for (idx, cmd) in items.into_iter().take(max_show).enumerate() {
            let rr = Rect::new(r.x + 8.0, y, r.w - 16.0, 40.0);
            let sel = idx == selected_idx;
            if sel {
                ctx.painter.fill_rounded_rect(rr, 7.0, ctx.theme.selected);
            } else if ctx.is_hovered(rr) {
                ctx.painter.fill_rounded_rect(rr, 7.0, ctx.theme.hover);
            }
            ctx.painter.draw_text(
                &cmd.title,
                Rect::new(rr.x + 12.0, rr.y + 4.0, rr.w - 92.0, 18.0),
                FontStyle::SmallMedium,
                TextAlign::Left,
                ctx.theme.text_1,
            );
            ctx.painter.draw_text(
                &cmd.subtitle,
                Rect::new(rr.x + 12.0, rr.y + 21.0, rr.w - 92.0, 15.0),
                FontStyle::Caption,
                TextAlign::Left,
                ctx.theme.text_3,
            );
            if !cmd.shortcut.is_empty() {
                ctx.badge(
                    Rect::new(rr.x + rr.w - 68.0, rr.y + 10.0, 58.0, 20.0),
                    &cmd.shortcut,
                    ctx.theme.subtle,
                    ctx.theme.text_2,
                );
            }
            ctx.push_hit(rr, UiAction::PaletteExecute(cmd.id), HitCursor::Hand);
            y += 44.0;
        }
    }
}

fn draw_port_detail_modal(
    ctx: &mut DrawCtx<'_>,
    detail: &pm_core::PortDetailVO,
    win_w: f32,
    win_h: f32,
) {
    let w = 720.0f32.min(win_w - 40.0);
    let h = 480.0f32.min(win_h - 60.0);
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        &format!("端口 :{} 深度诊断详情", detail.port),
        &format!(
            "连接数 {} · 关联进程 {} · 监听态 {}",
            detail.bindings.len(),
            detail.processes.len(),
            if detail.has_listener { "是" } else { "否" }
        ),
    );

    let mut y = r.y + 68.0;
    ctx.painter.draw_text(
        "关联进程列表",
        Rect::new(r.x + 18.0, y, 200.0, 20.0),
        FontStyle::SmallMedium,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    y += 24.0;

    for p in detail.processes.iter().take(4) {
        let pr = Rect::new(r.x + 18.0, y, r.w - 36.0, 62.0);
        ctx.painter.fill_rounded_rect(pr, 7.0, ctx.theme.subtle);
        ctx.painter.draw_text(
            &format!(
                "{}  (PID {})  ·  MEM {:.1}MB  ·  优先级 {}",
                p.name,
                p.pid,
                p.memory_mb.unwrap_or(0.0),
                p.priority
            ),
            Rect::new(pr.x + 10.0, pr.y + 6.0, pr.w - 110.0, 18.0),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &format!("路径: {}", p.exe),
            Rect::new(pr.x + 10.0, pr.y + 24.0, pr.w - 110.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.painter.draw_text(
            &format!("命令: {}", p.cmdline),
            Rect::new(pr.x + 10.0, pr.y + 41.0, pr.w - 110.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        if !p.is_protected {
            ctx.button(
                Rect::new(pr.x + pr.w - 86.0, pr.y + 18.0, 76.0, 26.0),
                "终止进程",
                BtnKind::Danger,
                true,
                UiAction::PortRequestKillPid(p.pid, p.name.clone()),
            );
        }
        y += 68.0;
    }

    y += 4.0;
    ctx.painter.draw_text(
        "套接字绑定明细",
        Rect::new(r.x + 18.0, y, 200.0, 20.0),
        FontStyle::SmallMedium,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    y += 24.0;

    for b in detail.bindings.iter().take(5) {
        if y + 24.0 > r.y + r.h - 52.0 {
            break;
        }
        let remote = b
            .remote_port
            .map(|rp| format!(" -> {}:{rp}", b.remote_ip))
            .unwrap_or_default();
        ctx.painter.draw_text(
            &format!(
                "[{}] {}:{} {}  [{}]  PID {}",
                b.protocol,
                b.local_ip,
                b.local_port,
                remote,
                b.status,
                b.pid.map(|p| p.to_string()).unwrap_or_else(|| "-".into())
            ),
            Rect::new(r.x + 18.0, y, r.w - 36.0, 22.0),
            FontStyle::SmallMono,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        y += 24.0;
    }

    // 底部按钮
    if detail.is_occupied {
        ctx.button(
            Rect::new(r.x + 18.0, r.y + r.h - 42.0, 124.0, 30.0),
            "一键释放该端口",
            BtnKind::Danger,
            true,
            UiAction::PortRequestKillPort(detail.port),
        );
    }
    ctx.button(
        Rect::new(r.x + r.w - 94.0, r.y + r.h - 42.0, 76.0, 30.0),
        "关闭",
        BtnKind::Primary,
        true,
        UiAction::CloseOverlay,
    );
}

fn draw_process_detail_modal(
    ctx: &mut DrawCtx<'_>,
    detail: &pm_core::ProcessDeepDetailVO,
    win_w: f32,
    win_h: f32,
) {
    let w = 740.0f32.min(win_w - 40.0);
    let h = 500.0f32.min(win_h - 50.0);
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        &format!("进程深度检查器 — {} (PID {})", detail.name, detail.pid),
        &format!(
            "PPID {} · CPU {:.1}% · 内存 {:.1} MB · 优先级 {} · 启动于 {}",
            detail.ppid, detail.cpu_percent, detail.memory_mb, detail.priority, detail.create_time
        ),
    );

    let mut y = r.y + 68.0;
    let kv_rows = [
        ("可执行文件", detail.exe.as_str()),
        ("启动命令行", detail.cmdline.as_str()),
        ("工作目录 (CWD)", detail.cwd.as_str()),
    ];
    for (k, v) in kv_rows {
        let box_r = Rect::new(r.x + 18.0, y, r.w - 36.0, 44.0);
        ctx.painter.fill_rounded_rect(box_r, 6.0, ctx.theme.subtle);
        ctx.painter.draw_text(
            k,
            Rect::new(box_r.x + 10.0, box_r.y + 4.0, 120.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        ctx.painter.draw_text(
            if v.is_empty() { "-" } else { v },
            Rect::new(box_r.x + 10.0, box_r.y + 21.0, box_r.w - 20.0, 18.0),
            FontStyle::SmallMono,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        y += 50.0;
    }

    ctx.painter.draw_text(
        &format!(
            "直接子进程 ({} 个)：{}   |   网络套接字 ({} 条)",
            detail.child_pids.len(),
            if detail.child_pids.is_empty() {
                "无".to_owned()
            } else {
                detail
                    .child_pids
                    .iter()
                    .take(10)
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            },
            detail.bindings.len()
        ),
        Rect::new(r.x + 18.0, y + 4.0, r.w - 36.0, 20.0),
        FontStyle::SmallMedium,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    y += 30.0;

    for b in detail.bindings.iter().take(6) {
        if y + 22.0 > r.y + r.h - 90.0 {
            break;
        }
        let remote = b
            .remote_port
            .map(|rp| format!(" -> {}:{rp}", b.remote_ip))
            .unwrap_or_default();
        ctx.painter.draw_text(
            &format!("[{}] {}:{} {}  ({})", b.protocol, b.local_ip, b.local_port, remote, b.status),
            Rect::new(r.x + 18.0, y, r.w - 36.0, 20.0),
            FontStyle::SmallMono,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        y += 22.0;
    }

    // 底部快捷控制条（调度优先级 / EcoQoS / 定位文件 / 终止进程树）
    let fy = r.y + r.h - 44.0;
    let mut lx = r.x + 18.0;
    if !detail.is_protected {
        for (prio, lbl) in [("high", "高"), ("normal", "正常"), ("below_normal", "较低"), ("idle", "低")] {
            ctx.tab_pill(
                Rect::new(lx, fy + 2.0, 46.0, 26.0),
                lbl,
                detail.priority == prio,
                UiAction::ProcSetPriority(detail.pid, detail.create_time_ns, prio.into()),
            );
            lx += 49.0;
        }
        lx += 6.0;
        ctx.button(
            Rect::new(lx, fy, 88.0, 30.0),
            if detail.efficiency_mode { "关闭效率" } else { "开启效率" },
            BtnKind::Secondary,
            true,
            UiAction::ProcToggleEco(detail.pid, detail.create_time_ns, !detail.efficiency_mode),
        );
        lx += 94.0;
        ctx.button(
            Rect::new(lx, fy, 92.0, 30.0),
            "结束进程树",
            BtnKind::Danger,
            true,
            UiAction::ProcKillPid(detail.pid, detail.name.clone()),
        );
    }
    if !detail.exe.is_empty() {
        ctx.button(
            Rect::new(r.x + r.w - 186.0, fy, 84.0, 30.0),
            "定位文件",
            BtnKind::Secondary,
            true,
            UiAction::ProcOpenExplorer(detail.exe.clone()),
        );
    }
    ctx.button(
        Rect::new(r.x + r.w - 94.0, fy, 76.0, 30.0),
        "关闭",
        BtnKind::Primary,
        true,
        UiAction::CloseOverlay,
    );
}

fn draw_kill_confirm_modal(
    ctx: &mut DrawCtx<'_>,
    kc: &pm_state::KillConfirmState,
    win_w: f32,
    win_h: f32,
) {
    let w = 480.0f32.min(win_w - 40.0);
    let h = if kc.is_port_mode { 306.0 } else { 268.0 };
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        if kc.is_port_mode {
            "确认释放端口"
        } else {
            "确认终止进程"
        },
        "请核对清理范围，系统关键进程与自身进程链受四重防误杀保护",
    );

    let box_r = Rect::new(r.x + 18.0, r.y + 70.0, r.w - 36.0, 46.0);
    ctx.painter.fill_rounded_rect(box_r, 7.0, ctx.theme.subtle);
    ctx.painter.draw_text(
        &kc.summary,
        Rect::new(box_r.x + 12.0, box_r.y, box_r.w - 24.0, box_r.h),
        FontStyle::BodyMedium,
        TextAlign::Left,
        ctx.theme.text_1,
    );

    let mut y = box_r.y + 58.0;
    ctx.checkbox(Rect::new(r.x + 18.0, y, 24.0, 26.0), kc.kill_tree, UiAction::KillToggleTree);
    ctx.painter.draw_text(
        "递归清理全部子孙进程树（防止热重载子进程残留）",
        Rect::new(r.x + 48.0, y, r.w - 66.0, 26.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    y += 34.0;

    ctx.checkbox(Rect::new(r.x + 18.0, y, 24.0, 26.0), kc.force, UiAction::KillToggleForce);
    ctx.painter.draw_text(
        "强制终止模式 (Force Kill)，立即释放端口句柄",
        Rect::new(r.x + 48.0, y, r.w - 66.0, 26.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    y += 34.0;

    if kc.is_port_mode {
        ctx.checkbox(
            Rect::new(r.x + 18.0, y, 24.0, 26.0),
            kc.listen_only,
            UiAction::KillToggleListenOnly,
        );
        ctx.painter.draw_text(
            "仅清理监听 / 绑定态服务端进程（避免误杀客户端连接）",
            Rect::new(r.x + 48.0, y, r.w - 66.0, 26.0),
            FontStyle::Small,
            TextAlign::Left,
            ctx.theme.text_1,
        );
    }

    ctx.button(
        Rect::new(r.x + r.w - 190.0, r.y + r.h - 42.0, 76.0, 30.0),
        "取消",
        BtnKind::Secondary,
        true,
        UiAction::CloseOverlay,
    );
    ctx.button(
        Rect::new(r.x + r.w - 106.0, r.y + r.h - 42.0, 88.0, 30.0),
        "确认终止",
        BtnKind::Danger,
        true,
        UiAction::KillConfirmExecute,
    );
}

fn draw_log_viewer_modal(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    lv: &pm_state::LogViewerState,
    win_w: f32,
    win_h: f32,
) {
    let w = (win_w - 64.0).clamp(640.0, 1020.0);
    let h = (win_h - 64.0).clamp(440.0, 680.0);
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        &format!("运行透视与实时日志 — {}", lv.title),
        &format!("状态: {} · 工作目录: {}", lv.state_label, lv.work_dir),
    );

    // 诊断条
    let diag_r = Rect::new(r.x + 16.0, r.y + 66.0, r.w - 32.0, 30.0);
    ctx.painter.fill_rounded_rect(diag_r, 6.0, ctx.theme.subtle);
    ctx.painter.draw_text(
        &format!("诊断：{}  |  命令/路径：{}", lv.diagnosis, lv.command_or_path),
        Rect::new(diag_r.x + 10.0, diag_r.y, diag_r.w - 20.0, diag_r.h),
        FontStyle::Caption,
        TextAlign::Left,
        ctx.theme.text_2,
    );

    // 日志过滤条
    let bar_y = r.y + 104.0;
    ctx.text_input(
        state,
        Rect::new(r.x + 16.0, bar_y, 240.0, 26.0),
        InputSlot::LogFilter,
        "筛选日志行 (如 ERROR / started)...",
        false,
        true,
    );
    ctx.button(
        Rect::new(r.x + 266.0, bar_y, 92.0, 26.0),
        if lv.auto_scroll {
            "自动滚底 ✓"
        } else {
            "锁定位置"
        },
        BtnKind::Secondary,
        true,
        UiAction::LogToggleAutoScroll,
    );
    ctx.button(
        Rect::new(r.x + r.w - 178.0, bar_y, 76.0, 26.0),
        "复制日志",
        BtnKind::Secondary,
        true,
        UiAction::LogCopy,
    );
    ctx.button(
        Rect::new(r.x + r.w - 94.0, bar_y, 78.0, 26.0),
        "清空日志",
        BtnKind::Ghost,
        true,
        UiAction::LogClear,
    );

    // 终端输出区域
    let term_r = Rect::new(r.x + 16.0, r.y + 138.0, r.w - 32.0, r.h - 190.0);
    ctx.painter.fill_rounded_rect(term_r, 8.0, ctx.theme.sky_top);
    ctx.painter
        .stroke_rounded_rect(term_r, 8.0, ctx.theme.border, 1.0);

    let kw = state.log_filter_text.trim().to_ascii_lowercase();
    let lines: Vec<&String> = lv
        .log
        .lines
        .iter()
        .filter(|l| kw.is_empty() || l.to_ascii_lowercase().contains(&kw))
        .collect();

    ctx.painter.push_clip(term_r);
    if lines.is_empty() {
        let hint = if lv.log.hint.is_empty() {
            "暂无控制台输出日志"
        } else {
            lv.log.hint.as_str()
        };
        ctx.painter.draw_text(
            hint,
            term_r,
            FontStyle::Small,
            TextAlign::Center,
            ctx.theme.text_3,
        );
    } else {
        let line_h = 18.0;
        let total_h = lines.len() as f32 * line_h + 16.0;
        let effective_scroll = if lv.auto_scroll {
            (total_h - term_r.h).max(0.0)
        } else {
            lv.scroll_y.clamp(0.0, (total_h - term_r.h).max(0.0))
        };
        let first_idx = (effective_scroll / line_h).floor() as usize;
        let vis_count = (term_r.h / line_h).ceil() as usize + 2;
        for (i, line) in lines
            .iter()
            .enumerate()
            .skip(first_idx)
            .take(vis_count)
        {
            let ly = term_r.y + 8.0 + (i as f32) * line_h - effective_scroll;
            let low = line.to_ascii_lowercase();
            let col = if low.contains("error") || low.contains("exception") || low.contains("fatal")
            {
                ctx.theme.danger
            } else if low.contains("warn") {
                ctx.theme.amber
            } else if line.starts_with('[') && line.contains(">>>") {
                ctx.theme.accent
            } else if low.contains("http://") || low.contains("https://") {
                ctx.theme.success
            } else {
                ctx.theme.text_2
            };
            ctx.painter.draw_text(
                line,
                Rect::new(term_r.x + 10.0, ly, term_r.w - 24.0, line_h),
                FontStyle::SmallMono,
                TextAlign::Left,
                col,
            );
        }
        ctx.draw_scrollbar(term_r, total_h, effective_scroll);
    }
    ctx.painter.pop_clip();

    // 底部启停操控按钮
    let fy = r.y + r.h - 42.0;
    let id = lv.item_id.clone();
    if lv.is_project {
        ctx.button(Rect::new(r.x + 16.0, fy, 74.0, 30.0), "启动", BtnKind::Primary, true, UiAction::ProjStart(id.clone()));
        ctx.button(Rect::new(r.x + 96.0, fy, 74.0, 30.0), "重启", BtnKind::Secondary, true, UiAction::ProjRestart(id.clone()));
        ctx.button(Rect::new(r.x + 176.0, fy, 74.0, 30.0), "停止", BtnKind::Danger, true, UiAction::ProjStop(id));
    } else {
        ctx.button(Rect::new(r.x + 16.0, fy, 74.0, 30.0), "启动", BtnKind::Primary, true, UiAction::ScriptStart(id.clone()));
        ctx.button(Rect::new(r.x + 96.0, fy, 74.0, 30.0), "重启", BtnKind::Secondary, true, UiAction::ScriptRestart(id.clone()));
        ctx.button(Rect::new(r.x + 176.0, fy, 74.0, 30.0), "停止", BtnKind::Danger, true, UiAction::ScriptStop(id));
    }
    ctx.button(
        Rect::new(r.x + r.w - 94.0, fy, 78.0, 30.0),
        "关闭",
        BtnKind::Secondary,
        true,
        UiAction::CloseOverlay,
    );
}

fn draw_candidates_modal(
    ctx: &mut DrawCtx<'_>,
    pc: &pm_state::ProjectCandidatesState,
    win_w: f32,
    win_h: f32,
) {
    let w = 680.0f32.min(win_w - 40.0);
    let h = 480.0f32.min(win_h - 60.0);
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        &format!("识别到 {} 个可运行项目/子模块", pc.candidates.len()),
        &pc.selected_dir,
    );

    ctx.button(
        Rect::new(r.x + 18.0, r.y + 66.0, 64.0, 26.0),
        "全选",
        BtnKind::Secondary,
        true,
        UiAction::CandidatesSelectAll,
    );
    ctx.button(
        Rect::new(r.x + 88.0, r.y + 66.0, 64.0, 26.0),
        "清空",
        BtnKind::Ghost,
        true,
        UiAction::CandidatesSelectNone,
    );

    let mut y = r.y + 100.0;
    for (idx, c) in pc.candidates.iter().enumerate() {
        if y + 48.0 > r.y + r.h - 52.0 {
            break;
        }
        let rr = Rect::new(r.x + 18.0, y, r.w - 36.0, 44.0);
        if ctx.is_hovered(rr) {
            ctx.painter.fill_rounded_rect(rr, 6.0, ctx.theme.hover);
        }
        let chk = pc.checked.get(idx).copied().unwrap_or(false);
        ctx.checkbox(
            Rect::new(rr.x + 6.0, rr.y + 10.0, 24.0, 24.0),
            chk,
            UiAction::CandidatesToggle(idx),
        );
        ctx.painter.draw_text(
            &format!("{}  [{}]", c.name, c.framework),
            Rect::new(rr.x + 36.0, rr.y + 4.0, rr.w - 48.0, 18.0),
            FontStyle::SmallMedium,
            TextAlign::Left,
            ctx.theme.text_1,
        );
        ctx.painter.draw_text(
            &format!("命令: {}  |  目录: {}", c.default_command, c.work_dir),
            Rect::new(rr.x + 36.0, rr.y + 23.0, rr.w - 48.0, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_3,
        );
        y += 48.0;
    }

    let sel_n = pc.checked.iter().filter(|&&b| b).count();
    ctx.painter.draw_text(
        &format!("已勾选 {sel_n} 项"),
        Rect::new(r.x + 18.0, r.y + r.h - 42.0, 140.0, 30.0),
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_2,
    );
    ctx.button(
        Rect::new(r.x + r.w - 208.0, r.y + r.h - 42.0, 76.0, 30.0),
        "取消",
        BtnKind::Secondary,
        true,
        UiAction::CloseOverlay,
    );
    ctx.button(
        Rect::new(r.x + r.w - 124.0, r.y + r.h - 42.0, 106.0, 30.0),
        "导入选中项目",
        BtnKind::Primary,
        sel_n > 0,
        UiAction::CandidatesImport,
    );
}

fn draw_project_form_modal(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    pf: &pm_state::ProjectFormState,
    win_w: f32,
    win_h: f32,
) {
    let w = 680.0f32.min(win_w - 40.0);
    let h = 524.0f32.min(win_h - 40.0);
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        if pf.id.is_empty() {
            "手动添加前后端项目"
        } else {
            "编辑项目配置"
        },
        "填写目录后可点「自动识别」自动填充框架、包管理器与启动命令",
    );

    let mut y = r.y + 68.0;
    let lw = r.w - 36.0;
    let half = (lw - 12.0) * 0.5;

    // 0: 工作目录 + 自动识别
    ctx.painter.draw_text("项目工作目录 *", Rect::new(r.x + 18.0, y, 160.0, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw - 96.0, 28.0), InputSlot::FormField0, r"例如 D:\work\my-app", false, false);
    ctx.button(Rect::new(r.x + 18.0 + lw - 90.0, y + 18.0, 90.0, 28.0), "自动识别", BtnKind::Secondary, true, UiAction::FormAutoDetectDir);
    y += 54.0;

    // 1: 名称 + 分类切换
    ctx.painter.draw_text("项目名称", Rect::new(r.x + 18.0, y, half, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, half, 28.0), InputSlot::FormField1, "留空默认取文件夹名", false, false);
    ctx.painter.draw_text("归属类别", Rect::new(r.x + 30.0 + half, y, half, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.tab_pill(Rect::new(r.x + 30.0 + half, y + 18.0, 90.0, 28.0), "前端工程", pf.category == "frontend", UiAction::FormSetProjCategory("frontend".into()));
    ctx.tab_pill(Rect::new(r.x + 126.0 + half, y + 18.0, 90.0, 28.0), "后端服务", pf.category != "frontend", UiAction::FormSetProjCategory("backend".into()));
    y += 54.0;

    // 2: 启动命令
    ctx.painter.draw_text("启动命令 *", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw, 28.0), InputSlot::FormField2, "如 pnpm run dev / mvn spring-boot:run / cargo run / python main.py / go run .", false, false);
    y += 54.0;

    // 3 & 4: 预期端口 + 指定 JAVA_HOME
    ctx.painter.draw_text("预期端口（逗号分隔）", Rect::new(r.x + 18.0, y, half, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, half, 28.0), InputSlot::FormField3, "如 5173 或 8080", false, false);
    ctx.painter.draw_text("指定 JAVA_HOME（留空自动匹配）", Rect::new(r.x + 30.0 + half, y, half, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 30.0 + half, y + 18.0, half, 28.0), InputSlot::FormField4, "仅 Java 项目需要", false, false);
    y += 54.0;

    // 5 & 6: Spring Profile + JVM Args
    ctx.painter.draw_text("Spring Profile（Java 秒开注入）", Rect::new(r.x + 18.0, y, half, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, half, 28.0), InputSlot::FormField5, "如 dev / local", false, false);
    ctx.painter.draw_text("JVM 参数（点击预设快捷填入）", Rect::new(r.x + 30.0 + half, y, half, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 30.0 + half, y + 18.0, half, 28.0), InputSlot::FormField6, "如 -Xms256m -Xmx512m", false, false);
    y += 50.0;
    ctx.button(Rect::new(r.x + 30.0 + half, y, 76.0, 22.0), "256M/512M", BtnKind::Ghost, true, UiAction::FormSetJvmPreset("-Xms256m -Xmx512m".into()));
    ctx.button(Rect::new(r.x + 110.0 + half, y, 76.0, 22.0), "512M/1G", BtnKind::Ghost, true, UiAction::FormSetJvmPreset("-Xms512m -Xmx1024m".into()));
    ctx.button(Rect::new(r.x + 190.0 + half, y, 76.0, 22.0), "1G/2G", BtnKind::Ghost, true, UiAction::FormSetJvmPreset("-Xms1024m -Xmx2048m".into()));
    y += 28.0;

    // 7: 自定义环境变量
    ctx.painter.draw_text("自定义环境变量（KEY=VALUE，多个用分号或换行分隔）", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw, 28.0), InputSlot::FormField7, "例如 SPRING_PROFILES_ACTIVE=local", false, false);

    ctx.button(Rect::new(r.x + r.w - 190.0, r.y + r.h - 42.0, 76.0, 30.0), "取消", BtnKind::Secondary, true, UiAction::CloseOverlay);
    ctx.button(Rect::new(r.x + r.w - 106.0, r.y + r.h - 42.0, 88.0, 30.0), "保存项目", BtnKind::Primary, true, UiAction::FormSaveProject);
}

fn draw_script_form_modal(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    sf: &pm_state::ScriptFormState,
    win_w: f32,
    win_h: f32,
) {
    let w = 560.0f32.min(win_w - 40.0);
    let h = 456.0;
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        if sf.id.is_empty() {
            "添加托管脚本"
        } else {
            "编辑托管脚本"
        },
        "支持 .bat / .cmd / .lnk 快捷方式，支持自启动与前端地址快速打开",
    );

    let mut y = r.y + 68.0;
    let lw = r.w - 36.0;
    ctx.painter.draw_text("脚本或快捷方式完整路径 *", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw - 80.0, 28.0), InputSlot::FormField0, r"例如 D:\bat\start-redis.bat", false, false);
    ctx.button(Rect::new(r.x + 18.0 + lw - 74.0, y + 18.0, 74.0, 28.0), "浏览...", BtnKind::Secondary, true, UiAction::FormBrowseScriptPath);
    y += 56.0;

    ctx.painter.draw_text("显示名称（留空自动取文件名）", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw, 28.0), InputSlot::FormField1, "如 Redis 缓存服务", false, false);
    y += 56.0;

    ctx.painter.draw_text("自定义预期监听端口（可选，逗号分隔）", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw, 28.0), InputSlot::FormField2, "留空则自动推断，如 8848, 9848", false, false);
    y += 56.0;

    ctx.painter.draw_text("前端访问地址（可选，多个逗号分隔；留空自动识别）", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw, 28.0), InputSlot::FormField4, "例如 http://127.0.0.1:8009/", false, false);
    y += 56.0;

    ctx.painter.draw_text("备注说明（可选）", Rect::new(r.x + 18.0, y, lw, 16.0), FontStyle::Caption, TextAlign::Left, ctx.theme.text_2);
    ctx.text_input(state, Rect::new(r.x + 18.0, y + 18.0, lw, 28.0), InputSlot::FormField3, "本地微服务调试依赖", false, false);
    y += 56.0;

    ctx.checkbox(
        Rect::new(r.x + 18.0, y, 22.0, 24.0),
        sf.auto_start,
        UiAction::FormToggleScriptAutoStart,
    );
    let lbl_r = Rect::new(r.x + 44.0, y, lw - 28.0, 24.0);
    ctx.painter.draw_text(
        "随软件启动自动在后台静默运行（自启动模式）",
        lbl_r,
        FontStyle::Small,
        TextAlign::Left,
        ctx.theme.text_1,
    );
    ctx.push_hit(
        lbl_r,
        UiAction::FormToggleScriptAutoStart,
        crate::action::HitCursor::Hand,
    );

    ctx.button(Rect::new(r.x + r.w - 190.0, r.y + r.h - 42.0, 76.0, 30.0), "取消", BtnKind::Secondary, true, UiAction::CloseOverlay);
    ctx.button(Rect::new(r.x + r.w - 106.0, r.y + r.h - 42.0, 88.0, 30.0), "保存脚本", BtnKind::Primary, true, UiAction::FormSaveScript);
}

fn draw_close_guard_modal(
    ctx: &mut DrawCtx<'_>,
    running_projects: usize,
    running_scripts: usize,
    win_w: f32,
    win_h: f32,
) {
    let w = 460.0f32.min(win_w - 40.0);
    let h = 290.0;
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        "检测到后台仍有托管运行中的开发服务",
        "直接退出软件将自动终止所有 JobObject 托管进程，请选择处理方式",
    );

    let box_r = Rect::new(r.x + 18.0, r.y + 68.0, r.w - 36.0, 36.0);
    ctx.painter.fill_rounded_rect(box_r, 7.0, ctx.theme.amber_soft);
    ctx.painter.draw_text(
        &format!("当前托管中：项目 {running_projects} 个 · 脚本 {running_scripts} 个"),
        box_r,
        FontStyle::SmallMedium,
        TextAlign::Center,
        ctx.theme.amber,
    );

    ctx.button(
        Rect::new(r.x + 18.0, r.y + 116.0, r.w - 36.0, 34.0),
        "静默隐藏至系统托盘继续运行（Ctrl+Alt+P 秒唤醒）",
        BtnKind::Primary,
        true,
        UiAction::CloseGuardHideBg,
    );
    ctx.button(
        Rect::new(r.x + 18.0, r.y + 158.0, r.w - 36.0, 34.0),
        "最小化至任务栏继续运行",
        BtnKind::Secondary,
        true,
        UiAction::CloseGuardMinimize,
    );
    ctx.button(
        Rect::new(r.x + 18.0, r.y + 200.0, r.w - 36.0, 34.0),
        "停止全部托管服务并退出软件",
        BtnKind::Danger,
        true,
        UiAction::CloseGuardQuitAll,
    );
    ctx.button(
        Rect::new(r.x + r.w - 94.0, r.y + r.h - 40.0, 76.0, 28.0),
        "取消",
        BtnKind::Ghost,
        true,
        UiAction::CloseOverlay,
    );
}

fn draw_reboot_modal(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    rm: &pm_state::RebootModalState,
    win_w: f32,
    win_h: f32,
) {
    use pm_core::sys_reboot::{
        format_countdown_hms, format_target_datetime_now, parse_hhmm, preview_countdown_target,
        preview_daily_target,
    };
    use pm_state::RebootMode;

    let active_rem = state.reboot_remaining_secs();
    let w = 520.0f32.min(win_w - 40.0);
    let h = if active_rem.is_some() { 438.0 } else { 386.0 };
    let r = Rect::new((win_w - w) * 0.5, (win_h - h) * 0.5, w, h);
    draw_modal_shell(
        ctx,
        r,
        "本机定时重启设置",
        "支持间隔倒计时与每天定点循环，触发前先优雅关闭托管服务并保留 15 秒系统缓冲",
    );

    let mut y = r.y + 68.0;
    let lw = r.w - 36.0;

    // 若当前已有生效中的定时重启计划，顶部展示醒目状态横幅与一键取消按钮
    if let Some(rem) = active_rem {
        let urgent = rem <= 60;
        let box_r = Rect::new(r.x + 18.0, y, lw, 40.0);
        ctx.painter.fill_rounded_rect(
            box_r,
            7.0,
            if urgent {
                ctx.theme.danger_soft
            } else {
                ctx.theme.amber_soft
            },
        );
        ctx.painter.stroke_rounded_rect(
            box_r,
            7.0,
            if urgent {
                ctx.theme.danger
            } else {
                ctx.theme.amber
            },
            1.0,
        );
        let mode_tag = if state.reboot_mode == RebootMode::Daily {
            format!("每天 {}", state.reboot_daily_time)
        } else {
            "单次倒计时".to_owned()
        };
        let target_lbl = format_target_datetime_now(state.reboot_target_epoch);
        ctx.painter.draw_text(
            &format!(
                "已启用 [{mode_tag}] · 剩余 {}（预计 {target_lbl}）",
                format_countdown_hms(rem)
            ),
            Rect::new(box_r.x + 12.0, box_r.y, box_r.w - 110.0, box_r.h),
            FontStyle::SmallMedium,
            TextAlign::Left,
            if urgent {
                ctx.theme.danger
            } else {
                ctx.theme.amber
            },
        );
        ctx.button(
            Rect::new(box_r.x + box_r.w - 88.0, box_r.y + 7.0, 78.0, 26.0),
            "取消计划",
            BtnKind::Danger,
            true,
            UiAction::RebootCancelSchedule,
        );
        y += 52.0;
    }

    // 模式切换栏：倒计时 / 每天定点
    let is_daily = rm.mode == RebootMode::Daily;
    let half = (lw - 8.0) * 0.5;
    ctx.tab_pill(
        Rect::new(r.x + 18.0, y, half, 30.0),
        "倒计时 / 固定间隔重启",
        !is_daily,
        UiAction::RebootModalSetMode(false),
    );
    ctx.tab_pill(
        Rect::new(r.x + 18.0 + half + 8.0, y, half, 30.0),
        "每天定点循环重启",
        is_daily,
        UiAction::RebootModalSetMode(true),
    );
    y += 42.0;

    if !is_daily {
        ctx.painter.draw_text(
            "快捷预设间隔",
            Rect::new(r.x + 18.0, y, lw, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        y += 20.0;
        let presets: &[(u32, &str)] = &[
            (15, "15 分钟"),
            (30, "30 分钟"),
            (60, "1 小时"),
            (120, "2 小时"),
            (240, "4 小时"),
            (360, "6 小时"),
            (720, "12 小时"),
            (1440, "24 小时"),
        ];
        let cur_min: u32 = rm.minutes_text.trim().parse().unwrap_or(0);
        let pw = (lw - 18.0) / 4.0;
        for (idx, &(mins, lbl)) in presets.iter().enumerate() {
            let col = (idx % 4) as f32;
            let row = (idx / 4) as f32;
            let pr = Rect::new(r.x + 18.0 + col * (pw + 6.0), y + row * 32.0, pw, 26.0);
            ctx.tab_pill(
                pr,
                lbl,
                cur_min == mins,
                UiAction::RebootModalPresetMinutes(mins),
            );
        }
        y += 72.0;

        ctx.painter.draw_text(
            "自定义倒计时（单位：分钟，范围 1 ~ 10080）",
            Rect::new(r.x + 18.0, y, lw, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.text_input(
            state,
            Rect::new(r.x + 18.0, y + 20.0, lw, 30.0),
            InputSlot::FormField0,
            "例如输入 60 表示 1 小时后重启",
            false,
            false,
        );
        y += 58.0;

        let (preview, prev_col) = match rm.minutes_text.trim().parse::<u32>() {
            Ok(m) if (1..=10_080).contains(&m) => (
                format!(
                    "预计触发时间：{}（{} 后重启电脑，仅执行一次）",
                    preview_countdown_target(m),
                    format_countdown_hms((m as i64) * 60)
                ),
                ctx.theme.text_2,
            ),
            _ => (
                "请输入 1 ~ 10080 之间的整数分钟数".to_owned(),
                ctx.theme.danger,
            ),
        };
        ctx.painter.draw_text(
            &preview,
            Rect::new(r.x + 18.0, y, lw, 20.0),
            FontStyle::Caption,
            TextAlign::Left,
            prev_col,
        );
    } else {
        ctx.painter.draw_text(
            "常用夜间定点（点击快填）",
            Rect::new(r.x + 18.0, y, lw, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        y += 20.0;
        let presets = ["03:00", "04:00", "05:00", "06:00", "23:30"];
        let pw = (lw - 24.0) / 5.0;
        for (idx, &t) in presets.iter().enumerate() {
            let pr = Rect::new(r.x + 18.0 + (idx as f32) * (pw + 6.0), y, pw, 28.0);
            ctx.tab_pill(
                pr,
                t,
                rm.daily_time_text.trim() == t,
                UiAction::RebootModalPresetDaily(t.to_owned()),
            );
        }
        y += 42.0;

        ctx.painter.draw_text(
            "每天重启时间点（24 小时制 HH:MM，重启自启后长期循环生效）",
            Rect::new(r.x + 18.0, y, lw, 16.0),
            FontStyle::Caption,
            TextAlign::Left,
            ctx.theme.text_2,
        );
        ctx.text_input(
            state,
            Rect::new(r.x + 18.0, y + 20.0, lw, 30.0),
            InputSlot::FormField1,
            "例如 04:00 或 03:30",
            false,
            false,
        );
        y += 60.0;

        let (preview, prev_col) = match parse_hhmm(&rm.daily_time_text) {
            Some((hh, mm)) => {
                let (target_lbl, rem) =
                    preview_daily_target(hh, mm, state.telemetry.host.uptime_seconds);
                (
                    format!(
                        "下次预计重启：{target_lbl}（距今 {} · 已内置防循环重启保护）",
                        format_countdown_hms(rem)
                    ),
                    ctx.theme.text_2,
                )
            }
            None => (
                "请输入合法的 24 小时制时间，例如 04:00 或 23:30".to_owned(),
                ctx.theme.danger,
            ),
        };
        ctx.painter.draw_text(
            &preview,
            Rect::new(r.x + 18.0, y, lw, 20.0),
            FontStyle::Caption,
            TextAlign::Left,
            prev_col,
        );
    }

    ctx.button(
        Rect::new(r.x + r.w - 208.0, r.y + r.h - 44.0, 76.0, 30.0),
        "关闭",
        BtnKind::Secondary,
        true,
        UiAction::CloseOverlay,
    );
    ctx.button(
        Rect::new(r.x + r.w - 124.0, r.y + r.h - 44.0, 106.0, 30.0),
        "启用定时重启",
        BtnKind::Primary,
        true,
        UiAction::RebootConfirmSchedule,
    );
}

// ==================== Direct2D 自绘弹出菜单（端口右键 / 托盘菜单共用） ====================

#[derive(Debug, Clone)]
pub struct MenuEntry {
    pub label: String,
    pub danger: bool,
    pub separator_before: bool,
    pub enabled: bool,
}

impl MenuEntry {
    pub fn item(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            danger: false,
            separator_before: false,
            enabled: true,
        }
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn sep(mut self) -> Self {
        self.separator_before = true;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }
}

pub fn measure_popup_menu_height(entries: &[MenuEntry]) -> f32 {
    let mut h = 12.0;
    for e in entries {
        if e.separator_before {
            h += 9.0;
        }
        h += 30.0;
    }
    h
}

pub fn hit_test_popup_menu(entries: &[MenuEntry], lx: f32, ly: f32, width: f32) -> Option<usize> {
    if lx < 4.0 || lx > width - 4.0 {
        return None;
    }
    let mut y = 6.0;
    for (idx, e) in entries.iter().enumerate() {
        if e.separator_before {
            y += 9.0;
        }
        if ly >= y && ly < y + 30.0 {
            return e.enabled.then_some(idx);
        }
        y += 30.0;
    }
    None
}

pub fn draw_popup_menu_surface(
    painter: &Painter,
    theme: &Theme,
    entries: &[MenuEntry],
    width: f32,
    height: f32,
    hover: Option<(f32, f32)>,
) {
    let full = Rect::new(0.0, 0.0, width, height);
    painter.clear(theme.panel);
    painter.stroke_rounded_rect(full, 8.0, theme.border_strong, 1.2);

    let mut y = 6.0;
    for e in entries {
        if e.separator_before {
            painter.draw_line(10.0, y + 4.0, width - 10.0, y + 4.0, theme.border, 1.0);
            y += 9.0;
        }
        let rr = Rect::new(6.0, y, width - 12.0, 28.0);
        let hovered = e.enabled && hover.is_some_and(|(hx, hy)| rr.contains(hx, hy));
        if hovered {
            painter.fill_rounded_rect(
                rr,
                5.0,
                if e.danger {
                    theme.danger_soft
                } else {
                    theme.hover
                },
            );
        }
        let fg = if !e.enabled {
            theme.text_3
        } else if e.danger {
            theme.danger
        } else {
            theme.text_1
        };
        painter.draw_text(
            &e.label,
            Rect::new(rr.x + 10.0, rr.y, rr.w - 20.0, rr.h),
            FontStyle::Small,
            TextAlign::Left,
            fg,
        );
        y += 30.0;
    }
}
