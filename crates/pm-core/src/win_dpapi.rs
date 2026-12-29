use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use crate::config::{AppError, AppResult};

const DPAPI_PREFIX: &str = "dpapi:";
/// 与 Go 版 `internal/winapi/dpapi.go` 保持 100% 一致的附加熵，确保已有密文无缝互通
const DPAPI_ENTROPY: &[u8] = b"PortManager-DPAPI-Secret-v1";

/// 使用 Windows DPAPI（绑定当前登录用户）加密敏感字符串（如威胁情报 API Key）
pub fn protect_secret(plain: &str) -> AppResult<String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let mut plain_bytes = plain.as_bytes().to_vec();
    let mut entropy_bytes = DPAPI_ENTROPY.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain_bytes.len() as u32,
        pbData: plain_bytes.as_mut_ptr(),
    };
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_bytes.len() as u32,
        pbData: entropy_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: in_blob and entropy_blob point to valid live buffers; out_blob receives LocalAlloc memory.
    unsafe {
        CryptProtectData(
            &in_blob,
            None,
            Some(&entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    }
    .map_err(|e| AppError::internal(format!("DPAPI 加密失败: {e}")))?;

    let result = if !out_blob.pbData.is_null() && out_blob.cbData > 0 {
        // SAFETY: out_blob.pbData was allocated by CryptProtectData with length cbData.
        let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
        let encoded = format!("{DPAPI_PREFIX}{}", BASE64.encode(slice));
        // SAFETY: out_blob.pbData must be released with LocalFree.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        encoded
    } else {
        String::new()
    };

    Ok(result)
}

/// 使用 Windows DPAPI 解密由 `protect_secret` 或旧 Go 版生成的 `dpapi:` 密文
pub fn unprotect_secret(encoded: &str) -> AppResult<String> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let Some(b64) = trimmed.strip_prefix(DPAPI_PREFIX) else {
        return Err(AppError::validation("非法的 DPAPI 密文格式"));
    };
    let mut cipher_bytes = BASE64
        .decode(b64)
        .map_err(|e| AppError::validation(format!("DPAPI 密文 Base64 解码失败: {e}")))?;
    if cipher_bytes.is_empty() {
        return Ok(String::new());
    }

    let mut entropy_bytes = DPAPI_ENTROPY.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher_bytes.len() as u32,
        pbData: cipher_bytes.as_mut_ptr(),
    };
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_bytes.len() as u32,
        pbData: entropy_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: in_blob and entropy_blob point to valid live buffers; out_blob receives LocalAlloc memory.
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            Some(&entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    }
    .map_err(|e| AppError::internal(format!("DPAPI 解密失败: {e}")))?;

    let plain = if !out_blob.pbData.is_null() && out_blob.cbData > 0 {
        // SAFETY: out_blob.pbData was allocated by CryptUnprotectData with length cbData.
        let slice = unsafe {
            std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize)
        };
        let text = String::from_utf8_lossy(slice).into_owned();
        slice.fill(0);
        // SAFETY: out_blob.pbData must be released with LocalFree.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        text
    } else {
        String::new()
    };

    Ok(plain)
}
