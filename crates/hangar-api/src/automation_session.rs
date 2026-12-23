//! Private, identity-bound publication of the desktop automation broker.
//!
//! The descriptor contains no credential. It lets the Connector-only CLI pin
//! the exact desktop process before the CLI reads its token from Windows
//! Credential Manager. The published file stays open without write/delete
//! sharing for the life of the desktop session, so another local process cannot
//! silently replace a live broker claim.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{SecondsFormat, Utc};
use hangar_agent::LocalProcessIdentity;

use crate::PinnedLocalDirectory;

pub const SESSION_SCHEMA: &str = "codehangar/automation-session/1";
pub const SESSION_EDITION: &str = "connector";
pub const SESSION_DESCRIPTOR_NAME: &str = "session-v1.json";
const RUNTIME_DIRECTORY_NAME: &str = "automation-runtime";
const MAX_DESCRIPTOR_BYTES: usize = 16 * 1024;

#[derive(Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    volume: u64,
    file: u64,
}

/// Owns the exact descriptor file and removes only that file identity on drop.
///
/// Keeping the descriptor handle alive also denies write, rename and deletion
/// sharing while the broker is live. CLI readers remain allowed.
pub struct AutomationRuntimeSession {
    directory: PinnedLocalDirectory,
    descriptor_path: PathBuf,
    descriptor: Option<File>,
    identity: FileIdentity,
    content_digest: blake3::Hash,
    activation: Option<Arc<AtomicBool>>,
}

impl AutomationRuntimeSession {
    pub fn descriptor_path(&self) -> &Path {
        &self.descriptor_path
    }

    /// Bind this descriptor to the broker's fail-closed activation latch.
    ///
    /// The latch is enabled only after publication and endpoint registration
    /// both succeed. Keeping it here also disables request dispatch before the
    /// descriptor is removed during shutdown.
    pub(crate) fn activate(&mut self, activation: Arc<AtomicBool>) {
        self.activation = Some(activation);
        if let Some(activation) = self.activation.as_ref() {
            activation.store(true, Ordering::Release);
        }
    }

    /// Recheck the exact live descriptor without resolving through a new path.
    pub fn verify(&mut self) -> Result<(), String> {
        self.directory.verify()?;
        let descriptor = self.descriptor.as_mut().ok_or_else(session_storage_error)?;
        verify_descriptor_handle(descriptor, self.identity)?;
        if !hangar_fs::windows_dacl_is_current_user_private(descriptor, false)
            .map_err(|_| session_storage_error())?
        {
            return Err(session_storage_error());
        }
        let current = hangar_fs::inspect_path_identity(&self.descriptor_path);
        if current.inaccessible
            || current.is_symlink
            || current.is_reparse
            || current.link_count != Some(1)
            || current.volume_id.as_deref() != Some(self.identity.volume.to_string().as_str())
            || current.inode_key.as_deref() != Some(self.identity.file.to_string().as_str())
        {
            return Err(session_storage_error());
        }
        descriptor
            .seek(SeekFrom::Start(0))
            .map_err(|_| session_storage_error())?;
        let mut bytes = Vec::new();
        descriptor
            .take(MAX_DESCRIPTOR_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| session_storage_error())?;
        if bytes.len() > MAX_DESCRIPTOR_BYTES || blake3::hash(&bytes) != self.content_digest {
            return Err(session_storage_error());
        }
        verify_descriptor_bytes(&bytes)?;
        self.directory.verify()?;
        Ok(())
    }

    fn remove_exact(&mut self) -> Result<(), String> {
        self.verify()?;
        let descriptor = self.descriptor.as_ref().ok_or_else(session_storage_error)?;
        remove_open_file_exact(descriptor).map_err(|_| session_storage_error())?;
        // Closing the marked handle completes removal. Never unlink by path.
        drop(self.descriptor.take());
        self.directory.sync()?;
        Ok(())
    }
}

