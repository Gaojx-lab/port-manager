use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey,
    UnregisterHotKey, VK_CONTROL, VK_MENU, VK_SHIFT,
};

pub const TOGGLE_WINDOW_HOTKEY_ID: i32 = 0x504D;
const VK_P: u32 = 0x50;

/// 注册全局热键 `Ctrl + Alt + P`（呼出或隐藏主控制台窗口）
pub fn register_default_toggle_hotkey(hwnd: HWND) -> bool {
    // SAFETY: hwnd is a valid window owned by the calling UI thread.
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), TOGGLE_WINDOW_HOTKEY_ID);
        RegisterHotKey(
            Some(hwnd),
            TOGGLE_WINDOW_HOTKEY_ID,
            HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0),
            VK_P,
        )
        .is_ok()
    }
}

pub fn unregister_default_toggle_hotkey(hwnd: HWND) {
    // SAFETY: unregistering hotkey slot owned by hwnd.
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), TOGGLE_WINDOW_HOTKEY_ID);
    }
}

pub fn is_ctrl_down() -> bool {
    // SAFETY: GetKeyState reads UI thread key state.
    unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 }
}

pub fn is_shift_down() -> bool {
    // SAFETY: GetKeyState reads UI thread key state.
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

pub fn is_alt_down() -> bool {
    // SAFETY: GetKeyState reads UI thread key state.
    unsafe { GetKeyState(VK_MENU.0 as i32) < 0 }
}
