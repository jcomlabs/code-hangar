//! Exact-object cleanup for Start over's application-owned Recovery folders.
//!
//! A persisted proof names every object by native identity.  Cleanup opens the
//! object no-follow, compares that identity (and file bytes) through the same
//! handle, and requests disposition through that handle.  A stale, legacy or
//! corrupt proof therefore grants no path-based deletion authority.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FORMAT: &str = "code-hangar-exact-erase";
const VERSION: u32 = 2;
const MAX_MANIFEST_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ErasePurpose {
    PendingEntries,
    AsideTree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NativeIdentity {
    volume: u64,
    object: u64,
    created_ticks: i128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileProof {
    bytes: u64,
    modified_ticks: i128,
    links: u64,
    blake3: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryProof {
    components: Vec<String>,
    kind: EntryKind,
    identity: NativeIdentity,
    file: Option<FileProof>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EraseManifest {
    purpose: ErasePurpose,
    target_name: String,
    root: NativeIdentity,
    entries: Vec<EntryProof>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestEnvelope {
    format: String,
    version: u32,
    manifest: EraseManifest,
    checksum: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BoundFacts {
    identity: NativeIdentity,
    kind: EntryKind,
    bytes: u64,
    modified_ticks: i128,
    links: u64,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message.into())
}

fn permission(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, message.into())
}

fn target_name(path: &Path) -> io::Result<String> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| invalid("erase target has no plain UTF-8 leaf name"))?;
    if !plain_component(name) {
        return Err(invalid("erase target leaf name is not a plain component"));
    }
    Ok(name.to_string())
}

fn plain_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value != "."
        && value != ".."
        && !value.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\0'))
}

fn joined(root: &Path, components: &[String]) -> io::Result<PathBuf> {
    if components.is_empty()
        || components.len() > MAX_DEPTH
        || components.iter().any(|part| !plain_component(part))
    {
        return Err(invalid("erase proof contains an invalid relative path"));
    }
    let mut path = root.to_path_buf();
    for component in components {
        path.push(component);
    }
    Ok(path)
}

fn manifest_checksum(manifest: &EraseManifest) -> io::Result<String> {
    serde_json::to_vec(manifest)
        .map(|bytes| blake3::hash(&bytes).to_hex().to_string())
        .map_err(|error| invalid(format!("erase proof cannot be encoded: {error}")))
}

fn encode_manifest(manifest: EraseManifest) -> io::Result<Vec<u8>> {
    let checksum = manifest_checksum(&manifest)?;
    let envelope = ManifestEnvelope {
        format: FORMAT.to_string(),
        version: VERSION,
        manifest,
        checksum,
    };
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| invalid(format!("erase proof cannot be encoded: {error}")))?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(invalid("erase proof exceeds the safe size limit"));
    }
    Ok(bytes)
}

fn decode_manifest(
    bytes: &[u8],
    target: &Path,
    expected_purpose: ErasePurpose,
) -> io::Result<EraseManifest> {
    if bytes.is_empty() || bytes.len() > MAX_MANIFEST_BYTES {
        return Err(invalid(
            "erase proof is empty or exceeds the safe size limit",
        ));
    }
    let envelope: ManifestEnvelope = serde_json::from_slice(bytes)
        .map_err(|error| invalid(format!("erase proof is not valid versioned JSON: {error}")))?;
    if envelope.format != FORMAT || envelope.version != VERSION {
        return Err(invalid("legacy or unknown erase proof is not trusted"));
    }
    if envelope.manifest.purpose != expected_purpose
        || envelope.manifest.target_name != target_name(target)?
    {
        return Err(invalid("erase proof does not belong to this target"));
    }
    if manifest_checksum(&envelope.manifest)? != envelope.checksum {
        return Err(invalid("erase proof checksum does not match"));
    }
    validate_manifest(&envelope.manifest)?;
    Ok(envelope.manifest)
}

