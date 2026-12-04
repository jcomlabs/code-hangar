//! Code Hangar's own records for files edited in the Viewer (files outside
//! your projects): the journal of a save in progress, the previous versions an
//! older Code Hangar kept, and the drafts (soft saves) of an edit.
//!
//! Since the two-level saving of 25 Sep 2026, a real save keeps the text from
//! before as an old copy (`notas.old.md`, see `inplace_write`), in Code
//! Hangar's own `old-copies` folder or, when the person asks, next to the file;
//! nothing new is kept here any more. This store now holds:
//! - the journal of a save in progress (`pending`), so a save cut short by a
//!   crash is detected and can be put back from its old copy;
//! - previous versions an older Code Hangar kept here, still listed, compared,
//!   put back and deleted until the person deletes them (never pruned);
//! - drafts, in their own `viewer-drafts` folder ([`DraftStore`]).
//!
//! Nothing here touches the catalog. One folder per file:
//!
//! `<data dir>/viewer-versions/<first 32 hex of blake3(path key)>/`
//!   `manifest.json`   which file this is, its versions and any unfinished save
//!   `<id>-<hash12>.bin` the exact bytes from before a save (older versions)
//!
//! A key names the drive and the path on it (`drive:<ID>|\notes\plan.md`, see
//! `viewer_volume`), so two drives that Windows gave the same letter never
//! share a journal or a draft. Records an earlier Code Hangar keyed by the
//! full path (drive letter included) are still read under that older key.
//!
//! The path key compares the way Windows compares paths (letter case, separators
//! and the long-path prefix don't matter; letter case does matter for a key
//! marked [`EXACT_CASE_MARK`], a file under a folder that tells `Notas.md` from
//! `notas.md`), so a restart or a Start over never
//! loses the link between a file and its versions. The manifest records the path
//! it was made for and is checked against the requested path, so two paths that
//! happened to share a folder name could never mix their versions.
//!
//! Every write to one file's folder holds an in-process lock and an exclusive
//! lock file, so two saves (even from two Code Hangar editions) never interleave.
//! A file's folder is removed once it holds no version and no pending save.

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::viewer_volume::DRIVE_MARK;

/// Why an older Code Hangar kept a version (`before_edit` or
/// `before_put_back`, stored with it).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const REASON_BEFORE_EDIT: &str = "before_edit";
const MANIFEST: &str = "manifest.json";
const LOCK_FILE: &str = ".lock";
const SCHEMA: &str = "viewer_versions/1";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_VERSION_BYTES: u64 = 4 * 1024 * 1024;
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Serialises every writer in this process. A save holds it for the whole
/// read-verify-keep-write-verify pipeline, which is short and rare.
static STORE_MUTEX: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    schema: String,
    pub(crate) path: String,
    pub(crate) updated_at: String,
    /// The file's full path as last saved, for a key made from its drive
    /// (which names no drive letter): shown in Settings, and where an
    /// unfinished save is looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) shown_path: Option<String>,
    #[serde(default)]
    pub(crate) pending: Option<Pending>,
    #[serde(default)]
    pub(crate) versions: Vec<VersionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pending {
    /// A save by an older Code Hangar: the version kept here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) version_id: Option<i64>,
    pub(crate) before_hash: String,
    pub(crate) after_hash: String,
    pub(crate) started_at: String,
    /// The old copy next to the file that holds the text from before
    /// (`notas.old.md`), once the save got that far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) old_copy: Option<String>,
    /// The temporary file in the chain's folder the copy is written to
    /// first; settled (kept as an old copy, or removed) with the save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) temp_copy: Option<String>,
    /// Where the old copy goes (`appFolder` or `nextToFile`). A journal
    /// written before the choice existed has none: next to the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) old_copy_place: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VersionEntry {
    pub(crate) id: i64,
    pub(crate) file: String,
    pub(crate) created_at: String,
    pub(crate) bytes: u64,
    pub(crate) blake3: String,
    pub(crate) reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoreSummary {
    pub(crate) files: u64,
    pub(crate) versions: u64,
    pub(crate) bytes: u64,
    /// Every save that didn't finish.
    pub(crate) interrupted: Vec<Interrupted>,
}

/// A save that didn't finish, as the store lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Interrupted {
    /// The key its journal is kept under.
    pub(crate) key: String,
    /// The file's full path: the path it was last saved as for a key made
    /// from its drive, the key's own path for an older key.
    pub(crate) path: String,
    pub(crate) started_at: String,
}

pub(crate) struct VersionStore {
    root: PathBuf,
}

/// Exact records a native Viewer confirmation can remove. A later save or
/// recovery changes this snapshot and makes the confirmation stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EraseAllSnapshot {
    pub(crate) records: Vec<EraseRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EraseRecord {
    pub(crate) folder: PathBuf,
    pub(crate) manifest: Manifest,
    pub(crate) files: VersionFileProofs,
}

/// Transient facts placed in the native confirmation digest. Older manifests
/// did not persist file identity, so the proof is captured from a local handle
/// when the question is built. Missing legacy copies remain explicitly missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) enum OwnedFileProof {
    Missing,
    Present {
        volume_id: String,
        file_id: String,
        bytes: u64,
        blake3: String,
        link_count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct VersionFileProofs {
    pub(crate) manifest: OwnedFileProof,
    pub(crate) versions: Vec<OwnedFileProof>,
}

/// Starts the key of a file under a folder that tells letter case apart:
/// that key keeps its letter case, so `Notas.md` and `notas.md` never share a
/// draft or a journal.
pub(crate) const EXACT_CASE_MARK: &str = "exact-case:";

/// The path a key was made for, without its [`EXACT_CASE_MARK`]. A key made
/// from a drive holds only the path on that drive (`\notes\plan.md`).
pub(crate) fn key_path(key: &str) -> &str {
    let key = match key.strip_prefix(DRIVE_MARK) {
        Some(rest) => rest.split_once('|').map_or(rest, |(_, path)| path),
        None => key,
    };
    key.strip_prefix(EXACT_CASE_MARK).unwrap_or(key)
}

/// A path as Windows compares it: one separator, no long-path prefix, no
/// trailing separator, letter case ignored (kept for an exact-case key). A
/// key made from a drive keeps its drive (in capitals) and compares the path
/// on it the same way.
pub(crate) fn path_key(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(DRIVE_MARK) {
        if let Some((id, on_drive)) = rest.split_once('|') {
            return format!(
                "{DRIVE_MARK}{}|{}",
                id.trim().to_ascii_uppercase(),
                path_key(on_drive)
            );
        }
    }
    let (exact, path) = match path.strip_prefix(EXACT_CASE_MARK) {
        Some(rest) => (true, rest),
        None => (false, path),
    };
    let mut value = path.trim().replace('/', "\\");
    if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
        value = format!(r"\\{rest}");
    } else if let Some(rest) = value.strip_prefix(r"\\?\") {
        value = rest.to_string();
    }
    while value.len() > 1 && value.ends_with('\\') && !value.ends_with(":\\") {
        value.pop();
    }
    if exact {
        format!("{EXACT_CASE_MARK}{value}")
    } else {
        value.to_lowercase()
    }
}

fn folder_name_for(path: &str) -> String {
    let hex = blake3::hash(path_key(path).as_bytes()).to_hex().to_string();
    hex[..32].to_string()
}

fn is_store_folder_name(name: &str) -> bool {
    name.len() == 32
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn now_text() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn plain_entry(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}

fn plain_folder(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.is_dir() && plain_entry(&metadata))
        .unwrap_or(false)
}

fn direct_local(path: &Path) -> io::Result<()> {
    crate::validate_external_local_drive(path)
        .map_err(|message| io::Error::new(io::ErrorKind::PermissionDenied, message))
}

/// Pin ancestors from the drive root down. This prevents a parent from being
/// redirected after local classification but before a path-based file open.
fn pin_local_ancestors(folder: &Path) -> io::Result<Vec<File>> {
    direct_local(folder)?;
    let mut paths = folder
        .ancestors()
        .filter(|ancestor| ancestor.is_absolute())
        .collect::<Vec<_>>();
    paths.reverse();
    let mut pinned = Vec::with_capacity(paths.len());
    for path in paths {
        pinned.push(hangar_fs::open_local_directory_pinned_no_recall(path)?);
    }
    Ok(pinned)
}

/// A legacy version key may have no folder yet. Hold its existing parent while
/// checking the final component so an absent folder is a real Missing proof.
fn pin_folder_if_exists(folder: &Path) -> io::Result<Option<Vec<File>>> {
    let parent = folder.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Viewer folder has no parent")
    })?;
    let _parent_pins = pin_local_ancestors(parent)?;
    match fs::symlink_metadata(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
        Ok(metadata) if metadata.is_dir() && plain_entry(&metadata) => {
            pin_local_ancestors(folder).map(Some)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Viewer folder is no longer one plain local folder",
        )),
    }
}

#[cfg(windows)]
fn opened_file_identity(file: &File) -> io::Result<(String, String, u32, bool)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let file_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let unsafe_kind = info.dwFileAttributes
        & (FILE_ATTRIBUTE_DIRECTORY
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0;
    Ok((
        info.dwVolumeSerialNumber.to_string(),
        file_id.to_string(),
        info.nNumberOfLinks,
        unsafe_kind,
    ))
}

#[cfg(unix)]
fn opened_file_identity(file: &File) -> io::Result<(String, String, u32, bool)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((
        metadata.dev().to_string(),
        metadata.ino().to_string(),
        metadata.nlink() as u32,
        !metadata.is_file(),
    ))
}

#[cfg(not(any(windows, unix)))]
fn opened_file_identity(_file: &File) -> io::Result<(String, String, u32, bool)> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "exact file identity is unavailable on this platform",
    ))
}

fn read_bounded_handle(file: &mut File, max: u64) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file too large"));
    }
    Ok(bytes)
}

fn proof_from_handle(file: &mut File, max: u64) -> io::Result<OwnedFileProof> {
    let (volume_id, file_id, link_count, unsafe_kind) = opened_file_identity(file)?;
    if unsafe_kind || link_count != 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a Viewer record is a link, offline file, folder or hard-linked file",
        ));
    }
    let bytes = read_bounded_handle(file, max)?;
    Ok(OwnedFileProof::Present {
        volume_id,
        file_id,
        bytes: bytes.len() as u64,
        blake3: blake3::hash(&bytes).to_hex().to_string(),
        link_count,
    })
}

fn capture_owned_file(path: &Path, max: u64) -> io::Result<OwnedFileProof> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Viewer file has no folder"))?;
    let Some(_ancestors) = pin_folder_if_exists(folder)? else {
        return Ok(OwnedFileProof::Missing);
    };
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(OwnedFileProof::Missing)
        }
        Err(error) => return Err(error),
        Ok(metadata) if metadata.is_file() && plain_entry(&metadata) => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a Viewer record is no longer one plain local file",
            ))
        }
    }
    let mut file = hangar_fs::open_local_file_pinned_no_recall(path)?;
    proof_from_handle(&mut file, max)
}

