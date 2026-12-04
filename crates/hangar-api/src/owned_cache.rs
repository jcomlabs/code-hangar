//! Exact-handle access to Code Hangar's disposable, DPAPI-protected cache leaves.
//!
//! These helpers deliberately are not a general mutation surface. They accept
//! only one filename immediately below an already pinned Code Hangar data
//! directory. An existing leaf is opened without following a reparse point,
//! must have exactly one hard-link name, and remains locked against writes,
//! rename and deletion until the read/write and its verification finish.

use crate::PinnedLocalDirectory;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LeafIdentity {
    volume: u64,
    file: u64,
}

struct LockedCacheLeaf {
    path: PathBuf,
    identity: LeafIdentity,
    file: File,
}

impl LockedCacheLeaf {
    fn verify(&self, directory: &PinnedLocalDirectory) -> Result<(), String> {
        directory.verify()?;
        let (identity, is_directory, unsafe_attributes, links) =
            handle_characteristics(&self.file).map_err(cache_error)?;
        if identity != self.identity || is_directory || unsafe_attributes || links != 1 {
            return Err(unsafe_cache_leaf(&self.path));
        }

        // On Windows this handle denies delete sharing, so the name cannot have
        // changed. The path identity check also makes the best-effort Unix build
        // discard a read/write result if another process rebound the name.
        let current = hangar_fs::inspect_path_identity(&self.path);
        if current.inaccessible
            || current.is_symlink
            || current.is_reparse
            || current.link_count != Some(1)
            || current.volume_id.as_deref() != Some(identity.volume.to_string().as_str())
            || current.inode_key.as_deref() != Some(identity.file.to_string().as_str())
        {
            return Err(unsafe_cache_leaf(&self.path));
        }
        Ok(())
    }
}

pub(crate) fn read_leaf(
    directory: &PinnedLocalDirectory,
    name: &OsStr,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, String> {
    let path = leaf_path(directory, name)?;
    let Some(mut leaf) = open_existing(directory, &path, false)? else {
        return Ok(None);
    };
    leaf.file.seek(SeekFrom::Start(0)).map_err(cache_error)?;
    let mut bytes = Vec::new();
    (&mut leaf.file)
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(cache_error)?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!(
            "Code Hangar ignored an unexpectedly large local cache at {}.",
            path.display()
        ));
    }
    leaf.verify(directory)?;
    Ok(Some(bytes))
}

pub(crate) fn write_leaf(
    directory: &PinnedLocalDirectory,
    name: &OsStr,
    bytes: &[u8],
) -> Result<(), String> {
    write_leaf_with(directory, name, bytes, |_| {})
}

fn write_leaf_with(
    directory: &PinnedLocalDirectory,
    name: &OsStr,
    bytes: &[u8],
    after_open: impl FnOnce(&Path),
) -> Result<(), String> {
    let path = leaf_path(directory, name)?;
    let mut leaf = match open_existing(directory, &path, true)? {
        Some(leaf) => leaf,
        None => create_new(directory, &path)?,
    };
    leaf.verify(directory)?;
    after_open(&path);
    // The same verified handle is used for every byte. A path replacement
    // cannot redirect this write, and Windows denies such a replacement while
    // the handle is alive.
    leaf.file.seek(SeekFrom::Start(0)).map_err(cache_error)?;
    leaf.file.write_all(bytes).map_err(cache_error)?;
    leaf.file
        .set_len(bytes.len() as u64)
        .and_then(|()| leaf.file.sync_all())
        .map_err(cache_error)?;
    leaf.verify(directory)?;
    leaf.file.seek(SeekFrom::Start(0)).map_err(cache_error)?;
    let mut readback = Vec::new();
    (&mut leaf.file)
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut readback)
        .map_err(cache_error)?;
    if readback != bytes {
        return Err(format!(
            "Code Hangar could not verify its local cache at {}.",
            path.display()
        ));
    }
    leaf.verify(directory)?;
    directory.sync()
}

/// Invalidate a cache through its exact handle. A zero-byte DPAPI payload is
/// unreadable and therefore has the same cache semantics as a missing leaf,
/// without a path-based unlink that could remove a concurrent replacement.
pub(crate) fn clear_leaf(directory: &PinnedLocalDirectory, name: &OsStr) -> Result<(), String> {
    let path = leaf_path(directory, name)?;
    let Some(mut leaf) = open_existing(directory, &path, true)? else {
        return Ok(());
    };
    leaf.verify(directory)?;
    leaf.file.seek(SeekFrom::Start(0)).map_err(cache_error)?;
    leaf.file
        .set_len(0)
        .and_then(|()| leaf.file.sync_all())
        .map_err(cache_error)?;
    leaf.verify(directory)?;
    directory.sync()
}

fn leaf_path(directory: &PinnedLocalDirectory, name: &OsStr) -> Result<PathBuf, String> {
    directory.verify()?;
    let relative = Path::new(name);
    let mut components = relative.components();
    let valid_component =
        matches!(components.next(), Some(Component::Normal(part)) if part == name);
    let spelling = name.to_string_lossy();
    if !valid_component
        || components.next().is_some()
        || spelling.is_empty()
        || spelling == "."
        || spelling == ".."
        || spelling.contains(['\\', '/', ':'])
    {
        return Err("A Code Hangar cache leaf must be one plain local filename.".to_string());
    }
    Ok(directory.path().join(name))
}

