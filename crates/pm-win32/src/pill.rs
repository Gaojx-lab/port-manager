use std::cell::{Cell, RefCell};

use pm_core::to_wide_null;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW,
    DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, GetWindowRect, IDC_HAND,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CREATE, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_core::PCWSTR;

pub const PILL_LOGICAL_W: f32 = 258.0;
pub const PILL_LOGICAL_H: f32 = 38.0;

pub trait PillHandler: 'static {
    fn on_pill_paint(&mut self, hwnd: HWND, dpi: u32);
    fn on_pill_resize(&mut self, hwnd: HWND, width: u32, height: u32);
    fn on_pill_click(&mut self);
    fn on_pill_right_click(&mut self, hwnd: HWND);
    fn on_pill_moved(&mut self, x: i32, y: i32);
}

struct PillState {
    handler: RefCell<Box<dyn PillHandler>>,
    dragging: Cell<bool>,
    moved_during_drag: Cell<bool>,
    drag_start_cursor: Cell<POINT>,
    drag_start_win: Cell<POINT>,
    cloaked_until_first_paint: Cell<bool>,
}

fn ensure_pill_class() -> Vec<u16> {
    let class_name = to_wide_null("PortManagerFloatingPillWnd");
    // SAFETY: registering floating pill window class.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    }
    class_name
}

/// 创建高 DPI 置顶桌面悬浮胶囊窗（参考 Velt Floating Pill）
pub fn create_pill_window<H: PillHandler>(
    owner: HWND,
    saved_pos: Option<(i32, i32)>,
    handler: H,
) -> Option<HWND> {
    let class_name = ensure_pill_class();
    // SAFETY: querying DPI and primary monitor work area.
    let (dpi, work) = unsafe {
        let dpi = GetDpiForWindow(owner).max(96);
        let mon = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        };
        (dpi, work)
    };
    let scale = dpi as f32 / 96.0;
    let w = (PILL_LOGICAL_W * scale).round() as i32;
    let h = (PILL_LOGICAL_H * scale).round() as i32;
    let (x, y) = saved_pos.unwrap_or((work.right - w - 24, work.bottom - h - 24));
    let x = x.clamp(work.left, (work.right - w).max(work.left));
    let y = y.clamp(work.top, (work.bottom - h).max(work.top));

    let state = Box::new(PillState {
        handler: RefCell::new(Box::new(handler)),
        dragging: Cell::new(false),
        moved_during_drag: Cell::new(false),
        drag_start_cursor: Cell::new(POINT::default()),
        drag_start_win: Cell::new(POINT::default()),
        cloaked_until_first_paint: Cell::new(true),
    });
    let state_ptr = Box::into_raw(state);

    // SAFETY: creating topmost tool window for floating pill.
    let hwnd = unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(hinst.into()),
            Some(state_ptr.cast()),
        )
    };
    let Ok(hwnd) = hwnd else {
        unsafe {
            let _ = Box::from_raw(state_ptr);
        }
        return None;
    };

    unsafe {
        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        crate::set_window_cloaked(hwnd, true);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = UpdateWindow(hwnd);
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PillState;
        if !ptr.is_null() && (*ptr).cloaked_until_first_paint.replace(false) {
            crate::uncloak_after_present(hwnd);
        }
    }
    Some(hwnd)
}

pub fn set_pill_visible(hwnd: HWND, visible: bool) {
    // SAFETY: showing or hiding existing pill HWND.
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

pub fn invalidate_pill(hwnd: HWND) {
    // SAFETY: triggering repaint on pill HWND.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn get_pill_pos(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rc = RECT::default();
    // SAFETY: querying current screen coordinates of pill HWND.
    unsafe { GetWindowRect(hwnd, &mut rc) }
        .ok()
        .map(|_| (rc.left, rc.top))
}

pub fn destroy_pill_window(hwnd: HWND) {
    // SAFETY: destroying pill HWND; WM_DESTROY frees PillState.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn pill_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PillState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            unsafe {
                let cur = LoadCursorW(None, IDC_HAND).unwrap_or_default();
                SetCursor(Some(cur));
            }
            LRESULT(1)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_pill_resize(hwnd, w, h);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dpi = unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                GetDpiForWindow(hwnd).max(96)
            };
            let painted = if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_pill_paint(hwnd, dpi);
                true
            } else {
                false
            };
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if painted && state.cloaked_until_first_paint.replace(false) {
                crate::uncloak_after_present(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mut cur = POINT::default();
            let mut rc = RECT::default();
            unsafe {
                let _ = GetCursorPos(&mut cur);
                let _ = GetWindowRect(hwnd, &mut rc);
                SetCapture(hwnd);
            }
            state.dragging.set(true);
            state.moved_during_drag.set(false);
            state.drag_start_cursor.set(cur);
            state.drag_start_win.set(POINT {
                x: rc.left,
                y: rc.top,
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging.get() {
                let mut cur = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut cur);
                }
                let sc = state.drag_start_cursor.get();
                let dx = cur.x - sc.x;
                let dy = cur.y - sc.y;
                if dx.abs() > 3 || dy.abs() > 3 {
                    state.moved_during_drag.set(true);
                    let sw = state.drag_start_win.get();
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            sw.x + dx,
                            sw.y + dy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.dragging.replace(false) {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if state.moved_during_drag.get() {
                    if let Some((x, y)) = get_pill_pos(hwnd)
                        && let Ok(mut hdl) = state.handler.try_borrow_mut()
                    {
                        hdl.on_pill_moved(x, y);
                    }
                } else if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                    hdl.on_pill_click();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_pill_click();
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_pill_right_click(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = Box::from_raw(ptr);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
