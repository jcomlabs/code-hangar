//! Exact-handle operations for application-owned single-file artifacts.
//!
//! A pathname is used only to acquire authority. Existing objects stay bound
//! to held handles; missing names are never resolved again by the same plan.

use std::fs::File;
#[cfg(not(windows))]
use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileFacts {
    volume: u64,
    object: u64,
    created_ticks: i128,
    bytes: u64,
    modified_ticks: i128,
    links: u64,
}

fn permission(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, message.into())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message.into())
}

/// One exact regular file. The handle intentionally does not share delete,
/// so the pathname cannot be exchanged while this authority is live.
pub(crate) struct ExactFile {
    path: PathBuf,
    file: Option<File>,
    expected: FileFacts,
}

impl ExactFile {
    pub(crate) fn open(path: &Path) -> io::Result<Option<Self>> {
        let file = match open_existing(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let expected = safe_facts(&file)?;
        Ok(Some(Self {
            path: path.to_path_buf(),
            file: Some(file),
            expected,
        }))
    }

    pub(crate) fn open_guarded(path: &Path) -> io::Result<Option<Self>> {
        let file = match open_guard(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let expected = safe_facts(&file)?;
        Ok(Some(Self {
            path: path.to_path_buf(),
            file: Some(file),
            expected,
        }))
    }

    /// Create a new random staging file. `share_write` lets SQLite populate an
    /// already-created carry file while this handle prevents replacement.
    pub(crate) fn create_new(path: &Path, share_write: bool) -> io::Result<Self> {
        let parent = path
            .parent()
            .ok_or_else(|| invalid("exact file has no parent directory"))?;
        let _parent = hangar_fs::open_local_directory_pinned_no_recall(parent)?;
        let file = create_new_file(path, share_write)?;
        let expected = safe_facts(&file)?;
        Ok(Self {
            path: path.to_path_buf(),
            file: Some(file),
            expected,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn read_all(&mut self, max_bytes: usize) -> io::Result<Vec<u8>> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| invalid("exact file was already disposed"))?;
        let len = file.metadata()?.len();
        if len > max_bytes as u64 {
            return Err(invalid("exact file exceeds its safe read limit"));
        }
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::with_capacity(len as usize);
        Read::by_ref(file)
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)?;
        file.seek(SeekFrom::Start(0))?;
        if bytes.len() > max_bytes {
            return Err(invalid("exact file exceeds its safe read limit"));
        }
        Ok(bytes)
    }

    pub(crate) fn write_all_synced(&mut self, bytes: &[u8]) -> io::Result<()> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| invalid("exact file was already disposed"))?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(bytes)?;
        file.set_len(bytes.len() as u64)?;
        file.sync_all()?;
        let readback = self.read_all(bytes.len())?;
        if readback != bytes {
            return Err(invalid("exact staging file failed its read-back"));
        }
        self.refresh()
    }

    pub(crate) fn sync_all(&mut self) -> io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| invalid("exact file was already disposed"))?
            .sync_all()
    }

    /// Accept writes made through a cooperating SQLite handle only while this
    /// remains the same safe, single-link object.
    pub(crate) fn refresh(&mut self) -> io::Result<()> {
        let current = safe_facts(
            self.file
                .as_ref()
                .ok_or_else(|| invalid("exact file was already disposed"))?,
        )?;
        if current.volume != self.expected.volume
            || current.object != self.expected.object
            || current.created_ticks != self.expected.created_ticks
        {
            return Err(permission("exact staging file changed identity"));
        }
        self.expected = current;
        Ok(())
    }

    pub(crate) fn revalidate(&self) -> io::Result<()> {
        ensure_unchanged(
            self.file
                .as_ref()
                .ok_or_else(|| invalid("exact file was already disposed"))?,
            self.expected,
        )
    }

    /// Replace a write-shared staging handle with a DELETE-capable handle. The
    /// first handle pins the object while SQLite writes. After it closes, a
    /// same-name swap can only make identity comparison fail; the replacement
    /// is never promoted or deleted.
    pub(crate) fn reacquire_for_delete(&mut self) -> io::Result<()> {
        self.reacquire_for_delete_with(|| {})
    }

    fn reacquire_for_delete_with(&mut self, between_handles: impl FnOnce()) -> io::Result<()> {
        self.revalidate()?;
        drop(self.file.take());
        between_handles();
        let file = open_existing(&self.path)?;
        let current = safe_facts(&file)?;
        if current != self.expected {
            return Err(permission(
                "staging pathname no longer names the exact written object",
            ));
        }
        self.file = Some(file);
        Ok(())
    }

    pub(crate) fn rename_no_replace(&mut self, destination: &Path) -> io::Result<()> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| invalid("exact file was already disposed"))?;
        ensure_unchanged(file, self.expected)?;
        rename_handle_no_replace(file, destination)?;
        self.path = destination.to_path_buf();
        Ok(())
    }

    /// On failure the handle remains available for a retry. On success the
    /// handle is dropped and the pathname is never resolved again.
    pub(crate) fn dispose(&mut self) -> io::Result<()> {
        let Some(file) = self.file.as_ref() else {
            return Ok(());
        };
        ensure_unchanged(file, self.expected)?;
        dispose_handle(file)?;
        drop(self.file.take());
        Ok(())
    }

    pub(crate) fn is_disposed(&self) -> bool {
        self.file.is_none()
    }
}