struct ExactOwnedFile {
    #[cfg(any(test, not(windows)))]
    path: PathBuf,
    file: File,
    original: Vec<u8>,
    _ancestors: Vec<File>,
}

#[cfg(test)]
type ExactRemoveTestHook = std::cell::RefCell<Option<Box<dyn FnOnce(&Path)>>>;

#[cfg(test)]
thread_local! {
    static BEFORE_EXACT_REMOVE: ExactRemoveTestHook = std::cell::RefCell::new(None);
    static AFTER_TEMP_CLOSE: ExactRemoveTestHook = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn test_before_exact_remove(path: &Path) {
    BEFORE_EXACT_REMOVE.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(test)]
fn test_after_temp_close(path: &Path) {
    AFTER_TEMP_CLOSE.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(windows)]
fn dispose_exact_handle(file: &File) -> io::Result<()> {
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
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Promote the exact open temporary file to a plain name in its pinned folder.
/// The source is never re-resolved by path between readback and rename.
#[cfg(windows)]
fn rename_exact_in_folder(file: &File, folder: &File, to: &str, replace: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;
    const FILE_RENAME_INFORMATION: i32 = 10;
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
    if to.is_empty() || to.contains(['\\', '/', ':']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Viewer destination must be one file name",
        ));
    }
    let name = to.encode_utf16().collect::<Vec<_>>();
    let header = std::mem::size_of::<FILE_RENAME_INFO>();
    let total = header + name.len() * 2;
    let mut buffer = vec![0u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = replace;
        (*info).RootDirectory = folder.as_raw_handle() as _;
        (*info).FileNameLength = (name.len() * 2) as u32;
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
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(())
}

impl ExactOwnedFile {
    fn open(
        path: &Path,
        proof: &OwnedFileProof,
        max: u64,
        write: bool,
    ) -> io::Result<Option<Self>> {
        let folder = path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Viewer file has no folder")
        })?;
        let ancestors = match pin_folder_if_exists(folder)? {
            Some(ancestors) => ancestors,
            None if *proof == OwnedFileProof::Missing => return Ok(None),
            None => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Viewer folder disappeared after confirmation",
                ))
            }
        };
        if *proof == OwnedFileProof::Missing {
            return match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a missing Viewer record appeared after confirmation",
                )),
            };
        }
        hangar_fs::validate_local_content_path(path)?;
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const GENERIC_READ: u32 = 0x8000_0000;
            const GENERIC_WRITE: u32 = 0x4000_0000;
            const DELETE: u32 = 0x0001_0000;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            const FILE_SHARE_READ: u32 = 0x0000_0001;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            let mut access = GENERIC_READ | DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
            if write {
                access |= GENERIC_WRITE;
            }
            options
                .access_mode(access)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        #[cfg(not(windows))]
        {
            options.write(write);
        }
        let mut file = options.open(path)?;
        let observed = proof_from_handle(&mut file, max)?;
        if &observed != proof {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Viewer record identity or content changed after confirmation",
            ));
        }
        let original = read_bounded_handle(&mut file, max)?;
        Ok(Some(Self {
            #[cfg(any(test, not(windows)))]
            path: path.to_path_buf(),
            file,
            original,
            _ancestors: ancestors,
        }))
    }

    fn remove(self) -> io::Result<()> {
        #[cfg(test)]
        test_before_exact_remove(&self.path);
        #[cfg(windows)]
        {
            dispose_exact_handle(&self.file)
        }
        #[cfg(not(windows))]
        {
            let current = capture_owned_file(&self.path, self.original.len() as u64)?;
            let held = proof_from_handle(&mut self.file.try_clone()?, self.original.len() as u64)?;
            if current != held {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Viewer record changed before removal",
                ));
            }
            fs::remove_file(&self.path)
        }
    }

    fn rewrite(&mut self, bytes: &[u8]) -> io::Result<()> {
        let result = self
            .file
            .seek(SeekFrom::Start(0))
            .and_then(|_| self.file.write_all(bytes))
            .and_then(|_| self.file.set_len(bytes.len() as u64))
            .and_then(|_| self.file.sync_all())
            .and_then(|_| read_bounded_handle(&mut self.file, bytes.len() as u64))
            .and_then(|actual| {
                if actual == bytes {
                    Ok(())
                } else {
                    Err(io::Error::other("Viewer manifest readback did not match"))
                }
            });
        if let Err(error) = result {
            let rollback = self
                .file
                .seek(SeekFrom::Start(0))
                .and_then(|_| self.file.write_all(&self.original))
                .and_then(|_| self.file.set_len(self.original.len() as u64))
                .and_then(|_| self.file.sync_all())
                .and_then(|_| read_bounded_handle(&mut self.file, self.original.len() as u64))
                .and_then(|actual| {
                    if actual == self.original {
                        Ok(())
                    } else {
                        Err(io::Error::other("Viewer manifest rollback did not match"))
                    }
                });
            return Err(match rollback {
                Ok(()) => io::Error::other(format!(
                    "Viewer manifest write failed and previous bytes were restored: {error}"
                )),
                Err(rollback) => io::Error::other(format!(
                    "Viewer manifest write failed and rollback is uncertain: {error}; {rollback}"
                )),
            });
        }
        Ok(())
    }
}

fn capture_version_files(folder: &Path, manifest: &Manifest) -> io::Result<VersionFileProofs> {
    let manifest_proof = capture_owned_file(&folder.join(MANIFEST), MAX_MANIFEST_BYTES)?;
    if manifest_proof == OwnedFileProof::Missing {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Viewer manifest disappeared during confirmation",
        ));
    }
    let versions = manifest
        .versions
        .iter()
        .map(|entry| capture_owned_file(&folder.join(&entry.file), MAX_VERSION_BYTES))
        .collect::<io::Result<Vec<_>>>()?;
    Ok(VersionFileProofs {
        manifest: manifest_proof,
        versions,
    })
}

fn delete_selected_with_proofs(
    folder: &Path,
    manifest: &Manifest,
    proofs: &VersionFileProofs,
    selected: &[usize],
) -> io::Result<u64> {
    if proofs.versions.len() != manifest.versions.len()
        || capture_version_files(folder, manifest)? != *proofs
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "previous-version files changed after confirmation",
        ));
    }
    let Some(mut pinned_manifest) = ExactOwnedFile::open(
        &folder.join(MANIFEST),
        &proofs.manifest,
        MAX_MANIFEST_BYTES,
        true,
    )?
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Viewer manifest disappeared after confirmation",
        ));
    };
    let held_manifest: Manifest = serde_json::from_slice(&pinned_manifest.original)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if &held_manifest != manifest {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Viewer manifest changed after confirmation",
        ));
    }
    let mut held = Vec::with_capacity(selected.len());
    for index in selected {
        let entry = manifest.versions.get(*index).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid previous-version selection",
            )
        })?;
        held.push((
            *index,
            ExactOwnedFile::open(
                &folder.join(&entry.file),
                &proofs.versions[*index],
                MAX_VERSION_BYTES,
                false,
            )?,
        ));
    }
    // A missing legacy copy is a fact of the confirmed state, not permission
    // to delete a new file that later takes its name.
    for (index, file) in &held {
        if file.is_none() {
            ExactOwnedFile::open(
                &folder.join(&manifest.versions[*index].file),
                &OwnedFileProof::Missing,
                MAX_VERSION_BYTES,
                false,
            )?;
        }
    }
    for (_, file) in held {
        if let Some(file) = file {
            file.remove()?;
        }
    }
    let mut updated = manifest.clone();
    updated.versions = manifest
        .versions
        .iter()
        .enumerate()
        .filter(|(index, _)| !selected.contains(index))
        .map(|(_, entry)| entry.clone())
        .collect();
    updated.updated_at = now_text();
    let bytes = serde_json::to_vec_pretty(&updated)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    pinned_manifest.rewrite(&bytes)?;
    Ok(selected.len() as u64)
}

fn read_bounded(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Viewer file has no folder"))?;
    let _ancestors = pin_local_ancestors(folder)?;
    let mut file = hangar_fs::open_local_file_pinned_no_recall(path)?;
    read_bounded_handle(&mut file, max)
}

/// Write through a random CREATE_NEW temporary file in the pinned local folder,
/// verify bytes on its handle, then promote that exact identity by handle.
fn write_durably_proof_with_replace(
    destination: &Path,
    bytes: &[u8],
    replace: bool,
) -> io::Result<OwnedFileProof> {
    let folder = destination
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    let name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid file name"))?;
    let ancestors = pin_local_ancestors(folder)?;
    #[cfg(windows)]
    let pinned_folder = ancestors
        .last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no Viewer folder handle"))?;
    let mut named = tempfile::Builder::new()
        .prefix(".viewer-write-")
        .tempfile_in(folder)?;
    make_named_temp_private(&named)?;
    named.write_all(bytes)?;
    named.as_file_mut().sync_all()?;
    let readback = read_bounded_handle(named.as_file_mut(), bytes.len() as u64)?;
    if readback != bytes {
        return Err(io::Error::other(
            "Viewer temporary file did not match readback",
        ));
    }
    let proof = proof_from_handle(named.as_file_mut(), bytes.len() as u64)?;
    let (created, temp) = named.keep().map_err(|error| error.error)?;
    drop(created);
    #[cfg(test)]
    test_after_temp_close(&temp);
    let Some(exact) = ExactOwnedFile::open(&temp, &proof, bytes.len() as u64, false)? else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Viewer temporary file disappeared before promotion",
        ));
    };
    #[cfg(windows)]
    {
        if let Err(error) = rename_exact_in_folder(&exact.file, pinned_folder, name, replace) {
            // A no-replace failure must not leave another copy of a draft in
            // the app folder. Dispose only the temporary identity we hold.
            let _ = exact.remove();
            return Err(error);
        }
        let destination_identity = hangar_fs::inspect_path_identity(destination);
        if let OwnedFileProof::Present {
            ref volume_id,
            ref file_id,
            ..
        } = proof
        {
            if destination_identity.volume_id.as_deref() != Some(volume_id)
                || destination_identity.inode_key.as_deref() != Some(file_id)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Viewer destination did not retain the promoted file identity",
                ));
            }
        }
        Ok(proof)
    }
    #[cfg(not(windows))]
    {
        drop(exact);
        drop(ancestors);
        if replace {
            fs::rename(temp, destination)?;
        } else {
            fs::hard_link(&temp, destination)?;
            fs::remove_file(temp)?;
        }
        Ok(proof)
    }
}

#[cfg(windows)]
fn make_named_temp_private(named: &tempfile::NamedTempFile) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

    let mut options = fs::OpenOptions::new();
    options
        .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    let security = options.open(named.path())?;
    let original_facts = opened_file_identity(named.as_file())?;
    let security_facts = opened_file_identity(&security)?;
    if original_facts != security_facts || original_facts.2 != 1 || original_facts.3 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Viewer temporary file changed before its private DACL was applied",
        ));
    }
    hangar_fs::apply_current_user_private_dacl(&security, false)
}

#[cfg(not(windows))]
fn make_named_temp_private(_named: &tempfile::NamedTempFile) -> io::Result<()> {
    Ok(())
}