impl Drop for AutomationRuntimeSession {
    fn drop(&mut self) {
        if let Some(activation) = self.activation.as_ref() {
            activation.store(false, Ordering::Release);
        }
        // A failed exact check deliberately leaves a stale descriptor for the
        // next fail-closed startup to inspect. Drop must not remove by name.
        let _ = self.remove_exact();
    }
}

/// Publish the no-secret descriptor below the already pinned private app root.
pub fn publish(
    app_data: &PinnedLocalDirectory,
    endpoint: &str,
    server: &LocalProcessIdentity,
) -> Result<AutomationRuntimeSession, String> {
    app_data.verify()?;
    validate_server_claim(endpoint, server)?;
    let runtime_path = app_data.path().join(RUNTIME_DIRECTORY_NAME);
    let directory = crate::prepare_private_storage_directory(&runtime_path)?;
    directory.verify()?;

    let session_nonce = hangar_agent::random_token(32)?;
    if session_nonce.len() != 64
        || !session_nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(session_storage_error());
    }
    let descriptor = SessionDescriptor {
        schema: SESSION_SCHEMA.to_string(),
        protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
        edition: SESSION_EDITION.to_string(),
        endpoint: endpoint.to_string(),
        server_pid: server.pid,
        server_started_100ns: server.started_100ns.to_string(),
        windows_session_id: server.session_id,
        server_user_sid: server.user_sid.clone(),
        server_image_path: server.image_path.clone(),
        session_nonce: session_nonce.clone(),
        published_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    };
    let bytes = serde_json::to_vec(&descriptor).map_err(|_| session_storage_error())?;
    if bytes.is_empty()
        || bytes.len() > MAX_DESCRIPTOR_BYTES
        || bytes.starts_with(&[0xef, 0xbb, 0xbf])
    {
        return Err(session_storage_error());
    }
    verify_descriptor_bytes(&bytes)?;

    let temporary_name = format!("session-v1.{session_nonce}.tmp");
    let temporary_path = directory.path().join(&temporary_name);
    let final_path = directory.path().join(SESSION_DESCRIPTOR_NAME);
    let mut file = open_relative(
        &directory,
        OsStr::new(&temporary_name),
        OpenDisposition::Create,
        true,
        true,
    )
    .map_err(|_| session_storage_error())?;
    let prepared = (|| -> Result<FileIdentity, String> {
        let identity = descriptor_handle_identity(&file).map_err(|_| session_storage_error())?;
        hangar_fs::apply_current_user_private_dacl(&file, false)
            .map_err(|_| session_storage_error())?;
        verify_descriptor_handle(&file, identity)?;
        if !hangar_fs::windows_dacl_is_current_user_private(&file, false)
            .map_err(|_| session_storage_error())?
        {
            return Err(session_storage_error());
        }
        file.write_all(&bytes)
            .and_then(|()| file.set_len(bytes.len() as u64))
            .and_then(|()| file.sync_all())
            .map_err(|_| session_storage_error())?;
        verify_descriptor_handle(&file, identity)?;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| session_storage_error())?;
        let mut readback = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_DESCRIPTOR_BYTES as u64 + 1)
            .read_to_end(&mut readback)
            .map_err(|_| session_storage_error())?;
        if readback != bytes {
            return Err(session_storage_error());
        }

        // The private-directory preparation above rejects linked/reparse stale
        // descendants. Rename the verified temporary by its open handle so the
        // source cannot be exchanged, replacing only the fixed descriptor name.
        rename_open_relative(&file, &directory, OsStr::new(SESSION_DESCRIPTOR_NAME), true)
            .map_err(|_| session_storage_error())?;
        directory.sync()?;
        verify_descriptor_handle(&file, identity)?;
        let current = hangar_fs::inspect_path_identity(&final_path);
        if current.inaccessible
            || current.is_symlink
            || current.is_reparse
            || current.link_count != Some(1)
            || current.volume_id.as_deref() != Some(identity.volume.to_string().as_str())
            || current.inode_key.as_deref() != Some(identity.file.to_string().as_str())
            || temporary_path.exists()
        {
            return Err(session_storage_error());
        }
        Ok(identity)
    })();
    let identity = match prepared {
        Ok(identity) => identity,
        Err(error) => {
            // Remove only the verified open file identity. If the rename had
            // already succeeded this removes that exact final instance; it
            // never follows the path to a replacement supplied by a race.
            let _ = remove_open_file_exact(&file);
            drop(file);
            let _ = directory.sync();
            return Err(error);
        }
    };

    let mut session = AutomationRuntimeSession {
        directory,
        descriptor_path: final_path,
        descriptor: Some(file),
        identity,
        content_digest: blake3::hash(&bytes),
        activation: None,
    };
    session.verify()?;
    Ok(session)
}

