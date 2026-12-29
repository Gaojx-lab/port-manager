//! `pm-ui`: 基于 Direct2D / DirectWrite 的原生自绘 UI 层（三套像素级主题 × 浅/深模式、7 大工作台页面、全套浮层与桌面胶囊）。

pub mod action;
pub mod overlays;
pub mod pages;
pub mod painter;
pub mod pill_ui;
pub mod shell;
pub mod theme;
pub mod widgets;

use pm_state::{ActiveOverlay, AppState, NavTab};
use windows::Win32::Foundation::HWND;

pub use action::{HitCursor, HitRegion, Rect, UiAction};
pub use overlays::{
    MenuEntry, draw_popup_menu_surface, hit_test_popup_menu, measure_popup_menu_height,
};
pub use painter::Painter;
pub use pill_ui::{PillSnapshot, draw_floating_pill};
pub use theme::Theme;

use widgets::DrawCtx;

/// 顶层 Direct2D 渲染协调器（无业务状态，纯投影绘制 + 热区/滚动/IME 锚点管理）
pub struct PmUi {
    painter: Painter,
    hits: Vec<HitRegion>,
    caption_rects: Vec<Rect>,
    content_rect: Rect,
    scroll_y: [f32; NavTab::COUNT],
    last_content_h: [f32; NavTab::COUNT],
    hover: Option<(f32, f32)>,
    ime_anchor: Option<(f32, f32)>,
    caret_visible: bool,
}