fn write_durably_proof(destination: &Path, bytes: &[u8]) -> io::Result<OwnedFileProof> {
    write_durably_proof_with_replace(destination, bytes, true)
}

pub(crate) fn write_durably(destination: &Path, bytes: &[u8]) -> io::Result<()> {
    write_durably_proof(destination, bytes).map(|_| ())
}

fn remove_if_exact(path: &Path, proof: &OwnedFileProof, max: u64) -> io::Result<()> {
    if let Some(file) = ExactOwnedFile::open(path, proof, max, false)? {
        file.remove()?;
    }
    Ok(())
}

fn read_manifest(folder: &Path) -> io::Result<Option<Manifest>> {
    let Some(_ancestors) = pin_folder_if_exists(folder)? else {
        return Ok(None);
    };
    let path = folder.join(MANIFEST);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let bytes = read_bounded(&path, MAX_MANIFEST_BYTES)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if manifest.schema != SCHEMA {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unknown previous-version list format",
        ));
    }
    // The list names the copy files, and those names are joined onto this
    // folder: accept only the exact names `keep` writes, never a path.
    if !manifest.versions.iter().all(version_file_name_is_valid) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the previous-version list names a file this app didn't write",
        ));
    }
    Ok(Some(manifest))
}

/// `<id>-<first 12 hex of the blake3>.bin`, exactly as `keep` names a copy.
fn version_file_name_is_valid(entry: &VersionEntry) -> bool {
    let Some(stem) = entry.file.strip_suffix(".bin") else {
        return false;
    };
    let Some((id, hash12)) = stem.split_once('-') else {
        return false;
    };
    !id.is_empty()
        && id.bytes().all(|byte| byte.is_ascii_digit())
        && hash12.len() == 12
        && hash12
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && id == entry.id.to_string()
        && entry.blake3.get(..12) == Some(hash12)
}

#[cfg(windows)]
fn open_owned_folder_for_delete(
    folder: &Path,
    expected_volume: &str,
    expected_inode: &str,
) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const DELETE: u32 = 0x0001_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

    hangar_fs::validate_local_scan_root(folder)?;
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        );
    let file = options.open(folder)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let opened_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0
        || expected_volume != info.dwVolumeSerialNumber.to_string()
        || expected_inode != opened_id.to_string()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Viewer folder identity changed before cleanup",
        ));
    }
    Ok(file)
}

#[cfg(not(windows))]
fn open_owned_folder_for_delete(
    folder: &Path,
    _expected_volume: &str,
    _expected_inode: &str,
) -> io::Result<File> {
    if !plain_folder(folder) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe Viewer folder",
        ));
    }
    File::open(folder)
}

/// Remove one store folder, but only files this module writes. A folder that
/// holds anything else is left as it is.
fn remove_owned_folder(folder: &Path) -> io::Result<()> {
    let parent = folder.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Viewer folder has no parent")
    })?;
    let _ancestors = pin_local_ancestors(parent)?;
    if !plain_folder(folder) {
        return Ok(());
    }
    let folder_identity = hangar_fs::inspect_path_identity(folder);
    let expected_volume = folder_identity.volume_id.as_deref().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Viewer folder identity unavailable",
        )
    })?;
    let expected_inode = folder_identity.inode_key.as_deref().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Viewer folder identity unavailable",
        )
    })?;
    let manifest = read_manifest(folder)?;
    if manifest
        .as_ref()
        .is_some_and(|manifest| !manifest.versions.is_empty() || manifest.pending.is_some())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Viewer folder gained a version or pending save before cleanup",
        ));
    }
    // Empty folders contain only the manifest and the lock. A stray copy or
    // temporary file is not authorized by the empty manifest and is retained.
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != MANIFEST && name != LOCK_FILE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Viewer folder contains an unlisted file",
            ));
        }
    }
    let manifest_proof = capture_owned_file(&folder.join(MANIFEST), MAX_MANIFEST_BYTES)?;
    let lock_proof = capture_owned_file(&folder.join(LOCK_FILE), MAX_MANIFEST_BYTES)?;
    let held_manifest = ExactOwnedFile::open(
        &folder.join(MANIFEST),
        &manifest_proof,
        MAX_MANIFEST_BYTES,
        false,
    )?;
    let held_lock = ExactOwnedFile::open(
        &folder.join(LOCK_FILE),
        &lock_proof,
        MAX_MANIFEST_BYTES,
        false,
    )?;
    if let Some(file) = held_manifest {
        file.remove()?;
    }
    if let Some(file) = held_lock {
        file.remove()?;
    }
    let directory = open_owned_folder_for_delete(folder, expected_volume, expected_inode)?;
    #[cfg(windows)]
    {
        dispose_exact_handle(&directory)
    }
    #[cfg(not(windows))]
    {
        drop(directory);
        fs::remove_dir(folder)
    }
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
            .open(path)?;
        let (_, _, links, unsafe_kind) = opened_file_identity(&file)?;
        if unsafe_kind || links != 1 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Viewer lock is a link, offline file or folder",
            ));
        }
        Ok(file)
    }
    #[cfg(not(windows))]
    {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    }
}

