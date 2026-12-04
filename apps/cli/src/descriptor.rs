use std::path::PathBuf;

use hangar_agent::{LocalProcessIdentity, PROTOCOL_VERSION};
use serde::Deserialize;

#[cfg(not(windows))]
use crate::output::EXIT_INTERNAL;
use crate::output::{CliError, EXIT_PROTOCOL_OR_TRANSPORT};

pub(crate) const SESSION_SCHEMA: &str = "codehangar/automation-session/1";
pub(crate) const SESSION_EDITION: &str = "connector";
pub(crate) const BROKER_BINDING_SCHEMA: &str = "codehangar/cli-broker-binding/1";
const MAX_DESCRIPTOR_BYTES: u64 = 16 * 1024;
#[cfg(not(all(feature = "qa-identifier", debug_assertions)))]
const PRODUCTION_APP_IDENTIFIER: &str =
    hangar_credentials::automation_cli::PRODUCTION_APP_IDENTIFIER;

#[cfg(all(feature = "qa-identifier", debug_assertions))]
const QA_APP_IDENTIFIER: Option<&str> = option_env!("CODE_HANGAR_CLI_QA_IDENTIFIER");
#[cfg(not(all(feature = "qa-identifier", debug_assertions)))]
const APP_IDENTIFIER: &str = PRODUCTION_APP_IDENTIFIER;

#[cfg(all(feature = "qa-identifier", debug_assertions))]
const _: () = if let Some(value) = QA_APP_IDENTIFIER {
    assert!(valid_qa_identifier(value));
};

pub(crate) const fn app_identifier() -> Option<&'static str> {
    #[cfg(all(feature = "qa-identifier", debug_assertions))]
    {
        QA_APP_IDENTIFIER
    }
    #[cfg(not(all(feature = "qa-identifier", debug_assertions)))]
    {
        Some(APP_IDENTIFIER)
    }
}

pub(crate) const fn broker_binding_mode() -> &'static str {
    if cfg!(all(feature = "qa-identifier", debug_assertions)) {
        if app_identifier().is_some() {
            "qa-compile-time"
        } else {
            "qa-unbound"
        }
    } else {
        "production-fixed"
    }
}

pub(crate) fn credential_account_prefix() -> Option<String> {
    let app_identifier = app_identifier()?;
    hangar_credentials::automation_cli::automation_cli_credential_binding(app_identifier)
        .ok()
        .map(|binding| binding.account_prefix().to_string())
}

pub(crate) fn credential_account(command: &str, profile: &str) -> Result<String, CliError> {
    let app_identifier = required_app_identifier(command)?;
    let binding =
        hangar_credentials::automation_cli::automation_cli_credential_binding(app_identifier)
            .map_err(|_| {
                rejected(
                    command,
                    "This CLI has no trusted Credential Manager namespace binding.",
                )
            })?;
    Ok(binding.account(profile))
}

fn required_app_identifier(command: &str) -> Result<&'static str, CliError> {
    app_identifier().ok_or_else(|| {
        rejected(
            command,
            "This QA CLI has no compile-time Connector identifier binding.",
        )
    })
}

#[cfg(any(test, all(feature = "qa-identifier", debug_assertions)))]
const fn valid_qa_identifier(value: &str) -> bool {
    const PREFIX: &[u8] = b"local.codehangar.qa-";
    let bytes = value.as_bytes();
    if bytes.len() <= PREFIX.len() || bytes.len() > 128 {
        return false;
    }
    let mut index = 0;
    while index < PREFIX.len() {
        if bytes[index] != PREFIX[index] {
            return false;
        }
        index += 1;
    }
    let first = bytes[PREFIX.len()];
    let last = bytes[bytes.len() - 1];
    if !ascii_lower_or_digit(first) || !ascii_lower_or_digit(last) {
        return false;
    }
    let mut previous_dot = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if !(ascii_lower_or_digit(byte) || byte == b'.' || byte == b'-') {
            return false;
        }
        if byte == b'.' && previous_dot {
            return false;
        }
        previous_dot = byte == b'.';
        index += 1;
    }
    true
}