fn validate_server_claim(endpoint: &str, server: &LocalProcessIdentity) -> Result<(), String> {
    if endpoint.len() > 256
        || endpoint.chars().any(char::is_control)
        || !endpoint.starts_with(r"\\.\pipe\codehangar-")
        || server.pid == 0
        || server.started_100ns == 0
        || server.user_sid.len() < 7
        || server.user_sid.len() > 184
        || !server.user_sid.starts_with("S-1-")
        || server.user_sid.ends_with('-')
        || server.user_sid.contains("--")
        || !server
            .user_sid
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'S' || byte == b'-')
        || server.image_path.is_empty()
        || server.image_path.len() > 32_767
        || server.image_path.chars().any(char::is_control)
        || !Path::new(&server.image_path).is_absolute()
    {
        return Err(session_storage_error());
    }
    Ok(())
}

fn verify_descriptor_bytes(bytes: &[u8]) -> Result<(), String> {
    let parsed: SessionDescriptor =
        serde_json::from_slice(bytes).map_err(|_| session_storage_error())?;
    if parsed.schema != SESSION_SCHEMA
        || parsed.protocol != hangar_agent::PROTOCOL_VERSION
        || parsed.edition != SESSION_EDITION
        || parsed.server_started_100ns.parse::<u64>().ok() == Some(0)
        || parsed.server_started_100ns.parse::<u64>().is_err()
        || parsed.session_nonce.len() != 64
        || !parsed
            .session_nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(session_storage_error());
    }
    validate_server_claim(
        &parsed.endpoint,
        &LocalProcessIdentity {
            pid: parsed.server_pid,
            started_100ns: parsed
                .server_started_100ns
                .parse()
                .map_err(|_| session_storage_error())?,
            session_id: parsed.windows_session_id,
            user_sid: parsed.server_user_sid,
            image_path: parsed.server_image_path,
        },
    )
}

fn session_storage_error() -> String {
    "Code Hangar could not publish its private local automation session safely. No CLI credential was exposed."
        .to_string()
}