fn validate_manifest(manifest: &EraseManifest) -> io::Result<()> {
    if manifest.entries.len() > MAX_ENTRIES {
        return Err(invalid("erase proof contains too many entries"));
    }
    let mut paths = HashSet::with_capacity(manifest.entries.len());
    let mut directory_paths = HashSet::new();
    for entry in &manifest.entries {
        if entry.components.is_empty()
            || entry.components.len() > MAX_DEPTH
            || entry.components.iter().any(|part| !plain_component(part))
            || !paths.insert(entry.components.clone())
        {
            return Err(invalid("erase proof contains an invalid or duplicate path"));
        }
        match (&entry.kind, &entry.file) {
            (EntryKind::Directory, None) => {
                directory_paths.insert(entry.components.clone());
            }
            (EntryKind::File, Some(file))
                if file.links == 1
                    && file.blake3.len() == 64
                    && file.blake3.bytes().all(|byte| byte.is_ascii_hexdigit()) => {}
            _ => return Err(invalid("erase proof contains inconsistent entry facts")),
        }
    }
    for entry in &manifest.entries {
        for depth in 1..entry.components.len() {
            if !directory_paths.contains(&entry.components[..depth]) {
                return Err(invalid(
                    "erase proof has an entry without a proved directory parent",
                ));
            }
        }
    }
    Ok(())
}

fn hash_bound_file(file: &mut File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn file_proof(file: &mut File, facts: &BoundFacts) -> io::Result<FileProof> {
    if facts.kind != EntryKind::File || facts.links != 1 {
        return Err(permission(
            "erase proof refuses non-files and hard-linked files",
        ));
    }
    Ok(FileProof {
        bytes: facts.bytes,
        modified_ticks: facts.modified_ticks,
        links: facts.links,
        blake3: hash_bound_file(file)?,
    })
}

fn capture_children(
    root: &Path,
    relative: &mut Vec<String>,
    entries: &mut Vec<EntryProof>,
) -> io::Result<()> {
    if relative.len() >= MAX_DEPTH {
        return Err(invalid("erase target exceeds the safe directory depth"));
    }
    let current = relative.iter().fold(root.to_path_buf(), |mut path, part| {
        path.push(part);
        path
    });
    let mut children = fs::read_dir(&current)?.collect::<Result<Vec<_>, _>>()?;
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        if entries.len() >= MAX_ENTRIES {
            return Err(invalid("erase target contains too many entries"));
        }
        let name = child
            .file_name()
            .to_str()
            .filter(|name| plain_component(name))
            .ok_or_else(|| invalid("erase target contains a non-plain entry name"))?
            .to_string();
        let path = child.path();
        relative.push(name);
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            relative.pop();
            return Err(permission("erase proof refuses linked entries"));
        }
        if metadata.is_dir() {
            let directory = hangar_fs::open_local_directory_pinned_no_recall(&path)?;
            let facts = bound_facts(&directory)?;
            if facts.kind != EntryKind::Directory {
                relative.pop();
                return Err(permission(
                    "erase directory changed type while it was proved",
                ));
            }
            entries.push(EntryProof {
                components: relative.clone(),
                kind: EntryKind::Directory,
                identity: facts.identity,
                file: None,
            });
            capture_children(root, relative, entries)?;
            drop(directory);
        } else if metadata.is_file() {
            let mut file = hangar_fs::open_local_file_pinned_no_recall(&path)?;
            let facts = bound_facts(&file)?;
            let proof = file_proof(&mut file, &facts)?;
            entries.push(EntryProof {
                components: relative.clone(),
                kind: EntryKind::File,
                identity: facts.identity,
                file: Some(proof),
            });
        } else {
            relative.pop();
            return Err(permission("erase proof refuses special filesystem entries"));
        }
        relative.pop();
    }
    Ok(())
}

pub(super) fn capture_root_identity(path: &Path) -> io::Result<NativeIdentity> {
    let directory = hangar_fs::open_local_directory_pinned_no_recall(path)?;
    let facts = bound_facts(&directory)?;
    if facts.kind != EntryKind::Directory {
        return Err(permission("erase target is not a plain local directory"));
    }
    Ok(facts.identity)
}

fn capture_manifest(
    target: &Path,
    purpose: ErasePurpose,
    expected_root: NativeIdentity,
) -> io::Result<EraseManifest> {
    let root = hangar_fs::open_local_directory_pinned_no_recall(target)?;
    let root_facts = bound_facts(&root)?;
    if root_facts.kind != EntryKind::Directory || root_facts.identity != expected_root {
        return Err(permission(
            "erase target identity changed before it could be proved",
        ));
    }
    let mut entries = Vec::new();
    capture_children(target, &mut Vec::new(), &mut entries)?;
    entries.sort_by(|left, right| left.components.cmp(&right.components));
    drop(root);
    Ok(EraseManifest {
        purpose,
        target_name: target_name(target)?,
        root: expected_root,
        entries,
    })
}