impl PmUi {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            painter: Painter::new()?,
            hits: Vec::with_capacity(256),
            caption_rects: Vec::with_capacity(4),
            content_rect: Rect::default(),
            scroll_y: [0.0; NavTab::COUNT],
            last_content_h: [0.0; NavTab::COUNT],
            hover: None,
            ime_anchor: None,
            caret_visible: true,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.painter.resize(width, height);
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.painter.set_dpi(dpi);
    }

    pub fn set_hover(&mut self, pos: Option<(f32, f32)>) {
        self.hover = pos;
    }

    pub fn toggle_caret_blink(&mut self) {
        self.caret_visible = !self.caret_visible;
    }

    pub fn reset_caret_visible(&mut self) {
        self.caret_visible = true;
    }

    pub fn ime_anchor(&self) -> Option<(f32, f32)> {
        self.ime_anchor
    }

    pub fn reset_scroll(&mut self, tab: NavTab) {
        self.scroll_y[tab as usize] = 0.0;
    }

    pub fn scroll_page(&mut self, state: &mut AppState, delta_steps: f32) {
        if let ActiveOverlay::LogViewer(ref mut lv) = state.overlay {
            lv.auto_scroll = false;
            lv.scroll_y = (lv.scroll_y - delta_steps * 54.0).max(0.0);
            return;
        }
        let idx = state.active_tab as usize;
        let max_s = (self.last_content_h[idx] - self.content_rect.h).max(0.0);
        self.scroll_y[idx] = (self.scroll_y[idx] - delta_steps * 56.0).clamp(0.0, max_s);
    }

    pub fn is_caption_drag_area(&self, x: f32, y: f32) -> bool {
        if self.hits.iter().any(|h| h.rect.contains(x, y)) {
            return false;
        }
        self.caption_rects.iter().any(|r| r.contains(x, y))
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<UiAction> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| h.action.clone())
    }

    pub fn cursor_at(&self, x: f32, y: f32) -> HitCursor {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| h.cursor)
            .unwrap_or(HitCursor::Arrow)
    }

    pub fn paint(&mut self, hwnd: HWND, dpi: u32, state: &AppState) {
        if !self.painter.begin_frame(hwnd, dpi) {
            return;
        }

        let (win_w, win_h) = self.painter.logical_size();
        let theme = Theme::resolve(state.theme_id, state.theme_mode);
        self.hits.clear();
        self.caption_rects.clear();
        self.ime_anchor = None;

        let mut ctx = DrawCtx {
            painter: &self.painter,
            theme: &theme,
            hover: self.hover,
            hits: &mut self.hits,
            ime_anchor: &mut self.ime_anchor,
            caret_visible: self.caret_visible,
        };

        // 1. 窗口外壳（Paper 顶栏 / Fluent & Neutral 可折叠左侧栏 + 动态页头 + 底栏）
        let shell_layout = shell::draw_shell(&mut ctx, state, win_w, win_h);
        self.content_rect = shell_layout.content_rect;
        self.caption_rects = shell_layout.caption_rects;

        // 2. 裁剪区绘制当前激活页面
        let tab_idx = state.active_tab as usize;
        let area = self.content_rect;
        let scroll = self.scroll_y[tab_idx];
        ctx.painter.push_clip(area);
        let content_h = match state.active_tab {
            NavTab::Home => pages::home::draw_home_page(&mut ctx, state, area, scroll),
            NavTab::Projects => pages::projects::draw_projects_page(&mut ctx, state, area, scroll),
            NavTab::Scripts => pages::scripts::draw_scripts_page(&mut ctx, state, area, scroll),
            NavTab::Ports => pages::ports::draw_ports_page(&mut ctx, state, area, scroll),
            NavTab::Processes => {
                pages::processes::draw_processes_page(&mut ctx, state, area, scroll)
            }
            NavTab::Performance => {
                pages::performance::draw_performance_page(&mut ctx, state, area, scroll)
            }
            NavTab::Startup => pages::startup::draw_startup_page(&mut ctx, state, area, scroll),
            NavTab::Services => pages::services::draw_services_page(&mut ctx, state, area, scroll),
            NavTab::Memory => pages::memory::draw_memory_page(&mut ctx, state, area, scroll),
            NavTab::FileLock => pages::filelock::draw_filelock_page(&mut ctx, state, area, scroll),
            NavTab::Purity => pages::purity::draw_purity_page(&mut ctx, state, area, scroll),
            NavTab::Settings => pages::settings::draw_settings_page(&mut ctx, state, area, scroll),
        };
        ctx.draw_scrollbar(area, content_h, scroll);
        ctx.painter.pop_clip();

        self.last_content_h[tab_idx] = content_h;
        let max_scroll = (content_h - area.h).max(0.0);
        if self.scroll_y[tab_idx] > max_scroll {
            self.scroll_y[tab_idx] = max_scroll;
        }

        // 3. 模态框与命令面板浮层
        overlays::draw_active_overlay(&mut ctx, state, win_w, win_h);

        // 4. Toast 通知栈
        ctx.draw_toast_stack(state, win_w, win_h);

        self.painter.end_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pm_state::{ThemeId, ThemeMode};

    #[test]
    fn all_three_themes_and_both_modes_resolve_valid_tokens() {
        for tid in ThemeId::ALL {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let t = Theme::resolve(tid, mode);
                assert_eq!(t.id, tid);
                assert_eq!(t.mode, mode);
                assert_eq!(t.uses_left_nav, tid != ThemeId::VeltPaper);
                assert!(t.card_radius > 0.0);
                assert!(t.control_radius > 0.0);
            }
        }
    }

    #[test]
    fn popup_menu_height_and_hit_test() {
        let entries = vec![
            MenuEntry::item("详情"),
            MenuEntry::item("断开 TCP"),
            MenuEntry::item("终止进程").danger().sep(),
        ];
        let h = measure_popup_menu_height(&entries);
        assert!(h > 100.0);
        assert_eq!(hit_test_popup_menu(&entries, 40.0, 12.0, 200.0), Some(0));
        assert_eq!(hit_test_popup_menu(&entries, 40.0, 44.0, 200.0), Some(1));
        assert_eq!(hit_test_popup_menu(&entries, 40.0, 82.0, 200.0), Some(2));
        assert_eq!(hit_test_popup_menu(&entries, 1.0, 12.0, 200.0), None);
    }
}
