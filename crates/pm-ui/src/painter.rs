//! Direct2D + DirectWrite 高 DPI 原生渲染器（对标 Velt `painter.rs`）。
//! 支持硬件优先 / 软件回退、单 SolidColorBrush 零分配复用、DirectWrite 字体阶梯与 60s 流动面积曲线绘制。

use std::cell::RefCell;
use std::collections::HashMap;

use pm_core::to_wide_null;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_HARDWARE, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1CreateFactory,
    ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_PIXEL_GEOMETRY_RGB,
    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteRenderingParams,
    IDWriteTextFormat,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows_core::{BOOL, PCWSTR, w};
use windows_numerics::Vector2;

use crate::action::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontStyle {
    Title,
    Section,
    Brand,
    Body,
    BodyMedium,
    BodySemi,
    Small,
    SmallMedium,
    Caption,
    Mono,
    SmallMono,
    KpiValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconGlyph {
    Home,
    Projects,
    Scripts,
    Ports,
    Unlock,
    Shield,
    Settings,
    Sun,
    Moon,
    Search,
    Refresh,
    Plus,
    Star,
    StarFilled,
    Pill,
    Close,
    Maximize,
    Minimize,
    ChevronRight,
    ChevronDown,
    Processes,
    Cpu,
    Startup,
    Services,
    Memory,
    Folder,
    Repo,
    Module,
    MoreHorizontal,
}

const UI_FONT_CANDIDATES: &[&str] = &[
    "Noto Sans SC",
    "HarmonyOS Sans SC",
    "PingFang SC",
    "Microsoft YaHei UI",
    "Segoe UI",
];
const MONO_FONT_CANDIDATES: &[&str] = &["Cascadia Mono", "Consolas"];
const LOCALE_ZH: PCWSTR = w!("zh-CN");

pub struct Painter {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    text_params: Option<IDWriteRenderingParams>,
    round_stroke: Option<ID2D1StrokeStyle>,
    target: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    formats: HashMap<(FontStyle, TextAlign), IDWriteTextFormat>,
    utf16_buf: RefCell<Vec<u16>>,
    dpi: u32,
}

impl Painter {
    pub fn new() -> Result<Self, String> {
        // SAFETY: creating single-threaded Direct2D factory and shared DirectWrite factory.
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|e| format!("D2D1CreateFactory 失败: {e}"))?;
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|e| format!("DWriteCreateFactory 失败: {e}"))?;

        // 开启双向对称子像素 ClearType 与增强对比度，在 96 DPI 与高 DPI 屏下都保持锐利细腻
        let text_params = unsafe {
            dwrite_factory.CreateCustomRenderingParams(
                1.8,
                0.65,
                1.0,
                DWRITE_PIXEL_GEOMETRY_RGB,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            )
        }
        .ok();

        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        let round_stroke = unsafe { d2d_factory.CreateStrokeStyle(&stroke_props, None) }.ok();

        let mut painter = Self {
            d2d_factory,
            dwrite_factory,
            text_params,
            round_stroke,
            target: None,
            brush: None,
            formats: HashMap::with_capacity(48),
            utf16_buf: RefCell::new(Vec::with_capacity(512)),
            dpi: 96,
        };
        painter.init_formats();
        Ok(painter)
    }

    fn resolve_font_family(&self, candidates: &[&str], fallback: &str) -> Vec<u16> {
        let mut collection: Option<IDWriteFontCollection> = None;
        let has_col = unsafe {
            self.dwrite_factory
                .GetSystemFontCollection(&mut collection, false)
        }
        .is_ok();
        if has_col && let Some(col) = collection {
            for &name in candidates {
                let wide = to_wide_null(name);
                let mut idx = 0u32;
                let mut exists = BOOL(0);
                if unsafe { col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists) }
                    .is_ok()
                    && exists.as_bool()
                {
                    return wide;
                }
            }
        }
        to_wide_null(fallback)
    }

    fn init_formats(&mut self) {
        let ui_family = self.resolve_font_family(UI_FONT_CANDIDATES, "Microsoft YaHei UI");
        let mono_family = self.resolve_font_family(MONO_FONT_CANDIDATES, "Consolas");
        let ui_ptr = PCWSTR(ui_family.as_ptr());
        let mono_ptr = PCWSTR(mono_family.as_ptr());

        // 规整的 96 DPI 友好字号阶梯 + 真正的 Regular(400) / Medium(500) / SemiBold(600) 字重区分
        let specs: &[(FontStyle, PCWSTR, DWRITE_FONT_WEIGHT, f32)] = &[
            (FontStyle::Title, ui_ptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0),
            (FontStyle::Section, ui_ptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0),
            (FontStyle::Brand, ui_ptr, DWRITE_FONT_WEIGHT_BOLD, 14.5),
            (FontStyle::Body, ui_ptr, DWRITE_FONT_WEIGHT_REGULAR, 13.0),
            (FontStyle::BodyMedium, ui_ptr, DWRITE_FONT_WEIGHT_MEDIUM, 13.0),
            (FontStyle::BodySemi, ui_ptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.0),
            (FontStyle::Small, ui_ptr, DWRITE_FONT_WEIGHT_REGULAR, 12.0),
            (FontStyle::SmallMedium, ui_ptr, DWRITE_FONT_WEIGHT_MEDIUM, 12.0),
            (FontStyle::Caption, ui_ptr, DWRITE_FONT_WEIGHT_REGULAR, 11.0),
            (FontStyle::Mono, mono_ptr, DWRITE_FONT_WEIGHT_REGULAR, 12.0),
            (FontStyle::SmallMono, mono_ptr, DWRITE_FONT_WEIGHT_REGULAR, 11.0),
            (FontStyle::KpiValue, ui_ptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, 22.0),
        ];

        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };

        for &(style, family, weight, size) in specs {
            for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
                // SAFETY: creating DirectWrite text formats with valid UTF-16 family names.
                if let Ok(fmt) = unsafe {
                    self.dwrite_factory.CreateTextFormat(
                        family,
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        LOCALE_ZH,
                    )
                } {
                    let ta = match align {
                        TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                        TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                        TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    };
                    let ellipsis = unsafe { self.dwrite_factory.CreateEllipsisTrimmingSign(&fmt) }.ok();
                    unsafe {
                        let _ = fmt.SetTextAlignment(ta);
                        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                        let _ = fmt.SetTrimming(&trimming, ellipsis.as_ref());
                    }
                    self.formats.insert((style, align), fmt);
                }
            }
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND, dpi: u32) -> bool {
        self.dpi = dpi.max(96);
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut rc);
        }
        let w = (rc.right - rc.left).max(1) as u32;
        let h = (rc.bottom - rc.top).max(1) as u32;

        if let Some(ref rt) = self.target {
            let f_dpi = self.dpi as f32;
            unsafe {
                rt.SetDpi(f_dpi, f_dpi);
                // 每帧校准 RenderTarget 物理像素尺寸与真实客户区一致，彻底杜绝最大化/还原拉伸失真
                let cur = rt.GetPixelSize();
                if cur.width != w || cur.height != h {
                    let _ = rt.Resize(&D2D_SIZE_U { width: w, height: h });
                }
            }
            return true;
        }

        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: w,
                height: h,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };

        let mut rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_HARDWARE,
            dpiX: self.dpi as f32,
            dpiY: self.dpi as f32,
            ..Default::default()
        };

        // 硬件优先，失败自动回退软件光栅化（兼容远程桌面/无独显虚拟机）
        let created = unsafe {
            self.d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                .or_else(|_| {
                    rt_props.r#type = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
                    self.d2d_factory
                        .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                })
        };

        let Ok(rt) = created else {
            return false;
        };
        unsafe {
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            if let Some(ref params) = self.text_params {
                rt.SetTextRenderingParams(params);
            }
        }
        let brush = unsafe {
            rt.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )
        }
        .ok();

        self.target = Some(rt);
        self.brush = brush;
        true
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(ref rt) = self.target {
            let sz = D2D_SIZE_U {
                width: width.max(1),
                height: height.max(1),
            };
            unsafe {
                let _ = rt.Resize(&sz);
            }
        }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi.max(96);
        if let Some(ref rt) = self.target {
            let f = self.dpi as f32;
            unsafe {
                rt.SetDpi(f, f);
            }
        }
    }

    pub fn discard_target(&mut self) {
        self.brush = None;
        self.target = None;
    }

    pub fn begin_frame(&mut self, hwnd: HWND, dpi: u32) -> bool {
        if !self.ensure_target(hwnd, dpi) {
            return false;
        }
        if let Some(ref rt) = self.target {
            unsafe {
                rt.BeginDraw();
            }
            return true;
        }
        false
    }

    pub fn end_frame(&mut self) {
        let needs_recreate = if let Some(ref rt) = self.target {
            unsafe { rt.EndDraw(None, None) }.is_err()
        } else {
            false
        };
        if needs_recreate {
            self.discard_target();
        }
    }

    pub fn logical_size(&self) -> (f32, f32) {
        if let Some(ref rt) = self.target {
            let sz = unsafe { rt.GetSize() };
            (sz.width.max(1.0), sz.height.max(1.0))
        } else {
            (1280.0, 820.0)
        }
    }

    fn set_brush_color(&self, color: D2D1_COLOR_F) -> Option<&ID2D1SolidColorBrush> {
        let b = self.brush.as_ref()?;
        unsafe {
            b.SetColor(&color);
        }
        Some(b)
    }

    pub fn clear(&self, color: D2D1_COLOR_F) {
        if let Some(ref rt) = self.target {
            unsafe {
                rt.Clear(Some(&color));
            }
        }
    }

    pub fn push_clip(&self, rect: Rect) {
        if let Some(ref rt) = self.target {
            let r = to_d2d_rect(rect);
            unsafe {
                rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
        }
    }

    pub fn pop_clip(&self) {
        if let Some(ref rt) = self.target {
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
    }

    #[inline]
    fn dpi_scale(&self) -> f32 {
        (self.dpi as f32 / 96.0).max(1.0)
    }

    #[inline]
    fn snap_px(&self, v: f32) -> f32 {
        let s = self.dpi_scale();
        (v * s).round() / s
    }

    #[inline]
    fn snap_half(&self, v: f32) -> f32 {
        let s = self.dpi_scale();
        ((v * s).floor() + 0.5) / s
    }

    #[inline]
    fn snapped_fill_rect(&self, r: Rect) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.snap_px(r.x),
            top: self.snap_px(r.y),
            right: self.snap_px(r.x + r.w),
            bottom: self.snap_px(r.y + r.h),
        }
    }

    #[inline]
    fn snapped_stroke_rect(&self, r: Rect) -> D2D_RECT_F {
        let half = 0.5 / self.dpi_scale();
        D2D_RECT_F {
            left: self.snap_px(r.x) + half,
            top: self.snap_px(r.y) + half,
            right: self.snap_px(r.x + r.w) - half,
            bottom: self.snap_px(r.y + r.h) - half,
        }
    }

    pub fn fill_rect(&self, rect: Rect, color: D2D1_COLOR_F) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let r = self.snapped_fill_rect(rect);
            unsafe {
                rt.FillRectangle(&r, b);
            }
        }
    }

    pub fn stroke_rect(&self, rect: Rect, color: D2D1_COLOR_F, width: f32) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let r = self.snapped_stroke_rect(rect);
            unsafe {
                rt.DrawRectangle(&r, b, width, None);
            }
        }
    }

    pub fn fill_rounded_rect(&self, rect: Rect, radius: f32, color: D2D1_COLOR_F) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let rr = D2D1_ROUNDED_RECT {
                rect: self.snapped_fill_rect(rect),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                rt.FillRoundedRectangle(&rr, b);
            }
        }
    }

    pub fn stroke_rounded_rect(&self, rect: Rect, radius: f32, color: D2D1_COLOR_F, width: f32) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let rr = D2D1_ROUNDED_RECT {
                rect: self.snapped_stroke_rect(rect),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                rt.DrawRoundedRectangle(&rr, b, width, None);
            }
        }
    }

    /// 绘制轻盈双层卡片投影（浅色柔光悬浮，深色柔和压底）
    pub fn draw_card_shadow(&self, rect: Rect, radius: f32, dark_mode: bool) {
        if dark_mode {
            self.fill_rounded_rect(
                Rect::new(rect.x, rect.y + 2.0, rect.w, rect.h),
                radius,
                D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.24,
                },
            );
        } else {
            self.fill_rounded_rect(
                Rect::new(rect.x - 1.0, rect.y + 1.0, rect.w + 2.0, rect.h + 2.0),
                radius + 1.0,
                D2D1_COLOR_F {
                    r: 0.06,
                    g: 0.09,
                    b: 0.16,
                    a: 0.026,
                },
            );
            self.fill_rounded_rect(
                Rect::new(rect.x, rect.y + 1.0, rect.w, rect.h + 1.0),
                radius,
                D2D1_COLOR_F {
                    r: 0.06,
                    g: 0.09,
                    b: 0.16,
                    a: 0.045,
                },
            );
        }
    }

    pub fn fill_vertical_gradient(
        &self,
        rect: Rect,
        top_color: D2D1_COLOR_F,
        bottom_color: D2D1_COLOR_F,
    ) {
        let Some(rt) = self.target.as_ref() else {
            return;
        };
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top_color,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bottom_color,
            },
        ];
        // SAFETY: creating short-lived linear gradient brush for header/backdrop band.
        if let Ok(sc) =
            unsafe { rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
        {
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::new(rect.x, rect.y),
                endPoint: Vector2::new(rect.x, rect.y + rect.h),
            };
            if let Ok(gb) = unsafe { rt.CreateLinearGradientBrush(&props, None, &sc) } {
                let r = to_d2d_rect(rect);
                unsafe {
                    rt.FillRectangle(&r, &gb);
                }
            }
        }
    }

    pub fn draw_line(&self, x0: f32, y0: f32, x1: f32, y1: f32, color: D2D1_COLOR_F, width: f32) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let (p0, p1) = if width <= 1.25 && (y0 - y1).abs() < 0.01 {
                let sy = self.snap_half(y0);
                (
                    Vector2::new(self.snap_px(x0), sy),
                    Vector2::new(self.snap_px(x1), sy),
                )
            } else if width <= 1.25 && (x0 - x1).abs() < 0.01 {
                let sx = self.snap_half(x0);
                (
                    Vector2::new(sx, self.snap_px(y0)),
                    Vector2::new(sx, self.snap_px(y1)),
                )
            } else {
                (Vector2::new(x0, y0), Vector2::new(x1, y1))
            };
            unsafe {
                rt.DrawLine(p0, p1, b, width, None);
            }
        }
    }

    /// 使用圆头/圆角笔触绘制矢量线条（用于图标、勾选对勾等精致微图形）
    pub fn draw_round_line(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: D2D1_COLOR_F,
        width: f32,
    ) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            unsafe {
                rt.DrawLine(
                    Vector2::new(x0, y0),
                    Vector2::new(x1, y1),
                    b,
                    width,
                    self.round_stroke.as_ref(),
                );
            }
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let el = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: r,
                radiusY: r,
            };
            unsafe {
                rt.FillEllipse(&el, b);
            }
        }
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F, width: f32) {
        if let (Some(rt), Some(b)) = (self.target.as_ref(), self.set_brush_color(color)) {
            let el = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: r,
                radiusY: r,
            };
            unsafe {
                rt.DrawEllipse(&el, b, width, None);
            }
        }
    }

    pub fn draw_text(
        &self,
        text: &str,
        rect: Rect,
        style: FontStyle,
        align: TextAlign,
        color: D2D1_COLOR_F,
    ) {
        if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        let Some(fmt) = self.formats.get(&(style, align)) else {
            return;
        };
        let Some(rt) = self.target.as_ref() else {
            return;
        };
        let Some(b) = self.set_brush_color(color) else {
            return;
        };

        let mut buf = self.utf16_buf.borrow_mut();
        buf.clear();
        buf.extend(text.encode_utf16());
        let d2d_rect = to_d2d_rect(rect);
        // SAFETY: buf contains valid UTF-16 code units; fmt and b are valid COM interfaces.
        unsafe {
            rt.DrawText(
                &buf,
                fmt,
                &d2d_rect,
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn draw_text_top_left(
        &self,
        text: &str,
        rect: Rect,
        style: FontStyle,
        color: D2D1_COLOR_F,
    ) {
        if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        let Some(fmt) = self.formats.get(&(style, TextAlign::Left)) else {
            return;
        };
        let Some(rt) = self.target.as_ref() else {
            return;
        };
        let Some(b) = self.set_brush_color(color) else {
            return;
        };
        unsafe {
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        }
        let mut buf = self.utf16_buf.borrow_mut();
        buf.clear();
        buf.extend(text.encode_utf16());
        let d2d_rect = to_d2d_rect(rect);
        unsafe {
            rt.DrawText(
                &buf,
                fmt,
                &d2d_rect,
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
    }

    pub fn measure_text_width(&self, text: &str, style: FontStyle) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let Some(fmt) = self.formats.get(&(style, TextAlign::Left)) else {
            return text.chars().count() as f32 * 7.0;
        };
        let wide = to_wide_null(text);
        let len = wide.len().saturating_sub(1);
        // SAFETY: measuring single-line text width via DirectWrite layout.
        if let Ok(layout) =
            unsafe { self.dwrite_factory.CreateTextLayout(&wide[..len], fmt, 4000.0, 40.0) }
        {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                return metrics.widthIncludingTrailingWhitespace;
            }
        }
        text.chars().count() as f32 * 7.0
    }

    /// 绘制 60 秒实时流动面积曲线图（对标 Velt 性能曲线风格）
    pub fn draw_sparkline_area(
        &self,
        rect: Rect,
        values: &[f64],
        stroke: D2D1_COLOR_F,
        fill: D2D1_COLOR_F,
        grid: D2D1_COLOR_F,
    ) {
        if rect.w < 8.0 || rect.h < 8.0 {
            return;
        }
        // 背景参考水平线（25% / 50% / 75%）
        for frac in [0.25f32, 0.5, 0.75] {
            let gy = rect.y + rect.h * frac;
            self.draw_line(rect.x, gy, rect.x + rect.w, gy, grid, 1.0);
        }
        if values.is_empty() {
            return;
        }

        let Some(rt) = self.target.as_ref() else {
            return;
        };

        let max_pts = 60usize;
        let count = values.len().min(max_pts);
        let start_idx = values.len() - count;
        let slice = &values[start_idx..];

        let mut pts = Vec::with_capacity(count);
        let denom = (max_pts - 1) as f32;
        let offset_slots = (max_pts - count) as f32;
        for (i, &v) in slice.iter().enumerate() {
            let norm = (v.clamp(0.0, 100.0) as f32) / 100.0;
            let x = rect.x + ((offset_slots + i as f32) / denom) * rect.w;
            let y = rect.y + rect.h - norm * (rect.h - 4.0) - 2.0;
            pts.push(Vector2::new(x, y));
        }

        if pts.len() == 1 {
            self.fill_circle(pts[0].X, pts[0].Y, 2.5, stroke);
            return;
        }

        // 填充面积多边形路径
        if let Ok(area_geo) = unsafe { self.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { area_geo.Open() }
        {
            unsafe {
                sink.BeginFigure(
                    Vector2::new(pts[0].X, rect.y + rect.h),
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                for &pt in &pts {
                    sink.AddLine(pt);
                }
                sink.AddLine(Vector2::new(pts[pts.len() - 1].X, rect.y + rect.h));
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
            }
            if let Some(b) = self.set_brush_color(fill) {
                unsafe {
                    rt.FillGeometry(&area_geo, b, None);
                }
            }
        }

        // 顶部折线描边路径
        if let Ok(line_geo) = unsafe { self.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { line_geo.Open() }
        {
            unsafe {
                sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
                for &pt in &pts[1..] {
                    sink.AddLine(pt);
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sink.Close();
            }
            if let Some(b) = self.set_brush_color(stroke) {
                unsafe {
                    rt.DrawGeometry(&line_geo, b, 1.8, self.round_stroke.as_ref());
                }
            }
        }

        if let Some(&last) = pts.last() {
            self.fill_circle(last.X, last.Y, 2.6, stroke);
        }
    }

    /// 绘制 Velt 风格四柱几何品牌微标
    pub fn draw_brand_logo(&self, x: f32, y: f32, size: f32, accent: D2D1_COLOR_F, ink: D2D1_COLOR_F) {
        let r = size * 0.24;
        self.fill_rounded_rect(Rect::new(x, y, size, size), r, D2D1_COLOR_F { a: 0.14, ..accent });
        self.stroke_rounded_rect(Rect::new(x, y, size, size), r, D2D1_COLOR_F { a: 0.35, ..accent }, 1.0);
        let bw = (size * 0.12).max(2.0);
        let gap = size * 0.08;
        let total_w = bw * 4.0 + gap * 3.0;
        let sx = x + (size - total_w) * 0.5;
        let base_y = y + size * 0.78;
        let heights = [0.32f32, 0.56, 0.42, 0.62];
        for (i, h_ratio) in heights.iter().enumerate() {
            let bh = size * h_ratio;
            let bx = sx + i as f32 * (bw + gap);
            let col = if i == 1 || i == 3 { accent } else { ink };
            self.fill_rounded_rect(Rect::new(bx, base_y - bh, bw, bh), bw * 0.45, col);
        }
    }

    /// 绘制清晰矢量小图标（全圆头笔触，类似 Lucide / SF Symbols 细腻观感）
    pub fn draw_icon(&self, glyph: IconGlyph, cx: f32, cy: f32, size: f32, color: D2D1_COLOR_F) {
        let s = size * 0.5;
        let w = 1.45;
        match glyph {
            IconGlyph::Home => {
                self.draw_round_line(cx - s, cy, cx, cy - s * 0.85, color, w);
                self.draw_round_line(cx, cy - s * 0.85, cx + s, cy, color, w);
                self.stroke_rounded_rect(Rect::new(cx - s * 0.65, cy, s * 1.3, s * 0.85), 1.5, color, w);
            }
            IconGlyph::Projects => {
                self.stroke_rounded_rect(Rect::new(cx - s, cy - s * 0.8, s * 2.0, s * 1.6), 2.5, color, w);
                self.draw_round_line(cx - s, cy - s * 0.2, cx + s, cy - s * 0.2, color, 1.2);
                self.draw_round_line(cx, cy - s * 0.2, cx, cy + s * 0.8, color, 1.2);
            }
            IconGlyph::Scripts => {
                self.draw_round_line(cx - s * 0.75, cy - s * 0.5, cx - s * 0.15, cy, color, w);
                self.draw_round_line(cx - s * 0.75, cy + s * 0.5, cx - s * 0.15, cy, color, w);
                self.draw_round_line(cx + s * 0.05, cy + s * 0.5, cx + s * 0.8, cy + s * 0.5, color, w);
            }
            IconGlyph::Ports => {
                self.draw_round_line(cx - s, cy, cx - s * 0.45, cy, color, w);
                self.draw_round_line(cx - s * 0.45, cy, cx - s * 0.15, cy - s * 0.75, color, w);
                self.draw_round_line(cx - s * 0.15, cy - s * 0.75, cx + s * 0.2, cy + s * 0.75, color, w);
                self.draw_round_line(cx + s * 0.2, cy + s * 0.75, cx + s * 0.5, cy, color, w);
                self.draw_round_line(cx + s * 0.5, cy, cx + s, cy, color, w);
            }
            IconGlyph::Unlock => {
                self.stroke_rounded_rect(Rect::new(cx - s * 0.7, cy - s * 0.1, s * 1.4, s * 1.0), 2.0, color, w);
                self.draw_round_line(cx - s * 0.35, cy - s * 0.1, cx - s * 0.35, cy - s * 0.7, color, w);
                self.draw_round_line(cx - s * 0.35, cy - s * 0.7, cx + s * 0.35, cy - s * 0.7, color, w);
            }
            IconGlyph::Shield => {
                self.draw_round_line(cx, cy - s, cx + s * 0.85, cy - s * 0.55, color, w);
                self.draw_round_line(cx + s * 0.85, cy - s * 0.55, cx + s * 0.65, cy + s * 0.35, color, w);
                self.draw_round_line(cx + s * 0.65, cy + s * 0.35, cx, cy + s, color, w);
                self.draw_round_line(cx, cy + s, cx - s * 0.65, cy + s * 0.35, color, w);
                self.draw_round_line(cx - s * 0.65, cy + s * 0.35, cx - s * 0.85, cy - s * 0.55, color, w);
                self.draw_round_line(cx - s * 0.85, cy - s * 0.55, cx, cy - s, color, w);
            }
            IconGlyph::Settings => {
                self.stroke_circle(cx, cy, s * 0.45, color, w);
                self.stroke_circle(cx, cy, s * 0.88, D2D1_COLOR_F { a: 0.45, ..color }, 1.2);
            }
            IconGlyph::Sun => {
                self.stroke_circle(cx, cy, s * 0.45, color, w);
                for (dx, dy) in [(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)] {
                    self.draw_round_line(cx + dx * s * 0.7, cy + dy * s * 0.7, cx + dx * s, cy + dy * s, color, w);
                }
            }
            IconGlyph::Moon => {
                self.stroke_circle(cx, cy, s * 0.75, color, w);
                self.fill_circle(cx + s * 0.3, cy - s * 0.25, s * 0.4, D2D1_COLOR_F { a: 0.2, ..color });
            }
            IconGlyph::Search => {
                self.stroke_circle(cx - s * 0.2, cy - s * 0.2, s * 0.58, color, w);
                self.draw_round_line(cx + s * 0.22, cy + s * 0.22, cx + s * 0.85, cy + s * 0.85, color, w);
            }
            IconGlyph::Refresh => {
                self.stroke_circle(cx, cy, s * 0.72, color, w);
                self.draw_round_line(cx + s * 0.5, cy - s * 0.8, cx + s * 0.8, cy - s * 0.2, color, w);
            }
            IconGlyph::Plus => {
                self.draw_round_line(cx - s * 0.75, cy, cx + s * 0.75, cy, color, w);
                self.draw_round_line(cx, cy - s * 0.75, cx, cy + s * 0.75, color, w);
            }
            IconGlyph::Star => {
                self.stroke_circle(cx, cy, s * 0.65, color, 1.3);
            }
            IconGlyph::StarFilled => {
                self.fill_circle(cx, cy, s * 0.65, color);
            }
            IconGlyph::Pill => {
                self.stroke_rounded_rect(Rect::new(cx - s, cy - s * 0.5, s * 2.0, s), s * 0.5, color, w);
                self.fill_circle(cx - s * 0.45, cy, 2.0, color);
            }
            IconGlyph::Close => {
                let d = s * 0.68;
                self.draw_round_line(cx - d, cy - d, cx + d, cy + d, color, 1.4);
                self.draw_round_line(cx + d, cy - d, cx - d, cy + d, color, 1.4);
            }
            IconGlyph::Maximize => {
                let d = s * 0.68;
                self.stroke_rounded_rect(Rect::new(cx - d, cy - d, d * 2.0, d * 2.0), 1.5, color, 1.3);
            }
            IconGlyph::Minimize => {
                let d = s * 0.72;
                self.draw_round_line(cx - d, cy, cx + d, cy, color, 1.4);
            }
            IconGlyph::ChevronRight => {
                self.draw_round_line(cx - s * 0.3, cy - s * 0.55, cx + s * 0.35, cy, color, w);
                self.draw_round_line(cx + s * 0.35, cy, cx - s * 0.3, cy + s * 0.55, color, w);
            }
            IconGlyph::ChevronDown => {
                self.draw_round_line(cx - s * 0.55, cy - s * 0.3, cx, cy + s * 0.35, color, w);
                self.draw_round_line(cx, cy + s * 0.35, cx + s * 0.55, cy - s * 0.3, color, w);
            }
            IconGlyph::Processes => {
                self.draw_round_line(cx - s * 0.8, cy - s * 0.45, cx + s * 0.8, cy - s * 0.45, color, w);
                self.draw_round_line(cx - s * 0.8, cy, cx + s * 0.8, cy, color, w);
                self.draw_round_line(cx - s * 0.8, cy + s * 0.45, cx + s * 0.5, cy + s * 0.45, color, w);
            }
            IconGlyph::Cpu => {
                self.stroke_rounded_rect(Rect::new(cx - s * 0.65, cy - s * 0.65, s * 1.3, s * 1.3), 2.0, color, w);
                self.fill_rounded_rect(Rect::new(cx - s * 0.25, cy - s * 0.25, s * 0.5, s * 0.5), 1.0, color);
            }
            IconGlyph::Startup => {
                self.draw_round_line(cx, cy - s * 0.85, cx, cy + s * 0.85, color, w);
                self.draw_round_line(cx - s * 0.5, cy - s * 0.35, cx, cy - s * 0.85, color, w);
                self.draw_round_line(cx + s * 0.5, cy - s * 0.35, cx, cy - s * 0.85, color, w);
            }
            IconGlyph::Services => {
                self.stroke_rounded_rect(Rect::new(cx - s * 0.8, cy - s * 0.75, s * 1.6, s * 0.6), 1.8, color, 1.3);
                self.stroke_rounded_rect(Rect::new(cx - s * 0.8, cy + s * 0.15, s * 1.6, s * 0.6), 1.8, color, 1.3);
            }
            IconGlyph::Memory => {
                self.stroke_rounded_rect(Rect::new(cx - s * 0.85, cy - s * 0.5, s * 1.7, s * 1.0), 2.0, color, w);
                self.draw_round_line(cx - s * 0.3, cy - s * 0.5, cx - s * 0.3, cy + s * 0.5, color, 1.2);
                self.draw_round_line(cx + s * 0.3, cy - s * 0.5, cx + s * 0.3, cy + s * 0.5, color, 1.2);
            }
            IconGlyph::Folder => {
                // 极简线性文件夹轮廓
                let l = cx - s * 0.92;
                let r = cx + s * 0.92;
                let t = cy - s * 0.72;
                let b = cy + s * 0.74;
                let tab_x = cx - s * 0.12;
                let neck_y = cy - s * 0.42;
                self.draw_round_line(l, t + 1.0, l, b - 1.0, color, w);
                self.draw_round_line(l + 1.0, b, r - 1.0, b, color, w);
                self.draw_round_line(r, b - 1.0, r, neck_y + 1.0, color, w);
                self.draw_round_line(r - 1.0, neck_y, tab_x + 1.5, neck_y, color, w);
                self.draw_round_line(tab_x + 1.5, neck_y, tab_x - 1.0, t, color, w);
                self.draw_round_line(tab_x - 1.0, t, l + 1.0, t, color, w);
            }
            IconGlyph::Repo => {
                // 极简项目仓卡片图标
                self.stroke_rounded_rect(
                    Rect::new(cx - s * 0.85, cy - s * 0.78, s * 1.7, s * 1.56),
                    2.2,
                    color,
                    w,
                );
                self.draw_round_line(cx - s * 0.85, cy - s * 0.22, cx + s * 0.85, cy - s * 0.22, color, 1.15);
                self.fill_circle(cx - s * 0.42, cy - s * 0.50, 1.05, color);
                self.fill_circle(cx - s * 0.08, cy - s * 0.50, 1.05, color);
            }
            IconGlyph::Module => {
                // 极简 2x2 模块方块图标
                let g = s * 0.14;
                let box_s = s * 0.68;
                for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let rx = if dx < 0.0 { cx - g - box_s } else { cx + g };
                    let ry = if dy < 0.0 { cy - g - box_s } else { cy + g };
                    self.stroke_rounded_rect(Rect::new(rx, ry, box_s, box_s), 1.3, color, 1.2);
                }
            }
            IconGlyph::MoreHorizontal => {
                let rad = (s * 0.22).clamp(1.2, 1.7);
                let dx = s * 0.68;
                self.fill_circle(cx - dx, cy, rad, color);
                self.fill_circle(cx, cy, rad, color);
                self.fill_circle(cx + dx, cy, rad, color);
            }
        }
    }
}

fn to_d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}