fn secure_create_new(path: &Path) -> io::Result<File> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("erase proof has no parent directory"))?;
    let _parent = hangar_fs::open_local_directory_pinned_no_recall(parent)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub(super) fn capture_and_write(
    target: &Path,
    marker: &Path,
    purpose: ErasePurpose,
    expected_root: NativeIdentity,
) -> io::Result<()> {
    let manifest = capture_manifest(target, purpose, expected_root)?;
    let bytes = encode_manifest(manifest)?;
    // CREATE_NEW makes a pre-existing legacy, corrupt, linked or attacker-made
    // marker a hard refusal.  A crash during this single synced write leaves a
    // corrupt marker, which the strict reader also refuses.
    let mut file = secure_create_new(marker)?;
    file.write_all(&bytes)?;
    file.sync_all()
}

fn read_bound_bytes(file: &mut File) -> io::Result<Vec<u8>> {
    let len = file.metadata()?.len();
    if len == 0 || len > MAX_MANIFEST_BYTES as u64 {
        return Err(invalid(
            "erase proof is empty or exceeds the safe size limit",
        ));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::with_capacity(len as usize);
    Read::by_ref(file)
        .take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(invalid("erase proof exceeds the safe size limit"));
    }
    Ok(bytes)
}

fn file_matches_proof(file: &mut File, facts: &BoundFacts, proof: &FileProof) -> io::Result<bool> {
    if facts.kind != EntryKind::File
        || facts.bytes != proof.bytes
        || facts.modified_ticks != proof.modified_ticks
        || facts.links != proof.links
        || proof.links != 1
    {
        return Ok(false);
    }
    Ok(hash_bound_file(file)? == proof.blake3)
}

enum OpenExact {
    Missing,
    Open(File, BoundFacts),
}

fn open_matching(path: &Path, proof: &EntryProof) -> io::Result<OpenExact> {
    let file = match open_for_delete(path, proof.kind) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(OpenExact::Missing),
        Err(error) => return Err(error),
    };
    let facts = bound_facts(&file)?;
    Ok(OpenExact::Open(file, facts))
}

fn direct_children<'a>(manifest: &'a EraseManifest, prefix: &[String]) -> Vec<&'a EntryProof> {
    let mut children: Vec<_> = manifest
        .entries
        .iter()
        .filter(|entry| {
            entry.components.len() == prefix.len() + 1
                && entry.components[..prefix.len()] == *prefix
        })
        .collect();
    children.sort_by(|left, right| left.components.cmp(&right.components));
    children
}

/// Delete only exact, proved descendants. `false` means at least one original
/// object could not be disposed and the proof must stay for a later retry.
fn purge_children(root: &Path, manifest: &EraseManifest, prefix: &[String]) -> io::Result<bool> {
    let mut complete = true;
    for entry in direct_children(manifest, prefix) {
        let path = joined(root, &entry.components)?;
        let OpenExact::Open(mut file, facts) = open_matching(&path, entry)? else {
            continue;
        };
        if facts.identity != entry.identity || facts.kind != entry.kind {
            // The pathname now holds a replacement. Never touch it and never
            // let the old proof authorize it on another launch.
            continue;
        }
        match entry.kind {
            EntryKind::File => {
                let proof = entry
                    .file
                    .as_ref()
                    .ok_or_else(|| invalid("file entry has no content proof"))?;
                if !file_matches_proof(&mut file, &facts, proof)? {
                    continue;
                }
                if let Err(_error) = dispose_exact(file, &path, &facts) {
                    #[cfg(test)]
                    eprintln!("exact file dispose refused {}: {_error}", path.display());
                    complete = false;
                }
            }
            EntryKind::Directory => {
                let children_complete = purge_children(root, manifest, &entry.components)?;
                if !children_complete {
                    complete = false;
                    continue;
                }
                match dispose_exact(file, &path, &facts) {
                    Ok(()) => {}
                    // Capture was complete. A non-empty directory now contains
                    // only data added later, so preserve it and retire this
                    // record rather than deleting the new contents on a retry.
                    Err(error) if directory_not_empty(&error) => {}
                    Err(_error) => {
                        #[cfg(test)]
                        eprintln!(
                            "exact directory dispose refused {}: {_error}",
                            path.display()
                        );
                        complete = false;
                    }
                }
            }
        }
    }
    Ok(complete)
}

fn remove_manifest_handle(file: File, marker: &Path) -> io::Result<()> {
    let facts = bound_facts(&file)?;
    if facts.kind != EntryKind::File || facts.links != 1 {
        return Err(permission(
            "erase proof marker changed type or is hard-linked",
        ));
    }
    dispose_exact(file, marker, &facts)
}

