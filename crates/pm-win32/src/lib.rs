//! `pm-win32`: 对标 Velt 的原生 Win32 窗口外壳（无边框圆角主窗、Per-Monitor V2 DPI、托盘、全局热键、IME 定位、剪贴板、文件对话框、单实例互斥与桌面悬浮胶囊）。

pub mod hotkey;
pub mod pill;
pub mod popup_menu;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use pm_core::{decode_utf16_nul, to_wide_null};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM,
    LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_CLOAK, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT, ScreenToClient, UpdateWindow,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, GetDpiForWindow,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM, ImmGetContext, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
    FileOpenDialog, HDROP, IFileOpenDialog, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, SIGDN_FILESYSPATH, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CREATESTRUCTW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GWLP_USERDATA, GetClientRect,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, ICON_BIG, ICON_SMALL,
    IDC_ARROW, IDC_HAND, IDC_IBEAM, IDI_APPLICATION, IMAGE_ICON, IsIconic, IsWindowVisible,
    IsZoomed, KillTimer, LR_DEFAULTSIZE, LR_SHARED, LoadCursorW, LoadIconW, LoadImageW,
    MINMAXINFO, MSG, NCCALCSIZE_PARAMS, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SC_MAXIMIZE, SC_RESTORE, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, WM_APP, WM_CHAR, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_HOTKEY, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SETICON, WM_SIZE,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};
use windows_core::{BOOL, PCWSTR, PWSTR};

pub use hotkey::{
    TOGGLE_WINDOW_HOTKEY_ID, is_alt_down, is_ctrl_down, is_shift_down,
    register_default_toggle_hotkey, unregister_default_toggle_hotkey,
};
pub use pill::{
    PILL_LOGICAL_H, PILL_LOGICAL_W, PillHandler, create_pill_window, destroy_pill_window,
    get_pill_pos, invalidate_pill, set_pill_visible,
};
pub use popup_menu::{PopupMenuHandler, show_popup_menu};

pub const MAIN_WND_CLASS: &str = "PortManagerRustDirect2DMainWnd";
pub const SINGLE_INSTANCE_MUTEX: &str = r"Local\PortManager_RustNative_SingleInstance_v3";

pub const WM_APP_WORKER_READY: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;
pub const WM_APP_ACTIVATE_INSTANCE: u32 = WM_APP + 3;
const TICK_TIMER_ID: usize = 1;
const FORCE_CLOSE_WPARAM: usize = 0x504D_5154;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    Hand,
    IBeam,
}

pub struct WindowConfig {
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub min_width: i32,
    pub min_height: i32,
    pub start_minimized: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Porttools - 端口与进程管理".to_owned(),
            width: 1280,
            height: 820,
            min_width: 960,
            min_height: 620,
            start_minimized: false,
        }
    }
}

