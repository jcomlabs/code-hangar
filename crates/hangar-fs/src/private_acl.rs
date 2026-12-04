//! Windows DACL primitives for Code Hangar-owned plaintext storage.
//!
//! These operate on already-open handles. Callers are responsible for opening
//! with READ_CONTROL and WRITE_DAC, without following reparses and with the
//! sharing policy appropriate to the object they are protecting.

use std::fs::File;
use std::io;

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetKernelObjectSecurity, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
        GetSecurityDescriptorOwner, GetTokenInformation, SetKernelObjectSecurity,
        SetTokenInformation, TokenOwner, TokenUser, DACL_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
        TOKEN_ADJUST_DEFAULT, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    static CURRENT_USER_SID: OnceLock<String> = OnceLock::new();

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: this wrapper owns the successful OpenProcessToken handle.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalAllocation(*mut core::ffi::c_void);

    impl Drop for LocalAllocation {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the pointer came from a LocalAlloc-family Windows API.
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    fn current_user_sid_uncached() -> io::Result<String> {
        let mut token = std::ptr::null_mut();
        // SAFETY: token is a valid out pointer and the pseudo process handle
        // is valid in the current process.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(token);
        let mut needed = 0_u32;
        // SAFETY: this is the documented size query.
        unsafe {
            GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        }
        if needed < std::mem::size_of::<TOKEN_USER>() as u32 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
        // SAFETY: the aligned buffer contains at least needed writable bytes.
        if unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful TokenUser output begins with TOKEN_USER and its SID
        // remains valid while buffer is alive.
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let mut string_sid = std::ptr::null_mut();
        // SAFETY: the token-owned SID is valid and string_sid is an out pointer.
        if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut string_sid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let allocation = LocalAllocation(string_sid.cast());
        let mut length = 0_usize;
        // SAFETY: ConvertSidToStringSidW returns a NUL-terminated allocation.
        while unsafe { *string_sid.add(length) } != 0 {
            length += 1;
        }
        // SAFETY: the preceding scan found the allocation's terminator.
        let sid = String::from_utf16(unsafe { std::slice::from_raw_parts(string_sid, length) })
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid user SID"))?;
        drop(allocation);
        Ok(sid)
    }

    /// Make this process create files and folders owned by the signed-in user.
    ///
    /// A process running as administrator creates objects owned by the Administrators
    /// group by default. Code Hangar's private storage is only accepted when the user owns
    /// it, so without this an elevated start (or a PC with UAC off) could not open its own
    /// data folder and never started. The user is always a valid owner for their own token.
    pub(super) fn own_new_objects_as_current_user() -> io::Result<()> {
        let mut token = std::ptr::null_mut();
        // SAFETY: token is a valid out pointer and the pseudo process handle is valid.
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
                &mut token,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(token);
        let mut needed = 0_u32;
        // SAFETY: this is the documented size query.
        unsafe {
            GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        }
        if needed < std::mem::size_of::<TOKEN_USER>() as u32 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
        // SAFETY: the aligned buffer contains at least needed writable bytes.
        if unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful TokenUser output begins with TOKEN_USER; its SID stays valid
        // while buffer is alive, which covers the call below.
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        let owner = TOKEN_OWNER {
            Owner: user.User.Sid,
        };
        // SAFETY: owner points at a live TOKEN_OWNER whose SID outlives the call.
        if unsafe {
            SetTokenInformation(
                token.0,
                TokenOwner,
                std::ptr::from_ref(&owner).cast(),
                std::mem::size_of::<TOKEN_OWNER>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn current_user_sid() -> io::Result<&'static str> {
        if let Some(sid) = CURRENT_USER_SID.get() {
            return Ok(sid);
        }
        let sid = current_user_sid_uncached()?;
        let _ = CURRENT_USER_SID.set(sid);
        CURRENT_USER_SID
            .get()
            .map(String::as_str)
            .ok_or_else(|| io::Error::other("could not retain the current user SID"))
    }

    fn descriptor_from_sddl(sddl: &str) -> io::Result<LocalAllocation> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::ffi::OsStr::new(sddl)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: wide is NUL terminated and descriptor is a valid out pointer.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(LocalAllocation(descriptor))
    }

    fn private_descriptor(inheritable: bool) -> io::Result<LocalAllocation> {
        let sid = current_user_sid()?;
        let flags = if inheritable { "OICI" } else { "" };
        descriptor_from_sddl(&format!(
            "D:P(A;{flags};FA;;;{sid})(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)"
        ))
    }

    fn read_descriptor(file: &File) -> io::Result<Vec<u64>> {
        let handle = file.as_raw_handle() as _;
        let information = DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION;
        let mut needed = 0_u32;
        // SAFETY: documented size query; no buffer is written.
        unsafe {
            GetKernelObjectSecurity(handle, information, std::ptr::null_mut(), 0, &mut needed);
        }
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut descriptor = vec![0_u64; (needed as usize).div_ceil(8)];
        // SAFETY: descriptor holds at least needed writable bytes.
        if unsafe {
            GetKernelObjectSecurity(
                handle,
                information,
                descriptor.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(descriptor)
    }

    unsafe fn dacl_bytes(descriptor: *mut core::ffi::c_void) -> io::Result<Vec<u8>> {
        let mut present = 0;
        let mut dacl = std::ptr::null_mut();
        let mut defaulted = 0;
        // SAFETY: caller supplies a live SECURITY_DESCRIPTOR.
        if unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        if present == 0 || dacl.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing a missing or NULL DACL",
            ));
        }
        // SAFETY: a valid ACL begins with ACL and AclSize covers the allocation.
        let length = unsafe { (*dacl).AclSize as usize };
        Ok(unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), length) }.to_vec())
    }

    fn descriptor_is_protected(descriptor: *mut core::ffi::c_void) -> io::Result<bool> {
        let mut control = 0_u16;
        let mut revision = 0_u32;
        // SAFETY: descriptor is live and outputs are writable scalars.
        if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(control & SE_DACL_PROTECTED != 0)
    }

    fn descriptor_owner_is_current(descriptor: *mut core::ffi::c_void) -> io::Result<bool> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;

        let mut owner = std::ptr::null_mut();
        let mut defaulted = 0;
        // SAFETY: descriptor is live and outputs are writable.
        if unsafe { GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) } == 0
            || owner.is_null()
        {
            return Err(io::Error::last_os_error());
        }
        let sid_wide: Vec<u16> = std::ffi::OsStr::new(current_user_sid()?)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut current = std::ptr::null_mut();
        // SAFETY: SID string is NUL terminated and current is an out pointer.
        if unsafe { ConvertStringSidToSidW(sid_wide.as_ptr(), &mut current) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let current = LocalAllocation(current);
        // SAFETY: both pointers refer to valid SID structures.
        Ok(unsafe { EqualSid(owner, current.0) } != 0)
    }

    pub(super) fn apply_private(file: &File, inheritable: bool) -> io::Result<()> {
        let current = read_descriptor(file)?;
        if !descriptor_owner_is_current(current.as_ptr() as _)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "private storage object is not owned by the current Windows user",
            ));
        }
        let descriptor = private_descriptor(inheritable)?;
        // SAFETY: file is an open kernel handle with WRITE_DAC and descriptor is live.
        if unsafe {
            SetKernelObjectSecurity(
                file.as_raw_handle() as _,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor.0,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if !is_private(file, inheritable)? {
            return Err(io::Error::other(
                "Windows did not retain Code Hangar's private DACL",
            ));
        }
        Ok(())
    }

    pub(super) fn copy_dacl(from: &File, to: &File) -> io::Result<()> {
        let mut source = read_descriptor(from)?;
        let source_ptr = source.as_mut_ptr().cast();
        let protected = descriptor_is_protected(source_ptr)?;
        // Validate before SetKernelObjectSecurity: NULL DACLs are never copied.
        unsafe {
            dacl_bytes(source_ptr)?;
        }
        let protection = if protected {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        // SAFETY: target has WRITE_DAC and source remains live for the call.
        if unsafe {
            SetKernelObjectSecurity(
                to.as_raw_handle() as _,
                DACL_SECURITY_INFORMATION | protection,
                source_ptr,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut copied = read_descriptor(to)?;
        let copied_ptr = copied.as_mut_ptr().cast();
        if descriptor_is_protected(copied_ptr)? != protected
            || unsafe { dacl_bytes(source_ptr)? } != unsafe { dacl_bytes(copied_ptr)? }
        {
            return Err(io::Error::other(
                "Windows did not preserve the source DACL on the copy",
            ));
        }
        Ok(())
    }

    pub(super) fn capture_dacl_sddl(file: &File) -> io::Result<String> {
        let mut descriptor = read_descriptor(file)?;
        let descriptor_ptr = descriptor.as_mut_ptr().cast();
        // Refuse NULL or absent DACLs before serializing anything that Recovery
        // could later apply to an external application file.
        unsafe {
            dacl_bytes(descriptor_ptr)?;
        }
        let mut text = std::ptr::null_mut();
        let mut text_len = 0_u32;
        // SAFETY: descriptor is live and self-relative; Windows allocates a
        // NUL-terminated SDDL string which LocalAllocation releases below.
        if unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor_ptr,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                &mut text_len,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let allocation = LocalAllocation(text.cast());
        let length = (text_len as usize).checked_sub(1).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Windows returned empty DACL SDDL",
            )
        })?;
        // SAFETY: the conversion call returned text_len UTF-16 code units,
        // including the trailing NUL, in the live LocalAlloc allocation.
        // The reported length can count more than one trailing NUL for some
        // ACLs; the SDDL text ends at the first one.
        let units = unsafe { std::slice::from_raw_parts(text, length) };
        let units = &units[..units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len())];
        let value = String::from_utf16(units)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid DACL SDDL"))?;
        drop(allocation);
        if value.is_empty() || value.len() > 64 * 1024 || !value.starts_with("D:") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "captured Windows DACL is outside the supported bound",
            ));
        }
        Ok(value)
    }

    pub(super) fn apply_dacl_sddl(file: &File, sddl: &str) -> io::Result<()> {
        if sddl.is_empty() || sddl.len() > 64 * 1024 || !sddl.starts_with("D:") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid saved Windows DACL",
            ));
        }
        let descriptor = descriptor_from_sddl(sddl)?;
        let descriptor_ptr = descriptor.0;
        let expected_dacl = unsafe { dacl_bytes(descriptor_ptr)? };
        let protected = descriptor_is_protected(descriptor_ptr)?;
        let protection = if protected {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        // SAFETY: file is an open exact-object handle with WRITE_DAC and the
        // parsed self-relative descriptor remains live for the call.
        if unsafe {
            SetKernelObjectSecurity(
                file.as_raw_handle() as _,
                DACL_SECURITY_INFORMATION | protection,
                descriptor_ptr,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut applied = read_descriptor(file)?;
        let applied_ptr = applied.as_mut_ptr().cast();
        if descriptor_is_protected(applied_ptr)? != protected
            || unsafe { dacl_bytes(applied_ptr)? } != expected_dacl
        {
            return Err(io::Error::other(
                "Windows did not restore the saved source DACL",
            ));
        }
        Ok(())
    }

    pub(super) fn dacl_matches_sddl(file: &File, sddl: &str) -> io::Result<bool> {
        if sddl.is_empty() || sddl.len() > 64 * 1024 || !sddl.starts_with("D:") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid saved Windows DACL",
            ));
        }
        let expected = descriptor_from_sddl(sddl)?;
        let expected_ptr = expected.0;
        let expected_protected = descriptor_is_protected(expected_ptr)?;
        let expected_bytes = unsafe { dacl_bytes(expected_ptr)? };
        let mut current = read_descriptor(file)?;
        let current_ptr = current.as_mut_ptr().cast();
        Ok(descriptor_is_protected(current_ptr)? == expected_protected
            && unsafe { dacl_bytes(current_ptr)? } == expected_bytes)
    }

    pub(super) fn is_private(file: &File, inheritable: bool) -> io::Result<bool> {
        let mut current = read_descriptor(file)?;
        let current_ptr = current.as_mut_ptr().cast();
        if !descriptor_owner_is_current(current_ptr)? || !descriptor_is_protected(current_ptr)? {
            return Ok(false);
        }
        let expected = private_descriptor(inheritable)?;
        Ok(unsafe { dacl_bytes(current_ptr)? } == unsafe { dacl_bytes(expected.0)? })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;
        use std::os::windows::fs::OpenOptionsExt;

        fn open_for_dacl(path: &std::path::Path) -> File {
            const GENERIC_READ: u32 = 0x8000_0000;
            const GENERIC_WRITE: u32 = 0x4000_0000;
            const READ_CONTROL: u32 = 0x0002_0000;
            const WRITE_DAC: u32 = 0x0004_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            let mut options = fs::OpenOptions::new();
            options
                .access_mode(GENERIC_READ | GENERIC_WRITE | READ_CONTROL | WRITE_DAC)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            options.open(path).unwrap()
        }

        fn replace_dacl(file: &File, sddl: &str, protected: bool) {
            let descriptor = descriptor_from_sddl(sddl).unwrap();
            let protection = if protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            assert_ne!(
                unsafe {
                    SetKernelObjectSecurity(
                        file.as_raw_handle() as _,
                        DACL_SECURITY_INFORMATION | protection,
                        descriptor.0,
                    )
                },
                0
            );
        }

        fn dacl_state(file: &File) -> (bool, Vec<u8>) {
            let mut descriptor = read_descriptor(file).unwrap();
            let pointer = descriptor.as_mut_ptr().cast();
            (descriptor_is_protected(pointer).unwrap(), unsafe {
                dacl_bytes(pointer).unwrap()
            })
        }

        #[test]
        fn new_objects_belong_to_the_user_after_the_default_owner_is_set() {
            // Started as administrator, Windows would give new files to the Administrators
            // group and private storage would refuse them (the app never started, 13 Nov).
            own_new_objects_as_current_user().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("owned");
            fs::write(&path, b"x").unwrap();
            let file = open_for_dacl(&path);
            apply_private(&file, false).unwrap();
            assert!(is_private(&file, false).unwrap());
        }

        #[test]
        fn exact_dacl_copy_preserves_protected_and_unprotected_state() {
            let dir = tempfile::tempdir().unwrap();
            let source_path = dir.path().join("source");
            let target_path = dir.path().join("target");
            fs::write(&source_path, b"source").unwrap();
            fs::write(&target_path, b"target").unwrap();
            let source = open_for_dacl(&source_path);
            let target = open_for_dacl(&target_path);

            replace_dacl(&source, "D:P(A;;FA;;;OW)(A;;FR;;;WD)", true);
            copy_dacl(&source, &target).unwrap();
            assert_eq!(dacl_state(&target), dacl_state(&source));
            assert!(dacl_state(&target).0);

            replace_dacl(&source, "D:(A;;FA;;;OW)(A;;FR;;;WD)", false);
            copy_dacl(&source, &target).unwrap();
            assert_eq!(dacl_state(&target), dacl_state(&source));
            assert!(!dacl_state(&target).0);
        }

        #[test]
        fn serialized_source_dacl_roundtrips_without_touching_private_preimage_acl() {
            let dir = tempfile::tempdir().unwrap();
            let source_path = dir.path().join("source");
            let preimage_path = dir.path().join("preimage");
            let restored_path = dir.path().join("restored");
            fs::write(&source_path, b"source").unwrap();
            fs::write(&preimage_path, b"preimage").unwrap();
            fs::write(&restored_path, b"restored").unwrap();
            let source = open_for_dacl(&source_path);
            let preimage = open_for_dacl(&preimage_path);
            let restored = open_for_dacl(&restored_path);

            replace_dacl(&source, "D:P(A;;FA;;;OW)(A;;FR;;;WD)", true);
            let saved = capture_dacl_sddl(&source).unwrap();
            apply_private(&preimage, false).unwrap();
            assert!(is_private(&preimage, false).unwrap());

            apply_dacl_sddl(&restored, &saved).unwrap();
            assert_eq!(dacl_state(&restored), dacl_state(&source));
            assert!(dacl_matches_sddl(&restored, &saved).unwrap());
            assert!(is_private(&preimage, false).unwrap());
        }
    }
}