pub(super) fn purge(
    target: &Path,
    marker: &Path,
    purpose: ErasePurpose,
    delete_root: bool,
) -> io::Result<()> {
    let mut marker_file = match open_marker_for_delete(marker) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let marker_facts = bound_facts(&marker_file)?;
    if marker_facts.kind != EntryKind::File || marker_facts.links != 1 {
        return Err(permission(
            "erase proof marker changed type or is hard-linked",
        ));
    }
    let bytes = read_bound_bytes(&mut marker_file)?;
    let manifest = decode_manifest(&bytes, target, purpose)?;

    let parent = target
        .parent()
        .ok_or_else(|| invalid("erase target has no parent directory"))?;
    let _parent_guard = hangar_fs::open_local_directory_pinned_no_recall(parent)?;
    let root = match open_for_delete(target, EntryKind::Directory) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return remove_manifest_handle(marker_file, marker)
        }
        Err(error) => return Err(error),
    };
    let root_facts = bound_facts(&root)?;
    if root_facts.kind != EntryKind::Directory || root_facts.identity != manifest.root {
        // The target path was replaced. Retire this exact marker and leave the
        // replacement untouched; the old object is no longer addressable here.
        return remove_manifest_handle(marker_file, marker);
    }
    if !purge_children(target, &manifest, &[])? {
        return Ok(());
    }
    if delete_root {
        match dispose_exact(root, target, &root_facts) {
            Ok(()) => {}
            Err(error) if directory_not_empty(&error) => {
                // Unlisted entries are later data. Preserve the directory and
                // retire the proof so a later launch cannot touch them.
            }
            Err(_error) => {
                #[cfg(test)]
                eprintln!("exact root dispose refused {}: {_error}", target.display());
                return Ok(());
            }
        }
    } else {
        // The live folder is deliberately retained for fresh Recovery data.
        drop(root);
    }
    remove_manifest_handle(marker_file, marker)
}

pub(super) fn entry_is_pending(folder: &Path, marker: &Path, entry: &str) -> io::Result<bool> {
    if !plain_component(entry) {
        return Ok(false);
    }
    // `open_local_file_pinned_no_recall` deliberately maps an unprovable final
    // path (including absence) to PermissionDenied. For this read-only status
    // query, an explicitly absent marker means no pending erase. This check is
    // never used as deletion authority; a marker that appears immediately
    // afterwards is handled by the next query/purge and cannot make this call
    // remove anything.
    match fs::symlink_metadata(marker) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(permission("erase proof marker is not a plain file"));
        }
        Ok(_) => {}
    }
    let mut marker_file = hangar_fs::open_local_file_pinned_no_recall(marker)?;
    let bytes = read_bound_bytes(&mut marker_file)?;
    let manifest = decode_manifest(&bytes, folder, ErasePurpose::PendingEntries)?;
    let root = match hangar_fs::open_local_directory_pinned_no_recall(folder) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if bound_facts(&root)?.identity != manifest.root {
        return Ok(false);
    }
    let Some(proof) = manifest
        .entries
        .iter()
        .find(|proof| proof.components.as_slice() == [entry])
    else {
        return Ok(false);
    };
    let path = folder.join(entry);
    let file = match proof.kind {
        EntryKind::File => hangar_fs::open_local_file_pinned_no_recall(&path),
        EntryKind::Directory => hangar_fs::open_local_directory_pinned_no_recall(&path),
    };
    let mut file = match file {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let facts = bound_facts(&file)?;
    if facts.identity != proof.identity || facts.kind != proof.kind {
        return Ok(false);
    }
    match &proof.file {
        Some(file_proof) => file_matches_proof(&mut file, &facts, file_proof),
        None => Ok(true),
    }
}