/// 主窗口事件处理器接口（在 UI 线程调用）
pub trait WindowHandler: 'static {
    fn on_create(&mut self, hwnd: HWND, dpi: u32);
    fn on_paint(&mut self, hwnd: HWND);
    fn on_resize(&mut self, hwnd: HWND, width: u32, height: u32);
    fn on_dpi_changed(&mut self, hwnd: HWND, dpi: u32);
    fn on_mouse_move(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_leave(&mut self, _hwnd: HWND) {}
    fn on_mouse_down(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_up(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_right_up(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_double_click(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_wheel(&mut self, hwnd: HWND, x: f32, y: f32, delta: f32);
    fn on_key_down(&mut self, hwnd: HWND, vk: u16, ctrl: bool, shift: bool, alt: bool);
    fn on_key_up(&mut self, hwnd: HWND, vk: u16, ctrl: bool);
    fn on_char(&mut self, hwnd: HWND, ch: char);
    fn on_timer(&mut self, hwnd: HWND);
    fn on_worker_ready(&mut self, hwnd: HWND);
    fn on_files_dropped(&mut self, hwnd: HWND, paths: Vec<String>);
    fn on_hotkey(&mut self, hwnd: HWND, id: i32);
    fn on_tray_click(&mut self, hwnd: HWND);
    fn on_tray_right_click(&mut self, hwnd: HWND);
    fn on_activate_instance(&mut self, hwnd: HWND);
    /// 返回 `true` 拦截默认关闭（用于关闭守卫弹窗）
    fn on_close_requested(&mut self, hwnd: HWND) -> bool;
    fn on_destroy(&mut self, hwnd: HWND);
    fn is_caption_drag_area(&self, x: f32, y: f32) -> bool;
    fn cursor_at(&self, x: f32, y: f32) -> CursorKind;
    fn ime_anchor_dip(&self) -> Option<(f32, f32)>;
}

struct MainWndState {
    handler: RefCell<Box<dyn WindowHandler>>,
    dpi: Cell<u32>,
    min_w: i32,
    min_h: i32,
    tracking_leave: Cell<bool>,
    taskbar_created_msg: u32,
    last_mouse_dip: Cell<(f32, f32)>,
    cloaked_until_first_paint: Cell<bool>,
    pending_resize: Cell<Option<(u32, u32)>>,
}

// ==================== DPI 与坐标换算 ====================

pub fn enable_per_monitor_dpi() {
    // SAFETY: configuring Per-Monitor V2 DPI awareness before window creation.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn get_window_dpi(hwnd: HWND) -> u32 {
    // SAFETY: querying DPI for live HWND.
    unsafe { GetDpiForWindow(hwnd).max(96) }
}

pub fn dip_to_physical(dip: f32, dpi: u32) -> i32 {
    (dip * (dpi.max(96) as f32 / 96.0)).round() as i32
}

pub fn physical_to_dip(px: i16, dpi: u32) -> f32 {
    (px as f32) * 96.0 / (dpi.max(96) as f32)
}

// ==================== 单实例互斥锁 ====================

pub struct SingleInstanceGuard {
    handle: Option<HANDLE>,
}

impl SingleInstanceGuard {
    /// 尝试获取命名互斥锁；返回 `Ok(Some(guard))` 表示首次实例，`Ok(None)` 表示已有实例运行
    pub fn acquire(name: &str) -> Result<Option<Self>, String> {
        let wname = to_wide_null(name);
        // SAFETY: CreateMutexW with valid NUL-terminated UTF-16 name.
        let h = unsafe { CreateMutexW(None, true, PCWSTR(wname.as_ptr())) }
            .map_err(|e| format!("创建单实例互斥锁失败: {e}"))?;
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            unsafe {
                let _ = CloseHandle(h);
            }
            return Ok(None);
        }
        Ok(Some(Self { handle: Some(h) }))
    }

    pub fn release(&mut self) {
        if let Some(h) = self.handle.take() {
            // SAFETY: releasing and closing owned mutex handle.
            unsafe {
                let _ = ReleaseMutex(h);
                let _ = CloseHandle(h);
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.release();
    }
}

/// 唤醒已运行的单实例主窗口
pub fn wake_existing_instance() -> bool {
    let wcls = to_wide_null(MAIN_WND_CLASS);
    // SAFETY: finding existing window by unique class name and posting wake message.
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(wcls.as_ptr()), PCWSTR::null())
            && !hwnd.0.is_null()
        {
            let _ = PostMessageW(Some(hwnd), WM_APP_ACTIVATE_INSTANCE, WPARAM(0), LPARAM(0));
            return true;
        }
    }
    false
}

// ==================== 窗口控制辅助 ====================

pub fn invalidate_window(hwnd: HWND) {
    // SAFETY: triggering repaint on valid HWND.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn post_worker_ready(hwnd: HWND) {
    // SAFETY: thread-safe Win32 message post to UI thread HWND.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP_WORKER_READY, WPARAM(0), LPARAM(0));
    }
}

pub fn set_window_dark_mode(hwnd: HWND, dark: bool) {
    let val: BOOL = BOOL::from(dark);
    // SAFETY: setting DWMWA_USE_IMMERSIVE_DARK_MODE attribute.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&val as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        );
    }
}

pub(crate) fn set_window_cloaked(hwnd: HWND, cloaked: bool) {
    let val: BOOL = BOOL::from(cloaked);
    // SAFETY: toggling DWMWA_CLOAK on our own top-level HWND to prevent unpainted first-frame flash.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&val as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        );
    }
}