fn open_existing(
    directory: &PinnedLocalDirectory,
    path: &Path,
    writable: bool,
) -> Result<Option<LockedCacheLeaf>, String> {
    directory.verify()?;
    let before = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            let identity = hangar_fs::inspect_path_identity(path);
            if identity.inaccessible
                || identity.is_symlink
                || identity.is_reparse
                || identity.link_count != Some(1)
            {
                return Err(unsafe_cache_leaf(path));
            }
            LeafIdentity {
                volume: identity
                    .volume_id
                    .as_deref()
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| unsafe_cache_leaf(path))?,
                file: identity
                    .inode_key
                    .as_deref()
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| unsafe_cache_leaf(path))?,
            }
        }
        Ok(_) => return Err(unsafe_cache_leaf(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(cache_error(error)),
    };
    let file = open_file(path, writable).map_err(cache_error)?;
    let (identity, is_directory, unsafe_attributes, links) =
        handle_characteristics(&file).map_err(cache_error)?;
    if identity != before || is_directory || unsafe_attributes || links != 1 {
        return Err(unsafe_cache_leaf(path));
    }
    let leaf = LockedCacheLeaf {
        path: path.to_path_buf(),
        identity,
        file,
    };
    leaf.verify(directory)?;
    Ok(Some(leaf))
}

fn create_new(directory: &PinnedLocalDirectory, path: &Path) -> Result<LockedCacheLeaf, String> {
    directory.verify()?;
    let file = create_new_file(path).map_err(cache_error)?;
    let (identity, is_directory, unsafe_attributes, links) =
        handle_characteristics(&file).map_err(cache_error)?;
    if is_directory || unsafe_attributes || links != 1 {
        return Err(unsafe_cache_leaf(path));
    }
    let leaf = LockedCacheLeaf {
        path: path.to_path_buf(),
        identity,
        file,
    };
    leaf.verify(directory)?;
    Ok(leaf)
}

#[cfg(windows)]
fn open_file(path: &Path, writable: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

    let mut options = fs::OpenOptions::new();
    let access = GENERIC_READ
        | FILE_READ_ATTRIBUTES
        | SYNCHRONIZE
        | if writable { GENERIC_WRITE } else { 0 };
    options
        .access_mode(access)
        // Readers may coexist. Writers, renames and deletes are denied until
        // the exact cache operation and readback verification are complete.
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    options.open(path)
}

#[cfg(not(windows))]
fn open_file(path: &Path, writable: bool) -> io::Result<File> {
    fs::OpenOptions::new().read(true).write(writable).open(path)
}

#[cfg(windows)]
fn create_new_file(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;

    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_READ | GENERIC_WRITE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    options.open(path)
}

#[cfg(not(windows))]
fn create_new_file(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
}

#[cfg(windows)]
fn handle_characteristics(file: &File) -> io::Result<(LeafIdentity, bool, bool, u32)> {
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
    let attributes = info.dwFileAttributes;
    Ok((
        LeafIdentity {
            volume: info.dwVolumeSerialNumber as u64,
            file: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        },
        attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        attributes
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0,
        info.nNumberOfLinks,
    ))
}

#[cfg(unix)]
fn handle_characteristics(file: &File) -> io::Result<(LeafIdentity, bool, bool, u32)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((
        LeafIdentity {
            volume: metadata.dev(),
            file: metadata.ino(),
        },
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        metadata.nlink().try_into().unwrap_or(u32::MAX),
    ))
}

#[cfg(not(any(windows, unix)))]
fn handle_characteristics(file: &File) -> io::Result<(LeafIdentity, bool, bool, u32)> {
    let metadata = file.metadata()?;
    Ok((
        LeafIdentity {
            volume: 0,
            file: metadata.len(),
        },
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        1,
    ))
}

fn cache_error(error: io::Error) -> String {
    format!("Code Hangar could not use its protected local cache: {error}")
}

fn unsafe_cache_leaf(path: &Path) -> String {
    format!(
        "Code Hangar ignored the local cache at {} because it is linked, redirected, online-only or changed identity.",
        path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_hardlinked_cache_leaf_never_overwrites_its_other_name() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let directory = crate::prepare_local_storage_directory(&data).unwrap();
        let victim = root.path().join("victim.txt");
        fs::write(&victim, b"keep this").unwrap();
        let cache = data.join("inventory.projects.dpapi");
        fs::hard_link(&victim, &cache).unwrap();

        assert!(write_leaf(&directory, cache.file_name().unwrap(), b"new cache").is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"keep this");
        assert_eq!(fs::read(&cache).unwrap(), b"keep this");
        assert!(read_leaf(&directory, cache.file_name().unwrap(), 1024).is_err());
        assert!(clear_leaf(&directory, cache.file_name().unwrap()).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"keep this");
    }

    #[cfg(windows)]
    #[test]
    fn a_cache_leaf_cannot_be_replaced_while_its_exact_handle_is_written() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let directory = crate::prepare_local_storage_directory(&data).unwrap();
        let name = OsStr::new("inventory.projects.dpapi");
        write_leaf(&directory, name, b"old cache").unwrap();
        let displaced = data.join("displaced.dpapi");
        let mut rename_refused = false;
        let mut overwrite_refused = false;

        write_leaf_with(&directory, name, b"new cache", |path| {
            rename_refused = fs::rename(path, &displaced).is_err();
            overwrite_refused = fs::write(path, b"replacement").is_err();
        })
        .unwrap();

        assert!(rename_refused, "the held cache identity was renamed");
        assert!(
            overwrite_refused,
            "a concurrent writer changed the held cache"
        );
        assert_eq!(
            read_leaf(&directory, name, 1024).unwrap().unwrap(),
            b"new cache"
        );
        assert!(!displaced.exists());
    }
}