/// A single inventory pass over a complete set. Missing leaves are omitted and
/// can never be deleted if they appear after capture.
pub(crate) struct ExactFileSet {
    files: Vec<ExactFile>,
}

impl ExactFileSet {
    pub(crate) fn capture(paths: &[PathBuf]) -> io::Result<Self> {
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            if files.iter().any(|file: &ExactFile| file.path() == path) {
                continue;
            }
            if let Some(file) = ExactFile::open(path)? {
                files.push(file);
            }
        }
        Ok(Self { files })
    }

    /// Capture no-delete guards so a cooperating read-only SQLite connection
    /// can open the catalog while every present leaf remains unswappable.
    pub(crate) fn capture_guarded(paths: &[PathBuf]) -> io::Result<Self> {
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            if files.iter().any(|file: &ExactFile| file.path() == path) {
                continue;
            }
            if let Some(file) = ExactFile::open_guarded(path)? {
                files.push(file);
            }
        }
        Ok(Self { files })
    }

    /// Close each guard and reacquire DELETE authority only for the same
    /// identity. A swap in any close/reopen gap aborts before any disposition.
    /// Every other change is refused too, except that the files named in
    /// `cooperatively_written` may have been written (new size and time) while
    /// their no-delete guard was held. SQLite rebuilds a WAL catalog's `-shm`
    /// index even on a read-only open, so the guard that pins it can't also
    /// pin its contents. The guard shares no delete, so the object itself
    /// can't be renamed or replaced meanwhile; its identity (volume, file id,
    /// creation time, single link, one data stream) is still required to match,
    /// and the close/reopen gap is still checked exactly.
    pub(crate) fn reacquire_all_for_delete_accepting_writes_to(
        &mut self,
        cooperatively_written: &[PathBuf],
    ) -> io::Result<()> {
        for file in &mut self.files {
            let written = cooperatively_written.iter().any(|path| path == file.path());
            let result = if written {
                file.refresh().and_then(|()| file.reacquire_for_delete())
            } else {
                file.reacquire_for_delete()
            };
            result.map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", file.path().display()))
            })?;
        }
        Ok(())
    }

    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.files
            .iter()
            .any(|file| !file.is_disposed() && file.path() == path)
    }

    /// Retry only captured handles. Partial success cannot grant authority over
    /// a later same-name replacement.
    pub(crate) fn dispose_remaining(&mut self) -> io::Result<()> {
        let mut first_error = None;
        for file in &mut self.files {
            if let Err(error) = file.dispose() {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.files.iter().all(ExactFile::is_disposed)
    }
}

#[cfg(windows)]
fn open_existing(path: &Path) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | DELETE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

#[cfg(windows)]
fn open_guard(path: &Path) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

#[cfg(not(windows))]
fn open_existing(path: &Path) -> io::Result<File> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(permission("exact file is not a direct regular file"));
    }
    OpenOptions::new().read(true).open(path)
}

#[cfg(not(windows))]
fn open_guard(path: &Path) -> io::Result<File> {
    open_existing(path)
}

#[cfg(windows)]
fn create_new_file(path: &Path, share_write: bool) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let share = FILE_SHARE_READ | if share_write { FILE_SHARE_WRITE } else { 0 };
    let desired_access = GENERIC_READ | GENERIC_WRITE | if share_write { 0 } else { DELETE };
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            desired_access,
            share,
            std::ptr::null(),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

#[cfg(not(windows))]
fn create_new_file(path: &Path, _share_write: bool) -> io::Result<File> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)
}

#[cfg(windows)]
fn file_facts(file: &File) -> io::Result<FileFacts> {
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
    let blocked = FILE_ATTRIBUTE_DIRECTORY
        | FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    if info.dwFileAttributes & blocked != 0 {
        return Err(permission("exact file is not a direct, local regular file"));
    }
    Ok(FileFacts {
        volume: info.dwVolumeSerialNumber as u64,
        object: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        created_ticks: (((info.ftCreationTime.dwHighDateTime as u64) << 32)
            | info.ftCreationTime.dwLowDateTime as u64) as i128,
        bytes: ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64,
        modified_ticks: (((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
            | info.ftLastWriteTime.dwLowDateTime as u64) as i128,
        links: info.nNumberOfLinks as u64,
    })
}

#[cfg(unix)]
fn file_facts(file: &File) -> io::Result<FileFacts> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(permission("exact file is not a regular file"));
    }
    Ok(FileFacts {
        volume: metadata.dev(),
        object: metadata.ino(),
        created_ticks: 0,
        bytes: metadata.len(),
        modified_ticks: metadata.mtime() as i128 * 1_000_000_000_i128
            + metadata.mtime_nsec() as i128,
        links: metadata.nlink(),
    })
}