pub(crate) fn uncloak_after_present(hwnd: HWND) {
    // SAFETY: waiting for DWM to latch the just-presented Direct2D frame before uncloaking.
    unsafe {
        let _ = DwmFlush();
    }
    set_window_cloaked(hwnd, false);
}

pub fn show_and_focus_window(hwnd: HWND) {
    // SAFETY: restoring, showing, and focusing main window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn hide_window(hwnd: HWND) {
    // SAFETY: hiding main window to tray/background.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

pub fn minimize_window(hwnd: HWND) {
    // SAFETY: minimizing main window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
}

fn update_window_corner_preference(hwnd: HWND, maximized: bool) {
    let corner: DWM_WINDOW_CORNER_PREFERENCE = if maximized {
        DWMWCP_DONOTROUND
    } else {
        DWMWCP_ROUND
    };
    // SAFETY: toggling Win11 rounded/square corners based on maximized state.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
    }
}

pub fn toggle_maximize_window(hwnd: HWND) {
    // 使用 PostMessageW(WM_SYSCOMMAND) 异步派发最大化/还原，彻底避免在 WM_LBUTTONUP / WM_LBUTTONDBLCLK
    // 持有 handler RefCell 借用期间同步重入 WM_SIZE 导致 on_resize 被跳过，同时保留原生缩放动画。
    unsafe {
        let cmd = if IsZoomed(hwnd).as_bool() {
            SC_RESTORE
        } else {
            SC_MAXIMIZE
        };
        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0));
    }
}

pub fn is_window_maximized(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd).as_bool() }
}

pub fn is_window_visible_and_active(hwnd: HWND) -> bool {
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetForegroundWindow() == hwnd
    }
}

pub fn force_close_window(hwnd: HWND) {
    // SAFETY: posting force-close marker to bypass close guard.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(FORCE_CLOSE_WPARAM), LPARAM(0));
    }
}

pub fn client_size_physical(hwnd: HWND) -> (u32, u32) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    ((rc.right - rc.left).max(1) as u32, (rc.bottom - rc.top).max(1) as u32)
}

// ==================== 系统托盘 ====================

fn load_app_icon() -> windows::Win32::UI::WindowsAndMessaging::HICON {
    // SAFETY: loading embedded icon resource ID 1, fallback to default application icon.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        if let Ok(h) = LoadImageW(
            Some(hinst.into()),
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        ) && !h.0.is_null()
        {
            return windows::Win32::UI::WindowsAndMessaging::HICON(h.0);
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

fn fill_tray_tip(dst: &mut [u16; 128], text: &str) {
    dst.fill(0);
    for (i, u) in text.encode_utf16().take(127).enumerate() {
        dst[i] = u;
    }
}

pub fn add_tray_icon(hwnd: HWND, tooltip: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: load_app_icon(),
        ..Default::default()
    };
    fill_tray_tip(&mut nid.szTip, tooltip);
    // SAFETY: nid is fully initialized.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

pub fn update_tray_tooltip(hwnd: HWND, tooltip: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_TIP,
        ..Default::default()
    };
    fill_tray_tip(&mut nid.szTip, tooltip);
    // SAFETY: modifying existing tray tooltip.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    // SAFETY: removing tray icon owned by hwnd.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

// ==================== 剪贴板 UTF-16 ====================

const CF_UNICODETEXT: u32 = 13;

pub fn clipboard_set_text(hwnd: HWND, text: &str) -> bool {
    let wide = to_wide_null(text);
    let bytes = wide.len() * 2;
    // SAFETY: standard Win32 clipboard sequence with GMEM_MOVEABLE global buffer.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes);
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(hmem));
        }
        let _ = CloseClipboard();
        ok
    }
}