#[cfg(windows)]
pub(super) fn rename_directory_exact_no_replace(
    source: &Path,
    destination: &Path,
    expected: NativeIdentity,
) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, FileRenameInfoEx, SetFileInformationByHandle, FILE_RENAME_INFO,
    };

    let parent = destination
        .parent()
        .ok_or_else(|| invalid("erase rename destination has no parent"))?;
    let _parent = hangar_fs::open_local_directory_pinned_no_recall(parent)?;
    let file = open_for_delete(source, EntryKind::Directory)?;
    let facts = bound_facts(&file)?;
    if facts.kind != EntryKind::Directory || facts.identity != expected {
        return Err(permission(
            "erase source identity changed before exact rename",
        ));
    }
    let wide: Vec<u16> = destination.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > (u32::MAX as usize / 2) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "invalid erase rename destination",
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
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
    }
    if unsafe { SetFileInformationByHandle(handle, FileRenameInfo, info.cast(), buffer_len as u32) }
        == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub(super) fn rename_directory_exact_no_replace(
    source: &Path,
    destination: &Path,
    expected: NativeIdentity,
) -> io::Result<()> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "erase destination exists",
        ));
    }
    let file = File::open(source)?;
    let facts = bound_facts(&file)?;
    if facts.kind != EntryKind::Directory || facts.identity != expected {
        return Err(permission("erase source identity changed before rename"));
    }
    fs::rename(source, destination)
}

#[cfg(windows)]
fn open_marker_for_delete(path: &Path) -> io::Result<File> {
    open_for_delete(path, EntryKind::File)
}

#[cfg(not(windows))]
fn open_marker_for_delete(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).open(path)
}

#[cfg(windows)]
fn open_for_delete(path: &Path, kind: EntryKind) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, OPEN_EXISTING,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let flags = FILE_FLAG_OPEN_REPARSE_POINT
        | FILE_FLAG_OPEN_NO_RECALL
        | if kind == EntryKind::Directory {
            FILE_FLAG_BACKUP_SEMANTICS
        } else {
            0
        };
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | DELETE,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            flags,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    let facts = bound_facts(&file)?;
    if facts.kind != kind {
        return Err(permission("erase target changed filesystem type"));
    }
    Ok(file)
}

#[cfg(not(windows))]
fn open_for_delete(path: &Path, kind: EntryKind) -> io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink()
        || (kind == EntryKind::File && !metadata.is_file())
        || (kind == EntryKind::Directory && !metadata.is_dir())
    {
        return Err(permission("erase target changed filesystem type"));
    }
    OpenOptions::new().read(true).open(path)
}

#[cfg(windows)]
fn bound_facts(file: &File) -> io::Result<BoundFacts> {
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
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    if info.dwFileAttributes & blocked != 0 {
        return Err(permission(
            "erase proof refuses linked, cloud-backed or offline objects",
        ));
    }
    let object = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let created_ticks = (((info.ftCreationTime.dwHighDateTime as u64) << 32)
        | info.ftCreationTime.dwLowDateTime as u64) as i128;
    let bytes = ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64;
    let modified_ticks = (((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
        | info.ftLastWriteTime.dwLowDateTime as u64) as i128;
    let kind = if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        EntryKind::Directory
    } else {
        EntryKind::File
    };
    validate_windows_stream_profile(file, kind, bytes)?;
    Ok(BoundFacts {
        identity: NativeIdentity {
            volume: info.dwVolumeSerialNumber as u64,
            object,
            created_ticks,
        },
        kind,
        bytes,
        modified_ticks,
        links: info.nNumberOfLinks as u64,
    })
}

/// Inventory streams through the already-bound handle. A proved file has
/// exactly its unnamed data stream; a proved directory has none. This keeps a
/// later named stream from being silently destroyed with the object.
#[cfg(windows)]
fn validate_windows_stream_profile(
    file: &File,
    kind: EntryKind,
    expected_bytes: u64,
) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileStreamInfo, GetFileInformationByHandleEx, FILE_STREAM_INFO,
    };

    const INITIAL_BYTES: usize = 4 * 1024;
    const MAX_BYTES: usize = 1024 * 1024;
    const MAX_STREAMS: usize = 4096;
    let handle = file.as_raw_handle() as _;
    let mut buffer_bytes = INITIAL_BYTES;
    let storage = loop {
        let words = buffer_bytes.div_ceil(std::mem::size_of::<usize>());
        let mut storage = vec![0_usize; words];
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileStreamInfo,
                storage.as_mut_ptr().cast(),
                (words * std::mem::size_of::<usize>()) as u32,
            )
        };
        if ok != 0 {
            break Some(storage);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error().map(|code| code as u32) == Some(ERROR_HANDLE_EOF) {
            break None;
        }
        if matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_INSUFFICIENT_BUFFER) | Some(ERROR_MORE_DATA)
        ) && buffer_bytes < MAX_BYTES
        {
            buffer_bytes = (buffer_bytes * 2).min(MAX_BYTES);
            continue;
        }
        return Err(permission(format!(
            "cannot inventory exact erase streams: {error}"
        )));
    };

    let Some(storage) = storage else {
        return if kind == EntryKind::Directory {
            Ok(())
        } else {
            Err(permission(
                "exact erase file has no provable unnamed data stream",
            ))
        };
    };
    let buffer_len = storage.len() * std::mem::size_of::<usize>();
    let base = storage.as_ptr().cast::<u8>();
    let header_len = std::mem::offset_of!(FILE_STREAM_INFO, StreamName);
    let mut offset = 0_usize;
    let mut stream_count = 0_usize;
    let mut one_default = false;
    loop {
        if offset
            .checked_add(header_len)
            .is_none_or(|end| end > buffer_len)
        {
            return Err(permission("ambiguous exact erase stream buffer"));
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
            return Err(permission("ambiguous exact erase stream entry"));
        }
        let name = unsafe {
            std::slice::from_raw_parts(
                base.add(offset + header_len).cast::<u16>(),
                name_bytes / std::mem::size_of::<u16>(),
            )
        };
        let name = String::from_utf16(name)
            .map_err(|_| permission("exact erase stream name is not valid UTF-16"))?;
        stream_count += 1;
        if stream_count > MAX_STREAMS {
            return Err(permission(
                "exact erase stream count exceeds the safe bound",
            ));
        }
        if name == "::$DATA" && info.StreamSize as u64 == expected_bytes {
            if one_default {
                return Err(permission("exact erase file has duplicate default streams"));
            }
            one_default = true;
        } else {
            return Err(permission(format!(
                "exact erase refuses a named or non-default stream {name:?}"
            )));
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        if !(info.NextEntryOffset as usize).is_multiple_of(std::mem::align_of::<usize>()) {
            return Err(permission("exact erase stream chain is misaligned"));
        }
        offset = offset
            .checked_add(info.NextEntryOffset as usize)
            .ok_or_else(|| invalid("exact erase stream offset overflow"))?;
    }
    match kind {
        EntryKind::File if stream_count == 1 && one_default => Ok(()),
        EntryKind::Directory if stream_count == 0 => Ok(()),
        EntryKind::File => Err(permission(
            "exact erase file stream inventory is not one unnamed data stream",
        )),
        EntryKind::Directory => Err(permission(
            "exact erase refuses a directory with a named stream",
        )),
    }
}

