//! The Windows window where the person types a key an AI app asked for (owner decision of 15
//! Oct 2026): Windows' own credentials window, opened by Code Hangar, so the AI app never sees
//! the key. The key goes from that window straight into Code Hangar's key store; it is never
//! shown, logged or kept in a buffer longer than the save.

/// Ask the person for a key in Windows' credentials window. `None` when they close it.
#[cfg(windows)]
pub fn prompt_key(
    caption: &str,
    message: &str,
) -> Result<Option<zeroize::Zeroizing<String>>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::Credentials::{
        CredPackAuthenticationBufferW, CredUIPromptForWindowsCredentialsW,
        CredUnPackAuthenticationBufferW, CREDUIWIN_GENERIC, CREDUI_INFOW,
        CRED_PACK_GENERIC_CREDENTIALS,
    };
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use zeroize::Zeroize;

    // A test run never opens Windows' credentials window.
    if hangar_api::native_question::questions_forbidden() {
        return Err(hangar_api::native_question::test_refusal());
    }

    let wide = |text: &str| {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let caption = wide(caption);
    let message = wide(message);
    // The user name field says what goes in the password field.
    let label = wide("API key");
    let empty = wide("");
    let mut packed_size = 0u32;
    // First call sizes the buffer.
    unsafe {
        CredPackAuthenticationBufferW(
            CRED_PACK_GENERIC_CREDENTIALS,
            label.as_ptr(),
            empty.as_ptr(),
            std::ptr::null_mut(),
            &mut packed_size,
        )
    };
    let mut packed = vec![0u8; packed_size as usize];
    if unsafe {
        CredPackAuthenticationBufferW(
            CRED_PACK_GENERIC_CREDENTIALS,
            label.as_ptr(),
            empty.as_ptr(),
            packed.as_mut_ptr(),
            &mut packed_size,
        )
    } == 0
    {
        return Err("Windows couldn't open the key window. Nothing was saved.".to_string());
    }
    // Owned by the main window, or by a helper window over it on this thread (CV-4), so it
    // opens in front of Code Hangar on its monitor and never waits on the window's thread.
    let owner = hangar_api::native_question::question_owner();
    let info = CREDUI_INFOW {
        cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
        hwndParent: owner.window() as _,
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let mut package = 0u32;
    let mut out: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut out_size = 0u32;
    let mut save = 0;
    let result = unsafe {
        CredUIPromptForWindowsCredentialsW(
            &info,
            0,
            &mut package,
            packed.as_ptr().cast(),
            packed_size,
            &mut out,
            &mut out_size,
            &mut save,
            CREDUIWIN_GENERIC,
        )
    };
    const ERROR_CANCELLED: u32 = 1223;
    if result == ERROR_CANCELLED {
        return Ok(None);
    }
    if result != 0 || out.is_null() {
        return Err("Windows couldn't show the key window. Nothing was saved.".to_string());
    }
    let mut user = [0u16; 256];
    let mut domain = [0u16; 256];
    let mut password = vec![0u16; 1024];
    let (mut user_len, mut domain_len, mut password_len) = (256u32, 256u32, 1024u32);
    let unpacked = unsafe {
        CredUnPackAuthenticationBufferW(
            0,
            out,
            out_size,
            user.as_mut_ptr(),
            &mut user_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            password.as_mut_ptr(),
            &mut password_len,
        )
    };
    // The window's buffer holds the key: wiped before it is given back to Windows.
    unsafe {
        std::slice::from_raw_parts_mut(out.cast::<u8>(), out_size as usize).zeroize();
        CoTaskMemFree(out);
    }
    if unpacked == 0 {
        password.zeroize();
        return Err(
            "Windows couldn't read the key from its window. Nothing was saved.".to_string(),
        );
    }
    let length = password
        .iter()
        .take(password_len as usize)
        .position(|unit| *unit == 0)
        .unwrap_or(password_len as usize);
    let key = zeroize::Zeroizing::new(String::from_utf16_lossy(&password[..length]));
    password.zeroize();
    if key.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(key))
}

#[cfg(not(windows))]
pub fn prompt_key(
    _caption: &str,
    _message: &str,
) -> Result<Option<zeroize::Zeroizing<String>>, String> {
    Err("Typing a key needs Windows' credentials window. Nothing was saved.".to_string())
}