#[cfg(not(any(windows, unix)))]
fn file_facts(_file: &File) -> io::Result<FileFacts> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "exact file identity is unsupported on this platform",
    ))
}

fn safe_facts(file: &File) -> io::Result<FileFacts> {
    let facts = file_facts(file)?;
    if facts.links != 1 {
        return Err(permission("exact file refuses a hard-linked object"));
    }
    validate_streams(file, facts.bytes)?;
    Ok(facts)
}

fn ensure_unchanged(file: &File, expected: FileFacts) -> io::Result<()> {
    let current = safe_facts(file)?;
    if current != expected {
        return Err(permission(
            "exact file identity or contents changed while authority was held",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn validate_streams(file: &File, expected_bytes: u64) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileStreamInfo, GetFileInformationByHandleEx, FILE_STREAM_INFO,
    };
    let mut buffer_bytes: usize = 4 * 1024;
    let storage = loop {
        let words = buffer_bytes.div_ceil(std::mem::size_of::<usize>());
        let mut storage = vec![0_usize; words];
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FileStreamInfo,
                storage.as_mut_ptr().cast(),
                (words * std::mem::size_of::<usize>()) as u32,
            )
        } != 0
        {
            break storage;
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error().map(|code| code as u32) == Some(ERROR_HANDLE_EOF) {
            return Err(permission("exact file has no unnamed data stream"));
        }
        if matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_INSUFFICIENT_BUFFER) | Some(ERROR_MORE_DATA)
        ) && buffer_bytes < 1024 * 1024
        {
            buffer_bytes = (buffer_bytes * 2).min(1024 * 1024);
            continue;
        }
        return Err(permission(format!(
            "exact file streams could not be inventoried: {error}"
        )));
    };
    let buffer_len = storage.len() * std::mem::size_of::<usize>();
    let base = storage.as_ptr().cast::<u8>();
    let header_len = std::mem::offset_of!(FILE_STREAM_INFO, StreamName);
    let mut offset = 0_usize;
    let mut streams = 0_usize;
    loop {
        if offset
            .checked_add(header_len)
            .is_none_or(|end| end > buffer_len)
        {
            return Err(permission("exact file stream inventory is ambiguous"));
        }
        let info = unsafe { &*(base.add(offset).cast::<FILE_STREAM_INFO>()) };
        let name_bytes = info.StreamNameLength as usize;
        let entry_span = if info.NextEntryOffset == 0 {
            buffer_len - offset
        } else {
            info.NextEntryOffset as usize
        };
        if !name_bytes.is_multiple_of(std::mem::size_of::<u16>())
            || entry_span < header_len
            || name_bytes > entry_span - header_len
            || offset
                .checked_add(entry_span)
                .is_none_or(|end| end > buffer_len)
            || info.StreamSize < 0
        {
            return Err(permission("exact file stream inventory is malformed"));
        }
        let name = unsafe {
            std::slice::from_raw_parts(
                base.add(offset + header_len).cast::<u16>(),
                name_bytes / std::mem::size_of::<u16>(),
            )
        };
        let name = String::from_utf16(name)
            .map_err(|_| permission("exact file stream name is invalid UTF-16"))?;
        streams += 1;
        if streams != 1 || name != "::$DATA" || info.StreamSize as u64 != expected_bytes {
            return Err(permission(
                "exact file has a named, duplicate or non-default stream",
            ));
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        if !(info.NextEntryOffset as usize).is_multiple_of(std::mem::align_of::<usize>()) {
            return Err(permission("exact file stream inventory is misaligned"));
        }
        offset = offset
            .checked_add(info.NextEntryOffset as usize)
            .ok_or_else(|| invalid("exact file stream offset overflow"))?;
    }
    if streams == 1 {
        Ok(())
    } else {
        Err(permission("exact file has no default data stream"))
    }
}

#[cfg(not(windows))]
fn validate_streams(_file: &File, _expected_bytes: u64) -> io::Result<()> {
    Ok(())
}

