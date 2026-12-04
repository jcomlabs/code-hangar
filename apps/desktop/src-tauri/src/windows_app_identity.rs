use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

const MAX_APP_USER_MODEL_ID_CHARS: usize = 128;

pub fn set_current(app_id: &str) -> Result<(), String> {
    validate(app_id)?;
    let wide = app_id
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // SAFETY: `wide` is a live, NUL-terminated UTF-16 buffer for the duration
    // of the call. This runs before Tauri creates the tray icon or any window.
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    if result < 0 {
        return Err(format!(
            "SetCurrentProcessExplicitAppUserModelID failed with HRESULT 0x{:08X}",
            result as u32
        ));
    }
    Ok(())
}

fn validate(app_id: &str) -> Result<(), String> {
    let chars = app_id.encode_utf16().count();
    if chars == 0 {
        return Err("the configured application identifier is empty".to_string());
    }
    if chars > MAX_APP_USER_MODEL_ID_CHARS {
        return Err(format!(
            "the configured application identifier exceeds {MAX_APP_USER_MODEL_ID_CHARS} UTF-16 characters"
        ));
    }
    if app_id.contains('\0') {
        return Err("the configured application identifier contains a NUL character".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{validate, MAX_APP_USER_MODEL_ID_CHARS};

    #[test]
    fn accepts_the_code_hangar_bundle_identifier() {
        assert!(validate("local.codehangar.desktop").is_ok());
    }

    #[test]
    fn rejects_empty_embedded_nul_and_overlong_identifiers() {
        assert!(validate("").is_err());
        assert!(validate("local.codehangar\0desktop").is_err());
        assert!(validate(&"a".repeat(MAX_APP_USER_MODEL_ID_CHARS + 1)).is_err());
    }
}
