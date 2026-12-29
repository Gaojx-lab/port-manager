use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

const CP_GBK: u32 = 936;

/// 将 Rust `&str` 转换为带末尾 `\0` 的 Windows UTF-16 宽字符数组
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 从带 `\0` 终止符的 UTF-16 切片解码为 UTF-8 `String`
pub fn decode_utf16_nul(units: &[u16]) -> String {
    let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

/// 使用指定 Windows 代码页将原始字节解码为 UTF-8 字符串
pub fn decode_code_page(raw: &[u8], code_page: u32) -> String {
    if raw.is_empty() {
        return String::new();
    }
    // SAFETY: MultiByteToWideChar queries required UTF-16 length without mutating raw.
    let needed = unsafe {
        MultiByteToWideChar(
            code_page,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            raw,
            None,
        )
    };
    if needed <= 0 {
        return String::from_utf8_lossy(raw).into_owned();
    }
    let mut buf = vec![0u16; needed as usize];
    // SAFETY: buf has exact capacity returned by the sizing call.
    let written = unsafe {
        MultiByteToWideChar(
            code_page,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            raw,
            Some(&mut buf),
        )
    };
    if written <= 0 {
        return String::from_utf8_lossy(raw).into_owned();
    }
    String::from_utf16_lossy(&buf[..written as usize])
}

/// 智能解码 Windows 脚本或控制台输出字节（优先 UTF-8，自动回退 GBK/CP936）
pub fn decode_console_bytes(raw: &[u8]) -> String {
    let trimmed = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(valid) = std::str::from_utf8(trimmed) {
        return valid.to_owned();
    }
    decode_code_page(trimmed, CP_GBK)
}

/// 解码脚本文本并返回 `(UTF-8 内容, 识别到的编码标签)`
pub fn detect_and_decode_text(raw: &[u8]) -> (String, String) {
    let has_bom = raw.starts_with(&[0xEF, 0xBB, 0xBF]);
    let trimmed = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if trimmed.is_empty() {
        return (String::new(), "UTF-8".to_owned());
    }
    if has_bom || std::str::from_utf8(trimmed).is_ok() {
        return (
            String::from_utf8_lossy(trimmed).into_owned(),
            "UTF-8".to_owned(),
        );
    }
    (decode_code_page(trimmed, CP_GBK), "GBK/ANSI".to_owned())
}
