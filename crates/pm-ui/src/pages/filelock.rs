use pm_state::{AppState, InputSlot};

use crate::action::{Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, TextAlign};
use crate::widgets::{BtnKind, DrawCtx};

/// 渲染文件与目录占用解锁页（RestartManager + 进程镜像/CWD 双轨诊断，支持直接拖入窗口）
pub fn draw_filelock_page(
    ctx: &mut DrawCtx<'_>,
    state: &AppState,
    area: Rect,
    scroll_y: f32,
) -> f32 {
    let mut y = area.y - scroll_y;

    // 顶部拖放与路径检测卡片（对标 Velt Hunter File 极简拖放区）
    let hero_r = Rect::new(area.x, y, area.w, 148.0);
    ctx.card(hero_r);

    ctx.painter.draw_icon(
        IconGlyph::Unlock,
        hero_r.x + hero_r.w * 0.5,
        hero_r.y + 28.0,
        20.0,
        ctx.theme.accent,
    );
    ctx.painter.draw_text(
        "把锁死的文件或文件夹直接拖进窗口，或粘贴路径立即排查",
        Rect::new(hero_r.x + 20.0, hero_r.y + 48.0, hero_r.w - 40.0, 22.0),
        FontStyle::BodyMedium,
        TextAlign::Center,
        ctx.theme.text_1,
    );
    ctx.painter.draw_text(
        "支持排查无法删除/覆盖的 .jar / .exe / node_modules / 日志文件，自动保护系统关键进程",
        Rect::new(hero_r.x + 20.0, hero_r.y + 70.0, hero_r.w - 40.0, 18.0),
        FontStyle::Caption,
        TextAlign::Center,
        ctx.theme.text_3,
    );

    let bar_y = hero_r.y + 100.0;
    let inp_w = (hero_r.w - 300.0).max(200.0);
    ctx.text_input(
        state,
        Rect::new(hero_r.x + 20.0, bar_y, inp_w, 30.0),
        InputSlot::FileLockPath,
        r"输入或粘贴完整路径，例如 D:\logs\app.log 或 D:\work\node_modules",
        false,
        false,
    );
    let mut bx = hero_r.x + 28.0 + inp_w;
    ctx.button(
        Rect::new(bx, bar_y, 76.0, 30.0),
        "选文件...",
        BtnKind::Secondary,
        true,
        UiAction::FileLockPickFile,
    );
    bx += 82.0;
    ctx.button(
        Rect::new(bx, bar_y, 76.0, 30.0),
        "选目录...",
        BtnKind::Secondary,
        true,
        UiAction::FileLockPickDir,
    );
    bx += 82.0;
    ctx.button(
        Rect::new(bx, bar_y, 92.0, 30.0),
        if state.filelock_busy { "检测中..." } else { "检测占用" },
        BtnKind::Primary,
        !state.filelock_busy,
        UiAction::FileLockInspect,
    );

    y += 162.0;

    if let Some(ref res) = state.filelock_result {
        let sum_h = 60.0 + (res.processes.len().max(1) as f32) * 58.0 + 18.0;
        let sr = Rect::new(area.x, y, area.w, sum_h);
        ctx.card(sr);

        let kind_lbl = if res.is_dir { "文件夹" } else { "文件" };
        ctx.painter.draw_text(
            &format!(
                "检测目标 ({kind_lbl})：{}  ·  扫描 {} 文件，发现 {} 个占用进程（可安全解锁 {} 个）",
                res.target_path, res.scanned_files, res.locked_count, res.killable_count
            ),
            Rect::new(sr.x + 14.0, sr.y + 14.0, sr.w - 300.0, 26.0),
            FontStyle::BodyMedium,
            TextAlign::Left,
            if res.locked_count > 0 {
                ctx.theme.amber
            } else {
                ctx.theme.success
            },
        );

        let mut rx = sr.x + sr.w - 14.0;
        if res.killable_count > 0 {
            rx -= 154.0;
            ctx.button(
                Rect::new(rx, sr.y + 13.0, 152.0, 28.0),
                "一键终止占用并解锁",
                BtnKind::Danger,
                true,
                UiAction::FileLockUnlockAll,
            );
            rx -= 8.0;
        }
        rx -= 114.0;
        ctx.button(
            Rect::new(rx, sr.y + 13.0, 110.0, 28.0),
            "在资源管理器查看",
            BtnKind::Secondary,
            true,
            UiAction::FileLockOpenExplorer,
        );

        let mut py = sr.y + 52.0;
        ctx.painter
            .draw_line(sr.x, py, sr.x + sr.w, py, ctx.theme.border, 1.0);
        py += 8.0;

        if res.processes.is_empty() {
            ctx.painter.draw_text(
                "未发现任何用户态进程占用该路径，可直接删除或覆盖。",
                Rect::new(sr.x + 20.0, py + 12.0, sr.w - 40.0, 24.0),
                FontStyle::Body,
                TextAlign::Center,
                ctx.theme.success,
            );
        } else {
            for proc_item in &res.processes {
                let pr = Rect::new(sr.x + 10.0, py, sr.w - 20.0, 52.0);
                if ctx.is_hovered(pr) {
                    ctx.painter.fill_rounded_rect(pr, 7.0, ctx.theme.hover);
                }
                ctx.badge(
                    Rect::new(pr.x + 8.0, pr.y + 15.0, 74.0, 20.0),
                    &format!("PID {}", proc_item.pid),
                    ctx.theme.subtle,
                    ctx.theme.text_1,
                );
                ctx.painter.draw_text(
                    &format!("{}  ·  {}", proc_item.name, proc_item.app_type),
                    Rect::new(pr.x + 90.0, pr.y + 6.0, pr.w - 260.0, 20.0),
                    FontStyle::BodyMedium,
                    TextAlign::Left,
                    ctx.theme.text_1,
                );
                let detail = if !proc_item.exe.is_empty() {
                    format!("{} · {}", proc_item.lock_reason, proc_item.exe)
                } else {
                    proc_item.lock_reason.clone()
                };
                ctx.painter.draw_text(
                    &detail,
                    Rect::new(pr.x + 90.0, pr.y + 27.0, pr.w - 260.0, 17.0),
                    FontStyle::Caption,
                    TextAlign::Left,
                    ctx.theme.text_3,
                );

                if proc_item.is_protected {
                    ctx.badge(
                        Rect::new(pr.x + pr.w - 118.0, pr.y + 15.0, 108.0, 22.0),
                        "系统受保护",
                        ctx.theme.amber_soft,
                        ctx.theme.amber,
                    );
                } else {
                    ctx.button(
                        Rect::new(pr.x + pr.w - 94.0, pr.y + 13.0, 84.0, 26.0),
                        "终止释放",
                        BtnKind::Danger,
                        true,
                        UiAction::FileLockKillPid(proc_item.pid, proc_item.name.clone()),
                    );
                }
                py += 58.0;
            }
        }
        return (y - (area.y - scroll_y)) + sum_h + 24.0;
    }

    (y - (area.y - scroll_y)) + 24.0
}