#[cfg(windows)]
fn rename_handle_no_replace(file: &File, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, FileRenameInfoEx, SetFileInformationByHandle, FILE_RENAME_INFO,
    };
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("exact rename destination has no parent"))?;
    let _parent_handle = hangar_fs::open_local_directory_pinned_no_recall(parent)?;
    let wide: Vec<u16> = destination.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > (u32::MAX as usize / 2) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "invalid exact rename destination",
        ));
    }
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    let buffer_len = std::mem::size_of::<FILE_RENAME_INFO>()
        + byte_len.saturating_sub(std::mem::size_of::<u16>());
    let words = buffer_len.div_ceil(std::mem::size_of::<usize>());
    let mut storage = vec![0_usize; words];
    let info = storage.as_mut_ptr() as *mut FILE_RENAME_INFO;
    unsafe {
        (*info).Anonymous.Flags = 0;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = byte_len as u32;
        std::ptr::copy_nonoverlapping(wide.as_ptr(), (*info).FileName.as_mut_ptr(), wide.len());
    }
    let handle = file.as_raw_handle() as _;
    if unsafe {
        SetFileInformationByHandle(handle, FileRenameInfoEx, info.cast(), buffer_len as u32)
    } != 0
    {
        return Ok(());
    }
    unsafe { (*info).Anonymous.ReplaceIfExists = false };
    if unsafe { SetFileInformationByHandle(handle, FileRenameInfo, info.cast(), buffer_len as u32) }
        == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn rename_handle_no_replace(file: &File, destination: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(destination).is_ok() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "exact rename destination exists",
        ));
    }
    std::fs::rename(handle_path(file)?, destination)
}

#[cfg(unix)]
fn handle_path(file: &File) -> io::Result<PathBuf> {
    use std::os::unix::io::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(not(any(windows, unix)))]
fn handle_path(_file: &File) -> io::Result<PathBuf> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "exact path is unsupported",
    ))
}

#[cfg(windows)]
fn dispose_handle(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, FileDispositionInfoEx, SetFileInformationByHandle,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    };
    let extended = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfoEx,
            (&extended as *const FILE_DISPOSITION_INFO_EX).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    } != 0
    {
        return Ok(());
    }
    let legacy = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            (&legacy as *const FILE_DISPOSITION_INFO).cast(),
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
fn dispose_handle(file: &File) -> io::Result<()> {
    std::fs::remove_file(handle_path(file)?)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn a_leaf_created_after_missing_inventory_is_never_deleted() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("late.db-wal");
        let mut set = ExactFileSet::capture(std::slice::from_ref(&path)).unwrap();
        std::fs::write(&path, "new").unwrap();
        set.dispose_remaining().unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "new");
    }

    #[test]
    fn a_hard_link_refuses_the_whole_inventory_before_any_delete() {
        let dir = tempdir().unwrap();
        let first = dir.path().join("catalog.db");
        let second = dir.path().join("catalog.db-wal");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&first, "db").unwrap();
        std::fs::write(&victim, "victim").unwrap();
        std::fs::hard_link(&victim, &second).unwrap();
        assert!(ExactFileSet::capture(&[first.clone(), second]).is_err());
        assert_eq!(std::fs::read_to_string(first).unwrap(), "db");
        assert_eq!(std::fs::read_to_string(victim).unwrap(), "victim");
    }

    #[test]
    fn only_a_named_cooperatively_written_file_may_change_under_its_guard() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("catalog.db");
        let shm = dir.path().join("catalog.db-shm");
        std::fs::write(&db, "db").unwrap();
        std::fs::write(&shm, "index").unwrap();
        let rewrite_index = || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            std::fs::write(&shm, "rebuilt index, longer").unwrap();
        };

        // Not named: the write is refused as a change.
        let mut set = ExactFileSet::capture_guarded(&[db.clone(), shm.clone()]).unwrap();
        rewrite_index();
        let refused = set.reacquire_all_for_delete_accepting_writes_to(&[]);
        assert!(refused.unwrap_err().to_string().contains("catalog.db-shm"));
        drop(set);

        // Named: accepted, and the whole set can be disposed.
        let mut set = ExactFileSet::capture_guarded(&[db.clone(), shm.clone()]).unwrap();
        rewrite_index();
        set.reacquire_all_for_delete_accepting_writes_to(std::slice::from_ref(&shm))
            .unwrap();
        set.dispose_remaining().unwrap();
        assert!(!db.exists() && !shm.exists());
    }

    #[test]
    fn a_same_name_swap_between_guard_and_delete_authority_preserves_both_files() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        let original = dir.path().join("original.db");
        std::fs::write(&path, "original").unwrap();
        let mut exact = ExactFile::open_guarded(&path).unwrap().unwrap();

        let result = exact.reacquire_for_delete_with(|| {
            std::fs::rename(&path, &original).unwrap();
            std::fs::write(&path, "replacement").unwrap();
        });

        assert!(result.is_err());
        assert!(exact.dispose().is_ok());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "replacement");
        assert_eq!(std::fs::read_to_string(original).unwrap(), "original");
    }
}