pub fn clipboard_get_text(hwnd: HWND) -> Option<String> {
    // SAFETY: reading CF_UNICODETEXT from clipboard safely.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return None;
        }
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let res = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hmem = HGLOBAL(h.0);
            let ptr = GlobalLock(hmem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 65_536 && *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(hmem);
            Some(s)
        })();
        let _ = CloseClipboard();
        res
    }
}

// ==================== 原生文件 / 文件夹 / 保存对话框 ====================

/// 弹出原生现代文件夹选择框（COM `IFileOpenDialog` + `FOS_PICKFOLDERS`）
pub fn pick_folder_dialog(owner: HWND, title: &str) -> Option<PathBuf> {
    // SAFETY: apartment-threaded COM call scoped cleanly within dialog invocation.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dlg: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST).ok()?;
            let wtitle = to_wide_null(title);
            let _ = dlg.SetTitle(PCWSTR(wtitle.as_ptr()));
            dlg.Show(Some(owner)).ok()?;
            let item = dlg.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0.cast()));
            s.map(PathBuf::from)
        })();
        if should_uninit {
            CoUninitialize();
        }
        result
    }
}

/// 弹出原生文件打开对话框（`filter` 使用 `\0` 分隔对，结尾双 `\0`）
pub fn pick_open_file_dialog(
    owner: HWND,
    title: &str,
    filter_pairs: &[(&str, &str)],
    allow_multi: bool,
) -> Vec<PathBuf> {
    let mut filter = Vec::<u16>::new();
    for (desc, pat) in filter_pairs {
        filter.extend(desc.encode_utf16());
        filter.push(0);
        filter.extend(pat.encode_utf16());
        filter.push(0);
    }
    filter.push(0);

    let wtitle = to_wide_null(title);
    let mut file_buf = vec![0u16; 16_384];
    let mut flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if allow_multi {
        flags |= OFN_ALLOWMULTISELECT;
    }

    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(wtitle.as_ptr()),
        Flags: flags,
        ..Default::default()
    };

    // SAFETY: ofn pointers remain live across GetOpenFileNameW.
    if !unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        return Vec::new();
    }

    if !allow_multi {
        let s = decode_utf16_nul(&file_buf);
        return if s.is_empty() {
            Vec::new()
        } else {
            vec![PathBuf::from(s)]
        };
    }

    // 多选格式：dir\0file1\0file2\0\0 或单选 fullpath\0\0
    let mut parts = Vec::new();
    let mut start = 0usize;
    for (i, &u) in file_buf.iter().enumerate() {
        if u == 0 {
            if i == start {
                break;
            }
            parts.push(String::from_utf16_lossy(&file_buf[start..i]));
            start = i + 1;
        }
    }
    match parts.len() {
        0 => Vec::new(),
        1 => vec![PathBuf::from(&parts[0])],
        _ => {
            let dir = PathBuf::from(&parts[0]);
            parts[1..].iter().map(|f| dir.join(f)).collect()
        }
    }
}

/// 弹出原生文件保存对话框
pub fn pick_save_file_dialog(
    owner: HWND,
    title: &str,
    default_name: &str,
    filter_pairs: &[(&str, &str)],
) -> Option<PathBuf> {
    let mut filter = Vec::<u16>::new();
    for (desc, pat) in filter_pairs {
        filter.extend(desc.encode_utf16());
        filter.push(0);
        filter.extend(pat.encode_utf16());
        filter.push(0);
    }
    filter.push(0);

    let wtitle = to_wide_null(title);
    let mut file_buf = vec![0u16; 4096];
    for (i, u) in default_name.encode_utf16().take(file_buf.len() - 1).enumerate() {
        file_buf[i] = u;
    }

    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(wtitle.as_ptr()),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    // SAFETY: ofn pointers remain live across GetSaveFileNameW.
    if unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        let s = decode_utf16_nul(&file_buf);
        (!s.is_empty()).then(|| PathBuf::from(s))
    } else {
        None
    }
}