/// Make this process create files and folders owned by the signed-in Windows user, also
/// when it runs as administrator. Call it once, before anything is created.
pub fn own_new_objects_as_current_user() -> io::Result<()> {
    #[cfg(windows)]
    {
        windows::own_new_objects_as_current_user()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Replace an object's DACL with a protected allow-list for the current user,
/// LocalSystem and local Administrators. Directory ACEs are inheritable when
/// inheritable is true.
pub fn apply_current_user_private_dacl(file: &File, inheritable: bool) -> io::Result<()> {
    #[cfg(windows)]
    {
        windows::apply_private(file, inheritable)
    }
    #[cfg(not(windows))]
    {
        let _ = (file, inheritable);
        Ok(())
    }
}

/// Copy one exact non-NULL Windows DACL and its protected/unprotected control
/// bit from one handle to another.
pub fn copy_windows_dacl(from: &File, to: &File) -> io::Result<()> {
    #[cfg(windows)]
    {
        windows::copy_dacl(from, to)
    }
    #[cfg(not(windows))]
    {
        let _ = (from, to);
        Ok(())
    }
}

/// Serialize one exact non-NULL Windows DACL, including its protected bit, for
/// storage inside a private Recovery manifest. The source DACL is metadata; it
/// is never applied to Code Hangar-owned backup files.
pub fn capture_windows_dacl_sddl(file: &File) -> io::Result<Option<String>> {
    #[cfg(windows)]
    {
        windows::capture_dacl_sddl(file).map(Some)
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Ok(None)
    }
}

/// Restore a DACL previously returned by [`capture_windows_dacl_sddl`] onto an
/// already-open external destination handle.
pub fn apply_windows_dacl_sddl(file: &File, sddl: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        windows::apply_dacl_sddl(file, sddl)
    }
    #[cfg(not(windows))]
    {
        let _ = (file, sddl);
        Ok(())
    }
}

/// Compare an object's current DACL and protected/unprotected control bit with
/// an exact saved SDDL representation. This compares parsed ACL bytes instead
/// of relying on textual SDDL canonicalization.
pub fn windows_dacl_matches_sddl(file: &File, sddl: &str) -> io::Result<bool> {
    #[cfg(windows)]
    {
        windows::dacl_matches_sddl(file, sddl)
    }
    #[cfg(not(windows))]
    {
        let _ = (file, sddl);
        Ok(true)
    }
}

/// Verify the exact private DACL installed by apply_current_user_private_dacl.
pub fn windows_dacl_is_current_user_private(file: &File, inheritable: bool) -> io::Result<bool> {
    #[cfg(windows)]
    {
        windows::is_private(file, inheritable)
    }
    #[cfg(not(windows))]
    {
        let _ = (file, inheritable);
        Ok(true)
    }
}
