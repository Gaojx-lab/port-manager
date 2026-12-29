//! 高 DPI 桌面悬浮胶囊（Floating Pill）Direct2D 渲染器（对标 Velt Compact Pill）。

use pm_state::{ThemeId, ThemeMode};

use crate::action::Rect;
use crate::painter::{FontStyle, Painter, TextAlign};
use crate::theme::Theme;

#[derive(Debug, Clone, Copy, Default)]
pub struct PillSnapshot {
    pub cpu_percent: f64,
    pub mem_percent: f64,
    pub managed_services: usize,
    pub listening_ports: usize,
}

pub fn draw_floating_pill(
    painter: &Painter,
    theme_id: ThemeId,
    theme_mode: ThemeMode,
    snap: PillSnapshot,
    w: f32,
    h: f32,
) {
    let theme = Theme::resolve(theme_id, theme_mode);
    painter.clear(theme.panel);
    let r = Rect::new(0.5, 0.5, (w - 1.0).max(1.0), (h - 1.0).max(1.0));
    painter.fill_rounded_rect(r, h * 0.5, theme.panel);
    painter.stroke_rounded_rect(r, h * 0.5, theme.border_strong, 1.2);

    // 品牌呼吸点
    let dot_col = if snap.managed_services > 0 {
        theme.success
    } else {
        theme.accent
    };
    painter.fill_circle(16.0, h * 0.5, 4.5, dot_col);

    // CPU
    painter.draw_text(
        &format!("CPU {:>2.0}%", snap.cpu_percent),
        Rect::new(26.0, 0.0, 64.0, h),
        FontStyle::SmallMono,
        TextAlign::Left,
        theme.cpu_line,
    );
    painter.draw_line(92.0, 10.0, 92.0, h - 10.0, theme.border, 1.0);

    // 内存
    painter.draw_text(
        &format!("MEM {:>2.0}%", snap.mem_percent),
        Rect::new(98.0, 0.0, 68.0, h),
        FontStyle::SmallMono,
        TextAlign::Left,
        theme.mem_line,
    );
    painter.draw_line(168.0, 10.0, 168.0, h - 10.0, theme.border, 1.0);

    // 托管服务数 / 监听端口
    let right_lbl = if snap.managed_services > 0 {
        format!("服务 {}", snap.managed_services)
    } else {
        format!("端口 {}", snap.listening_ports)
    };
    painter.draw_text(
        &right_lbl,
        Rect::new(174.0, 0.0, (w - 184.0).max(40.0), h),
        FontStyle::SmallMedium,
        TextAlign::Center,
        theme.text_1,
    );
}
