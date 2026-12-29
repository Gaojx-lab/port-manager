use std::collections::HashMap;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegOpenKeyExW, RegQueryValueExW,
};
use windows_core::PCWSTR;

use crate::win_encoding::{decode_utf16_nul, to_wide_null};

#[derive(Debug, Clone, Default)]
pub struct SystemProxyInfo {
    pub enabled: bool,
    pub server: String,
    pub override_rules: String,
    pub http_url: String,
}

fn read_reg_dword(hkey: HKEY, value_name: &str) -> Option<u32> {
    let wname = to_wide_null(value_name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: hkey is a valid open registry key; data/size match REG_DWORD.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut kind),
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status.0 == 0 && kind == REG_DWORD {
        Some(data)
    } else {
        None
    }
}

fn read_reg_string(hkey: HKEY, value_name: &str) -> Option<String> {
    let wname = to_wide_null(value_name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    // SAFETY: sizing query with None data pointer.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    if status.0 != 0 || size == 0 || kind != REG_SZ {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: buf is writable for `bytes` bytes.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.0 == 0 {
        Some(decode_utf16_nul(&buf))
    } else {
        None
    }
}

/// 读取当前 Windows 系统代理状态（仅读注册表，无副作用）
pub fn get_system_proxy_info() -> SystemProxyInfo {
    let subkey = to_wide_null(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let mut hkey = HKEY::default();
    // SAFETY: reading HKCU Internet Settings with KEY_READ.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
    };
    if status.0 != 0 {
        return SystemProxyInfo::default();
    }

    let enabled = read_reg_dword(hkey, "ProxyEnable").unwrap_or(0) != 0;
    let server = read_reg_string(hkey, "ProxyServer")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let override_rules = read_reg_string(hkey, "ProxyOverride")
        .unwrap_or_default()
        .trim()
        .to_owned();

    // SAFETY: hkey was successfully opened by RegOpenKeyExW.
    unsafe {
        let _ = RegCloseKey(hkey);
    }

    let mut info = SystemProxyInfo {
        enabled: enabled && !server.is_empty(),
        server: server.clone(),
        override_rules,
        http_url: String::new(),
    };
    if info.enabled {
        let raw = pick_windows_proxy_entry(&server, "https");
        if !raw.is_empty() {
            info.http_url = if raw.contains("://") {
                raw
            } else {
                format!("http://{raw}")
            };
        }
    }
    info
}

pub fn pick_windows_proxy_entry(proxy_server: &str, scheme: &str) -> String {
    let srv = proxy_server.trim();
    if srv.is_empty() {
        return String::new();
    }
    if !srv.contains('=') {
        return srv.to_owned();
    }
    let mut by_scheme = HashMap::new();
    for part in srv.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim().to_owned();
            if !k.is_empty() && !v.is_empty() {
                by_scheme.insert(k, v);
            }
        }
    }
    if let Some(v) = by_scheme.get(scheme) {
        return v.clone();
    }
    if scheme == "https"
        && let Some(v) = by_scheme.get("https")
    {
        return v.clone();
    }
    if let Some(v) = by_scheme.get("http") {
        return v.clone();
    }
    if let Some(v) = by_scheme.get("socks") {
        return if v.contains("://") {
            v.clone()
        } else {
            format!("socks5://{v}")
        };
    }
    String::new()
}

pub fn should_bypass_windows_proxy(host: &str, override_rules: &str) -> bool {
    let host_low = host.trim().to_ascii_lowercase();
    if host_low.is_empty() || host_low == "localhost" || host_low == "127.0.0.1" || host_low == "::1"
    {
        return true;
    }
    if override_rules.trim().is_empty() {
        return false;
    }
    for raw_pat in override_rules.split(';') {
        let mut pat = raw_pat.trim().to_ascii_lowercase();
        if pat.is_empty() {
            continue;
        }
        if pat == "<local>" {
            if !host_low.contains('.') {
                return true;
            }
            continue;
        }
        if let Some(idx) = pat.find("://") {
            pat = pat[idx + 3..].to_owned();
        }
        if let Some(colon) = pat.rfind(':')
            && !pat[colon..].contains(']')
        {
            pat.truncate(colon);
        }
        if wildcard_match(&pat, &host_low) {
            return true;
        }
    }
    false
}

pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    if pattern == "*" || pattern == text {
        return true;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let Some(found) = text[pos..].find(part) else {
            return false;
        };
        if i == 0 && !pattern.starts_with('*') && found != 0 {
            return false;
        }
        pos += found + part.len();
    }
    if !pattern.ends_with('*')
        && let Some(last) = parts.last()
    {
        return text.ends_with(last);
    }
    true
}