// ==================== IME 候选框锚点定位 ====================

pub fn sync_ime_position(hwnd: HWND, dip_x: f32, dip_y: f32) {
    let dpi = get_window_dpi(hwnd);
    let pt = POINT {
        x: dip_to_physical(dip_x, dpi),
        y: dip_to_physical(dip_y, dpi),
    };
    // SAFETY: standard ImmGetContext / ImmReleaseContext pair on UI thread.
    unsafe {
        let himc = ImmGetContext(hwnd);
        if !himc.0.is_null() {
            let cf = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: pt,
                rcArea: RECT::default(),
            };
            let _ = ImmSetCompositionWindow(himc, &cf);
            let cand = CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_CANDIDATEPOS,
                ptCurrentPos: pt,
                rcArea: RECT::default(),
            };
            let _ = ImmSetCandidateWindow(himc, &cand);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }
}

// ==================== 主窗口创建与消息循环 ====================

pub fn run_window<H: WindowHandler>(cfg: WindowConfig, handler: H) -> Result<(), String> {
    enable_per_monitor_dpi();
    let class_w = to_wide_null(MAIN_WND_CLASS);
    let title_w = to_wide_null(&cfg.title);
    let taskbar_msg_w = to_wide_null("TaskbarCreated");

    // SAFETY: registering main window class and creating frameless resizable window.
    let (hwnd, state_ptr) = unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW 失败: {e}"))?;
        let app_icon = load_app_icon();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinst.into(),
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let sys_dpi = GetDpiForSystem().max(96);
        let phys_w = dip_to_physical(cfg.width as f32, sys_dpi);
        let phys_h = dip_to_physical(cfg.height as f32, sys_dpi);

        let mut x = 120;
        let mut y = 80;
        let mon = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let ww = mi.rcWork.right - mi.rcWork.left;
            let wh = mi.rcWork.bottom - mi.rcWork.top;
            x = mi.rcWork.left + ((ww - phys_w) / 2).max(0);
            y = mi.rcWork.top + ((wh - phys_h) / 2).max(0);
        }

        let taskbar_created_msg = RegisterWindowMessageW(PCWSTR(taskbar_msg_w.as_ptr()));
        let state = Box::new(MainWndState {
            handler: RefCell::new(Box::new(handler)),
            dpi: Cell::new(sys_dpi),
            min_w: cfg.min_width,
            min_h: cfg.min_height,
            tracking_leave: Cell::new(false),
            taskbar_created_msg,
            last_mouse_dip: Cell::new((0.0, 0.0)),
            cloaked_until_first_paint: Cell::new(true),
            pending_resize: Cell::new(None),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
            x,
            y,
            phys_w,
            phys_h,
            None,
            None,
            Some(hinst.into()),
            Some(state_ptr.cast()),
        )
        .map_err(|e| {
            let _ = Box::from_raw(state_ptr);
            format!("CreateWindowExW 失败: {e}")
        })?;

        let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(app_icon.0 as isize)));
        let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(app_icon.0 as isize)));

        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        DragAcceptFiles(hwnd, true);
        let _ = SetTimer(Some(hwnd), TICK_TIMER_ID, 250, None);

        set_window_cloaked(hwnd, true);
        if !cfg.start_minimized {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = InvalidateRect(Some(hwnd), None, false);
            let _ = UpdateWindow(hwnd);
            if (*state_ptr).cloaked_until_first_paint.replace(false) {
                uncloak_after_present(hwnd);
            }
        }
        (hwnd, state_ptr)
    };

    let mut msg = MSG::default();
    // SAFETY: standard Win32 message pump until WM_QUIT.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(Some(hwnd), TICK_TIMER_ID);
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = Box::from_raw(state_ptr);
    }
    Ok(())
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        unsafe {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            let ptr = cs.lpCreateParams as *const MainWndState;
            if !ptr.is_null() {
                let state = &*ptr;
                let dpi = GetDpiForWindow(hwnd).max(96);
                state.dpi.set(dpi);
                if let Ok(mut h) = state.handler.try_borrow_mut() {
                    h.on_create(hwnd, dpi);
                }
            }
        }
        return LRESULT(0);
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const MainWndState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*ptr };

    if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
        add_tray_icon(hwnd, "Porttools - 端口与进程管理");
        return LRESULT(0);
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                // 最大化时自动裁剪越界边框，保证窗口完美贴合工作区不遮挡任务栏
                unsafe {
                    if IsZoomed(hwnd).as_bool() {
                        let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(mon, &mut mi).as_bool() {
                            params.rgrc[0] = mi.rcWork;
                        }
                    }
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            unsafe {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = state.dpi.get().max(96);
                mmi.ptMinTrackSize.x = dip_to_physical(state.min_w as f32, dpi);
                mmi.ptMinTrackSize.y = dip_to_physical(state.min_h as f32, dpi);
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                    mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                    mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                    mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let mut rc = RECT::default();
            let maximized = unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
                let _ = GetClientRect(hwnd, &mut rc);
                IsZoomed(hwnd).as_bool()
            };
            let border = dip_to_physical(6.0, state.dpi.get());
            if !maximized {
                let left = pt.x < border;
                let right = pt.x >= rc.right - border;
                let top = pt.y < border;
                let bottom = pt.y >= rc.bottom - border;
                match (left, right, top, bottom) {
                    (true, _, true, _) => return LRESULT(HTTOPLEFT as isize),
                    (_, true, true, _) => return LRESULT(HTTOPRIGHT as isize),
                    (true, _, _, true) => return LRESULT(HTBOTTOMLEFT as isize),
                    (_, true, _, true) => return LRESULT(HTBOTTOMRIGHT as isize),
                    (true, _, _, _) => return LRESULT(HTLEFT as isize),
                    (_, true, _, _) => return LRESULT(HTRIGHT as isize),
                    (_, _, true, _) => return LRESULT(HTTOP as isize),
                    (_, _, _, true) => return LRESULT(HTBOTTOM as isize),
                    _ => {}
                }
            }
            let lx = physical_to_dip(pt.x as i16, state.dpi.get());
            let ly = physical_to_dip(pt.y as i16, state.dpi.get());
            let is_drag = state
                .handler
                .try_borrow()
                .ok()
                .is_some_and(|h| h.is_caption_drag_area(lx, ly));
            LRESULT(if is_drag { HTCAPTION } else { HTCLIENT } as isize)
        }
        WM_SETCURSOR => {
            let ht = (lparam.0 & 0xFFFF) as u32;
            if ht == HTCLIENT {
                let (lx, ly) = state.last_mouse_dip.get();
                let kind = state
                    .handler
                    .try_borrow()
                    .ok()
                    .map(|h| h.cursor_at(lx, ly))
                    .unwrap_or(CursorKind::Arrow);
                let idc = match kind {
                    CursorKind::Arrow => IDC_ARROW,
                    CursorKind::Hand => IDC_HAND,
                    CursorKind::IBeam => IDC_IBEAM,
                };
                unsafe {
                    let cur = LoadCursorW(None, idc).unwrap_or_default();
                    SetCursor(Some(cur));
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            update_window_corner_preference(hwnd, zoomed);
            if w > 0 && h > 0 {
                if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                    state.pending_resize.set(None);
                    hdl.on_resize(hwnd, w, h);
                } else {
                    state.pending_resize.set(Some((w, h)));
                    invalidate_window(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 & 0xFFFF) as u32).max(96);
            state.dpi.set(new_dpi);
            unsafe {
                let suggested = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_dpi_changed(hwnd, new_dpi);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            let painted = if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                if let Some((pw, ph)) = state.pending_resize.take() {
                    hdl.on_resize(hwnd, pw, ph);
                }
                hdl.on_paint(hwnd);
                true
            } else {
                false
            };
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if painted
                && state.cloaked_until_first_paint.get()
                && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
            {
                state.cloaked_until_first_paint.set(false);
                uncloak_after_present(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let dpi = state.dpi.get();
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            state.last_mouse_dip.set((lx, ly));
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
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_move(hwnd, lx, ly);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave.set(false);
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_leave(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let dpi = state.dpi.get();
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_down(hwnd, lx, ly);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let dpi = state.dpi.get();
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_up(hwnd, lx, ly);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let dpi = state.dpi.get();
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_double_click(hwnd, lx, ly);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let dpi = state.dpi.get();
            let lx = physical_to_dip((lparam.0 & 0xFFFF) as i16, dpi);
            let ly = physical_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16, dpi);
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_right_up(hwnd, lx, ly);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let dpi = state.dpi.get();
            let lx = physical_to_dip(pt.x as i16, dpi);
            let ly = physical_to_dip(pt.y as i16, dpi);
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_mouse_wheel(hwnd, lx, ly, delta);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_key_down(hwnd, vk, is_ctrl_down(), is_shift_down(), is_alt_down());
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_key_up(hwnd, vk, is_ctrl_down());
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32)
                && let Ok(mut hdl) = state.handler.try_borrow_mut()
            {
                hdl.on_char(hwnd, ch);
            }
            LRESULT(0)
        }
        WM_IME_STARTCOMPOSITION => {
            let anchor = state
                .handler
                .try_borrow()
                .ok()
                .and_then(|h| h.ime_anchor_dip());
            if let Some((ax, ay)) = anchor {
                sync_ime_position(hwnd, ax, ay);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let mut paths = Vec::new();
            unsafe {
                let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                for idx in 0..count {
                    let len = DragQueryFileW(hdrop, idx, None);
                    if len > 0 {
                        let mut buf = vec![0u16; len as usize + 1];
                        DragQueryFileW(hdrop, idx, Some(&mut buf));
                        let s = decode_utf16_nul(&buf);
                        if !s.is_empty() {
                            paths.push(s);
                        }
                    }
                }
                DragFinish(hdrop);
            }
            if !paths.is_empty()
                && let Ok(mut hdl) = state.handler.try_borrow_mut()
            {
                hdl.on_files_dropped(hwnd, paths);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TICK_TIMER_ID
                && let Ok(mut hdl) = state.handler.try_borrow_mut()
            {
                hdl.on_timer(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_WORKER_READY => {
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_worker_ready(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_ACTIVATE_INSTANCE => {
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_activate_instance(hwnd);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_hotkey(hwnd, wparam.0 as i32);
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                    hdl.on_tray_click(hwnd);
                }
            } else if ev == WM_RBUTTONUP
                && let Ok(mut hdl) = state.handler.try_borrow_mut()
            {
                hdl.on_tray_right_click(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if wparam.0 != FORCE_CLOSE_WPARAM {
                let prevent = state
                    .handler
                    .try_borrow_mut()
                    .ok()
                    .is_some_and(|mut h| h.on_close_requested(hwnd));
                if prevent {
                    return LRESULT(0);
                }
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Ok(mut hdl) = state.handler.try_borrow_mut() {
                hdl.on_destroy(hwnd);
            }
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_mutex_blocks_duplicate_and_recovers_after_release() {
        let name = format!(r"Local\PM_Test_Mutex_{}", std::process::id());
        let mut g1 = SingleInstanceGuard::acquire(&name)
            .expect("first acquire")
            .expect("should hold lock");
        let g2 = SingleInstanceGuard::acquire(&name).expect("second acquire");
        assert!(g2.is_none());
        g1.release();
        let g3 = SingleInstanceGuard::acquire(&name).expect("third acquire");
        assert!(g3.is_some());
    }
}