fn lock_folder(folder: &Path, wait: Duration) -> io::Result<File> {
    let _ancestors = pin_local_ancestors(folder)?;
    let started = Instant::now();
    loop {
        match open_lock_file(&folder.join(LOCK_FILE)) {
            Ok(file) => return Ok(file),
            Err(error) if error.raw_os_error() == Some(32) && started.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Exclusive access to one file's folder in the store.
pub(crate) struct FileVersions<'a> {
    _process: MutexGuard<'static, ()>,
    _ancestors: Vec<File>,
    lock: Option<File>,
    folder: PathBuf,
    path: String,
    /// The file's full path, recorded with a key made from its drive.
    shown: Option<String>,
    _store: std::marker::PhantomData<&'a VersionStore>,
}

impl VersionStore {
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn folder_for(&self, path: &str) -> PathBuf {
        self.root.join(folder_name_for(path))
    }

    /// Code Hangar's data folder, which holds this store.
    pub(crate) fn data_dir(&self) -> &Path {
        self.root.parent().unwrap_or(Path::new(""))
    }

    fn ensure_root(&self) -> io::Result<Vec<File>> {
        let parent = self.root.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Viewer store has no parent")
        })?;
        let _parent_pins = pin_local_ancestors(parent)?;
        let private =
            crate::prepare_private_storage_directory(&self.root).map_err(io::Error::other)?;
        private.verify().map_err(io::Error::other)?;
        pin_local_ancestors(&self.root)
    }

    fn process_lock() -> MutexGuard<'static, ()> {
        STORE_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Take exclusive access to `path`'s versions, creating its folder.
    pub(crate) fn lock(&self, path: &str) -> io::Result<FileVersions<'_>> {
        self.lock_showing(path, None)
    }

    /// The same, recording `shown` (the file's full path) with what it writes.
    pub(crate) fn lock_showing(
        &self,
        path: &str,
        shown: Option<&str>,
    ) -> io::Result<FileVersions<'_>> {
        let process = Self::process_lock();
        let mut ancestors = self.ensure_root()?;
        let folder = self.folder_for(path);
        let private =
            crate::prepare_private_storage_directory(&folder).map_err(io::Error::other)?;
        private.verify().map_err(io::Error::other)?;
        if !plain_folder(&folder) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a previous-versions folder is a link",
            ));
        }
        ancestors.push(hangar_fs::open_local_directory_pinned_no_recall(&folder)?);
        let lock = lock_folder(&folder, LOCK_WAIT)?;
        let versions = FileVersions {
            _process: process,
            _ancestors: ancestors,
            lock: Some(lock),
            folder,
            path: path.to_string(),
            shown: shown.map(str::to_string),
            _store: std::marker::PhantomData,
        };
        // Refuse a folder that belongs to another path before anything uses it.
        versions.manifest()?;
        Ok(versions)
    }

    /// The manifest for `path`, read without taking the lock (a manifest is
    /// only ever replaced whole, by rename). None when nothing was kept.
    pub(crate) fn read(&self, path: &str) -> io::Result<Option<Manifest>> {
        let Some(_root_pins) = pin_folder_if_exists(&self.root)? else {
            return Ok(None);
        };
        let folder = self.folder_for(path);
        if !plain_folder(&folder) {
            return Ok(None);
        }
        let manifest = read_manifest(&folder)?;
        match manifest {
            Some(manifest) if path_key(&manifest.path) != path_key(path) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the previous-version list belongs to another file",
            )),
            other => Ok(other),
        }
    }

    fn store_folders(&self) -> Vec<PathBuf> {
        let Ok(Some(_root_pins)) = pin_folder_if_exists(&self.root) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|entry| is_store_folder_name(&entry.file_name().to_string_lossy()))
            .map(|entry| entry.path())
            .filter(|path| plain_folder(path))
            .collect()
    }

    pub(crate) fn summary(&self) -> StoreSummary {
        let _process = Self::process_lock();
        let mut summary = StoreSummary {
            files: 0,
            versions: 0,
            bytes: 0,
            interrupted: Vec::new(),
        };
        for folder in self.store_folders() {
            let Ok(Some(manifest)) = read_manifest(&folder) else {
                continue;
            };
            if manifest.versions.is_empty() && manifest.pending.is_none() {
                continue;
            }
            summary.files += 1;
            summary.versions += manifest.versions.len() as u64;
            summary.bytes += manifest
                .versions
                .iter()
                .map(|version| version.bytes)
                .sum::<u64>();
            if let Some(pending) = &manifest.pending {
                let path = manifest
                    .shown_path
                    .clone()
                    .unwrap_or_else(|| key_path(&manifest.path).to_string());
                summary.interrupted.push(Interrupted {
                    key: manifest.path.clone(),
                    path,
                    started_at: pending.started_at.clone(),
                });
            }
        }
        summary
            .interrupted
            .sort_by(|left, right| right.started_at.cmp(&left.started_at));
        summary
    }

    fn erase_snapshot_locked(&self) -> io::Result<EraseAllSnapshot> {
        let parent = self.root.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Viewer store has no parent")
        })?;
        let _parent_pins = pin_local_ancestors(parent)?;
        match fs::symlink_metadata(&self.root) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(EraseAllSnapshot {
                    records: Vec::new(),
                });
            }
            Err(error) => return Err(error),
            Ok(_) if !plain_folder(&self.root) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Code Hangar's previous-versions folder is a link",
                ));
            }
            Ok(_) => {}
        }
        let mut records = Vec::new();
        for folder in self.store_folders() {
            // As with the existing erase action, unknown or damaged records are
            // not selected for deletion. They must never silently enlarge a
            // later confirmed set.
            let Ok(Some(manifest)) = read_manifest(&folder) else {
                continue;
            };
            if manifest.pending.is_none() && !manifest.versions.is_empty() {
                let files = capture_version_files(&folder, &manifest)?;
                records.push(EraseRecord {
                    folder,
                    manifest,
                    files,
                });
            }
        }
        records.sort_by(|left, right| left.folder.cmp(&right.folder));
        Ok(EraseAllSnapshot { records })
    }

    pub(crate) fn erase_snapshot(&self) -> io::Result<EraseAllSnapshot> {
        let _process = Self::process_lock();
        self.erase_snapshot_locked()
    }

    pub(crate) fn removal_proofs(
        &self,
        keys: &[String],
        manifests: &[Option<Manifest>],
    ) -> io::Result<Vec<VersionFileProofs>> {
        if keys.len() != manifests.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid Viewer snapshot",
            ));
        }
        let _process = Self::process_lock();
        keys.iter()
            .zip(manifests)
            .map(|(key, manifest)| {
                let folder = self.folder_for(key);
                if read_manifest(&folder)? != *manifest {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "previous versions changed during confirmation",
                    ));
                }
                match manifest {
                    Some(manifest) => capture_version_files(&folder, manifest),
                    None => Ok(VersionFileProofs {
                        manifest: capture_owned_file(&folder.join(MANIFEST), MAX_MANIFEST_BYTES)?,
                        versions: Vec::new(),
                    }),
                }
            })
            .collect()
    }

    /// Recheck the full selected set after the native Yes and keep exclusive
    /// locks on every record through removal. New records are never swept in.
    pub(crate) fn erase_all_if_snapshot(&self, expected: &EraseAllSnapshot) -> io::Result<u64> {
        let _process = Self::process_lock();
        if &self.erase_snapshot_locked()? != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "previous versions changed after confirmation",
            ));
        }
        let mut locks = Vec::with_capacity(expected.records.len());
        for record in &expected.records {
            if !plain_folder(&record.folder) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "a previous-versions folder changed after confirmation",
                ));
            }
            locks.push(lock_folder(&record.folder, Duration::ZERO)?);
        }
        for record in &expected.records {
            if read_manifest(&record.folder)? != Some(record.manifest.clone())
                || capture_version_files(&record.folder, &record.manifest)? != record.files
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "previous versions changed after confirmation",
                ));
            }
        }
        let mut deleted = 0;
        for record in &expected.records {
            let selected = (0..record.manifest.versions.len()).collect::<Vec<_>>();
            deleted += delete_selected_with_proofs(
                &record.folder,
                &record.manifest,
                &record.files,
                &selected,
            )?;
        }
        drop(locks);
        // Empty manifests stay in their folders. Removing the open lock file
        // would require dropping its handle first and could race another app
        // instance saving a new version. The Viewer ignores empty manifests.
        Ok(deleted)
    }

    /// Recheck every key of one Viewer file under both process and file locks.
    /// This includes its legacy drive-letter key, so a second record cannot
    /// change after the first has already been removed.
    pub(crate) fn delete_if_snapshots(
        &self,
        keys: &[String],
        expected: &[Option<Manifest>],
        proofs: &[VersionFileProofs],
        version_id: Option<i64>,
    ) -> io::Result<u64> {
        if keys.len() != expected.len() || keys.len() != proofs.len() || keys.len() > 2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid version keys",
            ));
        }
        let _process = Self::process_lock();
        let _root_pins = self.ensure_root()?;
        let mut folders = Vec::with_capacity(keys.len());
        let mut locks = Vec::with_capacity(keys.len());
        for key in keys {
            let folder = self.folder_for(key);
            let private =
                crate::prepare_private_storage_directory(&folder).map_err(io::Error::other)?;
            private.verify().map_err(io::Error::other)?;
            if !plain_folder(&folder) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "a previous-versions folder is a link",
                ));
            }
            locks.push(lock_folder(&folder, LOCK_WAIT)?);
            folders.push(folder);
        }
        for (((key, folder), expected_manifest), proof) in
            keys.iter().zip(&folders).zip(expected).zip(proofs)
        {
            let actual = read_manifest(folder)?;
            if actual
                .as_ref()
                .is_some_and(|manifest| path_key(&manifest.path) != path_key(key))
                || &actual != expected_manifest
                || match expected_manifest {
                    Some(manifest) => capture_version_files(folder, manifest)? != *proof,
                    None => {
                        capture_owned_file(&folder.join(MANIFEST), MAX_MANIFEST_BYTES)?
                            != proof.manifest
                    }
                }
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "previous versions changed after confirmation",
                ));
            }
        }
        let mut selected = Vec::with_capacity(keys.len());
        let mut picked_single = false;
        for manifest in expected {
            let entries = manifest
                .as_ref()
                .map(|manifest| {
                    manifest
                        .versions
                        .iter()
                        .enumerate()
                        .filter(|(_, entry)| {
                            !picked_single
                                && version_id.is_none_or(|id| id == entry.id)
                                && manifest
                                    .pending
                                    .as_ref()
                                    .and_then(|pending| pending.version_id)
                                    != Some(entry.id)
                        })
                        .map(|(index, _)| index)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if version_id.is_some() && !entries.is_empty() {
                picked_single = true;
            }
            selected.push(entries);
        }
        let mut deleted = 0;
        for (((folder, expected_manifest), proof), entries) in
            folders.iter().zip(expected).zip(proofs).zip(&selected)
        {
            if entries.is_empty() {
                continue;
            }
            deleted += delete_selected_with_proofs(
                folder,
                expected_manifest.as_ref().unwrap(),
                proof,
                entries,
            )?;
        }
        drop(locks);
        Ok(deleted)
    }

    /// Delete every kept version except those of a file whose save didn't
    /// finish (that copy may be the only good text left). Returns how many
    /// versions were deleted.
    pub(crate) fn erase_all(&self) -> io::Result<u64> {
        let _process = Self::process_lock();
        let mut deleted = 0;
        for folder in self.store_folders() {
            let manifest = match read_manifest(&folder) {
                Ok(manifest) => manifest,
                Err(_) => continue,
            };
            if manifest
                .as_ref()
                .is_some_and(|manifest| manifest.pending.is_some())
            {
                continue;
            }
            let Ok(lock) = lock_folder(&folder, Duration::ZERO) else {
                continue;
            };
            if read_manifest(&folder)? != manifest {
                continue;
            }
            if let Some(ref manifest) = manifest {
                if !manifest.versions.is_empty() {
                    let proofs = capture_version_files(&folder, manifest)?;
                    for (entry, proof) in manifest.versions.iter().zip(&proofs.versions) {
                        if let OwnedFileProof::Present { bytes, blake3, .. } = proof {
                            if *bytes != entry.bytes || blake3 != &entry.blake3 {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "a previous version no longer matches its manifest",
                                ));
                            }
                        }
                    }
                    let selected = (0..manifest.versions.len()).collect::<Vec<_>>();
                    deleted += delete_selected_with_proofs(&folder, manifest, &proofs, &selected)?;
                }
            }
            drop(lock);
            remove_owned_folder(&folder)?;
        }
        Ok(deleted)
    }
}

impl FileVersions<'_> {
    /// The key this file's records are kept under.
    pub(crate) fn key(&self) -> &str {
        &self.path
    }

    pub(crate) fn manifest(&self) -> io::Result<Option<Manifest>> {
        let manifest = read_manifest(&self.folder)?;
        match manifest {
            Some(manifest) if path_key(&manifest.path) != path_key(&self.path) => {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the previous-version list belongs to another file",
                ))
            }
            other => Ok(other),
        }
    }

    fn manifest_or_new(&self) -> io::Result<Manifest> {
        Ok(self.manifest()?.unwrap_or_else(|| Manifest {
            schema: SCHEMA.to_string(),
            path: self.path.clone(),
            updated_at: now_text(),
            shown_path: None,
            pending: None,
            versions: Vec::new(),
        }))
    }

    fn write_manifest(&self, manifest: &mut Manifest) -> io::Result<()> {
        manifest.updated_at = now_text();
        if let Some(shown) = &self.shown {
            manifest.shown_path = Some(shown.clone());
        }
        let bytes = serde_json::to_vec_pretty(manifest)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        write_durably(&self.folder.join(MANIFEST), &bytes)
    }

    /// Keep `bytes` as a new version: written through a temp file, flushed,
    /// renamed, then read back and checked against `hash` before the manifest
    /// lists it. Only an older Code Hangar kept versions here; tests use this
    /// to make one.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn keep(&self, bytes: &[u8], hash: &str, reason: &str) -> io::Result<VersionEntry> {
        if blake3::hash(bytes).to_hex().as_str() != hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the text to keep doesn't match its check",
            ));
        }
        let mut manifest = self.manifest_or_new()?;
        let now_id = chrono::Utc::now().timestamp_micros();
        let id = manifest
            .versions
            .iter()
            .map(|version| version.id + 1)
            .max()
            .map_or(now_id, |next| next.max(now_id));
        let file = format!("{id}-{}.bin", &hash[..12]);
        let destination = self.folder.join(&file);
        let proof = write_durably_proof(&destination, bytes)?;
        let written = read_bounded(&destination, MAX_VERSION_BYTES)?;
        if blake3::hash(&written).to_hex().as_str() != hash {
            let _ = remove_if_exact(&destination, &proof, MAX_VERSION_BYTES);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the kept copy failed its check",
            ));
        }
        let entry = VersionEntry {
            id,
            file,
            created_at: now_text(),
            bytes: bytes.len() as u64,
            blake3: hash.to_string(),
            reason: reason.to_string(),
        };
        manifest.versions.push(entry.clone());
        if let Err(error) = self.write_manifest(&mut manifest) {
            let _ = remove_if_exact(&destination, &proof, MAX_VERSION_BYTES);
            return Err(error);
        }
        Ok(entry)
    }

    /// A save as an older Code Hangar recorded it (its copy kept here). Tests
    /// use this to leave one behind.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn mark_pending(
        &self,
        version_id: i64,
        before_hash: &str,
        after_hash: &str,
    ) -> io::Result<()> {
        let mut manifest = self.manifest_or_new()?;
        manifest.pending = Some(Pending {
            version_id: Some(version_id),
            before_hash: before_hash.to_string(),
            after_hash: after_hash.to_string(),
            started_at: now_text(),
            old_copy: None,
            temp_copy: None,
            old_copy_place: None,
        });
        self.write_manifest(&mut manifest)
    }

    /// Record a save before anything next to the file or in it changes: the
    /// file's hash before and after, the old copy that will hold the text
    /// from before, and the temporary file that copy is written to first.
    pub(crate) fn mark_pending_old_copy(
        &self,
        before_hash: &str,
        after_hash: &str,
        old_copy: &str,
        temp_copy: &str,
        place: &str,
    ) -> io::Result<()> {
        let mut manifest = self.manifest_or_new()?;
        manifest.pending = Some(Pending {
            version_id: None,
            before_hash: before_hash.to_string(),
            after_hash: after_hash.to_string(),
            started_at: now_text(),
            old_copy: Some(old_copy.to_string()),
            temp_copy: Some(temp_copy.to_string()),
            old_copy_place: Some(place.to_string()),
        });
        self.write_manifest(&mut manifest)
    }

    pub(crate) fn clear_pending(&self) -> io::Result<()> {
        let mut manifest = self.manifest_or_new()?;
        if manifest.pending.is_none() {
            return Ok(());
        }
        manifest.pending = None;
        self.write_manifest(&mut manifest)
    }

    /// Delete one version (its copy and its manifest entry). A version a
    /// pending save depends on is never deleted.
    pub(crate) fn delete(&self, version_id: Option<i64>) -> io::Result<u64> {
        let Some(manifest) = self.manifest()? else {
            return Ok(0);
        };
        let pending_id = manifest
            .pending
            .as_ref()
            .and_then(|pending| pending.version_id);
        let selected = manifest
            .versions
            .iter()
            .enumerate()
            .filter(|(_, version)| {
                version_id.is_none_or(|id| id == version.id) && Some(version.id) != pending_id
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Ok(0);
        }
        let proofs = capture_version_files(&self.folder, &manifest)?;
        for index in &selected {
            let entry = &manifest.versions[*index];
            if let OwnedFileProof::Present { bytes, blake3, .. } = &proofs.versions[*index] {
                if *bytes != entry.bytes || blake3 != &entry.blake3 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the previous version no longer matches its manifest",
                    ));
                }
            }
        }
        delete_selected_with_proofs(&self.folder, &manifest, &proofs, &selected)
    }

    /// The verified bytes of one version.
    pub(crate) fn read_version(&self, version_id: i64) -> io::Result<(VersionEntry, Vec<u8>)> {
        let manifest = self.manifest()?.unwrap_or_else(|| Manifest {
            schema: SCHEMA.to_string(),
            path: self.path.clone(),
            updated_at: String::new(),
            shown_path: None,
            pending: None,
            versions: Vec::new(),
        });
        let entry = manifest
            .versions
            .into_iter()
            .find(|version| version.id == version_id)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "that previous version is gone")
            })?;
        let bytes = read_bounded(&self.folder.join(&entry.file), MAX_VERSION_BYTES)?;
        if blake3::hash(&bytes).to_hex().as_str() != entry.blake3
            || bytes.len() as u64 != entry.bytes
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the previous version failed its check",
            ));
        }
        Ok((entry, bytes))
    }

    /// Remove this file's folder when nothing is kept for it any more.
    fn remove_if_empty(&mut self) {
        let empty = matches!(
            self.manifest(),
            Ok(Some(ref manifest)) if manifest.versions.is_empty() && manifest.pending.is_none()
        ) || matches!(self.manifest(), Ok(None));
        if empty {
            self.lock = None;
            // The exact directory-delete handle needs DELETE access. Release
            // only this folder pin; keep its root/parents pinned through the
            // identity-checked cleanup below.
            self._ancestors.pop();
            let _ = remove_owned_folder(&self.folder);
        }
    }
}