#[cfg(unix)]
fn bound_facts(file: &File) -> io::Result<BoundFacts> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok(BoundFacts {
        identity: NativeIdentity {
            volume: metadata.dev(),
            object: metadata.ino(),
            created_ticks: 0,
        },
        kind: if metadata.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        bytes: metadata.len(),
        modified_ticks: metadata.mtime() as i128 * 1_000_000_000_i128
            + metadata.mtime_nsec() as i128,
        links: metadata.nlink(),
    })
}

#[cfg(not(any(unix, windows)))]
fn bound_facts(_file: &File) -> io::Result<BoundFacts> {
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "exact erase identity is unsupported on this platform",
    ))
}

#[cfg(windows)]
fn dispose_exact(file: File, _path: &Path, expected: &BoundFacts) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, FileDispositionInfoEx, SetFileInformationByHandle,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    };

    let current = bound_facts(&file)?;
    if current.identity != expected.identity || current.kind != expected.kind {
        return Err(permission(
            "erase target identity changed on its bound handle",
        ));
    }
    let extended = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    let extended_ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfoEx,
            (&extended as *const FILE_DISPOSITION_INFO_EX).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if extended_ok == 0 {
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
            return Err(io::Error::last_os_error());
        }
    }
    drop(file);
    Ok(())
}

#[cfg(not(windows))]
fn dispose_exact(file: File, path: &Path, expected: &BoundFacts) -> io::Result<()> {
    let current_handle = bound_facts(&file)?;
    if current_handle.identity != expected.identity || current_handle.kind != expected.kind {
        return Err(permission(
            "erase target identity changed on its bound handle",
        ));
    }
    let current = fs::symlink_metadata(path)?;
    if current.file_type().is_symlink() {
        return Err(permission("erase target path became a link"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if current.dev() != expected.identity.volume || current.ino() != expected.identity.object {
            return Err(permission("erase target path identity changed"));
        }
    }
    drop(file);
    match expected.kind {
        EntryKind::File => fs::remove_file(path),
        EntryKind::Directory => fs::remove_dir(path),
    }
}

fn directory_not_empty(error: &io::Error) -> bool {
    error.kind() == ErrorKind::DirectoryNotEmpty || matches!(error.raw_os_error(), Some(39 | 145))
}
