use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use pm_core::to_wide_null;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW, IDC_ARROW,
    IDC_HAND, LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SW_SHOW,
    SetCursor, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, WA_INACTIVE,
    WM_ACTIVATE, WM_CANCELMODE, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NULL, WM_PAINT, WM_SETCURSOR, WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_core::PCWSTR;

use crate::physical_to_dip;

pub trait PopupMenuHandler: 'static {
    fn on_menu_paint(&mut self, hwnd: HWND, hover: Option<(f32, f32)>);
    fn on_menu_resize(&mut self, hwnd: HWND, width: u32, height: u32);
    fn hit_test_command(&self, lx: f32, ly: f32) -> Option<usize>;
}

struct MenuState {
    handler: RefCell<Box<dyn PopupMenuHandler>>,
    dpi: Cell<u32>,
    hover: Cell<Option<(f32, f32)>>,
    tracking_leave: Cell<bool>,
    selected: Cell<Option<usize>>,
    done: Cell<bool>,
}

fn ensure_popup_class() -> Vec<u16> {
    let class_name = to_wide_null("PortManagerPopupMenuWnd");
    // SAFETY: registering popup window class (idempotent if already registered).
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    }
    class_name
}

fn clamp_popup_rect(pt: POINT, logical_w: f32, logical_h: f32, dpi: u32, prefer_above: bool) -> RECT {
    let scale = dpi.max(96) as f32 / 96.0;
    let w = (logical_w * scale).round() as i32;
    let h = (logical_h * scale).round() as i32;

    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    // SAFETY: querying monitor work area containing cursor point.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            work = mi.rcWork;
        }
    }

    let mut y = if prefer_above { pt.y - h - 6 } else { pt.y + 4 };
    if prefer_above && y < work.top + 4 {
        y = pt.y + 6;
    }
    if !prefer_above && y + h > work.bottom - 4 {
        y = pt.y - h - 4;
    }
    let x = pt
        .x
        .clamp(work.left + 4, (work.right - w - 4).max(work.left + 4));
    let y = y.clamp(work.top + 4, (work.bottom - h - 4).max(work.top + 4));
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// 在鼠标位置弹出 Direct2D 自绘无边框菜单，阻塞返回选中的命令索引（或 `None`）
pub fn show_popup_menu<H: PopupMenuHandler>(
    owner: HWND,
    logical_w: f32,
    logical_h: f32,
    prefer_above: bool,
    handler: H,
) -> Option<usize> {
    let class_name = ensure_popup_class();
    let mut pt = POINT::default();
    // SAFETY: reading cursor position and owner DPI.
    let dpi = unsafe {
        let _ = GetCursorPos(&mut pt);
        GetDpiForWindow(owner).max(96)
    };
    let rect = clamp_popup_rect(pt, logical_w, logical_h, dpi, prefer_above);

    let state = Box::new(MenuState {
        handler: RefCell::new(Box::new(handler)),
        dpi: Cell::new(dpi),
        hover: Cell::new(None),
        tracking_leave: Cell::new(false),
        selected: Cell::new(None),
        done: Cell::new(false),
    });
    let state_ptr = Box::into_raw(state);

    // SAFETY: creating topmost borderless popup menu window.
    let hwnd = unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP | WS_CLIPCHILDREN,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(hinst.into()),
            Some(state_ptr.cast()),
        )
    };
    let Ok(hwnd) = hwnd else {
        // SAFETY: reclaim allocation on CreateWindowExW failure.
        unsafe {
            let _ = Box::from_raw(state_ptr);
        }
        return None;
    };

    // SAFETY: applying rounded corners and showing popup menu with focus.
    unsafe {
        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }

    let mut msg = MSG::default();
    // SAFETY: nested modal message loop until menu closes; never consumes/injects WM_QUIT.
    unsafe {
        while !(*state_ptr).done.get() {
            let ret = GetMessageW(&mut msg, None, 0, 0).0;
            if ret <= 0 {
                if ret == 0 {
                    // 真正的外部 WM_QUIT 需原样回传给主消息循环
                    PostQuitMessage(msg.wParam.0 as i32);
                }
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: popup window is destroyed before reclaiming MenuState.
    let selected = unsafe {
        let sel = (*state_ptr).selected.get();
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
        let _ = Box::from_raw(state_ptr);
        sel
    };
    selected
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        // SAFETY: lparam is CREATESTRUCTW containing MenuState pointer.
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }

    // SAFETY: retrieving stored MenuState pointer from GWLP_USERDATA.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const MenuState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_menu_resize(hwnd, w, h);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: BeginPaint/EndPaint pair for hwnd.
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_menu_paint(hwnd, state.hover.get());
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let dpi = state.dpi.get().max(96);
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            state.hover.set(Some((lx, ly)));
            if !state.tracking_leave.replace(true) {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave.set(false);
            state.hover.set(None);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let hand = state
                .hover
                .get()
                .and_then(|(x, y)| state.handler.try_borrow().ok()?.hit_test_command(x, y))
                .is_some();
            unsafe {
                let cur = LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).unwrap_or_default();
                SetCursor(Some(cur));
            }
            LRESULT(1)
        }
        WM_LBUTTONUP => {
            let dpi = state.dpi.get().max(96);
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            let hit = state
                .handler
                .try_borrow()
                .ok()
                .and_then(|h| h.hit_test_command(lx, ly));
            state.selected.set(hit);
            close_popup_menu(hwnd, state);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                close_popup_menu(hwnd, state);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                close_popup_menu(hwnd, state);
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_DESTROY => {
            let _ = ptr as *const c_void;
            close_popup_menu(hwnd, state);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn close_popup_menu(hwnd: HWND, state: &MenuState) {
    state.done.set(true);
    // 投递无害 WM_NULL 唤醒嵌套 GetMessageW，绝不使用 PostQuitMessage 污染主窗口线程队列
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{PM_NOREMOVE, PeekMessageW, WM_QUIT};

    #[test]
    fn close_popup_menu_does_not_leak_wm_quit() {
        struct DummyHandler;
        impl PopupMenuHandler for DummyHandler {
            fn on_menu_paint(&mut self, _hwnd: HWND, _hover: Option<(f32, f32)>) {}
            fn on_menu_resize(&mut self, _hwnd: HWND, _width: u32, _height: u32) {}
            fn hit_test_command(&self, _lx: f32, _ly: f32) -> Option<usize> {
                None
            }
        }

        let state = MenuState {
            handler: RefCell::new(Box::new(DummyHandler)),
            dpi: Cell::new(96),
            hover: Cell::new(None),
            tracking_leave: Cell::new(false),
            selected: Cell::new(None),
            done: Cell::new(false),
        };
        close_popup_menu(HWND::default(), &state);
        assert!(state.done.get());

        let mut msg = MSG::default();
        let has_quit =
            unsafe { PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_NOREMOVE).as_bool() };
        assert!(!has_quit, "closing popup menu must never post WM_QUIT");
    }
}