impl Drop for FileVersions<'_> {
    fn drop(&mut self) {
        if self.lock.is_some() {
            self.remove_if_empty();
        }
    }
}

// ---------------------------------------------------------------------------
// Drafts (soft saves) of a Viewer edit
// ---------------------------------------------------------------------------

/// Where drafts live, next to `viewer-versions` in Code Hangar's data folder.
/// Start over never erases them, not even Erase Recovery too: they are text the person hasn't saved yet, of a file that
/// isn't part of any project.
pub(crate) const DRAFTS_FOLDER: &str = "viewer-drafts";
const DRAFT_SCHEMA: &str = "viewer_draft/1";
/// A 2 MB draft can grow up to six times as JSON (`\u0001` escapes).
const MAX_DRAFT_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Serialises draft writes in this process.
static DRAFT_MUTEX: Mutex<()> = Mutex::new(());

/// A draft holds text the person typed, so on Windows it is kept encrypted
/// for the signed-in Windows user (DPAPI), like Code Hangar's other private
/// app data. The file starts with this marker; a draft written by an older
/// Code Hangar is plain JSON and is still read.
const PROTECTED_DRAFT_MARKER: &[u8] = b"CHDRAFT-DPAPI1\n";

/// The bytes written for a draft: encrypted for this Windows user where
/// Windows can do it, otherwise the JSON itself.
fn draft_bytes_at_rest(json: Vec<u8>) -> io::Result<Vec<u8>> {
    if cfg!(windows) {
        let protected = hangar_security::protect_local_bytes(&json)
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        let mut bytes = Vec::with_capacity(PROTECTED_DRAFT_MARKER.len() + protected.len());
        bytes.extend_from_slice(PROTECTED_DRAFT_MARKER);
        bytes.extend_from_slice(&protected);
        Ok(bytes)
    } else {
        Ok(json)
    }
}

/// The JSON of a draft read from disk: decrypted when it was kept encrypted.
fn draft_json_from_disk(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    match bytes.strip_prefix(PROTECTED_DRAFT_MARKER) {
        Some(protected) => hangar_security::unprotect_local_bytes(protected)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        None => Ok(bytes),
    }
}

/// The latest soft save of one file's edit. It never touches the file itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    schema: String,
    pub(crate) path: String,
    /// blake3 of the file's bytes the edit started from.
    pub(crate) base_hash: String,
    pub(crate) saved_at: String,
    pub(crate) text: String,
    /// Set on a copy of a draft an earlier Code Hangar kept under the drive
    /// letter (see [`DraftStore::copy_older`]): which one, as it was then. That
    /// older draft is removed only when this copy is saved into the file or
    /// discarded (and it is still exactly as copied), or when the person
    /// chooses it; never when it is only copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) copied_from: Option<CopiedFrom>,
}

/// The older draft a draft was copied from, as it was when copied.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CopiedFrom {
    pub(crate) key: String,
    pub(crate) base_hash: String,
    pub(crate) saved_at: String,
    /// blake3 of its text.
    pub(crate) text_hash: String,
}

impl CopiedFrom {
    fn of(key: &str, draft: &Draft) -> Self {
        Self {
            key: key.to_string(),
            base_hash: draft.base_hash.clone(),
            saved_at: draft.saved_at.clone(),
            text_hash: blake3::hash(draft.text.as_bytes()).to_hex().to_string(),
        }
    }

    /// `draft` is still exactly the one this names.
    pub(crate) fn names(&self, draft: &Draft) -> bool {
        *self == Self::of(&self.key, draft)
    }
}

/// One JSON file per edited path, named by the same path key as the versions.
pub(crate) struct DraftStore {
    root: PathBuf,
}

impl DraftStore {
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn file_for(&self, path: &str) -> PathBuf {
        self.root.join(format!("{}.json", folder_name_for(path)))
    }

    /// Capture the ciphertext file itself, including its identity. The proof
    /// goes into the native confirmation digest without exposing draft text.
    pub(crate) fn proof(&self, path: &str) -> io::Result<OwnedFileProof> {
        capture_owned_file(&self.file_for(path), MAX_DRAFT_FILE_BYTES)
    }

    pub(crate) fn proof_matching(
        &self,
        path: &str,
        expected: Option<&Draft>,
    ) -> io::Result<OwnedFileProof> {
        let proof = self.proof(path)?;
        self.open_expected(path, expected, &proof)?;
        Ok(proof)
    }

