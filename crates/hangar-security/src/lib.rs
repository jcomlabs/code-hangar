use hangar_core::SecurityStatus;

pub fn base_security_status() -> SecurityStatus {
    let active_features = vec![
        "core".to_string(),
        #[cfg(feature = "mutation")]
        "mutation".to_string(),
        #[cfg(feature = "agent_automation")]
        "agent_automation".to_string(),
    ];
    // These rows are shown in Settings › System and in the support file, so
    // they describe this version of Code Hangar in plain words. The Local
    // wording must never name an AI feature it doesn't include.
    SecurityStatus {
        outbound_network: if cfg!(feature = "agent_automation") {
            "Only when you send something: Explain with AI and Second opinion go to the services \
             you set up for them. Both stay off until you set them up, and your keys stay in \
             Windows Credential Manager. Explain with AI refuses private files before anything \
             is sent."
                .to_string()
        } else {
            "None. This version of Code Hangar never uses the internet.".to_string()
        },
        mutation_executor: if cfg!(feature = "mutation") {
            "Included. Every backup and move needs a cleanup check and your confirmation."
                .to_string()
        } else {
            "Not included in this version of Code Hangar.".to_string()
        },
        agent_ipc: if cfg!(feature = "agent_automation") {
            "AI apps on this PC only, with the permissions you give them. Nothing outside this PC \
             can connect."
                .to_string()
        } else {
            "Not included in this version of Code Hangar.".to_string()
        },
        active_features,
        notes: vec![
            "Previews never run scripts or load images from the internet.".to_string(),
            "What's inside private and protected files stays hidden and out of search, unless you choose to show one."
                .to_string(),
            "Code Hangar's data file is encrypted on disk.".to_string(),
            "Web links found in files are shown as text and never opened by Code Hangar."
                .to_string(),
        ],
    }
}

#[cfg(windows)]
pub fn protect_local_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err("Windows DPAPI failed to protect local cache bytes.".to_string());
    }
    let protected =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(protected)
}

#[cfg(not(windows))]
pub fn protect_local_bytes(_bytes: &[u8]) -> Result<Vec<u8>, String> {
    Err("Protected local cache bytes require Windows DPAPI in this phase.".to_string())
}

#[cfg(windows)]
pub fn unprotect_local_bytes(protected: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: protected.len() as u32,
        pbData: protected.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err("Windows DPAPI failed to unprotect local cache bytes.".to_string());
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(bytes)
}

#[cfg(not(windows))]
pub fn unprotect_local_bytes(_protected: &[u8]) -> Result<Vec<u8>, String> {
    Err("Protected local cache bytes require Windows DPAPI in this phase.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip_recovers_local_cache_bytes() {
        let input = b"project names and paths stay protected at rest";
        let protected = protect_local_bytes(input).expect("DPAPI should protect bytes");

        assert_ne!(protected, input);
        assert_eq!(
            unprotect_local_bytes(&protected).expect("DPAPI should recover bytes"),
            input
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn local_cache_protection_is_windows_only() {
        assert!(protect_local_bytes(b"cache").is_err());
        assert!(unprotect_local_bytes(b"cache").is_err());
    }
}