fn verify_plain_name(name: &OsStr) -> io::Result<()> {
    use std::path::Component;
    let relative = Path::new(name);
    let mut components = relative.components();
    let valid = matches!(components.next(), Some(Component::Normal(part)) if part == name)
        && components.next().is_none();
    let spelling = name.to_string_lossy();
    if !valid
        || spelling.is_empty()
        || matches!(spelling.as_ref(), "." | "..")
        || spelling.contains(['\\', '/', ':'])
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "automation session leaf must be one plain filename",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum OpenDisposition {
    #[cfg(test)]
    Open,
    Create,
}

#[cfg(windows)]
fn open_relative(
    directory: &PinnedLocalDirectory,
    name: &OsStr,
    disposition: OpenDisposition,
    writable: bool,
    delete_access: bool,
) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }
    #[repr(C)]
    struct ObjectAttributes {
        length: u32,
        root_directory: HANDLE,
        object_name: *mut UnicodeString,
        attributes: u32,
        security_descriptor: *mut core::ffi::c_void,
        security_quality_of_service: *mut core::ffi::c_void,
    }
    #[repr(C)]
    struct IoStatusBlock {
        status: isize,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtCreateFile(
            file_handle: *mut HANDLE,
            desired_access: u32,
            object_attributes: *mut ObjectAttributes,
            io_status_block: *mut IoStatusBlock,
            allocation_size: *const i64,
            file_attributes: u32,
            share_access: u32,
            create_disposition: u32,
            create_options: u32,
            ea_buffer: *const core::ffi::c_void,
            ea_length: u32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    directory
        .verify()
        .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
    verify_plain_name(name)?;
    let mut wide = name.encode_wide().collect::<Vec<_>>();
    let byte_len = wide
        .len()
        .checked_mul(2)
        .and_then(|length| u16::try_from(length).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "name too long"))?;
    let mut unicode = UnicodeString {
        length: byte_len,
        maximum_length: byte_len,
        buffer: wide.as_mut_ptr(),
    };
    let mut attributes = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: directory.handle.as_raw_handle() as HANDLE,
        object_name: &mut unicode,
        attributes: 0,
        security_descriptor: std::ptr::null_mut(),
        security_quality_of_service: std::ptr::null_mut(),
    };
    let mut status_block = IoStatusBlock {
        status: 0,
        information: 0,
    };
    let mut handle = std::ptr::null_mut();
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
    #[cfg(test)]
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_OPEN_NO_RECALL: u32 = 0x0040_0000;
    let desired_access = GENERIC_READ
        | READ_CONTROL
        | FILE_READ_ATTRIBUTES
        | SYNCHRONIZE
        | if writable {
            GENERIC_WRITE | WRITE_DAC
        } else {
            0
        }
        | if delete_access { DELETE } else { 0 };
    let create_disposition = match disposition {
        #[cfg(test)]
        OpenDisposition::Open => FILE_OPEN,
        OpenDisposition::Create => FILE_CREATE,
    };
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            desired_access,
            &mut attributes,
            &mut status_block,
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            create_disposition,
            FILE_NON_DIRECTORY_FILE
                | FILE_SYNCHRONOUS_IO_NONALERT
                | FILE_OPEN_REPARSE_POINT
                | FILE_OPEN_NO_RECALL,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 || handle.is_null() || handle == INVALID_HANDLE_VALUE {
        if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(handle) };
        }
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

#[cfg(not(windows))]
fn open_relative(
    directory: &PinnedLocalDirectory,
    name: &OsStr,
    disposition: OpenDisposition,
    writable: bool,
    _delete_access: bool,
) -> io::Result<File> {
    verify_plain_name(name)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(writable);
    match disposition {
        #[cfg(test)]
        OpenDisposition::Open => {}
        OpenDisposition::Create => {
            options.create_new(true);
        }
    }
    options.open(directory.path().join(name))
}

#[cfg(windows)]
fn rename_open_relative(
    file: &File,
    directory: &PinnedLocalDirectory,
    to: &OsStr,
    replace: bool,
) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;

    #[repr(C)]
    struct IoStatusBlock {
        status: isize,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSetInformationFile(
            file_handle: HANDLE,
            io_status_block: *mut IoStatusBlock,
            file_information: *const core::ffi::c_void,
            length: u32,
            file_information_class: i32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    verify_plain_name(to)?;
    directory
        .verify()
        .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
    let name = to.encode_wide().collect::<Vec<_>>();
    let name_bytes = name
        .len()
        .checked_mul(2)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "rename size overflow"))?;
    let total = std::mem::size_of::<FILE_RENAME_INFO>()
        .checked_add(name_bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "rename size overflow"))?;
    let mut buffer = vec![0_u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = replace;
        (*info).RootDirectory = directory.handle.as_raw_handle() as _;
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
    }
    let mut status_block = IoStatusBlock {
        status: 0,
        information: 0,
    };
    const FILE_RENAME_INFORMATION: i32 = 10;
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle() as _,
            &mut status_block,
            info.cast(),
            total as u32,
            FILE_RENAME_INFORMATION,
        )
    };
    if status < 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        Err(io::Error::from_raw_os_error(code as i32))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn rename_open_relative(
    _file: &File,
    directory: &PinnedLocalDirectory,
    to: &OsStr,
    _replace: bool,
) -> io::Result<()> {
    let source = std::fs::read_dir(directory.path())?
        .filter_map(Result::ok)
        .find(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "temporary not found"))?
        .path();
    std::fs::rename(source, directory.path().join(to))
}