#[cfg(any(test, all(feature = "qa-identifier", debug_assertions)))]
const fn ascii_lower_or_digit(byte: u8) -> bool {
    (byte >= b'a' && byte <= b'z') || (byte >= b'0' && byte <= b'9')
}

#[derive(Debug, Clone)]
pub(crate) struct VerifiedSession {
    pub endpoint: String,
    pub server: LocalProcessIdentity,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionDescriptor {
    schema: String,
    protocol: String,
    edition: String,
    endpoint: String,
    server_pid: u32,
    server_started_100ns: String,
    windows_session_id: u32,
    server_user_sid: String,
    server_image_path: String,
    session_nonce: String,
    published_at: String,
}

pub(crate) fn load(command: &str) -> Result<VerifiedSession, CliError> {
    #[cfg(windows)]
    {
        windows::load(command)
    }
    #[cfg(not(windows))]
    {
        Err(CliError::new(
            command,
            "unsupported_platform",
            "The Code Hangar CLI is available only on Windows.",
            false,
            EXIT_INTERNAL,
        ))
    }
}

/// Read and immediately wipe the synthetic credential used only by the
/// debug subprocess end-to-end test. The returned secret is then inserted in
/// the ordinary fake-vault abstraction and read back through `vault::read`.
#[cfg(all(windows, feature = "synthetic-e2e", debug_assertions))]
pub(crate) fn synthetic_e2e_credential(
    command: &str,
) -> Result<Option<hangar_credentials::vault::Secret>, CliError> {
    windows::synthetic_e2e_credential(command)
}

fn parse_descriptor(bytes: &[u8], command: &str) -> Result<VerifiedSession, CliError> {
    if bytes.is_empty()
        || bytes.len() as u64 > MAX_DESCRIPTOR_BYTES
        || bytes.starts_with(&[0xef, 0xbb, 0xbf])
    {
        return Err(rejected(
            command,
            "The automation session descriptor has an invalid size or encoding.",
        ));
    }
    let descriptor: SessionDescriptor = serde_json::from_slice(bytes).map_err(|_| {
        rejected(
            command,
            "The automation session descriptor is not strict valid JSON.",
        )
    })?;
    if descriptor.schema != SESSION_SCHEMA
        || descriptor.protocol != PROTOCOL_VERSION
        || descriptor.edition != SESSION_EDITION
    {
        return Err(rejected(
            command,
            "The automation session descriptor has an unsupported schema, protocol or edition.",
        ));
    }
    if descriptor.server_pid == 0 {
        return Err(rejected(
            command,
            "The automation session descriptor has no server process.",
        ));
    }
    let started_100ns = parse_decimal_u64(&descriptor.server_started_100ns)
        .filter(|value| *value > 0)
        .ok_or_else(|| rejected(command, "The automation session start identity is invalid."))?;
    if !valid_sid(&descriptor.server_user_sid)
        || descriptor.server_image_path.is_empty()
        || descriptor.server_image_path.len() > 32_767
        || descriptor.server_image_path.chars().any(char::is_control)
        || !PathBuf::from(&descriptor.server_image_path).is_absolute()
    {
        return Err(rejected(
            command,
            "The automation server identity is invalid.",
        ));
    }
    if descriptor.session_nonce.len() != 64
        || !descriptor
            .session_nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        || !valid_published_at(&descriptor.published_at)
    {
        return Err(rejected(
            command,
            "The automation session freshness fields are invalid.",
        ));
    }
    if descriptor.endpoint.len() > 256
        || descriptor.endpoint.chars().any(char::is_control)
        || !descriptor.endpoint.starts_with(r"\\.\pipe\codehangar-")
    {
        return Err(rejected(
            command,
            "The automation broker endpoint is invalid.",
        ));
    }
    Ok(VerifiedSession {
        endpoint: descriptor.endpoint,
        server: LocalProcessIdentity {
            pid: descriptor.server_pid,
            started_100ns,
            session_id: descriptor.windows_session_id,
            user_sid: descriptor.server_user_sid,
            image_path: descriptor.server_image_path,
        },
    })
}

fn parse_decimal_u64(value: &str) -> Option<u64> {
    if value.is_empty()
        || value.len() > 20
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return None;
    }
    value.parse().ok()
}