    fn open_expected(
        &self,
        path: &str,
        expected: Option<&Draft>,
        proof: &OwnedFileProof,
    ) -> io::Result<Option<ExactOwnedFile>> {
        let held = ExactOwnedFile::open(&self.file_for(path), proof, MAX_DRAFT_FILE_BYTES, false)?;
        match (held, expected) {
            (None, None) => Ok(None),
            (Some(held), Some(expected)) => {
                let json = draft_json_from_disk(held.original.clone())?;
                let actual: Draft = serde_json::from_slice(&json)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if actual.schema != DRAFT_SCHEMA
                    || path_key(&actual.path) != path_key(path)
                    || &actual != expected
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the exact draft changed after review",
                    ));
                }
                Ok(Some(held))
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the draft appeared or disappeared after review",
            )),
        }
    }

    fn process_lock() -> MutexGuard<'static, ()> {
        DRAFT_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keep `text` as the draft of `path`, replacing the one before (written
    /// through a temp file, flushed, then renamed).
    pub(crate) fn save(&self, path: &str, base_hash: &str, text: &str) -> io::Result<Draft> {
        let _process = Self::process_lock();
        let parent = self.root.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Viewer draft store has no parent",
            )
        })?;
        let _parent_pins = pin_local_ancestors(parent)?;
        let private =
            crate::prepare_private_storage_directory(&self.root).map_err(io::Error::other)?;
        private.verify().map_err(io::Error::other)?;
        let _root_pins = pin_local_ancestors(&self.root)?;
        // A copy of an older draft stays one while it is typed on.
        let copied_from = self
            .read(path)
            .ok()
            .flatten()
            .and_then(|before| before.copied_from);
        let draft = Draft {
            schema: DRAFT_SCHEMA.to_string(),
            path: path.to_string(),
            base_hash: base_hash.to_string(),
            saved_at: now_text(),
            text: text.to_string(),
            copied_from,
        };
        let json = serde_json::to_vec(&draft)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        write_durably(&self.file_for(path), &draft_bytes_at_rest(json)?)?;
        Ok(draft)
    }

    /// The draft of `path`, if there is one. A draft file that names another
    /// path (a hash collision, or a forged file) is refused.
    pub(crate) fn read(&self, path: &str) -> io::Result<Option<Draft>> {
        let Some(_root_pins) = pin_folder_if_exists(&self.root)? else {
            return Ok(None);
        };
        let file = self.file_for(path);
        match fs::symlink_metadata(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        let bytes = draft_json_from_disk(read_bounded(&file, MAX_DRAFT_FILE_BYTES)?)?;
        let draft: Draft = serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if draft.schema != DRAFT_SCHEMA || path_key(&draft.path) != path_key(path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the draft belongs to another file",
            ));
        }
        Ok(Some(draft))
    }

    /// Delete the draft of `path`. True when one was deleted.
    pub(crate) fn discard(&self, path: &str) -> io::Result<bool> {
        let _process = Self::process_lock();
        let Some(expected) = self.read(path)? else {
            return Ok(false);
        };
        let proof = self.proof(path)?;
        let held = self
            .open_expected(path, Some(&expected), &proof)?
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "draft disappeared before deletion",
                )
            })?;
        held.remove()?;
        Ok(true)
    }

    /// Delete only the exact draft whose facts appeared in a native question.
    /// For a copied draft, the older draft is checked under the same lock too.
    pub(crate) fn discard_if_unchanged(
        &self,
        path: &str,
        expected: &Draft,
        expected_older: Option<&Draft>,
        current_proof: &OwnedFileProof,
        older_proof: Option<&OwnedFileProof>,
        include_older: bool,
    ) -> io::Result<bool> {
        let _process = Self::process_lock();
        if self.read(path)?.as_ref() != Some(expected) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the draft changed after confirmation",
            ));
        }
        let current = self
            .open_expected(path, Some(expected), current_proof)?
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "draft disappeared after confirmation",
                )
            })?;
        if include_older {
            let actual_older = match &expected.copied_from {
                Some(from) => self.read(&from.key)?,
                None => None,
            };
            if actual_older.as_ref() != expected_older {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the older draft changed after confirmation",
                ));
            }
            let older = match (&expected.copied_from, older_proof) {
                (Some(from), Some(proof)) => {
                    self.open_expected(&from.key, expected_older, proof)?
                }
                (None, None) => None,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "invalid older draft proof",
                    ))
                }
            };
            if expected
                .copied_from
                .as_ref()
                .zip(expected_older)
                .is_some_and(|(from, older)| from.names(older))
            {
                older
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "older draft disappeared after confirmation",
                        )
                    })?
                    .remove()?;
            }
            current.remove()?;
        } else {
            if older_proof.is_some() || expected_older.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unexpected older draft proof",
                ));
            }
            current.remove()?;
        }
        Ok(true)
    }

    /// Copy the draft kept under an older key (`from`, the full path) to the
    /// key made from the file's drive (`to`), and never remove the older one:
    /// it may be another drive's that used the same letter. The copy is
    /// written as a new file, read back and compared field by field, and
    /// names the draft it came from ([`Draft::copied_from`]). A draft already
    /// kept under `to` is never replaced (`AlreadyExists`, both stay).
    pub(crate) fn copy_older(&self, from: &str, to: &str) -> io::Result<Draft> {
        let _process = Self::process_lock();
        self.copy_older_locked(from, to)
    }

    fn copy_older_locked(&self, from: &str, to: &str) -> io::Result<Draft> {
        let older = self
            .read(from)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no older draft"))?;
        let target = self.file_for(to);
        match fs::symlink_metadata(&target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a newer draft of this file is already kept",
                ))
            }
        }
        let copy = Draft {
            path: to.to_string(),
            copied_from: Some(CopiedFrom::of(from, &older)),
            ..older
        };
        let json = serde_json::to_vec(&copy)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let proof = write_durably_proof_with_replace(&target, &draft_bytes_at_rest(json)?, false)?;
        match self.read(to) {
            Ok(Some(written)) if written == copy => Ok(copy),
            _ => {
                let _ = remove_if_exact(&target, &proof, MAX_DRAFT_FILE_BYTES);
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the copied draft didn't read back the same",
                ))
            }
        }
    }

    /// The person chose the draft kept under an older key ("Continue this
    /// draft anyway"): it moves to `to` (copied and checked as in
    /// [`Self::copy_older`], then the older one is removed). When `to`
    /// already holds an unchanged copy of exactly that draft, only the older
    /// one is removed. Any other draft under `to` is never replaced
    /// (`AlreadyExists`, both stay); when anything fails the older draft stays.
    pub(crate) fn adopt(&self, from: &str, to: &str) -> io::Result<Draft> {
        let _process = Self::process_lock();
        let older_before = self
            .read(from)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no older draft"))?;
        let older_proof = self.proof(from)?;
        self.open_expected(from, Some(&older_before), &older_proof)?;
        let moved = match self.copy_older_locked(from, to) {
            Ok(copy) => copy,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let older = self.read(from)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "there is no older draft")
                })?;
                match self.read(to)? {
                    Some(copy)
                        if copy.text == older.text
                            && copy.base_hash == older.base_hash
                            && copy
                                .copied_from
                                .as_ref()
                                .is_some_and(|from_older| from_older.names(&older)) =>
                    {
                        copy
                    }
                    _ => return Err(error),
                }
            }
            Err(error) => return Err(error),
        };
        // Keep the verified destination present while retiring its source;
        // otherwise another process could remove this copy after the read.
        let target_proof = self.proof_matching(to, Some(&moved))?;
        let _target = self
            .open_expected(to, Some(&moved), &target_proof)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "copied draft disappeared"))?;
        let held = self
            .open_expected(from, Some(&older_before), &older_proof)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "older draft disappeared"))?;
        held.remove()?;
        Ok(moved)
    }

    /// Delete the draft of `path` (it was saved into the file, or the person
    /// discarded it). When it is a copy of a draft an earlier Code Hangar kept
    /// under the drive letter, and that older draft is still exactly as it was
    /// copied, the older one goes too: it was this draft. True when the draft
    /// of `path` was deleted.
    pub(crate) fn discard_with_older(&self, path: &str) -> io::Result<bool> {
        let _process = Self::process_lock();
        let Some(draft) = self.read(path)? else {
            return Ok(false);
        };
        self.remove_with_older(path, &draft)?;
        Ok(true)
    }

    /// After a real save of `path`: delete its draft only when it is still
    /// exactly the one the Viewer read and continued, or last kept itself
    /// (`saved_at`, the draft's own stamp, as the Viewer was given it). A
    /// draft the Viewer never read, couldn't read, or that changed since is
    /// the person's text and stays. Checked and deleted under the same lock
    /// as every draft write, so a draft saved meanwhile is never taken.
    pub(crate) fn discard_saved(&self, path: &str, saved_at: Option<&str>) -> SavedDraft {
        let _process = Self::process_lock();
        let draft = match self.read(path) {
            Ok(None) => return SavedDraft::None,
            Ok(Some(draft)) => draft,
            // What is there can't be told: it may be the only copy of what was typed.
            Err(_) => return SavedDraft::Kept,
        };
        if saved_at != Some(draft.saved_at.as_str()) {
            return SavedDraft::Kept;
        }
        match self.remove_with_older(path, &draft) {
            Ok(()) => SavedDraft::Deleted,
            Err(_) => SavedDraft::Kept,
        }
    }

    /// Remove `draft` (the draft of `path`, just read under the lock) and,
    /// when it is a copy of an older draft still exactly as copied, that one.
    fn remove_with_older(&self, path: &str, draft: &Draft) -> io::Result<()> {
        let current_proof = self.proof(path)?;
        let current = self
            .open_expected(path, Some(draft), &current_proof)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "draft disappeared"))?;
        let older = if let Some(from) = &draft.copied_from {
            match self.read(&from.key) {
                Ok(Some(expected)) if from.names(&expected) => {
                    let proof = self.proof(&from.key)?;
                    self.open_expected(&from.key, Some(&expected), &proof)?
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(older) = older {
            older.remove()?;
        }
        current.remove()?;
        Ok(())
    }
}

/// What a real save did with the file's draft ([`DraftStore::discard_saved`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SavedDraft {
    /// The file had no draft.
    None,
    /// The draft the Viewer continued was deleted: the file holds its text.
    Deleted,
    /// A draft is still kept: the Viewer didn't pass its stamp, it changed
    /// since, it couldn't be read, or deleting it failed.
    Kept,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(bytes: &[u8]) -> String {
        blake3::hash(bytes).to_hex().to_string()
    }

    #[cfg(windows)]
    #[test]
    fn durable_write_refuses_a_replaced_random_temp_before_promotion() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("viewer-settings.json");
        let displaced = temp.path().join("original-temp.bin");
        fs::write(&destination, b"previous setting").unwrap();
        AFTER_TEMP_CLOSE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |path| {
                fs::rename(path, &displaced).unwrap();
                fs::write(path, b"hostile").unwrap();
            }));
        });
        assert!(write_durably(&destination, b"new setting").is_err());
        assert_eq!(fs::read(destination).unwrap(), b"previous setting");
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_draft_delete_refuses_replacement_and_hardlink() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let key = r"C:\Notes\draft.md";
        let expected = drafts.save(key, "base", "typed text").unwrap();
        let path = drafts.file_for(key);
        let displaced = temp.path().join("displaced-draft.json");
        let original = fs::read(&path).unwrap();
        let proof = drafts.proof_matching(key, Some(&expected)).unwrap();

        fs::rename(&path, &displaced).unwrap();
        fs::write(&path, original).unwrap();
        assert!(drafts
            .discard_if_unchanged(key, &expected, None, &proof, None, false)
            .is_err());
        assert!(path.exists());
        assert!(displaced.exists());

        let current_proof = drafts.proof_matching(key, Some(&expected)).unwrap();
        let alias = temp.path().join("draft-hardlink.json");
        fs::hard_link(&path, &alias).unwrap();
        assert!(drafts
            .discard_if_unchanged(key, &expected, None, &current_proof, None, false)
            .is_err());
        assert!(path.exists());
        assert!(alias.exists());
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_draft_delete_holds_the_exact_file_through_the_gap() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let key = r"C:\Notes\draft.md";
        let expected = drafts.save(key, "base", "typed text").unwrap();
        let proof = drafts.proof_matching(key, Some(&expected)).unwrap();
        let displaced = temp.path().join("displaced-draft.json");
        BEFORE_EXACT_REMOVE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |held| {
                let writer_path = held.to_path_buf();
                let writer = std::thread::spawn(move || fs::write(writer_path, b"hostile"));
                assert!(writer.join().unwrap().is_err());
                assert!(fs::rename(held, &displaced).is_err());
            }));
        });
        assert!(drafts
            .discard_if_unchanged(key, &expected, None, &proof, None, false)
            .unwrap());
        assert!(!drafts.file_for(key).exists());
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_missing_older_draft_must_stay_missing() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let older_key = r"C:\Notes\old.md";
        let new_key = "drive:123|\\Notes\\old.md";
        drafts.save(older_key, "base", "old text").unwrap();
        let current = drafts.copy_older(older_key, new_key).unwrap();
        fs::remove_file(drafts.file_for(older_key)).unwrap();
        let current_proof = drafts.proof_matching(new_key, Some(&current)).unwrap();
        let missing = drafts.proof_matching(older_key, None).unwrap();
        assert_eq!(missing, OwnedFileProof::Missing);
        let newer_older = drafts.save(older_key, "base", "new text").unwrap();
        assert!(drafts
            .discard_if_unchanged(
                new_key,
                &current,
                None,
                &current_proof,
                Some(&missing),
                true
            )
            .is_err());
        assert_eq!(drafts.read(new_key).unwrap(), Some(current));
        assert_eq!(drafts.read(older_key).unwrap(), Some(newer_older));
    }

    #[cfg(windows)]
    #[test]
    fn copying_older_draft_never_overwrites_a_new_draft_in_the_promotion_gap() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let older_key = r"C:\Notes\old.md";
        let new_key = "drive:123|\\Notes\\old.md";
        drafts.save(older_key, "base", "old text").unwrap();
        let target = drafts.file_for(new_key);
        AFTER_TEMP_CLOSE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |_| {
                fs::write(&target, b"new draft held elsewhere").unwrap();
            }));
        });
        assert_eq!(
            drafts.copy_older(older_key, new_key).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            fs::read(drafts.file_for(new_key)).unwrap(),
            b"new draft held elsewhere"
        );
        assert!(drafts.read(older_key).unwrap().is_some());
    }

    #[cfg(windows)]
    #[test]
    fn linked_version_lock_is_refused_without_touching_its_other_name() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("viewer-versions"));
        let key = r"C:\Notes\linked-lock.md";
        let folder = store.folder_for(key);
        fs::create_dir_all(&folder).unwrap();
        let victim = temp.path().join("victim.txt");
        fs::write(&victim, b"kept").unwrap();
        fs::hard_link(&victim, folder.join(LOCK_FILE)).unwrap();
        assert!(store.lock(key).is_err());
        assert_eq!(fs::read(victim).unwrap(), b"kept");
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_version_delete_pins_the_copy_through_the_delete_gap() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("viewer-versions"));
        let key = r"C:\Notes\pinned.md".to_string();
        let versions = store.lock(&key).unwrap();
        let entry = versions
            .keep(b"before", &hash(b"before"), REASON_BEFORE_EDIT)
            .unwrap();
        drop(versions);
        let folder = store.folder_for(&key);
        let copy = folder.join(&entry.file);
        let replacement = folder.join("replacement.bin");
        let displaced = folder.join("displaced.bin");
        fs::write(&replacement, b"hostile").unwrap();
        let manifests = vec![store.read(&key).unwrap()];
        let proofs = store
            .removal_proofs(std::slice::from_ref(&key), &manifests)
            .unwrap();
        let replacement_hook = replacement.clone();
        let displaced_hook = displaced.clone();
        BEFORE_EXACT_REMOVE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |held| {
                let writer_path = held.to_path_buf();
                let writer = std::thread::spawn(move || fs::write(writer_path, b"new"));
                assert!(writer.join().unwrap().is_err());
                assert!(fs::rename(held, &displaced_hook).is_err());
                assert!(fs::rename(&replacement_hook, held).is_err());
            }));
        });
        assert_eq!(
            store
                .delete_if_snapshots(&[key], &manifests, &proofs, Some(entry.id))
                .unwrap(),
            1
        );
        assert!(!copy.exists());
        assert!(!displaced.exists());
        assert_eq!(fs::read(replacement).unwrap(), b"hostile");
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_version_delete_refuses_same_bytes_new_identity_and_changed_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("viewer-versions"));
        let key = r"C:\Notes\swapped.md".to_string();
        let versions = store.lock(&key).unwrap();
        let entry = versions
            .keep(b"before", &hash(b"before"), REASON_BEFORE_EDIT)
            .unwrap();
        drop(versions);
        let folder = store.folder_for(&key);
        let copy = folder.join(&entry.file);
        let manifests = vec![store.read(&key).unwrap()];
        let proofs = store
            .removal_proofs(std::slice::from_ref(&key), &manifests)
            .unwrap();

        fs::rename(&copy, folder.join("original.bin")).unwrap();
        fs::write(&copy, b"before").unwrap();
        assert!(store
            .delete_if_snapshots(
                std::slice::from_ref(&key),
                &manifests,
                &proofs,
                Some(entry.id)
            )
            .is_err());
        assert_eq!(fs::read(&copy).unwrap(), b"before");
        assert!(store.read(&key).unwrap().unwrap().versions.len() == 1);

        let fresh = store
            .removal_proofs(std::slice::from_ref(&key), &manifests)
            .unwrap();
        fs::write(&copy, b"changed").unwrap();
        assert!(store
            .delete_if_snapshots(&[key], &manifests, &fresh, Some(entry.id))
            .is_err());
        assert_eq!(fs::read(copy).unwrap(), b"changed");
    }

    #[cfg(windows)]
    #[test]
    fn confirmed_missing_legacy_copy_must_stay_missing() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("viewer-versions"));
        let key = r"C:\Notes\legacy.md".to_string();
        let versions = store.lock(&key).unwrap();
        let entry = versions
            .keep(b"before", &hash(b"before"), REASON_BEFORE_EDIT)
            .unwrap();
        drop(versions);
        let copy = store.folder_for(&key).join(&entry.file);
        fs::remove_file(&copy).unwrap();
        let manifests = vec![store.read(&key).unwrap()];
        let proofs = store
            .removal_proofs(std::slice::from_ref(&key), &manifests)
            .unwrap();
        assert_eq!(proofs[0].versions, vec![OwnedFileProof::Missing]);
        fs::write(&copy, b"new owner").unwrap();
        assert!(store
            .delete_if_snapshots(
                std::slice::from_ref(&key),
                &manifests,
                &proofs,
                Some(entry.id)
            )
            .is_err());
        assert_eq!(fs::read(&copy).unwrap(), b"new owner");
        fs::remove_file(&copy).unwrap();
        assert_eq!(
            store
                .delete_if_snapshots(&[key], &manifests, &proofs, Some(entry.id))
                .unwrap(),
            1
        );
        assert!(store
            .read(r"C:\Notes\legacy.md")
            .unwrap()
            .unwrap()
            .versions
            .is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn hardlinked_version_and_replaced_manifest_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("viewer-versions"));
        let key = r"C:\Notes\linked.md".to_string();
        let versions = store.lock(&key).unwrap();
        let entry = versions
            .keep(b"before", &hash(b"before"), REASON_BEFORE_EDIT)
            .unwrap();
        drop(versions);
        let folder = store.folder_for(&key);
        let copy = folder.join(&entry.file);
        let alias = folder.join("alias.bin");
        let manifests = vec![store.read(&key).unwrap()];
        fs::hard_link(&copy, &alias).unwrap();
        assert!(store
            .removal_proofs(std::slice::from_ref(&key), &manifests)
            .is_err());
        fs::remove_file(&alias).unwrap();

        let proofs = store
            .removal_proofs(std::slice::from_ref(&key), &manifests)
            .unwrap();
        let manifest_path = folder.join(MANIFEST);
        let bytes = fs::read(&manifest_path).unwrap();
        fs::rename(&manifest_path, folder.join("original-manifest.json")).unwrap();
        fs::write(&manifest_path, bytes).unwrap();
        assert!(store
            .delete_if_snapshots(&[key], &manifests, &proofs, Some(entry.id))
            .is_err());
        assert_eq!(fs::read(copy).unwrap(), b"before");
    }

    #[test]
    fn paths_compare_the_way_windows_compares_them() {
        assert_eq!(
            path_key(r"\\?\C:\Notes\Plan.md"),
            path_key("c:/notes/plan.md")
        );
        assert_eq!(
            folder_name_for(r"C:\Notes\Plan.md"),
            folder_name_for("c:/NOTES/plan.md")
        );
        assert_ne!(
            folder_name_for(r"C:\Notes\Plan.md"),
            folder_name_for(r"C:\Notes\Plan2.md")
        );
        assert!(is_store_folder_name(&folder_name_for("C:/x.md")));
    }

    /// V9: under a folder that tells letter case apart, two files that differ
    /// only in case never share a draft or a journal.
    #[test]
    fn an_exact_case_key_keeps_its_letter_case() {
        let upper = format!(r"{EXACT_CASE_MARK}C:\cs\Notas.md");
        let lower = format!(r"{EXACT_CASE_MARK}C:\cs\notas.md");
        assert_ne!(folder_name_for(&upper), folder_name_for(&lower));
        assert_eq!(
            path_key(&upper),
            path_key(&format!("{EXACT_CASE_MARK}C:/cs/Notas.md"))
        );
        assert_ne!(folder_name_for(&upper), folder_name_for(r"C:\cs\Notas.md"));
        assert_eq!(key_path(&upper), r"C:\cs\Notas.md");
        assert_eq!(key_path(r"C:\x.md"), r"C:\x.md");
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        drafts.save(&upper, "base", "upper draft").unwrap();
        assert!(drafts.read(&lower).unwrap().is_none());
        drafts.save(&lower, "base", "lower draft").unwrap();
        assert_eq!(drafts.read(&upper).unwrap().unwrap().text, "upper draft");
        assert_eq!(drafts.read(&lower).unwrap().unwrap().text, "lower draft");
    }

    /// F9: a key made from a drive compares its path the Windows way, keeps
    /// its drive, and never matches another drive or the drive-letter key.
    #[test]
    fn a_drive_key_never_matches_another_drive_or_the_letter_key() {
        let a = r"drive:aaaa1111|\Notes\Plan.md";
        assert_eq!(path_key(a), path_key(r"drive:AAAA1111|/notes/plan.md"));
        assert_ne!(path_key(a), path_key(r"drive:BBBB2222|\Notes\Plan.md"));
        assert_ne!(path_key(a), path_key(r"E:\Notes\Plan.md"));
        let exact = format!(r"drive:AAAA1111|{EXACT_CASE_MARK}\cs\Notas.md");
        assert_ne!(
            path_key(&exact),
            path_key(&format!(r"drive:AAAA1111|{EXACT_CASE_MARK}\cs\notas.md"))
        );
        assert_eq!(key_path(a), r"\Notes\Plan.md");
        assert_eq!(key_path(&exact), r"\cs\Notas.md");

        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        drafts.save(a, "base", "drive A").unwrap();
        assert!(drafts
            .read(r"drive:BBBB2222|\Notes\Plan.md")
            .unwrap()
            .is_none());
        assert!(drafts.read(r"E:\Notes\Plan.md").unwrap().is_none());
    }

    /// Moving a draft from the drive-letter key: copy, check, then remove the
    /// older one; a draft already under the new key is never replaced.
    #[test]
    fn adopting_an_older_draft_copies_checks_then_removes_and_never_replaces() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let letter = r"E:\Notes\Plan.md";
        let drive = r"drive:AAAA1111|\Notes\Plan.md";
        assert_eq!(
            drafts.adopt(letter, drive).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let older = drafts.save(letter, "base", "older").unwrap();
        let moved = drafts.adopt(letter, drive).unwrap();
        assert_eq!(
            (
                moved.text.as_str(),
                moved.base_hash.as_str(),
                moved.saved_at.as_str()
            ),
            ("older", "base", older.saved_at.as_str())
        );
        assert!(drafts.read(letter).unwrap().is_none());
        assert_eq!(drafts.read(drive).unwrap().unwrap(), moved);

        drafts.save(letter, "base", "another older").unwrap();
        assert_eq!(
            drafts.adopt(letter, drive).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(drafts.read(letter).unwrap().unwrap().text, "another older");
        assert_eq!(drafts.read(drive).unwrap().unwrap().text, "older");
    }

    /// B2: a copy never removes the older draft; discarding the copy removes
    /// the older one only while it is still exactly as it was copied, and
    /// "Continue" over an unchanged copy only removes the older one.
    #[test]
    fn a_copied_older_draft_goes_only_with_its_copy_and_only_unchanged() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let letter = r"E:\Notes\Plan.md";
        let drive = r"drive:AAAA1111|\Notes\Plan.md";
        drafts.save(letter, "base", "older").unwrap();
        let copy = drafts.copy_older(letter, drive).unwrap();
        assert_eq!(copy.text, "older");
        assert_eq!(drafts.read(letter).unwrap().unwrap().text, "older");
        // Typed on, it stays a copy of that older draft.
        drafts.save(drive, "base", "typed").unwrap();
        assert!(drafts.read(drive).unwrap().unwrap().copied_from.is_some());
        // The older draft changed since (another drive's session wrote it):
        // discarding the copy leaves it.
        drafts.save(letter, "base", "older, changed").unwrap();
        assert!(drafts.discard_with_older(drive).unwrap());
        assert_eq!(drafts.read(letter).unwrap().unwrap().text, "older, changed");
        // Unchanged: discarding the copy removes both.
        drafts.copy_older(letter, drive).unwrap();
        assert!(drafts.discard_with_older(drive).unwrap());
        assert!(drafts.read(letter).unwrap().is_none());
        assert!(!drafts.discard_with_older(drive).unwrap());
        // Continue over an unchanged copy: the older one goes, the copy stays.
        drafts.save(letter, "base", "again").unwrap();
        drafts.copy_older(letter, drive).unwrap();
        assert_eq!(drafts.adopt(letter, drive).unwrap().text, "again");
        assert!(drafts.read(letter).unwrap().is_none());
        assert_eq!(drafts.read(drive).unwrap().unwrap().text, "again");
    }

    #[test]
    fn keeps_verified_versions_and_reads_them_back() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("viewer-versions"));
        let path = r"C:\Notes\plan.md";
        let first = b"\xEF\xBB\xBFfirst\r\n";
        {
            let versions = store.lock(path).unwrap();
            let entry = versions
                .keep(first, &hash(first), REASON_BEFORE_EDIT)
                .unwrap();
            let (read_entry, bytes) = versions.read_version(entry.id).unwrap();
            assert_eq!(bytes, first);
            assert_eq!(read_entry.reason, REASON_BEFORE_EDIT);
            assert!(versions
                .keep(b"x", &hash(b"y"), REASON_BEFORE_EDIT)
                .is_err());
        }
        let manifest = store.read("c:/notes/PLAN.md").unwrap().unwrap();
        assert_eq!(manifest.versions.len(), 1);
        assert_eq!(manifest.path, path);
    }

    #[test]
    fn a_damaged_copy_is_never_handed_back() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path());
        let path = r"C:\Notes\plan.md";
        let versions = store.lock(path).unwrap();
        let entry = versions
            .keep(b"good", &hash(b"good"), REASON_BEFORE_EDIT)
            .unwrap();
        std::fs::write(versions.folder.join(&entry.file), b"evil").unwrap();
        assert!(versions.read_version(entry.id).is_err());
    }

    #[test]
    fn a_list_that_names_a_file_outside_its_folder_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path().join("store"));
        let path = r"C:\Notes\plan.md";
        {
            let versions = store.lock(path).unwrap();
            let entry = versions
                .keep(b"a", &hash(b"a"), REASON_BEFORE_EDIT)
                .unwrap();
            // Keep a second version so the folder survives the lock release.
            versions
                .keep(b"b", &hash(b"b"), REASON_BEFORE_EDIT)
                .unwrap();
            assert!(version_file_name_is_valid(&entry));
        }
        let folder = store.folder_for(path);
        let victim = folder.parent().unwrap().join("x.bin");
        std::fs::write(&victim, b"not yours").unwrap();
        for forged in [r"..\x.bin", "../x.bin", "x.bin", "1-ABCDEF123456.bin"] {
            let bytes = std::fs::read(folder.join(MANIFEST)).unwrap();
            let mut manifest: Manifest = serde_json::from_slice(&bytes).unwrap();
            manifest.versions[0].file = forged.to_string();
            std::fs::write(
                folder.join(MANIFEST),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            // Nothing reads, deletes or prunes through a forged list.
            assert!(store.read(path).is_err(), "{forged}");
            assert!(store.lock(path).is_err(), "{forged}");
            store.erase_all().unwrap();
            assert_eq!(std::fs::read(&victim).unwrap(), b"not yours", "{forged}");
            assert!(folder.join(MANIFEST).exists(), "{forged}");
        }
    }

    #[test]
    fn a_folder_that_belongs_to_another_path_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path());
        let path = r"C:\Notes\plan.md";
        {
            let versions = store.lock(path).unwrap();
            versions
                .keep(b"a", &hash(b"a"), REASON_BEFORE_EDIT)
                .unwrap();
        }
        // Forge a collision: the folder for `plan.md` claims another path.
        let folder = store.folder_for(path);
        let mut manifest = read_manifest(&folder).unwrap().unwrap();
        manifest.path = r"C:\Other\file.md".to_string();
        std::fs::write(
            folder.join(MANIFEST),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(store.read(path).is_err());
        assert!(store.lock(path).is_err());
    }

    #[test]
    fn versions_are_never_pruned_and_a_pending_one_is_never_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path());
        let path = r"C:\Notes\plan.md";
        let versions = store.lock(path).unwrap();
        let mut ids = Vec::new();
        for index in 0..30 {
            let text = format!("version {index}");
            ids.push(
                versions
                    .keep(text.as_bytes(), &hash(text.as_bytes()), REASON_BEFORE_EDIT)
                    .unwrap()
                    .id,
            );
        }
        assert_eq!(versions.manifest().unwrap().unwrap().versions.len(), 30);
        versions.mark_pending(ids[29], "b", "a").unwrap();
        assert_eq!(versions.delete(Some(ids[29])).unwrap(), 0);
        versions.clear_pending().unwrap();
        assert_eq!(versions.delete(Some(ids[29])).unwrap(), 1);
    }

    #[test]
    fn a_save_journal_names_its_old_copy_and_reads_an_older_journal_too() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path());
        let path = r"C:\Notes\plan.md";
        {
            let versions = store.lock(path).unwrap();
            versions
                .mark_pending_old_copy(
                    "before",
                    "after",
                    "plan.old.md",
                    ".plan.md.tmp",
                    "appFolder",
                )
                .unwrap();
        }
        let pending = store.read(path).unwrap().unwrap().pending.unwrap();
        assert_eq!(pending.version_id, None);
        assert_eq!(pending.old_copy.as_deref(), Some("plan.old.md"));
        assert_eq!(pending.temp_copy.as_deref(), Some(".plan.md.tmp"));
        assert_eq!(pending.old_copy_place.as_deref(), Some("appFolder"));
        // The journal alone keeps the folder; clearing it removes the folder.
        store.lock(path).unwrap().clear_pending().unwrap();
        assert!(store.read(path).unwrap().is_none());

        // A journal written by an older Code Hangar: a version id, no copy.
        let folder = store.folder_for(path);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(MANIFEST),
            format!(
                r#"{{"schema":"{SCHEMA}","path":"C:\\Notes\\plan.md","updatedAt":"t","pending":{{"versionId":7,"beforeHash":"b","afterHash":"a","startedAt":"s"}},"versions":[]}}"#
            ),
        )
        .unwrap();
        let pending = store.read(path).unwrap().unwrap().pending.unwrap();
        assert_eq!(pending.version_id, Some(7));
        assert_eq!(pending.old_copy, None);
        assert_eq!(pending.old_copy_place, None);
    }

    #[test]
    fn a_draft_is_kept_per_file_and_never_read_for_another() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let path = r"C:\Notes\plan.md";
        assert!(drafts.read(path).unwrap().is_none());
        assert!(!drafts.discard(path).unwrap());
        drafts.save(path, "base", "first draft").unwrap();
        let saved = drafts.save(path, "base", "second draft").unwrap();
        let read = drafts.read("c:/notes/PLAN.md").unwrap().unwrap();
        assert_eq!(read, saved);
        assert_eq!(read.text, "second draft");
        assert_eq!(read.base_hash, "base");
        assert!(drafts.read(r"C:\Notes\other.md").unwrap().is_none());

        // A draft file that names another path is refused, and kept.
        let forged = drafts.file_for(r"C:\Notes\other.md");
        std::fs::copy(drafts.file_for(path), &forged).unwrap();
        assert!(drafts.read(r"C:\Notes\other.md").is_err());
        assert!(drafts.discard(r"C:\Notes\other.md").is_err());
        assert!(forged.exists());

        assert!(drafts.discard(path).unwrap());
        assert!(drafts.read(path).unwrap().is_none());
    }

    /// On Windows a draft is encrypted for the signed-in user: the text isn't
    /// readable in the file. A plain draft left by an older Code Hangar is
    /// still read.
    #[test]
    fn a_draft_is_kept_encrypted_and_an_older_plain_draft_still_reads() {
        let temp = tempfile::tempdir().unwrap();
        let drafts = DraftStore::new(temp.path().join(DRAFTS_FOLDER));
        let path = r"C:\Notes\secret-plan.md";
        drafts
            .save(path, "base", "the launch date is private")
            .unwrap();
        let on_disk = std::fs::read(drafts.file_for(path)).unwrap();
        if cfg!(windows) {
            assert!(on_disk.starts_with(PROTECTED_DRAFT_MARKER));
            let text = String::from_utf8_lossy(&on_disk);
            assert!(
                !text.contains("launch date"),
                "the draft text is readable at rest"
            );
            assert!(
                !text.contains("secret-plan"),
                "the file path is readable at rest"
            );
        }
        assert_eq!(
            drafts.read(path).unwrap().unwrap().text,
            "the launch date is private"
        );

        // A draft written before drafts were encrypted: plain JSON.
        let plain = Draft {
            schema: DRAFT_SCHEMA.to_string(),
            path: path.to_string(),
            base_hash: "base".to_string(),
            saved_at: "2026-09-24T10:00:00Z".to_string(),
            text: "older plain draft".to_string(),
            copied_from: None,
        };
        std::fs::write(drafts.file_for(path), serde_json::to_vec(&plain).unwrap()).unwrap();
        assert_eq!(drafts.read(path).unwrap().unwrap(), plain);
        // A damaged encrypted draft is refused, not handed back.
        let mut damaged = PROTECTED_DRAFT_MARKER.to_vec();
        damaged.extend_from_slice(b"not a protected blob");
        std::fs::write(drafts.file_for(path), damaged).unwrap();
        assert!(drafts.read(path).is_err());
    }

    #[test]
    fn erase_all_keeps_only_unfinished_saves() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path());
        {
            let versions = store.lock(r"C:\a.md").unwrap();
            versions
                .keep(b"1", &hash(b"1"), REASON_BEFORE_EDIT)
                .unwrap();
            versions
                .keep(b"2", &hash(b"2"), REASON_BEFORE_EDIT)
                .unwrap();
        }
        {
            let versions = store.lock(r"C:\b.md").unwrap();
            let entry = versions
                .keep(b"3", &hash(b"3"), REASON_BEFORE_EDIT)
                .unwrap();
            versions
                .mark_pending(entry.id, &hash(b"3"), &hash(b"4"))
                .unwrap();
        }
        let summary = store.summary();
        assert_eq!((summary.files, summary.versions, summary.bytes), (2, 3, 3));
        assert_eq!(store.erase_all().unwrap(), 2);
        assert!(store.read(r"C:\a.md").unwrap().is_none());
        assert!(store.read(r"C:\b.md").unwrap().is_some());
    }

    #[test]
    fn an_empty_folder_is_removed_when_the_lock_is_released() {
        let temp = tempfile::tempdir().unwrap();
        let store = VersionStore::new(temp.path());
        let folder = store.folder_for(r"C:\gone.md");
        {
            let versions = store.lock(r"C:\gone.md").unwrap();
            assert!(folder.is_dir());
            drop(versions);
        }
        assert!(!folder.exists());
        {
            let versions = store.lock(r"C:\gone.md").unwrap();
            let entry = versions
                .keep(b"z", &hash(b"z"), REASON_BEFORE_EDIT)
                .unwrap();
            assert_eq!(versions.delete(Some(entry.id)).unwrap(), 1);
        }
        assert!(!folder.exists());
    }
}