fn descriptor_handle_identity(file: &File) -> io::Result<FileIdentity> {
    let (identity, directory, unsafe_attributes, links) = handle_characteristics(file)?;
    if directory || unsafe_attributes || links != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsafe descriptor identity",
        ));
    }
    Ok(identity)
}

fn verify_descriptor_handle(file: &File, expected: FileIdentity) -> Result<(), String> {
    let current = descriptor_handle_identity(file).map_err(|_| session_storage_error())?;
    if current != expected {
        return Err(session_storage_error());
    }
    Ok(())
}

#[cfg(windows)]
fn handle_characteristics(file: &File) -> io::Result<(FileIdentity, bool, bool, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let blocked = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    Ok((
        FileIdentity {
            volume: info.dwVolumeSerialNumber as u64,
            file: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        },
        info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        info.dwFileAttributes & blocked != 0,
        info.nNumberOfLinks,
    ))
}

#[cfg(unix)]
fn handle_characteristics(file: &File) -> io::Result<(FileIdentity, bool, bool, u32)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((
        FileIdentity {
            volume: metadata.dev(),
            file: metadata.ino(),
        },
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        metadata.nlink().try_into().unwrap_or(u32::MAX),
    ))
}

#[cfg(not(any(windows, unix)))]
fn handle_characteristics(file: &File) -> io::Result<(FileIdentity, bool, bool, u32)> {
    let metadata = file.metadata()?;
    Ok((
        FileIdentity {
            volume: 0,
            file: metadata.len(),
        },
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        1,
    ))
}