fn valid_sid(value: &str) -> bool {
    value.len() >= 7
        && value.len() <= 184
        && value.starts_with("S-1-")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'S' || byte == b'-')
        && !value.ends_with('-')
        && !value.contains("--")
}

fn valid_published_at(value: &str) -> bool {
    // Timestamp is audit/freshness metadata only. PID + creation time + session
    // + SID + image are the authoritative stale-descriptor proof.
    (20..=64).contains(&value.len())
        && value.as_bytes().get(4) == Some(&b'-')
        && value.as_bytes().get(7) == Some(&b'-')
        && value.as_bytes().get(10) == Some(&b'T')
        && value.as_bytes().get(13) == Some(&b':')
        && value.as_bytes().get(16) == Some(&b':')
        && value.bytes().all(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'-' | b':' | b'T' | b'Z' | b'.' | b'+')
        })
}

fn rejected(command: &str, message: &str) -> CliError {
    CliError::new(
        command,
        "session_descriptor_rejected",
        message,
        false,
        EXIT_PROTOCOL_OR_TRANSPORT,
    )
}

#[cfg(windows)]
mod windows {
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    use std::io::Write;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Component, Path, PathBuf, Prefix};

    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    use windows_sys::Win32::Foundation::GENERIC_WRITE;
    use windows_sys::Win32::Foundation::{LocalFree, GENERIC_READ, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetKernelObjectSecurity, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
        GetSecurityDescriptorOwner, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        SE_DACL_PROTECTED,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetDriveTypeW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_RoamingAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    };

    use super::{
        parse_descriptor, rejected, required_app_identifier, VerifiedSession, MAX_DESCRIPTOR_BYTES,
    };
    use crate::output::{CliError, EXIT_BROKER_UNAVAILABLE};

    const READ_CONTROL: u32 = 0x0002_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_TRAVERSE: u32 = 0x0000_0020;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;

    struct LocalAllocation(*mut core::ffi::c_void);

    impl Drop for LocalAllocation {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { LocalFree(self.0) };
            }
        }
    }

    pub(super) fn load(command: &str) -> Result<VerifiedSession, CliError> {
        let roaming = app_data_base(command)?;
        let root_path = roaming.join(required_app_identifier(command)?);
        let runtime_path = root_path.join("automation-runtime");
        let descriptor_path = runtime_path.join("session-v1.json");

        // Hold every traversed app-owned directory without delete sharing while
        // opening and reading the child. This prevents path replacement during
        // validation. Roaming AppData itself is a Windows known-folder result and
        // is pinned and checked for reparse/cloud state, but its ordinary Windows
        // ACL is intentionally not expected to equal the app-private DACL.
        let _roaming = open_directory(&roaming, false, command)?;
        let _root = open_directory(&root_path, true, command)?;
        let _runtime = open_directory(&runtime_path, true, command)?;
        let mut file = open_descriptor(&descriptor_path, command)?;
        verify_private_dacl(&file, false, command)?;
        let facts = object_facts(&file, command)?;
        if facts.directory
            || facts.unsafe_storage
            || facts.links != 1
            || facts.size > MAX_DESCRIPTOR_BYTES
        {
            return Err(rejected(
                command,
                "The automation session descriptor is not a safe local file.",
            ));
        }
        let mut bytes = Vec::with_capacity(facts.size as usize);
        Read::by_ref(&mut file)
            .take(MAX_DESCRIPTOR_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| {
                rejected(
                    command,
                    "The automation session descriptor could not be read safely.",
                )
            })?;
        if bytes.len() as u64 != facts.size {
            return Err(rejected(
                command,
                "The automation session descriptor changed while it was read.",
            ));
        }
        parse_descriptor(&bytes, command)
    }

    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    pub(super) fn synthetic_e2e_credential(
        command: &str,
    ) -> Result<Option<hangar_credentials::vault::Secret>, CliError> {
        const CREDENTIAL_NAME: &str = "synthetic-e2e-credential";
        let Some(roaming) = synthetic_e2e_app_data(command)? else {
            return Ok(None);
        };
        let root_path = roaming.join(required_app_identifier(command)?);
        let credential_path = root_path.join(CREDENTIAL_NAME);
        let _roaming = open_directory(&roaming, false, command)?;
        let _root = open_directory(&root_path, true, command)?;
        let mut file = open_test_credential(&credential_path, command)?;
        verify_private_dacl(&file, false, command)?;
        let identity = object_facts(&file, command)?;
        if identity.directory
            || identity.unsafe_storage
            || identity.links != 1
            || identity.size > hangar_agent::MAX_TOKEN_BYTES as u64
        {
            return Err(synthetic_e2e_rejected(command));
        }
        // An empty, still identity-pinned private placeholder represents the
        // absent Credential Manager entry in the synthetic child process.
        if identity.size == 0 {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(identity.size as usize);
        Read::by_ref(&mut file)
            .take(hangar_agent::MAX_TOKEN_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| synthetic_e2e_rejected(command))?;
        if bytes.len() as u64 != identity.size {
            return Err(synthetic_e2e_rejected(command));
        }
        let token = String::from_utf8(bytes).map_err(|_| synthetic_e2e_rejected(command))?;
        let token = hangar_credentials::vault::Secret::new(token);
        if token.is_empty()
            || token.len() > hangar_agent::MAX_TOKEN_BYTES
            || token.chars().any(char::is_control)
        {
            return Err(synthetic_e2e_rejected(command));
        }
        drop(file);

        // The synthetic capability is useful for only this one child process.
        // Reopen the exact object without sharing, recheck its identity and DACL,
        // overwrite the bytes, then truncate and flush before seeding fake vault.
        let mut wipe = open_test_credential_for_wipe(&credential_path, command)?;
        verify_private_dacl(&wipe, false, command)?;
        let wipe_identity = object_facts(&wipe, command)?;
        if wipe_identity.volume != identity.volume
            || wipe_identity.file_index != identity.file_index
            || wipe_identity.directory
            || wipe_identity.unsafe_storage
            || wipe_identity.links != 1
            || wipe_identity.size != identity.size
        {
            return Err(synthetic_e2e_rejected(command));
        }
        wipe.write_all(&vec![0_u8; token.len()])
            .and_then(|_| wipe.flush())
            .and_then(|_| wipe.set_len(0))
            .and_then(|_| wipe.sync_all())
            .map_err(|_| synthetic_e2e_rejected(command))?;
        Ok(Some(token))
    }

    fn app_data_base(command: &str) -> Result<PathBuf, CliError> {
        #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
        if let Some(path) = synthetic_e2e_app_data(command)? {
            return Ok(path);
        }
        roaming_app_data(command)
    }

    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    fn synthetic_e2e_app_data(command: &str) -> Result<Option<PathBuf>, CliError> {
        const ENV: &str = "CODE_HANGAR_CLI_SYNTHETIC_E2E_APPDATA";
        let Some(raw) = std::env::var_os(ENV) else {
            return Ok(None);
        };
        let path = PathBuf::from(raw);
        if !path.is_absolute() || !is_fixed_local_drive(&path) {
            return Err(synthetic_e2e_rejected(command));
        }
        Ok(Some(path))
    }

    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    fn synthetic_e2e_rejected(command: &str) -> CliError {
        CliError::new(
            command,
            "synthetic_e2e_rejected",
            "The isolated synthetic CLI test boundary was rejected.",
            false,
            crate::output::EXIT_INTERNAL,
        )
    }

    fn roaming_app_data(command: &str) -> Result<PathBuf, CliError> {
        let mut raw = std::ptr::null_mut();
        let result = unsafe {
            SHGetKnownFolderPath(
                &FOLDERID_RoamingAppData,
                KF_FLAG_DEFAULT as u32,
                std::ptr::null_mut(),
                &mut raw,
            )
        };
        if result < 0 || raw.is_null() {
            return Err(CliError::new(
                command,
                "session_descriptor_missing",
                "Windows could not resolve the current user's Roaming AppData folder.",
                false,
                EXIT_BROKER_UNAVAILABLE,
            ));
        }
        let mut length = 0_usize;
        while unsafe { *raw.add(length) } != 0 && length <= 32_767 {
            length += 1;
        }
        if length == 0 || length > 32_767 {
            unsafe { CoTaskMemFree(raw.cast()) };
            return Err(rejected(
                command,
                "Windows returned an invalid Roaming AppData path.",
            ));
        }
        let path = PathBuf::from(std::ffi::OsString::from_wide(unsafe {
            std::slice::from_raw_parts(raw, length)
        }));
        unsafe { CoTaskMemFree(raw.cast()) };
        if !path.is_absolute() {
            return Err(rejected(
                command,
                "Windows returned a relative Roaming AppData path.",
            ));
        }
        if !is_fixed_local_drive(&path) {
            return Err(rejected(
                command,
                "The automation session descriptor is not on a fixed local Windows drive.",
            ));
        }
        Ok(path)
    }

    fn is_fixed_local_drive(path: &Path) -> bool {
        const DRIVE_FIXED: u32 = 3;
        let drive = match path.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
                Prefix::UNC(..)
                | Prefix::VerbatimUNC(..)
                | Prefix::DeviceNS(..)
                | Prefix::Verbatim(_) => return false,
            },
            _ => return false,
        };
        if !drive.is_ascii_alphabetic() {
            return false;
        }
        let root = format!("{}:\\", (drive as char).to_ascii_uppercase())
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        (unsafe { GetDriveTypeW(root.as_ptr()) }) == DRIVE_FIXED
    }

    fn open_directory(path: &Path, require_private: bool, command: &str) -> Result<File, CliError> {
        let mut options = OpenOptions::new();
        options
            .access_mode(
                READ_CONTROL
                    | FILE_READ_ATTRIBUTES
                    | FILE_LIST_DIRECTORY
                    | FILE_TRAVERSE
                    | SYNCHRONIZE,
            )
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            );
        let directory = options.open(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CliError::new(
                    command,
                    "session_descriptor_missing",
                    "Code Hangar has not published a local automation session. Open Code Hangar AI Connector and pair this CLI profile.",
                    true,
                    EXIT_BROKER_UNAVAILABLE,
                )
            } else {
                rejected(command, "The automation session directory could not be opened safely.")
            }
        })?;
        let facts = object_facts(&directory, command)?;
        if !facts.directory || facts.unsafe_storage {
            return Err(rejected(
                command,
                "An automation session directory is a reparse, cloud or non-directory object.",
            ));
        }
        if require_private {
            verify_private_dacl(&directory, true, command)?;
        }
        Ok(directory)
    }

    fn open_descriptor(path: &Path, command: &str) -> Result<File, CliError> {
        let mut options = OpenOptions::new();
        options
            .access_mode(GENERIC_READ | READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            // The publisher deliberately keeps WRITE + DELETE access while
            // sharing only READ. A read-only client must advertise all share
            // modes so its open is compatible with that already-held access;
            // the publisher's own READ-only share still blocks every new
            // writer, deleter, rename or replacement.
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        options.open(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CliError::new(
                    command,
                    "session_descriptor_missing",
                    "Code Hangar has not published a local automation session. Open Code Hangar AI Connector and pair this CLI profile.",
                    true,
                    EXIT_BROKER_UNAVAILABLE,
                )
            } else {
                rejected(command, "The automation session descriptor could not be opened safely.")
            }
        })
    }

    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    fn open_test_credential(path: &Path, command: &str) -> Result<File, CliError> {
        let mut options = OpenOptions::new();
        options
            .access_mode(GENERIC_READ | READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        options
            .open(path)
            .map_err(|_| synthetic_e2e_rejected(command))
    }

    #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
    fn open_test_credential_for_wipe(path: &Path, command: &str) -> Result<File, CliError> {
        let mut options = OpenOptions::new();
        options
            .access_mode(
                GENERIC_READ | GENERIC_WRITE | READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            )
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        options
            .open(path)
            .map_err(|_| synthetic_e2e_rejected(command))
    }

    #[derive(Clone, Copy)]
    struct ObjectFacts {
        directory: bool,
        unsafe_storage: bool,
        links: u32,
        size: u64,
        #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
        volume: u32,
        #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
        file_index: u64,
    }

    fn object_facts(file: &File, command: &str) -> Result<ObjectFacts, CliError> {
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut information) }
            == 0
        {
            return Err(rejected(
                command,
                "Windows could not verify the automation session object.",
            ));
        }
        let blocked = FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
        Ok(ObjectFacts {
            directory: information.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
            unsafe_storage: information.dwFileAttributes & blocked != 0,
            links: information.nNumberOfLinks,
            size: ((information.nFileSizeHigh as u64) << 32) | information.nFileSizeLow as u64,
            #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
            volume: information.dwVolumeSerialNumber,
            #[cfg(all(feature = "synthetic-e2e", debug_assertions))]
            file_index: ((information.nFileIndexHigh as u64) << 32)
                | information.nFileIndexLow as u64,
        })
    }

    fn verify_private_dacl(file: &File, inheritable: bool, command: &str) -> Result<(), CliError> {
        let current = read_descriptor(file, command)?;
        let current_pointer = current.as_ptr() as *mut core::ffi::c_void;
        if !descriptor_is_protected(current_pointer)
            || !descriptor_owner_is_current(current_pointer, command)?
        {
            return Err(rejected(
                command,
                "The automation session object is not owned and protected for this Windows user.",
            ));
        }

        let identity = hangar_agent::current_process_identity().map_err(|_| {
            rejected(
                command,
                "Windows could not identify the current CLI process securely.",
            )
        })?;
        let flags = if inheritable { "OICI" } else { "" };
        let expected_sddl = format!(
            "D:P(A;{flags};FA;;;{})(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)",
            identity.user_sid
        );
        let expected = descriptor_from_sddl(&expected_sddl, command)?;
        let current_dacl = unsafe { dacl_bytes(current_pointer, command)? };
        let expected_dacl = unsafe { dacl_bytes(expected.0, command)? };
        if current_dacl != expected_dacl {
            return Err(rejected(
                command,
                "The automation session object has an unsafe Windows access list.",
            ));
        }
        Ok(())
    }

    fn read_descriptor(file: &File, command: &str) -> Result<Vec<u64>, CliError> {
        let information = DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION;
        let mut needed = 0_u32;
        unsafe {
            GetKernelObjectSecurity(
                file.as_raw_handle() as HANDLE,
                information,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
        }
        if needed == 0 || needed > 64 * 1024 {
            return Err(rejected(
                command,
                "Windows could not size the automation session access list.",
            ));
        }
        let mut descriptor = vec![0_u64; (needed as usize).div_ceil(8)];
        if unsafe {
            GetKernelObjectSecurity(
                file.as_raw_handle() as HANDLE,
                information,
                descriptor.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(rejected(
                command,
                "Windows could not read the automation session access list.",
            ));
        }
        Ok(descriptor)
    }

    fn descriptor_is_protected(descriptor: *mut core::ffi::c_void) -> bool {
        let mut control = 0_u16;
        let mut revision = 0_u32;
        (unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) }) != 0
            && control & SE_DACL_PROTECTED != 0
    }

    fn descriptor_owner_is_current(
        descriptor: *mut core::ffi::c_void,
        command: &str,
    ) -> Result<bool, CliError> {
        let mut owner = std::ptr::null_mut();
        let mut defaulted = 0;
        if unsafe { GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) } == 0
            || owner.is_null()
        {
            return Err(rejected(
                command,
                "Windows could not verify the automation session owner.",
            ));
        }
        let identity = hangar_agent::current_process_identity().map_err(|_| {
            rejected(
                command,
                "Windows could not identify the current CLI process securely.",
            )
        })?;
        let wide = identity
            .user_sid
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let mut current = std::ptr::null_mut();
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut current) } == 0 {
            return Err(rejected(
                command,
                "Windows could not parse the current user's identity.",
            ));
        }
        let current = LocalAllocation(current);
        Ok(unsafe { EqualSid(owner, current.0) } != 0)
    }

    fn descriptor_from_sddl(sddl: &str, command: &str) -> Result<LocalAllocation, CliError> {
        let wide = sddl
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let mut descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(rejected(
                command,
                "Windows could not build the expected private access list.",
            ));
        }
        Ok(LocalAllocation(descriptor))
    }

    unsafe fn dacl_bytes(
        descriptor: *mut core::ffi::c_void,
        command: &str,
    ) -> Result<Vec<u8>, CliError> {
        let mut present = 0;
        let mut dacl = std::ptr::null_mut();
        let mut defaulted = 0;
        if unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) }
            == 0
            || present == 0
            || dacl.is_null()
        {
            return Err(rejected(
                command,
                "The automation session object has a missing or invalid access list.",
            ));
        }
        let length = unsafe { (*dacl).AclSize as usize };
        if length == 0 || length > 64 * 1024 {
            return Err(rejected(
                command,
                "The automation session access list is outside its fixed bound.",
            ));
        }
        Ok(unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), length) }.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_json() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema": SESSION_SCHEMA,
            "protocol": PROTOCOL_VERSION,
            "edition": SESSION_EDITION,
            "endpoint": "\\\\.\\pipe\\codehangar-0123456789abcdef",
            "serverPid": 1234,
            "serverStarted100ns": "134000000000000000",
            "windowsSessionId": 2,
            "serverUserSid": "S-1-5-21-1000-1001-1002-1003",
            "serverImagePath": "C:\\Program Files\\Code Hangar\\code-hangar.exe",
            "sessionNonce": "a".repeat(64),
            "publishedAt": "2026-10-11T12:34:56Z"
        }))
        .unwrap()
    }

    #[test]
    fn strict_descriptor_maps_every_process_identity_field() {
        let parsed = parse_descriptor(&valid_json(), "projects").unwrap();
        assert_eq!(parsed.server.pid, 1234);
        assert_eq!(parsed.server.started_100ns, 134000000000000000);
        assert_eq!(parsed.server.session_id, 2);
        assert_eq!(parsed.server.user_sid, "S-1-5-21-1000-1001-1002-1003");
        assert_eq!(parsed.endpoint, r"\\.\pipe\codehangar-0123456789abcdef");
    }

    #[test]
    fn malformed_stale_shape_and_unknown_fields_are_rejected() {
        let mut value: serde_json::Value = serde_json::from_slice(&valid_json()).unwrap();
        value["serverStarted100ns"] = serde_json::json!(134000000000000000_u64);
        assert!(parse_descriptor(&serde_json::to_vec(&value).unwrap(), "projects").is_err());

        let mut value: serde_json::Value = serde_json::from_slice(&valid_json()).unwrap();
        value["unexpected"] = serde_json::json!(true);
        assert!(parse_descriptor(&serde_json::to_vec(&value).unwrap(), "projects").is_err());

        for (field, bad) in [
            (
                "schema",
                serde_json::json!("codehangar/automation-session/0"),
            ),
            ("protocol", serde_json::json!("codehangar-agent/1")),
            ("edition", serde_json::json!("local")),
            ("sessionNonce", serde_json::json!("short")),
            ("serverPid", serde_json::json!(0)),
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(&valid_json()).unwrap();
            value[field] = bad;
            assert!(
                parse_descriptor(&serde_json::to_vec(&value).unwrap(), "projects").is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn descriptor_never_accepts_a_socket_or_remote_endpoint() {
        for endpoint in ["127.0.0.1:8080", "https://localhost", r"\\server\pipe\x"] {
            let mut value: serde_json::Value = serde_json::from_slice(&valid_json()).unwrap();
            value["endpoint"] = serde_json::json!(endpoint);
            assert!(parse_descriptor(&serde_json::to_vec(&value).unwrap(), "status").is_err());
        }
    }

    #[test]
    fn qa_identifier_validator_accepts_only_the_isolated_namespace() {
        assert!(valid_qa_identifier(
            "local.codehangar.qa-connector-owner-20261011"
        ));
        for invalid in [
            "local.codehangar.desktop",
            "local.codehangar.qa-",
            "local.codehangar.qa-.bad",
            "local.codehangar.qa-bad.",
            "local.codehangar.qa-bad..id",
            "local.codehangar.qa-UPPER",
            "local.codehangar.qa-bad_identifier",
        ] {
            assert!(!valid_qa_identifier(invalid), "{invalid}");
        }
    }

    #[test]
    fn ordinary_builds_remain_bound_to_the_production_identifier() {
        #[cfg(not(all(feature = "qa-identifier", debug_assertions)))]
        {
            assert_eq!(app_identifier(), Some(PRODUCTION_APP_IDENTIFIER));
            assert_eq!(broker_binding_mode(), "production-fixed");
            assert_eq!(
                credential_account_prefix().as_deref(),
                Some("automation-cli/v1/")
            );
            assert_eq!(
                credential_account("projects", "codex-1").unwrap(),
                "automation-cli/v1/codex-1"
            );
        }
    }

    #[cfg(all(feature = "qa-identifier", debug_assertions))]
    #[test]
    fn qa_build_credential_namespace_matches_only_its_embedded_identifier() {
        match app_identifier() {
            Some(identifier) => {
                assert!(valid_qa_identifier(identifier));
                let expected_prefix = format!("automation-cli/v1/qa/{identifier}/");
                assert_eq!(
                    credential_account_prefix().as_deref(),
                    Some(expected_prefix.as_str())
                );
                assert_eq!(
                    credential_account("projects", "qa-cli").unwrap(),
                    format!("{expected_prefix}qa-cli")
                );
            }
            None => {
                assert_eq!(broker_binding_mode(), "qa-unbound");
                assert!(credential_account_prefix().is_none());
                assert!(credential_account("projects", "qa-cli").is_err());
            }
        }
    }

    #[test]
    fn runtime_environment_cannot_change_the_embedded_identifier() {
        const NAME: &str = "CODE_HANGAR_CLI_QA_IDENTIFIER";
        let embedded = app_identifier();
        let credential_prefix = credential_account_prefix();
        let prior = std::env::var_os(NAME);
        std::env::set_var(NAME, "local.codehangar.qa-runtime-must-not-win");
        assert_eq!(app_identifier(), embedded);
        assert_eq!(credential_account_prefix(), credential_prefix);
        match prior {
            Some(value) => std::env::set_var(NAME, value),
            None => std::env::remove_var(NAME),
        }
    }
}
