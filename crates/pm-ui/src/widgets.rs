//! 无状态 Direct2D 原生基础控件（按钮、胶囊标签、输入框、复选框、徽标、滚动条、Toast）。

use pm_state::{AppState, InputSlot, ThemeMode};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::action::{HitCursor, HitRegion, Rect, UiAction};
use crate::painter::{FontStyle, IconGlyph, Painter, TextAlign};
use crate::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Danger,
    Ghost,
    Success,
}

pub struct DrawCtx<'a> {
    pub painter: &'a Painter,
    pub theme: &'a Theme,
    pub hover: Option<(f32, f32)>,
    pub hits: &'a mut Vec<HitRegion>,
    pub ime_anchor: &'a mut Option<(f32, f32)>,
    pub caret_visible: bool,
}

impl<'a> DrawCtx<'a> {
    pub fn is_hovered(&self, r: Rect) -> bool {
        self.hover.is_some_and(|(x, y)| r.contains(x, y))
    }

    pub fn push_hit(&mut self, rect: Rect, action: UiAction, cursor: HitCursor) {
        self.hits.push(HitRegion {
            rect,
            action,
            cursor,
        });
    }

    pub fn card(&self, rect: Rect) {
        let dark = self.theme.mode == ThemeMode::Dark;
        self.painter
            .draw_card_shadow(rect, self.theme.card_radius, dark);
        self.painter
            .fill_rounded_rect(rect, self.theme.card_radius, self.theme.card);
        self.painter
            .stroke_rounded_rect(rect, self.theme.card_radius, self.theme.border, 1.0);
        if dark {
            self.painter.draw_line(
                rect.x + self.theme.card_radius,
                rect.y + 1.0,
                rect.x + rect.w - self.theme.card_radius,
                rect.y + 1.0,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.045,
                },
                1.0,
            );
        }
    }

    pub fn button(
        &mut self,
        rect: Rect,
        label: &str,
        kind: BtnKind,
        enabled: bool,
        action: UiAction,
    ) {
        let hovered = enabled && self.is_hovered(rect);
        let light = self.theme.mode == ThemeMode::Light;
        let (bg, fg, border) = match kind {
            BtnKind::Primary => (
                if !enabled {
                    D2D1_COLOR_F { a: 0.35, ..self.theme.accent }
                } else if hovered {
                    D2D1_COLOR_F { a: 0.88, ..self.theme.accent }
                } else {
                    self.theme.accent
                },
                self.theme.accent_inv,
                None,
            ),
            BtnKind::Secondary => (
                if hovered {
                    self.theme.control_hover
                } else {
                    self.theme.control
                },
                if enabled { self.theme.text_1 } else { self.theme.text_3 },
                Some(if hovered {
                    self.theme.border_strong
                } else {
                    self.theme.border
                }),
            ),
            BtnKind::Danger => {
                if !enabled {
                    (
                        D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
                        self.theme.text_3,
                        Some(self.theme.border),
                    )
                } else {
                    (
                        if hovered {
                            self.theme.danger
                        } else {
                            self.theme.danger_soft
                        },
                        if hovered {
                            self.theme.accent_inv
                        } else {
                            self.theme.danger
                        },
                        Some(D2D1_COLOR_F {
                            a: if hovered { 0.55 } else { 0.28 },
                            ..self.theme.danger
                        }),
                    )
                }
            }
            BtnKind::Success => {
                if !enabled {
                    (
                        D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
                        self.theme.text_3,
                        Some(self.theme.border),
                    )
                } else {
                    (
                        if hovered {
                            self.theme.success
                        } else {
                            self.theme.success_soft
                        },
                        if hovered {
                            self.theme.accent_inv
                        } else {
                            self.theme.success
                        },
                        Some(D2D1_COLOR_F {
                            a: if hovered { 0.55 } else { 0.28 },
                            ..self.theme.success
                        }),
                    )
                }
            }
            BtnKind::Ghost => (
                if hovered {
                    self.theme.hover
                } else {
                    D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }
                },
                if enabled { self.theme.text_2 } else { self.theme.text_3 },
                None,
            ),
        };

        if light && enabled && matches!(kind, BtnKind::Secondary | BtnKind::Primary) {
            self.painter.fill_rounded_rect(
                Rect::new(rect.x, rect.y + 1.0, rect.w, rect.h),
                self.theme.control_radius,
                D2D1_COLOR_F {
                    r: 0.06,
                    g: 0.09,
                    b: 0.16,
                    a: if kind == BtnKind::Primary { 0.10 } else { 0.045 },
                },
            );
        }
        if bg.a > 0.001 {
            self.painter
                .fill_rounded_rect(rect, self.theme.control_radius, bg);
        }
        if let Some(bc) = border {
            self.painter
                .stroke_rounded_rect(rect, self.theme.control_radius, bc, 1.0);
        }
        if enabled && kind == BtnKind::Primary && light {
            self.painter.draw_line(
                rect.x + self.theme.control_radius,
                rect.y + 1.0,
                rect.x + rect.w - self.theme.control_radius,
                rect.y + 1.0,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.14,
                },
                1.0,
            );
        }
        self.painter.draw_text(
            label,
            rect,
            FontStyle::SmallMedium,
            TextAlign::Center,
            fg,
        );
        if enabled {
            self.push_hit(rect, action, HitCursor::Hand);
        }
    }

    pub fn icon_button(
        &mut self,
        rect: Rect,
        glyph: IconGlyph,
        icon_size: f32,
        enabled: bool,
        action: UiAction,
    ) {
        let hovered = enabled && self.is_hovered(rect);
        if hovered {
            self.painter
                .fill_rounded_rect(rect, self.theme.control_radius, self.theme.hover);
        }
        let col = if !enabled {
            self.theme.text_3
        } else if hovered {
            self.theme.text_1
        } else {
            self.theme.text_2
        };
        self.painter.draw_icon(
            glyph,
            rect.x + rect.w * 0.5,
            rect.y + rect.h * 0.5,
            icon_size,
            col,
        );
        if enabled {
            self.push_hit(rect, action, HitCursor::Hand);
        }
    }

    pub fn tab_pill(&mut self, rect: Rect, label: &str, active: bool, action: UiAction) {
        let hovered = self.is_hovered(rect);
        let rad = (self.theme.control_radius - 1.0).max(4.0);
        let bg = if active {
            self.theme.control
        } else if hovered {
            self.theme.hover
        } else {
            D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }
        };
        if active && self.theme.mode == ThemeMode::Light {
            self.painter.fill_rounded_rect(
                Rect::new(rect.x, rect.y + 1.0, rect.w, rect.h),
                rad,
                D2D1_COLOR_F {
                    r: 0.06,
                    g: 0.09,
                    b: 0.16,
                    a: 0.045,
                },
            );
        }
        if bg.a > 0.001 {
            self.painter.fill_rounded_rect(rect, rad, bg);
        }
        if active {
            self.painter
                .stroke_rounded_rect(rect, rad, self.theme.border, 1.0);
        }
        self.painter.draw_text(
            label,
            rect,
            if active {
                FontStyle::SmallMedium
            } else {
                FontStyle::Small
            },
            TextAlign::Center,
            if active {
                self.theme.text_1
            } else {
                self.theme.text_2
            },
        );
        self.push_hit(rect, action, HitCursor::Hand);
    }

    pub fn badge(&self, rect: Rect, text: &str, bg: D2D1_COLOR_F, fg: D2D1_COLOR_F) {
        let rad = rect.h * 0.45;
        self.painter.fill_rounded_rect(rect, rad, bg);
        self.painter.stroke_rounded_rect(
            rect,
            rad,
            D2D1_COLOR_F {
                a: (fg.a * 0.16).min(0.20),
                ..fg
            },
            1.0,
        );
        self.painter
            .draw_text(text, rect, FontStyle::Caption, TextAlign::Center, fg);
    }

    pub fn checkbox(&mut self, rect: Rect, checked: bool, action: UiAction) {
        let box_s = 15.0;
        let bx = rect.x + (rect.w - box_s) * 0.5;
        let by = rect.y + (rect.h - box_s) * 0.5;
        let br = Rect::new(bx, by, box_s, box_s);
        if checked {
            self.painter.fill_rounded_rect(br, 4.0, self.theme.accent);
            self.painter.draw_round_line(
                bx + 3.5,
                by + 7.5,
                bx + 6.5,
                by + 10.6,
                self.theme.accent_inv,
                1.65,
            );
            self.painter.draw_round_line(
                bx + 6.5,
                by + 10.6,
                bx + 11.6,
                by + 4.6,
                self.theme.accent_inv,
                1.65,
            );
        } else {
            self.painter.fill_rounded_rect(br, 4.0, self.theme.control);
            self.painter.stroke_rounded_rect(
                br,
                4.0,
                if self.is_hovered(rect) {
                    self.theme.accent
                } else {
                    self.theme.border_strong
                },
                1.2,
            );
        }
        self.push_hit(rect, action, HitCursor::Hand);
    }

    pub fn text_input(
        &mut self,
        state: &AppState,
        rect: Rect,
        slot: InputSlot,
        placeholder: &str,
        password_mask: bool,
        with_search_icon: bool,
    ) {
        let focused = state.inputs.focused() == Some(slot);
        let raw_text = state.slot_text(slot);
        let display_text = if password_mask && !raw_text.is_empty() {
            "•".repeat(raw_text.chars().count())
        } else {
            raw_text.to_owned()
        };

        if focused {
            self.painter.stroke_rounded_rect(
                Rect::new(rect.x - 1.5, rect.y - 1.5, rect.w + 3.0, rect.h + 3.0),
                self.theme.control_radius + 1.5,
                self.theme.accent_soft,
                2.0,
            );
        }
        self.painter
            .fill_rounded_rect(rect, self.theme.control_radius, self.theme.control);
        let border = if focused {
            self.theme.accent
        } else if self.is_hovered(rect) {
            self.theme.border_strong
        } else {
            self.theme.border
        };
        self.painter.stroke_rounded_rect(
            rect,
            self.theme.control_radius,
            border,
            if focused { 1.3 } else { 1.0 },
        );

        let left_pad = if with_search_icon {
            self.painter.draw_icon(
                IconGlyph::Search,
                rect.x + 13.0,
                rect.y + rect.h * 0.5,
                12.0,
                self.theme.text_3,
            );
            26.0
        } else {
            9.0
        };
        let has_clear = !raw_text.is_empty() && rect.w > 85.0;
        let right_pad = if has_clear { 24.0 } else { 8.0 };
        let text_rect = Rect::new(
            rect.x + left_pad,
            rect.y,
            (rect.w - left_pad - right_pad).max(12.0),
            rect.h,
        );

        if display_text.is_empty() {
            self.painter.draw_text(
                placeholder,
                text_rect,
                FontStyle::Small,
                TextAlign::Left,
                self.theme.text_3,
            );
        } else {
            // 绘制选区底色
            if focused
                && !password_mask
                && let Some((s, e)) = state.inputs.field(slot).selection_range(raw_text)
            {
                let x0 = self.painter.measure_text_width(&raw_text[..s], FontStyle::Small);
                let x1 = self.painter.measure_text_width(&raw_text[..e], FontStyle::Small);
                let sel_rect = Rect::new(
                    (text_rect.x + x0).min(text_rect.x + text_rect.w),
                    text_rect.y + 4.0,
                    (x1 - x0).min(text_rect.w - x0).max(2.0),
                    (text_rect.h - 8.0).max(8.0),
                );
                self.painter
                    .fill_rounded_rect(sel_rect, 2.0, self.theme.accent_soft);
            }
            self.painter.draw_text(
                &display_text,
                text_rect,
                FontStyle::Small,
                TextAlign::Left,
                self.theme.text_1,
            );
        }

        if focused {
            let caret_x = if password_mask {
                text_rect.x + self.painter.measure_text_width(&display_text, FontStyle::Small)
            } else {
                let c_idx = state.inputs.field(slot).caret_in(raw_text);
                text_rect.x
                    + self
                        .painter
                        .measure_text_width(&raw_text[..c_idx], FontStyle::Small)
            }
            .min(text_rect.x + text_rect.w - 1.0);
            *self.ime_anchor = Some((caret_x, rect.y + rect.h));
            if self.caret_visible {
                self.painter.draw_line(
                    caret_x,
                    rect.y + 5.0,
                    caret_x,
                    rect.y + rect.h - 5.0,
                    self.theme.accent,
                    1.5,
                );
            }
        }

        self.push_hit(rect, UiAction::FocusInput(slot), HitCursor::IBeam);

        if has_clear {
            let clr_r = Rect::new(rect.x + rect.w - 22.0, rect.y + 3.0, 18.0, rect.h - 6.0);
            let col = if self.is_hovered(clr_r) {
                self.theme.text_1
            } else {
                self.theme.text_3
            };
            self.painter
                .draw_text("×", clr_r, FontStyle::SmallMedium, TextAlign::Center, col);
            self.push_hit(clr_r, UiAction::ClearInput(slot), HitCursor::Hand);
        }
    }

    pub fn progress_bar(&self, rect: Rect, ratio: f32, fill: D2D1_COLOR_F) {
        let r = (rect.h * 0.5).min(4.0);
        self.painter.fill_rounded_rect(rect, r, self.theme.subtle);
        let clamped = ratio.clamp(0.0, 1.0);
        if clamped > 0.005 {
            self.painter.fill_rounded_rect(
                Rect::new(rect.x, rect.y, (rect.w * clamped).max(rect.h), rect.h),
                r,
                fill,
            );
        }
    }

    pub fn draw_scrollbar(&self, viewport: Rect, content_h: f32, scroll_y: f32) {
        if viewport.h <= 12.0 || content_h <= viewport.h + 2.0 {
            return;
        }
        let track_x = viewport.x + viewport.w - 6.0;
        let max_thumb = (viewport.h - 8.0).max(8.0);
        let min_thumb = 28.0f32.min(max_thumb);
        let thumb_h = ((viewport.h / content_h) * viewport.h).clamp(min_thumb, max_thumb);
        let max_scroll = (content_h - viewport.h).max(1.0);
        let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = viewport.y + frac * (viewport.h - thumb_h);
        self.painter.fill_rounded_rect(
            Rect::new(track_x, thumb_y, 4.0, thumb_h),
            2.0,
            self.theme.border_strong,
        );
    }

    pub fn draw_toast_stack(&self, state: &AppState, win_w: f32, win_h: f32) {
        if state.toasts.is_empty() {
            return;
        }
        let toast_w = 340.0f32.min(win_w - 32.0);
        let toast_h = 36.0;
        let mut y = win_h - 18.0 - toast_h;
        for t in state.toasts.iter().rev() {
            let r = Rect::new(win_w - toast_w - 18.0, y, toast_w, toast_h);
            self.painter.fill_rounded_rect(r, 8.0, self.theme.panel);
            let stripe = if t.is_error {
                self.theme.danger
            } else {
                self.theme.accent
            };
            self.painter.stroke_rounded_rect(r, 8.0, stripe, 1.2);
            self.painter
                .fill_rounded_rect(Rect::new(r.x + 8.0, r.y + 8.0, 3.5, r.h - 16.0), 1.7, stripe);
            self.painter.draw_text(
                &t.text,
                Rect::new(r.x + 18.0, r.y, r.w - 26.0, r.h),
                FontStyle::Small,
                TextAlign::Left,
                self.theme.text_1,
            );
            y -= toast_h + 8.0;
        }
    }
}