#[cfg(windows)]
fn remove_open_file_exact(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            std::ptr::addr_of!(disposition).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn remove_open_file_exact(_file: &File) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "exact descriptor removal is Windows-only",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::fs;

    #[test]
    fn descriptor_shape_is_strict_and_contains_no_credential_field() {
        let descriptor = SessionDescriptor {
            schema: SESSION_SCHEMA.to_string(),
            protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
            edition: SESSION_EDITION.to_string(),
            endpoint: r"\\.\pipe\codehangar-0123456789abcdef".to_string(),
            server_pid: 123,
            server_started_100ns: "134000000000000000".to_string(),
            windows_session_id: 2,
            server_user_sid: "S-1-5-21-1000-1001-1002-1003".to_string(),
            server_image_path: r"C:\Program Files\Code Hangar\code-hangar-desktop.exe".to_string(),
            session_nonce: "a".repeat(64),
            published_at: "2026-10-11T12:34:56Z".to_string(),
        };
        let bytes = serde_json::to_vec(&descriptor).unwrap();
        verify_descriptor_bytes(&bytes).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        for forbidden in ["token", "credential", "secret", "password"] {
            assert!(
                !text.to_ascii_lowercase().contains(forbidden),
                "{forbidden}"
            );
        }
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value["unexpected"] = serde_json::json!(true);
        assert!(verify_descriptor_bytes(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    #[cfg(windows)]
    fn test_root() -> (tempfile::TempDir, PinnedLocalDirectory) {
        let parent = tempfile::tempdir().unwrap();
        let app_data = parent.path().join("local.codehangar.desktop");
        let root = crate::prepare_private_app_storage(&app_data).unwrap();
        (parent, root)
    }

    #[cfg(windows)]
    #[test]
    fn publish_is_private_verified_locked_and_removed_by_exact_handle() {
        let (_parent, root) = test_root();
        let identity = hangar_agent::current_process_identity().unwrap();
        let endpoint = format!(
            r"\\.\pipe\codehangar-{}",
            hangar_agent::random_token(16).unwrap()
        );
        let mut session = publish(&root, &endpoint, &identity).unwrap();
        session.verify().unwrap();
        let activation = Arc::new(AtomicBool::new(false));
        session.activate(activation.clone());
        assert!(activation.load(Ordering::Acquire));
        let path = session.descriptor_path().to_path_buf();
        let file = File::open(&path).unwrap();
        assert!(hangar_fs::windows_dacl_is_current_user_private(&file, false).unwrap());
        assert!(fs::write(&path, b"replacement").is_err());
        assert!(fs::remove_file(&path).is_err());
        drop(file);
        drop(session);
        assert!(!activation.load(Ordering::Acquire));
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn valid_stale_descriptor_is_atomically_replaced() {
        let (_parent, root) = test_root();
        let runtime =
            crate::prepare_private_storage_directory(&root.path().join(RUNTIME_DIRECTORY_NAME))
                .unwrap();
        let stale = runtime.path().join(SESSION_DESCRIPTOR_NAME);
        fs::write(&stale, b"stale public descriptor").unwrap();
        let stale_handle = open_relative(
            &runtime,
            OsStr::new(SESSION_DESCRIPTOR_NAME),
            OpenDisposition::Open,
            true,
            false,
        )
        .unwrap();
        hangar_fs::apply_current_user_private_dacl(&stale_handle, false).unwrap();
        drop(stale_handle);
        drop(runtime);

        let identity = hangar_agent::current_process_identity().unwrap();
        let endpoint = format!(
            r"\\.\pipe\codehangar-{}",
            hangar_agent::random_token(16).unwrap()
        );
        let mut session = publish(&root, &endpoint, &identity).unwrap();
        session.verify().unwrap();
        let bytes = fs::read(session.descriptor_path()).unwrap();
        assert_ne!(bytes, b"stale public descriptor");
        verify_descriptor_bytes(&bytes).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn failed_live_replacement_removes_only_its_temporary_instance() {
        let (_parent, root) = test_root();
        let identity = hangar_agent::current_process_identity().unwrap();
        let first_endpoint = format!(
            r"\\.\pipe\codehangar-{}",
            hangar_agent::random_token(16).unwrap()
        );
        let mut first = publish(&root, &first_endpoint, &identity).unwrap();
        let second_endpoint = format!(
            r"\\.\pipe\codehangar-{}",
            hangar_agent::random_token(16).unwrap()
        );
        assert!(publish(&root, &second_endpoint, &identity).is_err());
        first.verify().unwrap();

        let entries = fs::read_dir(first.directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], OsStr::new(SESSION_DESCRIPTOR_NAME));
    }

    #[cfg(windows)]
    #[test]
    fn linked_stale_descriptor_is_refused_without_touching_peer_bytes() {
        let (parent, root) = test_root();
        let runtime =
            crate::prepare_private_storage_directory(&root.path().join(RUNTIME_DIRECTORY_NAME))
                .unwrap();
        let victim = parent.path().join("victim.txt");
        fs::write(&victim, b"keep me").unwrap();
        fs::hard_link(&victim, runtime.path().join(SESSION_DESCRIPTOR_NAME)).unwrap();
        drop(runtime);

        let identity = hangar_agent::current_process_identity().unwrap();
        let endpoint = format!(
            r"\\.\pipe\codehangar-{}",
            hangar_agent::random_token(16).unwrap()
        );
        assert!(publish(&root, &endpoint, &identity).is_err());
        assert_eq!(fs::read(victim).unwrap(), b"keep me");
    }
}
