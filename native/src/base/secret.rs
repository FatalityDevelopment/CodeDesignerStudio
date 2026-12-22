//! Secrets as they are kept in files: encrypted by Windows (DPAPI) for the signed-in user, so a copy of the file is of
//! no use to another user or on another machine. As hex text, for JSON.

/// `text` encrypted; None when it cannot be (other systems have no such service).
pub fn protect(text: &str) -> Option<String> {
    let bytes = crypt(text.as_bytes(), true)?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// What `protect` was given; None when it was protected for another user or machine, or is damaged.
pub fn unprotect(hex: &str) -> Option<String> {
    if !hex.is_ascii() || !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(crypt(&bytes?, false)?).ok()
}

#[cfg(windows)]
fn crypt(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    use std::{ffi::c_void, ptr::null};

    #[repr(C)]
    struct Blob {
        size: u32,
        data: *mut u8,
    }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }
    /// Never ask the user anything.
    const UI_FORBIDDEN: u32 = 1;

    let blob = Blob {
        size: u32::try_from(input.len()).ok()?,
        data: input.as_ptr().cast_mut(),
    };
    let mut out = Blob {
        size: 0,
        data: std::ptr::null_mut(),
    };
    // SAFETY: `blob` points at `input`, which both only read, and the optional arguments may be null.
    let done = unsafe {
        if protect {
            CryptProtectData(
                &blob,
                null(),
                null(),
                null(),
                null(),
                UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob,
                std::ptr::null_mut(),
                null(),
                null(),
                null(),
                UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if done == 0 || out.data.is_null() {
        return None;
    }
    // SAFETY: on success `out` is a buffer of `size` bytes that is ours to free with LocalFree.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.data, out.size as usize).to_vec();
        LocalFree(out.data.cast());
        Some(bytes)
    }
}

#[cfg(not(windows))]
fn crypt(_: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_secret_comes_back_and_its_file_text_does_not_show_it() {
        let kept = protect("sk-ant-é").unwrap();
        assert!(kept.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(unprotect(&kept).as_deref(), Some("sk-ant-é"));
    }

    #[test]
    fn a_damaged_secret_is_none() {
        let kept = protect("secret").unwrap();
        assert_eq!(unprotect(&kept[..kept.len() - 8]), None);
        assert_eq!(unprotect("zz"), None);
        assert_eq!(unprotect("é1"), None);
        assert_eq!(unprotect(""), None);
    }
}
