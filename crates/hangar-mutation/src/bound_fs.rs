//! Identity-bound filesystem primitives for mutation.
//!
//! Windows is the release target. Every source is opened once with write/delete
//! sharing denied, classified from that handle, hashed through that handle, and
//! renamed or disposed through that same handle. Destination files are created
//! with `CREATE_NEW`. Ancestor directory handles are kept open without delete
//! sharing for the whole operation, so a checked directory cannot be replaced by
//! a junction between proof and mutation.

#[cfg(any(not(windows), test))]
use std::fs;
use std::fs::File;
#[cfg(not(windows))]
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

pub(crate) use crate::object_security::{DirectoryMetadata, RecordedDirectories};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub volume_id: String,
    pub file_id: String,
    pub bytes: u64,
    /// Whole Unix seconds from the bound handle. Legacy journal/manifest rows
    /// did not persist this value, so deserialisation deliberately defaults to
    /// `None`; newly reviewed mutation inputs always carry `Some` and must
    /// match it before any destination-side write.
    #[serde(default)]
    pub modified_unix_seconds: Option<i64>,
}

/// One direct-local, no-follow observation of a path.
///
/// `Absent` is returned only after the local volume root and every existing
/// ancestor have been pinned against rename/delete. A linked, cloud-backed,
/// delete-pending, inaccessible, redirected, or otherwise unprovable path is
/// always `Ambiguous`; callers must never turn that into a terminal "gone"
/// result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectLocalPathPresence {
    Present {
        stamp: FileStamp,
        is_directory: bool,
    },
    Absent,
    Ambiguous(String),
}

impl FileStamp {
    pub fn same_object(&self, other: &Self) -> bool {
        self.volume_id == other.volume_id && self.file_id == other.file_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveKind {
    Rename,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RacePoint {
    AfterSourceBoundAndHashed,
    BeforeDestinationCreate,
    AfterDestinationCreated,
    AfterPurgeValidatedBeforeDisposition,
    AfterDirectoryBoundBeforeDisposition,
    /// Every existing ancestor of a read-only presence probe is pinned and the
    /// final no-follow/no-recall open is about to begin.
    AfterPresenceAncestorsPinned,
    /// `ExclusiveBoundFile::dispose_confirmed`: every pre-arm check passed and
    /// the disposition is about to be set on the exact handle.
    BeforeConfirmedDisposition,
    /// A folder a move removed was just created again, as recorded, and its
    /// creating handle is held; nothing about it has been changed yet.
    AfterRecordedDirectoryCreated,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaultPoint {
    CreateAfterHandle,
    CopyAfterCreate,
    WriteAfterCreate,
    CancelDeleteOnClose,
    /// Every `FileDispositionInfoEx` request fails, as on Windows builds
    /// before 1809 (no IGNORE_READONLY_ATTRIBUTE). Only the legacy
    /// `FileDispositionInfo` request remains.
    ExtendedDispositionUnavailable,
    /// Folder records are applied without being checked again against the
    /// current token, as a record that stopped working after the check (a
    /// group membership changed meanwhile) would be.
    RecordRecheckSkipped,
    /// A restore that made folders from their records fails right after the
    /// destination's folders were guarded, before the file is put there (only
    /// while records are in use, so the plain retry is not failed with it).
    AfterRecordedChainGuarded,
    /// The file was renamed, and reading it back at its new place fails.
    AfterRenameBeforeProof,
}

#[cfg(test)]
type TestHook = std::sync::Arc<dyn Fn(RacePoint, &Path) + Send + Sync + 'static>;

#[cfg(test)]
thread_local! {
    static TEST_HOOK: std::cell::RefCell<Option<TestHook>> = const { std::cell::RefCell::new(None) };
    static TEST_FAULT: std::cell::Cell<Option<FaultPoint>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_test_hook(hook: Option<TestHook>) {
    TEST_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

#[cfg(test)]
pub(crate) fn set_test_fault(fault: Option<FaultPoint>) {
    TEST_FAULT.with(|slot| slot.set(fault));
}

#[cfg(test)]
pub(crate) fn set_cancel_delete_on_close_fault(enabled: bool) {
    set_test_fault(enabled.then_some(FaultPoint::CancelDeleteOnClose));
}

fn injected_fault(point: RacePoint) -> io::Result<()> {
    #[cfg(test)]
    {
        let expected = match point {
            RacePoint::AfterDestinationCreated => Some(FaultPoint::CopyAfterCreate),
            _ => None,
        };
        if expected.is_some() && TEST_FAULT.with(|slot| slot.get()) == expected {
            return Err(io::Error::other("deterministic post-CREATE_NEW copy fault"));
        }
    }
    let _ = point;
    Ok(())
}

fn injected_write_fault() -> io::Result<()> {
    #[cfg(test)]
    if TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::WriteAfterCreate) {
        return Err(io::Error::other(
            "deterministic post-CREATE_NEW write fault",
        ));
    }
    Ok(())
}

fn injected_create_fault() -> io::Result<()> {
    #[cfg(test)]
    if TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::CreateAfterHandle) {
        return Err(io::Error::other(
            "deterministic fault after CREATE_NEW returned a handle",
        ));
    }
    Ok(())
}

fn injected_cancel_delete_on_close_fault() -> io::Result<()> {
    #[cfg(test)]
    if TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::CancelDeleteOnClose) {
        return Err(io::Error::other(
            "deterministic delete-on-close cancellation fault",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn extended_disposition_unavailable() -> bool {
    #[cfg(test)]
    {
        TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::ExtendedDispositionUnavailable)
    }
    #[cfg(not(test))]
    {
        false
    }
}

pub(crate) fn race_hook(point: RacePoint, path: &Path) {
    #[cfg(test)]
    TEST_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow().clone() {
            hook(point, path);
        }
    });
    #[cfg(not(test))]
    {
        let _ = (point, path);
    }
}

#[derive(Debug)]
pub(crate) struct DirectoryGuard {
    stamp: FileStamp,
    #[cfg(windows)]
    handles: Vec<File>,
}

#[cfg(windows)]
impl DirectoryGuard {
    /// The innermost guarded directory handle (the path's own directory).
    /// Read-only, no delete sharing, reparse/cloud refused by the chain open.
    pub(crate) fn innermost_handle(&self) -> Option<&File> {
        self.handles.last()
    }
}

/// Retains both sides of an alias-containment proof for the caller's whole
/// operation. On Windows, none of the reviewed directory ancestors can be
/// renamed/replaced while this value is alive because the handles omit delete
/// sharing.
#[derive(Debug)]
pub(crate) struct ContainmentGuard {
    _source: DirectoryGuard,
    #[cfg(windows)]
    _destination_ancestors: Vec<File>,
    source_volume_id: String,
    destination_volume_id: String,
    available_space_bytes: Option<u64>,
}

impl ContainmentGuard {
    pub(crate) fn same_volume(&self) -> bool {
        self.source_volume_id == self.destination_volume_id
    }

    pub(crate) fn available_space_bytes(&self) -> Option<u64> {
        self.available_space_bytes
    }
}

#[derive(Debug)]
pub(crate) struct BoundFile {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    _ancestors: DirectoryGuard,
    delete_access: bool,
}

/// Parent-side proof handle for object-archive v2. Unlike `BoundFile`, this
/// deliberately permits named streams: the elevated helper captures and
/// round-trips them before this object can authorize a destructive operation.
/// It still rejects recall/cloud/reparse objects, binds every ancestor, denies
/// write/delete sharing, and verifies the reviewed identity/default stream.
#[derive(Debug)]
pub struct BoundObjectProof {
    path: PathBuf,
    file: File,
    /// Stamp observed on the live handle. For a directory whose children were
    /// removed by this exact batch, its modification time and directory-index
    /// EOF may differ from `authority_stamp`.
    stamp: FileStamp,
    /// Immutable stamp bound to the reviewed row and object_archive/2 proof.
    /// Keeping it separate prevents an internally changed directory mtime from
    /// rewriting the archive authority.
    authority_stamp: FileStamp,
    content_hash: String,
    directory: bool,
    stream_logical_bytes: u64,
    stream_count: u32,
    final_stream_profile_supported: bool,
    /// The file's one download mark (`Zone.Identifier`), when that is its only
    /// named stream. A final share-zero target keeps the mark's deny-write
    /// stream handle open until the target closes, so no writer can change the
    /// mark between its comparison with the archived mark and disposition.
    download_mark: Option<HeldDownloadMark>,
    internal_directory_time_drift_authorized: bool,
    /// Archive/helper handles retain containment. The final share-zero target
    /// handle deliberately does not: containment is acquired temporarily,
    /// target identity is rebound, then ancestors are released before a parent
    /// directory can itself be opened for final disposition.
    _ancestors: Option<DirectoryGuard>,
    /// Share-zero is tracked independently from `_ancestors`: a helper source
    /// remains share-compatible after its ancestors are deliberately released.
    exclusive: bool,
    #[allow(dead_code)] // exercised by portable/test legacy disposition only
    delete_access: bool,
}

/// One download mark bound on a held object: the digest of its bytes and, for
/// a final share-zero target, the deny-write stream handle that keeps them
/// unchanged until disposition.
#[derive(Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
struct HeldDownloadMark {
    blake3: String,
    handle: Option<File>,
}

#[derive(Debug)]
pub(crate) struct BoundDirectory {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    _ancestors: DirectoryGuard,
}

/// Exact Windows disposition mechanism selected for one held-object handle.
///
/// The legacy and extended APIs expose different link counts once disposition
/// is armed, so the mode is part of the proof exchanged with the independent
/// cancellation guardian.  It is process-local evidence only; durable journal
/// rows store [`Self::journal_label`] rather than a raw OS value.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum WindowsDeleteDispositionMode {
    /// `FileDispositionInfoEx(DELETE | ON_CLOSE)` retains the last pathname
    /// until close, so the armed handle must still report one link. Windows
    /// accepts ON_CLOSE only on a handle opened with delete-on-close; an
    /// ordinary handle gets ERROR_NOT_SUPPORTED (measured on Windows 11 26200).
    ExtendedOnClose,
    /// Immediate delete-pending: legacy `FileDispositionInfo`, or
    /// `FileDispositionInfoEx(DELETE | IGNORE_READONLY_ATTRIBUTE)` without
    /// ON_CLOSE. Both remove the armed pathname from the live link count
    /// immediately (measured), so one safe pre-arm link becomes zero, and both
    /// are cleared by either cancellation form.
    Legacy,
}

#[cfg(windows)]
impl WindowsDeleteDispositionMode {
    pub(crate) fn journal_label(self) -> &'static str {
        match self {
            Self::ExtendedOnClose => "extendedOnClose",
            Self::Legacy => "legacy",
        }
    }

    pub(crate) fn from_journal_label(value: &str) -> Option<Self> {
        match value {
            "extendedOnClose" => Some(Self::ExtendedOnClose),
            "legacy" => Some(Self::Legacy),
            _ => None,
        }
    }
}

/// Medium-integrity proof that the parent can create scratch objects in this
/// exact local directory. The elevated helper duplicates this handle and uses
/// it as NtCreateFile.RootDirectory; it never creates from an absolute scratch
/// pathname.
///
/// Its stamp is identity only (see `scratch_root_identity`): the pipeline
/// itself writes into this directory after binding it, so its LastWriteTime
/// and directory size are not part of what a capability authorizes.
#[derive(Debug)]
pub struct BoundScratchRoot {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    _ancestors: DirectoryGuard,
}

#[derive(Debug)]
pub(crate) struct CreatedFile {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    hash: String,
    delete_on_close_armed: bool,
    _parent: DirectoryGuard,
}

/// Fresh, exact-handle sidecar used only for the guardian's durable close
/// receipt. It starts empty and share-zero. Once the guardian has duplicated
/// the handle, the parent deliberately preserves the pathname across crashes;
/// cleanup is always identity-bound and happens only after terminal commit.
#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct BoundGuardianReceipt {
    created: Option<CreatedFile>,
    cleanup_on_drop: bool,
}

/// Fresh CREATE_NEW container retained by the medium-integrity parent while the
/// helper writes through a duplicated handle. It is deleted through that exact
/// handle on every pre-commit failure.
#[derive(Debug)]
pub struct ObjectArchiveContainer {
    created: Option<CreatedFile>,
}

/// Durable, no-overwrite archive container after parent-side verification and
/// exact-handle promotion from `.partial` to its final name.
#[derive(Debug)]
pub struct CommittedObjectArchive {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    hash: String,
    _parent: DirectoryGuard,
}

#[derive(Debug)]
pub(crate) struct PreparedMove {
    kind: MoveKind,
    destination_stamp: FileStamp,
    hash: String,
    /// Set when a folder a move removed could not be recreated as recorded
    /// and was created as a plain folder instead (see
    /// [`BoundFile::prepare_move_recreating`]): what to tell the person.
    folder_warning: Option<String>,
}

impl BoundFile {
    pub(crate) fn open_read(path: &Path) -> io::Result<Self> {
        Self::open(path, false)
    }

    /// [`Self::open_read`] for an in-app text save: a file whose only named
    /// stream is its download mark is accepted. Move, archive and delete keep
    /// the strict profile.
    pub(crate) fn open_read_for_text_edit(path: &Path) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let file = platform_open_existing_file_for_text_edit(path)?;
        let stamp = platform_file_stamp(&file)?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            _ancestors: ancestors,
            delete_access: false,
        })
    }

    /// [`Self::open_read`] that also accepts a file whose only named stream is
    /// its download mark (`Zone.Identifier`, at most
    /// [`DOWNLOAD_MARK_MAX_BYTES`]). Used by backups (which copy the contents
    /// only) and by recovery's read-only identity proofs. Every other named
    /// stream is still refused.
    pub(crate) fn open_read_allowing_download_mark(path: &Path) -> io::Result<Self> {
        Self::open_allowing_download_mark(path, false)
    }

    /// [`Self::open_for_move`] that also accepts a file whose only named
    /// stream is its download mark. A move and a restore are same-volume
    /// renames, so the mark travels with the file; every other named stream is
    /// still refused.
    pub(crate) fn open_for_move_allowing_download_mark(path: &Path) -> io::Result<Self> {
        Self::open_allowing_download_mark(path, true)
    }

    fn open_allowing_download_mark(path: &Path, delete_access: bool) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let file = platform_open_existing_file_allowing_download_mark(path, delete_access)?;
        let stamp = platform_file_stamp(&file)?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            _ancestors: ancestors,
            delete_access,
        })
    }

    pub(crate) fn open_for_move(path: &Path) -> io::Result<Self> {
        Self::open(path, true)
    }

    fn open(path: &Path, delete_access: bool) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let file = platform_open_existing_file(path, delete_access)?;
        let stamp = platform_file_stamp(&file)?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            _ancestors: ancestors,
            delete_access,
        })
    }

    pub(crate) fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    /// What the folder `level` steps above this file is (0: the folder it is
    /// in): security descriptor, attributes, case flag, read through the
    /// handle this binding already holds on it, so the record is of exactly
    /// the folder the bound file is in, with no second path open. `None` when
    /// the chain is shorter, and always off Windows, where no record is
    /// applied.
    pub(crate) fn enclosing_directory_metadata(&self, level: usize) -> Option<DirectoryMetadata> {
        #[cfg(windows)]
        {
            self._ancestors
                .handles
                .iter()
                .rev()
                .nth(level)
                .map(DirectoryMetadata::capture)
        }
        #[cfg(not(windows))]
        {
            let _ = level;
            None
        }
    }

    pub(crate) fn verify_stamp(&self, expected: &FileStamp) -> io::Result<()> {
        let modified_matches = expected.modified_unix_seconds.is_none()
            || self.stamp.modified_unix_seconds == expected.modified_unix_seconds;
        if self.stamp.same_object(expected)
            && self.stamp.bytes == expected.bytes
            && modified_matches
        {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "file identity changed before mutation: {}",
                    self.path.display()
                ),
            ))
        }
    }

    pub(crate) fn hash(&mut self) -> io::Result<String> {
        hash_open_file(&mut self.file)
    }

    pub(crate) fn read_all(&mut self) -> io::Result<Vec<u8>> {
        use std::io::Read;

        self.file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        let result = self.file.read_to_end(&mut bytes);
        let _ = self.file.seek(SeekFrom::Start(0));
        result?;
        Ok(bytes)
    }

    pub(crate) fn verify_hash(&mut self, expected: &str) -> io::Result<String> {
        let actual = self.hash()?;
        if actual == expected {
            Ok(actual)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "file content changed before mutation: {}",
                    self.path.display()
                ),
            ))
        }
    }

    /// [`Self::prepare_move_recreating`] with no folder records (the move
    /// itself passes the records of the private folders it creates).
    #[cfg(test)]
    pub(crate) fn prepare_move(
        self,
        destination: &Path,
        expected_hash: &str,
    ) -> io::Result<PreparedMove> {
        self.prepare_move_recreating(destination, expected_hash, &RecordedDirectories::none())
    }

    /// [`Self::prepare_move`] for a restore: a missing destination folder that
    /// `recorded` names (a folder the move itself removed) is created as it
    /// was recorded, not with what its parent passes down.
    ///
    /// A restore is never made to fail by a record where a restore without
    /// one would succeed. A record that would not let this process put files
    /// into the folder now is not applied (see
    /// [`DirectoryMetadata::still_usable`]). When anything fails after a
    /// record was used, while the file is still where it was, the folders this
    /// attempt created are removed again (each only while it is the same,
    /// empty folder it created) and the move runs once more creating them
    /// plainly, inheriting from their parent, as without a record. Either way
    /// [`PreparedMove::folder_warning`] says so. A failure that can't be
    /// undone (a created folder that can't be removed) is reported, not
    /// retried, so nothing is put into a folder this attempt left behind.
    pub(crate) fn prepare_move_recreating(
        mut self,
        destination: &Path,
        expected_hash: &str,
        recorded: &RecordedDirectories,
    ) -> io::Result<PreparedMove> {
        if !self.delete_access {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the bound source was not opened with delete access",
            ));
        }
        self.verify_hash(expected_hash)?;
        race_hook(RacePoint::AfterSourceBoundAndHashed, &self.path);

        let source = self.path.clone();
        let mut log = RecreateLog::default();
        match self.rename_bound(destination, expected_hash, recorded, &mut log) {
            Ok(mut prepared) => {
                prepared.folder_warning = log.refused_warning(destination);
                Ok(prepared)
            }
            // Only while the file has not moved: the failed attempt moved
            // nothing (so nothing was put into a folder it created), and the
            // plain retry is the move made without a record.
            Err(error) if log.used_record && self.path == source => {
                undo_recorded_attempt(&log, &error, true)?;
                let mut plain = RecreateLog::default();
                let mut prepared = self.rename_bound(
                    destination,
                    expected_hash,
                    &RecordedDirectories::none(),
                    &mut plain,
                )?;
                prepared.folder_warning = plain_folder_warning(destination, &log, &error);
                Ok(prepared)
            }
            Err(error) => Err(error),
        }
    }

    /// One attempt of [`Self::prepare_move_recreating`]: guard (and create)
    /// the destination's folders, then rename the bound handle there and prove
    /// it. `self.path` changes only once the rename succeeded.
    fn rename_bound(
        &mut self,
        destination: &Path,
        expected_hash: &str,
        recorded: &RecordedDirectories,
        log: &mut RecreateLog,
    ) -> io::Result<PreparedMove> {
        // Gate the destination volume from an already-open ancestor before a
        // missing component is created. Quarantine/restore are metadata-faithful
        // only as a same-volume rename; copy+unlink is disabled until a complete
        // metadata backup/restore format exists.
        let destination_parent = guard_or_create_parent_on_volume_logged(
            destination,
            &self.stamp.volume_id,
            recorded,
            log,
        )?;
        #[cfg(test)]
        if log.used_record
            && TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::AfterRecordedChainGuarded)
        {
            return Err(io::Error::other(
                "deterministic fault after folders were made from their records",
            ));
        }
        let source_stamp = self.stamp.clone();
        platform_rename_handle_no_replace(
            &self.file,
            &self.path,
            destination,
            &destination_parent,
        )?;
        self.path = destination.to_path_buf();
        self._ancestors = destination_parent;
        let destination_stamp = self
            .prove_renamed(&source_stamp, expected_hash)
            .map_err(|error| io::Error::new(error.kind(), RenamedWithoutProof(error)))?;
        Ok(PreparedMove {
            kind: MoveKind::Rename,
            destination_stamp,
            hash: expected_hash.to_string(),
            folder_warning: None,
        })
    }

    /// The renamed file, read back through its handle, is the one that was reviewed.
    fn prove_renamed(
        &mut self,
        source_stamp: &FileStamp,
        expected_hash: &str,
    ) -> io::Result<FileStamp> {
        #[cfg(test)]
        if TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::AfterRenameBeforeProof) {
            return Err(io::Error::other(
                "deterministic fault after the rename, before its proof",
            ));
        }
        let destination_stamp = platform_file_stamp(&self.file)?;
        let destination_hash = self.hash()?;
        if !destination_stamp.same_object(source_stamp)
            || destination_stamp.bytes != source_stamp.bytes
            || destination_hash != expected_hash
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the renamed handle no longer identifies the reviewed file and bytes",
            ));
        }
        Ok(destination_stamp)
    }

    pub(crate) fn delete_exact(mut self, expected_hash: &str) -> io::Result<()> {
        if !self.delete_access {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the bound source was not opened with delete access",
            ));
        }
        self.verify_hash(expected_hash)?;
        race_hook(RacePoint::AfterPurgeValidatedBeforeDisposition, &self.path);
        platform_delete_handle(self.file, &self.path, &self.stamp)
    }
}

/// A move that failed after its rename: the file is at its new place, but couldn't be read
/// back there. It isn't where it was, so the journal must not call it a move that never was.
#[derive(Debug)]
struct RenamedWithoutProof(io::Error);

impl std::fmt::Display for RenamedWithoutProof {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl std::error::Error for RenamedWithoutProof {}

/// Whether a failed [`BoundFile::prepare_move_recreating`] left the file at its new place.
pub(crate) fn failed_after_rename(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<RenamedWithoutProof>())
}

impl BoundObjectProof {
    /// Bind a regular local file or directory for an object-archive helper
    /// invocation. No filesystem side effect occurs.
    pub fn open_for_archive(
        path: &Path,
        expected_stamp: &FileStamp,
        expected_content_hash: &str,
    ) -> io::Result<Self> {
        Self::open(
            path,
            expected_stamp,
            expected_content_hash,
            false,
            false,
            false,
            false,
        )
    }

    /// Rebind a proof-ready held object for parent-side exact-handle disposal.
    /// Callers must still verify the persisted object_archive/2 semantic proof;
    /// this method alone never grants purge eligibility.
    pub(crate) fn open_for_archive_delete(
        path: &Path,
        expected_stamp: &FileStamp,
        expected_content_hash: &str,
    ) -> io::Result<Self> {
        Self::open(
            path,
            expected_stamp,
            expected_content_hash,
            true,
            false,
            false,
            false,
        )
    }

    /// Rebind an existing-archive directory after this exact batch removed all
    /// of its planned descendants. Only the reviewed directory timestamps and
    /// NTFS directory-index allocation length may drift; FileId, volume, type,
    /// default hash, stream profile and emptiness remain mandatory. File bytes
    /// never receive this exception. Callers separately prove descendant state.
    #[cfg(windows)]
    pub(crate) fn open_for_archive_delete_allow_directory_time_drift(
        path: &Path,
        expected_stamp: &FileStamp,
        expected_content_hash: &str,
    ) -> io::Result<Self> {
        Self::open(
            path,
            expected_stamp,
            expected_content_hash,
            true,
            false,
            true,
            true,
        )
    }

    /// Rebind an existing-archive directory for helper round-trip after earlier
    /// chunks removed its children. This source handle is deliberately
    /// read-only/share-compatible; DELETE access is acquired only by the final
    /// share-zero rebind after the helper returns.
    #[cfg(windows)]
    pub(crate) fn open_for_archive_allow_directory_time_drift(
        path: &Path,
        expected_stamp: &FileStamp,
        expected_content_hash: &str,
    ) -> io::Result<Self> {
        Self::open(
            path,
            expected_stamp,
            expected_content_hash,
            false,
            false,
            true,
            true,
        )
    }

    /// Mark a helper-verified directory as eligible for the narrowly bounded
    /// child-removal mtime exception. The final detached rebind still proves
    /// emptiness and every immutable field; this marker alone grants nothing.
    #[cfg(windows)]
    pub(crate) fn authorize_internal_directory_time_drift(&mut self) -> io::Result<()> {
        if !self.directory {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "internal directory time drift cannot be authorized for a file",
            ));
        }
        self.internal_directory_time_drift_authorized = true;
        Ok(())
    }

    /// Retain the exact share-compatible source handle used by the elevated
    /// helper, but release its containment chain once every destination handle
    /// is bound. This permits the next lazy capability to target a parent
    /// directory without weakening the helper's exact-handle authority.
    #[cfg(windows)]
    pub(crate) fn release_ancestors_for_helper(mut self) -> io::Result<Self> {
        if self.exclusive || self.delete_access {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "final-delete target cannot be converted back to a helper source",
            ));
        }
        drop(self._ancestors.take());
        Ok(self)
    }

    /// Rebind a held object with no sharing while retaining only its target
    /// handle. Containment is reacquired before the pathname is reopened, the
    /// exact object is revalidated, and the ancestor handles are released before
    /// this value is returned. The final-delete stage uses this only after the
    /// helper has finished with every share-compatible source handle, so a
    /// child never retains an ancestor while a parent target is rebound.
    #[cfg(windows)]
    pub(crate) fn detach_exclusive_target(self) -> io::Result<Self> {
        if self.exclusive {
            return Ok(self);
        }
        let path = self.path.clone();
        let authority_stamp = self.authority_stamp.clone();
        let content_hash = self.content_hash.clone();
        let allow_directory_time_drift = self.internal_directory_time_drift_authorized;
        let download_mark = self.download_mark_blake3().map(str::to_string);
        drop(self);
        let detached = Self::open(
            &path,
            &authority_stamp,
            &content_hash,
            true,
            true,
            allow_directory_time_drift,
            false,
        )?;
        if detached.download_mark_blake3() != download_mark.as_deref() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the held object's download mark changed before final disposition",
            ));
        }
        Ok(detached)
    }

    /// Revalidate the already-detached exact target immediately before arming
    /// disposition. No pathname is reopened in the normal helper path. This is
    /// also where a containing directory must prove it is empty after all of
    /// this batch's planned descendants reached a terminal deleted state.
    #[cfg(windows)]
    pub(crate) fn detach_exclusive_for_final_disposition(self) -> io::Result<Self> {
        let mut proof = self.detach_exclusive_target()?;
        let current = platform_file_stamp(&proof.file)?;
        let modified_matches = proof.authority_stamp.modified_unix_seconds.is_none()
            || current.modified_unix_seconds == proof.authority_stamp.modified_unix_seconds;
        let directory_time_drift_allowed =
            proof.internal_directory_time_drift_authorized && proof.directory;
        if !current.same_object(&proof.authority_stamp)
            || (!directory_time_drift_allowed
                && (current.bytes != proof.authority_stamp.bytes || !modified_matches))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "detached final target no longer matches its immutable archive authority",
            ));
        }
        let content_hash = if proof.directory {
            blake3::hash(&[]).to_hex().to_string()
        } else {
            hash_open_file(&mut proof.file.try_clone()?)?
        };
        if content_hash != proof.content_hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "detached final target default stream changed after helper verification",
            ));
        }
        let stream_inventory = platform_archive_stream_inventory(&proof.file)?;
        let download_mark_profile = proof.download_mark.is_some()
            && stream_inventory.matches_download_mark_profile(proof.directory);
        if !stream_inventory.matches_final_profile(proof.directory) && !download_mark_profile {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "detached final target has a named, non-default, or unproved stream profile",
            ));
        }
        if let Some(mark) = &proof.download_mark {
            // The share-zero target holds its mark deny-write, so these are the
            // bytes the caller compares with the archived mark and disposes.
            let handle = mark.handle.as_ref().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "detached final target does not hold its download mark",
                )
            })?;
            if !download_mark_profile || hash_download_mark(handle)? != mark.blake3 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "detached final target download mark changed after it was bound",
                ));
            }
        }
        if proof.directory {
            require_empty_bound_directory(&proof.file, &proof.path)?;
        }
        proof.stamp = current;
        proof.stream_logical_bytes = stream_inventory.logical_bytes;
        proof.stream_count = stream_inventory.count;
        proof.final_stream_profile_supported = true;
        Ok(proof)
    }

    fn open(
        path: &Path,
        expected_stamp: &FileStamp,
        expected_content_hash: &str,
        delete_access: bool,
        exclusive: bool,
        allow_directory_time_drift: bool,
        require_empty_directory: bool,
    ) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let (file, directory) = platform_open_archive_object(path, delete_access, exclusive)?;
        let stamp = platform_file_stamp(&file)?;
        let modified_matches = expected_stamp.modified_unix_seconds.is_none()
            || stamp.modified_unix_seconds == expected_stamp.modified_unix_seconds;
        let directory_time_drift_allowed = allow_directory_time_drift && directory;
        if !stamp.same_object(expected_stamp)
            || (!directory_time_drift_allowed
                && (stamp.bytes != expected_stamp.bytes || !modified_matches))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "archive source identity changed before capability creation: {}",
                    path.display()
                ),
            ));
        }
        let content_hash = if directory {
            blake3::hash(&[]).to_hex().to_string()
        } else {
            hash_open_file(&mut file.try_clone()?)?
        };
        if content_hash != expected_content_hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "archive source default stream changed before capability creation: {}",
                    path.display()
                ),
            ));
        }
        let stream_inventory = platform_archive_stream_inventory(&file)?;
        // One download mark is the only named stream the final profile allows:
        // object_archive/2 captures and replays exactly that stream, and the
        // final stage compares it with the mark recorded in the archive.
        let download_mark_profile = stream_inventory.matches_download_mark_profile(directory);
        let final_stream_profile_supported =
            stream_inventory.matches_final_profile(directory) || download_mark_profile;
        if require_empty_directory {
            if !directory {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory-time drift authority resolved to a file",
                ));
            }
            if !final_stream_profile_supported {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "directory-time drift authority refuses named or non-default streams",
                ));
            }
            require_empty_bound_directory(&file, path)?;
        }
        let download_mark = if download_mark_profile {
            Some(platform_bind_download_mark(&file, path, exclusive)?)
        } else {
            None
        };
        let (stream_logical_bytes, stream_count) =
            (stream_inventory.logical_bytes, stream_inventory.count);
        let retained_ancestors = if exclusive {
            // The share-zero target handle now pins the exact FileId. Releasing
            // containment is intentional so a child proof never prevents its
            // parent directory from acquiring its own final target handle.
            drop(ancestors);
            None
        } else {
            Some(ancestors)
        };
        Ok(Self {
            path: path.to_path_buf(),
            file,
            authority_stamp: expected_stamp.clone(),
            stamp,
            content_hash,
            directory,
            stream_logical_bytes,
            stream_count,
            final_stream_profile_supported,
            download_mark,
            internal_directory_time_drift_authorized: allow_directory_time_drift,
            _ancestors: retained_ancestors,
            exclusive,
            delete_access,
        })
    }

    pub fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    pub(crate) fn authority_stamp(&self) -> &FileStamp {
        &self.authority_stamp
    }

    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub fn is_directory(&self) -> bool {
        self.directory
    }

    pub fn stream_logical_bytes(&self) -> u64 {
        self.stream_logical_bytes
    }

    pub fn stream_count(&self) -> u32 {
        self.stream_count
    }

    pub(crate) fn matches_final_stream_profile(&self) -> bool {
        self.final_stream_profile_supported
    }

    /// Digest of the held object's download mark, when that is its only named
    /// stream.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn download_mark_blake3(&self) -> Option<&str> {
        self.download_mark.as_ref().map(|mark| mark.blake3.as_str())
    }

    #[cfg(windows)]
    pub fn raw_handle_value(&self) -> u64 {
        use std::os::windows::io::AsRawHandle;
        self.file.as_raw_handle() as usize as u64
    }

    #[cfg(not(windows))]
    pub fn raw_handle_value(&self) -> u64 {
        0
    }

    #[cfg(any(not(windows), test))] // Windows production requires the authenticated guardian.
    pub(crate) fn delete_exact(self) -> io::Result<()> {
        if !self.delete_access {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "archive source proof was not opened with delete access",
            ));
        }
        race_hook(RacePoint::AfterPurgeValidatedBeforeDisposition, &self.path);
        #[cfg(windows)]
        {
            platform_dispose_final_object_handle(self.file, &self.stamp)
        }
        #[cfg(not(windows))]
        if self.directory {
            platform_delete_directory_handle(self.file, &self.path, &self.stamp)
        } else {
            platform_delete_handle(self.file, &self.path, &self.stamp)
        }
    }

    /// Validate the exact exclusive handle before a separately authenticated
    /// guardian is allowed to observe an arm attempt.
    #[cfg(windows)]
    pub(crate) fn validate_final_disposition_prearm(&self) -> io::Result<()> {
        validate_final_disposition_profile_with(
            &self.file,
            false,
            None,
            self.download_mark.is_some(),
        )
    }

    /// Arm delete-on-close without closing the handle.  The caller must already
    /// have a guardian-bound durable intent and must either prove the profile
    /// and explicitly close, or cancel/retain both handles.
    #[cfg(windows)]
    pub(crate) fn arm_final_disposition(&self) -> io::Result<WindowsDeleteDispositionMode> {
        platform_arm_delete_on_close(&self.file)
    }

    #[cfg(all(test, windows))]
    pub(crate) fn arm_legacy_final_disposition_for_test(
        &self,
    ) -> io::Result<WindowsDeleteDispositionMode> {
        platform_arm_legacy_delete_on_close_for_test(&self.file)
    }

    #[cfg(windows)]
    pub(crate) fn validate_armed_final_disposition(
        &self,
        mode: WindowsDeleteDispositionMode,
    ) -> io::Result<()> {
        validate_final_disposition_profile_with(
            &self.file,
            true,
            Some(mode),
            self.download_mark.is_some(),
        )
    }

    #[cfg(windows)]
    pub(crate) fn cancel_final_disposition(
        &self,
        mode: WindowsDeleteDispositionMode,
    ) -> io::Result<()> {
        platform_cancel_delete_on_close_mode(&self.file, mode)
    }

    /// Cancel when the kernel may have accepted an arm but the mode query did
    /// not complete. This is the parent-side counterpart to the guardian's
    /// mode-agnostic crash path.
    #[cfg(windows)]
    pub(crate) fn cancel_final_disposition_unknown_mode(&self) -> io::Result<()> {
        guardian_cancel_delete_on_close(&self.file, None)
    }

    /// Close the final parent handle only after the guardian independently
    /// proved the same profile and acknowledged durable close authorization.
    #[cfg(windows)]
    pub(crate) fn close_proved_final_disposition(self) {
        drop(self);
    }

    /// Last-resort in-process retention when neither peer can prove
    /// cancellation.  The independently running guardian remains the durable
    /// parent-death safety boundary; this leak merely avoids making the current
    /// process the first closer.
    #[cfg(windows)]
    pub(crate) fn retain_unproved_final_disposition(self) {
        std::mem::forget(self);
    }
}

impl BoundDirectory {
    pub(crate) fn open_for_delete(path: &Path) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let file = platform_open_existing_directory_for_delete(path)?;
        let stamp = platform_file_stamp(&file)?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            _ancestors: ancestors,
        })
    }

    /// Current identity and full native LastWriteTime through the retained
    /// directory handle. Used by the Recycle Bin hand-off to detect a tree
    /// change that happened within the same whole second.
    #[cfg(windows)]
    pub(crate) fn current_ephemeral_stamp(&self) -> io::Result<(FileStamp, u64)> {
        Ok((
            platform_file_stamp(&self.file)?,
            platform_file_modified_100ns(&self.file)?,
        ))
    }

    pub(crate) fn delete_exact(self) -> io::Result<()> {
        race_hook(RacePoint::AfterDirectoryBoundBeforeDisposition, &self.path);
        platform_delete_directory_handle(self.file, &self.path, &self.stamp)
    }

    /// What this exact directory is (security descriptor, attributes and
    /// case-sensitivity), read through the bound handle, so a restore can
    /// create it again as it was.
    pub(crate) fn recreate_metadata(&self) -> DirectoryMetadata {
        DirectoryMetadata::capture(&self.file)
    }

    /// Prove through the already-bound directory handle that no child exists.
    /// The retained ancestor and directory handles keep the pathname authority
    /// stable for the whole enumeration.
    pub(crate) fn is_empty_exact(&self) -> io::Result<bool> {
        match require_empty_bound_directory(&self.file, &self.path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Delete one application-owned local directory tree without ever following a link or deleting a
/// path after a separate classification step. Every directory and file is opened no-follow and
/// pinned against rename/delete before it is enumerated, hashed or removed. A reparse point,
/// hardlink, special object, unreadable entry or concurrent replacement fails closed; callers may
/// retry, and must retain their recovery record when this returns an error.
pub fn delete_plain_local_tree_exact(root: &Path) -> io::Result<()> {
    fn delete_open_tree(path: &Path, directory: File, stamp: FileStamp) -> io::Result<()> {
        // `directory` already has DELETE access and denies delete sharing. Child objects are opened
        // directly while that parent stays pinned, so the recursion never needs to reopen (and
        // conflict with) its already-bound ancestors.
        let entries = std::fs::read_dir(path)?.collect::<Result<Vec<_>, _>>()?;
        for entry in entries {
            let child = entry.path();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "snapshot cleanup refuses a linked entry",
                ));
            }
            if kind.is_dir() {
                let child_directory = platform_open_existing_directory_for_delete(&child)?;
                let child_stamp = platform_file_stamp(&child_directory)?;
                delete_open_tree(&child, child_directory, child_stamp)?;
            } else if kind.is_file() {
                let mut file = platform_open_existing_file(&child, true)?;
                let file_stamp = platform_file_stamp(&file)?;
                #[cfg(windows)]
                if platform_link_count(&file)? != 1 {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "snapshot cleanup refuses a hard-linked file",
                    ));
                }
                // Hash through the bound handle and pass that same digest to the exact-handle
                // delete. This also refuses hardlinks, reparse/cloud objects and named streams.
                let digest = hash_open_file(&mut file)?;
                if hash_open_file(&mut file)? != digest {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "snapshot file changed while it was bound",
                    ));
                }
                platform_delete_handle(file, &child, &file_stamp)?;
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "snapshot cleanup refuses a special filesystem object",
                ));
            }
        }
        // A concurrent creator can only make this fail as non-empty; it cannot redirect the
        // already-bound handle. That preserves the recovery row for a later retry.
        platform_delete_directory_handle(directory, path, &stamp)
    }

    let bound = BoundDirectory::open_for_delete(root)?;
    let BoundDirectory {
        path,
        file,
        stamp,
        _ancestors,
    } = bound;
    let result = delete_open_tree(&path, file, stamp);
    drop(_ancestors);
    result
}

/// Reduce a scratch-root (backup destination) stamp to the fields that
/// identify the directory: volume serial and file index.
///
/// Code Hangar writes into this directory itself after binding it: the first
/// archive of a destination creates `.codehangar-object-archive-v2` in it, and
/// every capability creates and disposes one roundtrip leaf in it. Each of
/// those writes moves the directory's LastWriteTime and can grow its index
/// size. A lazy chunk shares one bind across up to 64 capabilities, and every
/// chunk after the first rebinds the directory after earlier chunks wrote into
/// it. Keeping either field would block every capability after the first
/// write, and would make the rebound chunk differ from its pre-UAC commitment.
///
/// Neither field adds safety. The directory is bound once through a
/// no-follow, directory-only, no-delete-share handle, the helper duplicates
/// that exact handle by value and rechecks directory + volume serial + file
/// index + NTFS, and it creates each leaf relative to the handle with
/// FILE_CREATE, FILE_OPEN_REPARSE_POINT and delete-on-close.
fn scratch_root_identity(stamp: FileStamp) -> FileStamp {
    FileStamp {
        bytes: 0,
        modified_unix_seconds: None,
        ..stamp
    }
}

impl BoundScratchRoot {
    pub fn open(path: &Path) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let file = platform_open_scratch_root(path)?;
        let stamp = scratch_root_identity(platform_file_stamp(&file)?);
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            _ancestors: ancestors,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Identity only: `bytes` is 0 and `modified_unix_seconds` is `None` by
    /// construction, so two binds of the same directory always compare equal.
    pub fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    #[cfg(windows)]
    pub fn raw_handle_value(&self) -> u64 {
        use std::os::windows::io::AsRawHandle;
        self.file.as_raw_handle() as usize as u64
    }

    #[cfg(not(windows))]
    pub fn raw_handle_value(&self) -> u64 {
        0
    }
}

pub fn inspect_local_mutation_file(path: &Path) -> io::Result<(FileStamp, String)> {
    let mut file = BoundFile::open_read(path)?;
    let stamp = file.stamp().clone();
    let hash = file.hash()?;
    Ok((stamp, hash))
}

/// [`inspect_local_mutation_file`] for an in-app text save: the same bound
/// identity and hash, but a file whose only named stream is its download mark
/// (`Zone.Identifier`, at most [`DOWNLOAD_MARK_MAX_BYTES`]) is accepted. The
/// save carries that mark over to the new version; every other named stream is
/// still refused.
pub fn inspect_local_edit_file(path: &Path) -> io::Result<(FileStamp, String)> {
    let mut file = BoundFile::open_read_for_text_edit(path)?;
    let stamp = file.stamp().clone();
    let hash = file.hash()?;
    Ok((stamp, hash))
}

/// [`inspect_local_mutation_file`] for a backup or a move: the same bound
/// identity and hash, but a file whose only named stream is its download mark
/// (`Zone.Identifier`, at most [`DOWNLOAD_MARK_MAX_BYTES`]) is accepted. A
/// backup copies the contents only; a move renames the file, so the mark goes
/// with it. Every other named stream is still refused.
pub fn inspect_local_mutation_file_allowing_download_mark(
    path: &Path,
) -> io::Result<(FileStamp, String)> {
    let mut file = BoundFile::open_read_allowing_download_mark(path)?;
    let stamp = file.stamp().clone();
    let hash = file.hash()?;
    Ok((stamp, hash))
}

#[cfg(all(test, windows))]
fn open_directory_attributes_for_test(path: &Path, write: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_WRITE_ATTRIBUTES,
    };
    std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if write { FILE_WRITE_ATTRIBUTES } else { 0 })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// The full stamp of a directory, LastWriteTime and index size included, read
/// through a fresh attributes-only handle.
#[cfg(all(test, windows))]
pub(crate) fn raw_directory_stamp_for_test(path: &Path) -> io::Result<FileStamp> {
    platform_file_stamp(&open_directory_attributes_for_test(path, false)?)
}

/// Move a directory's LastWriteTime one hour into the past, the way a real
/// backup destination is already old when a run binds it. Any later write into
/// the directory then lands in a different whole second, on every run.
#[cfg(all(test, windows))]
pub(crate) fn age_directory_for_test(path: &Path) -> io::Result<FileStamp> {
    let directory = open_directory_attributes_for_test(path, true)?;
    directory.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3_600))?;
    platform_file_stamp(&directory)
}

#[cfg(all(test, windows))]
pub(crate) fn inspect_local_mutation_object_for_test(
    path: &Path,
) -> io::Result<(FileStamp, String, bool)> {
    let (mut file, directory) = platform_open_archive_object(path, false, false)?;
    let stamp = platform_file_stamp(&file)?;
    let hash = if directory {
        blake3::hash(&[]).to_hex().to_string()
    } else {
        hash_open_file(&mut file)?
    };
    Ok((stamp, hash, directory))
}

/// Volume identity of the nearest existing directory at or above `path`, read
/// the same way the move executor reads it (`guard_directory_chain`: no-follow
/// directory handles, decimal volume serial). Read-only: it creates, opens for
/// writing and changes nothing, so a caller can use it to refuse a recovery
/// folder on another drive before any move is journaled.
///
/// Walking stops at the first missing component, so a recovery folder that
/// doesn't exist yet reports the drive it would be created on. A component that
/// exists but can't be opened as a plain directory is an error, never a guess.
pub fn nearest_directory_volume_id(path: &Path) -> io::Result<String> {
    validate_local_mutation_path(path)?;
    let mut volume_id = None;
    for component in directory_chain_components(path)? {
        #[cfg(windows)]
        let stamp = match platform_open_directory(&component) {
            Ok(handle) => platform_file_stamp(&handle)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error),
        };
        #[cfg(not(windows))]
        let stamp = match fs::symlink_metadata(&component) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                fallback_stamp(&metadata)
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "mutation ancestor is not a plain directory",
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error),
        };
        volume_id = Some(stamp.volume_id);
    }
    volume_id.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no existing local directory at or above this path",
        )
    })
}

pub(crate) fn bind_destination_outside_directory(
    destination_root: &Path,
    source_root: &Path,
) -> io::Result<ContainmentGuard> {
    validate_local_mutation_path(destination_root)?;
    validate_local_mutation_path(source_root)?;
    let source = guard_directory_chain(source_root, false, None)?;

    #[cfg(windows)]
    {
        let mut destination_ancestors = Vec::new();
        let mut destination_stamp = None;
        let mut available_space_bytes = None;
        for component in directory_chain_components(destination_root)? {
            let handle = match platform_open_directory(&component) {
                Ok(handle) => handle,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(error),
            };
            let stamp = platform_file_stamp(&handle)?;
            if stamp.same_object(&source.stamp) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "backup/holding destination aliases the reviewed source directory",
                ));
            }
            available_space_bytes = hangar_fs::available_space_bytes(&component);
            destination_stamp = Some(stamp);
            destination_ancestors.push(handle);
        }
        let destination_stamp = destination_stamp.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cannot bind a destination-volume ancestor",
            )
        })?;
        Ok(ContainmentGuard {
            source_volume_id: source.stamp.volume_id.clone(),
            destination_volume_id: destination_stamp.volume_id,
            available_space_bytes,
            _source: source,
            _destination_ancestors: destination_ancestors,
        })
    }
    #[cfg(not(windows))]
    {
        let mut destination_stamp = None;
        for component in directory_chain_components(destination_root)? {
            let metadata = match fs::symlink_metadata(&component) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(error),
            };
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "backup/holding destination ancestor is not a plain directory",
                ));
            }
            let stamp = fallback_stamp(&metadata);
            if stamp.same_object(&source.stamp) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "backup/holding destination aliases the reviewed source directory",
                ));
            }
            destination_stamp = Some(stamp);
        }
        let destination_stamp = destination_stamp.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cannot bind a destination-volume ancestor",
            )
        })?;
        Ok(ContainmentGuard {
            source_volume_id: source.stamp.volume_id.clone(),
            destination_volume_id: destination_stamp.volume_id,
            available_space_bytes: None,
            _source: source,
        })
    }
}

impl CreatedFile {
    pub(crate) fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    pub(crate) fn hash(&self) -> &str {
        &self.hash
    }

    fn delete_exact(self) -> io::Result<()> {
        platform_delete_handle(self.file, &self.path, &self.stamp)
    }

    fn cancel_delete_on_close(&mut self) -> io::Result<()> {
        if self.delete_on_close_armed {
            platform_cancel_delete_on_close(&self.file)?;
            self.delete_on_close_armed = false;
        }
        Ok(())
    }
}

#[cfg(windows)]
impl BoundGuardianReceipt {
    pub(crate) fn create_new(path: &Path) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let parent = guard_existing_parent(path)?;
        let created = create_new_bound_file(path, parent, false)?;
        Ok(Self {
            created: Some(created),
            cleanup_on_drop: true,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self
            .created
            .as_ref()
            .expect("guardian receipt exists until exact cleanup")
            .path
    }

    pub(crate) fn initial_stamp(&self) -> &FileStamp {
        &self
            .created
            .as_ref()
            .expect("guardian receipt exists until exact cleanup")
            .stamp
    }

    pub(crate) fn raw_handle_value(&self) -> u64 {
        use std::os::windows::io::AsRawHandle as _;
        self.created
            .as_ref()
            .expect("guardian receipt exists until exact cleanup")
            .file
            .as_raw_handle() as usize as u64
    }

    #[cfg(test)]
    pub(crate) fn file_for_test(&self) -> &File {
        &self
            .created
            .as_ref()
            .expect("guardian receipt exists until exact cleanup")
            .file
    }

    /// From this point the sidecar is recovery evidence, so ordinary Rust
    /// unwinding must not erase it. Process termination also leaves it intact.
    pub(crate) fn preserve_for_recovery(&mut self) {
        self.cleanup_on_drop = false;
    }

    pub(crate) fn cleanup_exact(mut self) -> io::Result<()> {
        self.cleanup_on_drop = false;
        self.created
            .take()
            .expect("guardian receipt exists until exact cleanup")
            .delete_exact()
    }
}

#[cfg(windows)]
impl Drop for BoundGuardianReceipt {
    fn drop(&mut self) {
        if !self.cleanup_on_drop {
            return;
        }
        if let Some(created) = self.created.take() {
            let _ = created.delete_exact();
        }
    }
}

/// Rebind and read an exact guardian receipt after both parent and guardian
/// processes are gone. Path substitution, reparse points, ADS, delete-pending
/// state and oversized/torn contents all fail closed.
#[cfg(windows)]
pub(crate) fn read_exact_guardian_receipt(
    path: &Path,
    expected_identity: &FileStamp,
    max_bytes: usize,
) -> io::Result<Vec<u8>> {
    validate_local_mutation_path(path)?;
    let _parent = guard_existing_parent(path)?;
    let mut file = platform_open_existing_file(path, false)?;
    let current = platform_file_stamp(&file)?;
    if !current.same_object(expected_identity) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "guardian receipt pathname no longer resolves to its pre-bound FileId",
        ));
    }
    let length = usize::try_from(current.bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "guardian receipt length exceeds the platform address range",
        )
    })?;
    if length == 0 || length > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "guardian receipt is empty, torn, or exceeds its bounded format",
        ));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::with_capacity(length);
    file.take((max_bytes + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() != length || bytes.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "guardian receipt changed while its exact handle was being read",
        ));
    }
    Ok(bytes)
}

#[cfg(windows)]
pub(crate) fn cleanup_exact_guardian_receipt(
    path: &Path,
    expected_identity: &FileStamp,
) -> io::Result<()> {
    validate_local_mutation_path(path)?;
    let _parent = guard_existing_parent(path)?;
    let file = platform_open_existing_file(path, true)?;
    let current = platform_file_stamp(&file)?;
    if !current.same_object(expected_identity) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "guardian receipt cleanup pathname no longer resolves to its pre-bound FileId",
        ));
    }
    platform_delete_handle(file, path, expected_identity)
}

impl ObjectArchiveContainer {
    pub fn create_new(path: &Path) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let parent = guard_or_create_parent(path)?;
        // The partial archive is crash-disposable from the instant CREATE_NEW
        // succeeds. Only a fully verified, exact-handle promotion may disarm it.
        let created = create_new_bound_file(path, parent, true)?;
        Ok(Self {
            created: Some(created),
        })
    }

    pub fn path(&self) -> &Path {
        &self
            .created
            .as_ref()
            .expect("archive container is present before commit")
            .path
    }

    pub fn initial_stamp(&self) -> &FileStamp {
        &self
            .created
            .as_ref()
            .expect("archive container is present before commit")
            .stamp
    }

    #[cfg(windows)]
    pub fn raw_handle_value(&self) -> u64 {
        use std::os::windows::io::AsRawHandle;
        self.created
            .as_ref()
            .expect("archive container is present before commit")
            .file
            .as_raw_handle() as usize as u64
    }

    #[cfg(not(windows))]
    pub fn raw_handle_value(&self) -> u64 {
        0
    }

    /// Independently re-hash/rebind the helper result, then promote it by its
    /// exact handle without replacement. The final path is never probed first.
    pub fn verify_and_commit(
        mut self,
        final_path: &Path,
        expected_stamp: &FileStamp,
        expected_hash: &str,
    ) -> io::Result<CommittedObjectArchive> {
        validate_local_mutation_path(final_path)?;
        let mut created = self
            .created
            .take()
            .expect("archive container can only be committed once");
        if let Err(error) = created.file.sync_all() {
            let _ = created.delete_exact();
            return Err(error);
        }
        let current_stamp = match platform_file_stamp(&created.file) {
            Ok(stamp) => stamp,
            Err(error) => {
                let _ = created.delete_exact();
                return Err(error);
            }
        };
        if !current_stamp.same_object(&created.stamp)
            || !current_stamp.same_object(expected_stamp)
            || current_stamp.bytes != expected_stamp.bytes
            || expected_stamp.modified_unix_seconds.is_some()
                && current_stamp.modified_unix_seconds != expected_stamp.modified_unix_seconds
        {
            let _ = created.delete_exact();
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "helper archive result does not match the parent CREATE_NEW object",
            ));
        }
        let hash = match hash_open_file(&mut created.file) {
            Ok(hash) => hash,
            Err(error) => {
                let _ = created.delete_exact();
                return Err(error);
            }
        };
        if hash != expected_hash {
            let _ = created.delete_exact();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "helper archive result does not match its authenticated digest",
            ));
        }
        let final_parent = match guard_or_create_parent_on_volume(
            final_path,
            &current_stamp.volume_id,
            &RecordedDirectories::none(),
        ) {
            Ok(parent) => parent,
            Err(error) => {
                let _ = created.delete_exact();
                return Err(error);
            }
        };
        // Windows refuses to rename a delete-pending file. Disarm only after
        // the bytes, identity, digest and destination parent are all proved.
        // The caller journals this deterministic partial path/stamp before
        // invoking the helper, so the narrow cancel-to-rename crash boundary is
        // recoverable without probing an attacker-selected pathname.
        if let Err(error) = created.cancel_delete_on_close() {
            let _ = created.delete_exact();
            return Err(error);
        }
        if let Err(error) = platform_rename_handle_no_replace(
            &created.file,
            &created.path,
            final_path,
            &final_parent,
        ) {
            let _ = created.delete_exact();
            return Err(error);
        }
        let promoted_stamp = match platform_file_stamp(&created.file) {
            Ok(stamp) => stamp,
            Err(error) => {
                let _ = created.delete_exact();
                return Err(error);
            }
        };
        if !promoted_stamp.same_object(&current_stamp)
            || promoted_stamp.bytes != current_stamp.bytes
        {
            let _ = created.delete_exact();
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "promoted archive no longer identifies the verified CREATE_NEW object",
            ));
        }
        Ok(CommittedObjectArchive {
            path: final_path.to_path_buf(),
            file: created.file,
            stamp: promoted_stamp,
            hash,
            _parent: final_parent,
        })
    }
}

impl Drop for ObjectArchiveContainer {
    fn drop(&mut self) {
        if let Some(created) = self.created.take() {
            let _ = created.delete_exact();
        }
    }
}

impl CommittedObjectArchive {
    /// Rebind an already committed archive payload without a pathname probe.
    /// The caller supplies the immutable journal identity and digest; opening a
    /// same-named replacement never succeeds as the expected archive.
    pub fn open_existing(
        path: &Path,
        expected_stamp: &FileStamp,
        expected_hash: &str,
    ) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let parent = guard_existing_parent(path)?;
        let mut file = platform_open_existing_file(path, false)?;
        let stamp = platform_file_stamp(&file)?;
        let modified_matches = expected_stamp.modified_unix_seconds.is_none()
            || stamp.modified_unix_seconds == expected_stamp.modified_unix_seconds;
        if !stamp.same_object(expected_stamp)
            || stamp.bytes != expected_stamp.bytes
            || !modified_matches
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "committed object archive identity no longer matches its journal proof",
            ));
        }
        let hash = hash_open_file(&mut file)?;
        if hash != expected_hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "committed object archive digest no longer matches its journal proof",
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            hash,
            _parent: parent,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Digest of the download mark recorded inside this exact committed
    /// payload (`None` when it holds no named stream), parsed through the held
    /// deny-write archive handle with the helper's own allowlisting parser.
    #[cfg(windows)]
    pub(crate) fn archived_download_mark_blake3(&self) -> io::Result<Option<String>> {
        let mut reader = self.file.try_clone()?;
        let parsed = crate::object_archive::archived_download_mark_blake3(&mut reader);
        reader.seek(SeekFrom::Start(0))?;
        parsed.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
    }

    #[cfg(windows)]
    pub fn raw_handle_value(&self) -> u64 {
        use std::os::windows::io::AsRawHandle;
        self.file.as_raw_handle() as usize as u64
    }

    #[cfg(not(windows))]
    pub fn raw_handle_value(&self) -> u64 {
        0
    }
}

impl PreparedMove {
    pub(crate) fn kind(&self) -> MoveKind {
        self.kind
    }

    /// What to tell the person when a folder above the destination was
    /// created as a plain folder instead of as recorded.
    pub(crate) fn folder_warning(&self) -> Option<&str> {
        self.folder_warning.as_deref()
    }

    pub(crate) fn destination_stamp(&self) -> &FileStamp {
        &self.destination_stamp
    }

    pub(crate) fn hash(&self) -> &str {
        &self.hash
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.destination_stamp.bytes
    }

    pub(crate) fn finalize_source_removal(&mut self) -> io::Result<()> {
        // The legacy content-only copy+unlink route is intentionally absent.
        // Metadata-faithful cross-volume movement is authorized only through
        // object_archive/2; this primitive currently returns rename-only moves.
        debug_assert_eq!(self.kind, MoveKind::Rename);
        Ok(())
    }
}

pub(crate) fn copy_to_new(
    source: &mut BoundFile,
    destination: &Path,
    expected_hash: &str,
) -> io::Result<CreatedFile> {
    source.verify_hash(expected_hash)?;
    race_hook(RacePoint::AfterSourceBoundAndHashed, &source.path);
    let parent = guard_or_create_parent(destination)?;
    let destination_file = create_new_bound_file(destination, parent, false)?;
    copy_bound_file(source, destination_file, expected_hash)
}

/// [`copy_to_new`] for putting a held file back where it came from while the
/// held copy stays (the return of a stopped move). The new file is made what
/// the held one is, not only byte for byte:
///
/// - it is created WITH the held file's security descriptor (owner and group
///   when Windows lets this user name them, and always the exact permission
///   list with its protected flag), never first with the folder's inherited
///   permissions;
/// - the held file's download mark (`Zone.Identifier`), when it has one, is
///   written to it byte for byte;
/// - its read-only, hidden, system, archive and not-indexed attributes are
///   given back, last, after everything else is written.
///
/// Then the permission list, the mark's bytes and the attributes are read back
/// through the new file's own handle. If any of it can't be made or proved, the
/// new file is removed through that exact handle and the copy fails: the held
/// copy is never touched either way. A held file with no readable permission
/// list (a drive without permissions) is copied as before. Missing folders the
/// move removed are recreated as `recorded` says, with the same fallback as
/// [`BoundFile::prepare_move_recreating`]: a record that would not work now is
/// not applied, and a failure after a record was used removes the folders
/// this attempt created and copies once more into plainly created folders.
/// The second value says when that happened.
pub(crate) fn copy_to_new_faithful(
    source: &mut BoundFile,
    destination: &Path,
    expected_hash: &str,
    recorded: &RecordedDirectories,
) -> io::Result<(CreatedFile, Option<String>)> {
    source.verify_hash(expected_hash)?;
    race_hook(RacePoint::AfterSourceBoundAndHashed, &source.path);
    let mut log = RecreateLog::default();
    match copy_to_new_faithful_once(source, destination, expected_hash, recorded, &mut log) {
        Ok(created) => Ok((created, log.refused_warning(destination))),
        Err(error) if log.used_record => {
            // A copy this attempt made is removed by the attempt itself; a
            // folder it can't remove (still holding that copy, or anything
            // else) stops the retry here. Whether the copy got into it isn't
            // known here, so the error doesn't claim either way.
            undo_recorded_attempt(&log, &error, false)?;
            source.verify_hash(expected_hash)?;
            let created = copy_to_new_faithful_once(
                source,
                destination,
                expected_hash,
                &RecordedDirectories::none(),
                &mut RecreateLog::default(),
            )?;
            Ok((created, plain_folder_warning(destination, &log, &error)))
        }
        Err(error) => Err(error),
    }
}

/// One attempt of [`copy_to_new_faithful`].
fn copy_to_new_faithful_once(
    source: &mut BoundFile,
    destination: &Path,
    expected_hash: &str,
    recorded: &RecordedDirectories,
    log: &mut RecreateLog,
) -> io::Result<CreatedFile> {
    #[cfg(windows)]
    {
        let security = crate::object_security::capture_security(&source.file);
        let attributes = crate::object_security::read_attributes(&source.file).ok();
        let mark = platform_read_download_mark(&source.file, &source.path)?;
        let parent = guard_or_create_parent_recreating_logged(destination, recorded, log)?;
        #[cfg(test)]
        if log.used_record
            && TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::AfterRecordedChainGuarded)
        {
            return Err(io::Error::other(
                "deterministic fault after folders were made from their records",
            ));
        }
        let destination_file = create_new_bound_file_with(
            destination,
            parent,
            false,
            security.dacl.is_some().then_some(&security),
        )?;
        let mut created = copy_bound_file(source, destination_file, expected_hash)?;
        if let Err(error) = finish_faithful_copy(&mut created, &security, attributes, mark.as_ref())
        {
            let removal = match created.delete_exact() {
                Ok(()) => "the new copy was removed again".to_string(),
                Err(removal) => format!("the new copy couldn't be removed again ({removal})"),
            };
            return Err(io::Error::other(format!(
                "Code Hangar couldn't give the copy at {} the permissions, download mark and attributes of the file in the recovery folder ({error}); {removal}. The copy in the recovery folder is unchanged.",
                destination.display()
            )));
        }
        Ok(created)
    }
    #[cfg(not(windows))]
    {
        let parent = guard_or_create_parent_recreating_logged(destination, recorded, log)?;
        let destination_file = create_new_bound_file(destination, parent, false)?;
        copy_bound_file(source, destination_file, expected_hash)
    }
}

/// The download mark of a file already bound with the download-mark profile
/// (at most one named stream, and it is the mark): its stream name and bytes,
/// read from a stream handle proved to belong to the same file. `None` when the
/// file has no mark.
#[cfg(windows)]
fn platform_read_download_mark(file: &File, path: &Path) -> io::Result<Option<(String, Vec<u8>)>> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, OPEN_EXISTING,
    };

    let named: Vec<String> = platform_stream_entries(file)?
        .into_iter()
        .filter_map(|entry| named_data_stream_name(&entry.raw_name).map(str::to_string))
        .collect();
    let stream = match named.as_slice() {
        [] => return Ok(None),
        [only] if is_download_mark_stream(only) => only.clone(),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the held file has a hidden stream other than its download mark",
            ))
        }
    };
    let mut stream_path = path.as_os_str().to_os_string();
    stream_path.push(":");
    stream_path.push(&stream);
    let wide = wide_path(Path::new(&stream_path));
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut mark = unsafe { File::from_raw_handle(handle as _) };
    if !platform_file_stamp(&mark)?.same_object(&platform_file_stamp(file)?) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the download mark stream does not belong to the held file",
        ));
    }
    let mut bytes = Vec::new();
    Read::take(&mut mark, DOWNLOAD_MARK_MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > DOWNLOAD_MARK_MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the download mark is larger than a download mark can be",
        ));
    }
    Ok(Some((stream, bytes)))
}

/// Write `bytes` as the download-mark stream `stream` of the new file `created`
/// (it must not have one yet), through a stream handle proved to belong to
/// that same file, flush it and read it back.
#[cfg(windows)]
fn write_download_mark(created: &CreatedFile, stream: &str, bytes: &[u8]) -> io::Result<()> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    };

    let mut stream_path = created.path.as_os_str().to_os_string();
    stream_path.push(":");
    stream_path.push(stream);
    let wide = wide_path(Path::new(&stream_path));
    // The file's own handle holds DELETE without sharing it; NTFS then
    // admits a stream open only if it shares DELETE.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut written = unsafe { File::from_raw_handle(handle as _) };
    if !platform_file_stamp(&written)?.same_object(&created.stamp) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the download mark was written to another file",
        ));
    }
    written.write_all(bytes)?;
    written.sync_all()?;
    if hash_download_mark(&written)? != blake3::hash(bytes).to_hex().to_string() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the download mark didn't read back as written",
        ));
    }
    Ok(())
}

/// [`copy_to_new`] for a backup copy: when the source carries a download mark
/// (`Zone.Identifier`, the only named stream a backup source may have), the
/// copy gets it too, byte for byte, so a file Windows treats as downloaded is
/// still treated so in the backup (and wherever a copy of it goes from there).
/// The mark is read through a stream handle proved to belong to the bound
/// source, written to the new copy the same way, read back, and the copy is
/// proved to hold exactly its contents and that mark. If any of it fails the
/// new copy is removed through its own handle and the copy fails; the source
/// is never touched. A source without a mark, or a backup drive that can't
/// hold named streams at all (FAT, exFAT), is copied exactly as
/// [`copy_to_new`] copies it.
pub(crate) fn copy_to_new_keeping_download_mark(
    source: &mut BoundFile,
    destination: &Path,
    expected_hash: &str,
) -> io::Result<CreatedFile> {
    #[cfg(windows)]
    {
        let mark = platform_read_download_mark(&source.file, &source.path)?;
        let mut created = copy_to_new(source, destination, expected_hash)?;
        let Some((stream, bytes)) = mark else {
            return Ok(created);
        };
        // A backup drive that can't hold named streams (FAT, exFAT) gets the
        // contents only, as every backup did before: refusing there would
        // turn a working backup into a failed one.
        if !platform_volume_holds_named_streams(&created.file) {
            return Ok(created);
        }
        let finished = (|| {
            write_download_mark(&created, &stream, &bytes)?;
            if !platform_archive_stream_inventory(&created.file)?
                .matches_download_mark_profile(false)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the backup copy holds something other than its contents and its download mark",
                ));
            }
            // Writing the mark can change the copy's last-write time: the
            // stamp the backup records is read after it.
            platform_file_stamp(&created.file)
        })();
        match finished {
            Ok(stamp) => {
                created.stamp = stamp;
                Ok(created)
            }
            Err(error) => {
                let removal = match created.delete_exact() {
                    Ok(()) => "the new copy was removed again".to_string(),
                    Err(removal) => format!("the new copy couldn't be removed again ({removal})"),
                };
                Err(io::Error::new(
                    error.kind(),
                    format!(
                        "giving the backup copy at {} its download mark failed ({error}); {removal}",
                        destination.display()
                    ),
                ))
            }
        }
    }
    #[cfg(not(windows))]
    {
        copy_to_new(source, destination, expected_hash)
    }
}

/// Write the download mark, prove the permission list, give back the
/// attributes (last: read-only must not stop the writes before it), and read
/// each back through handles bound to the new file.
#[cfg(windows)]
fn finish_faithful_copy(
    created: &mut CreatedFile,
    security: &crate::object_security::ObjectSecurity,
    attributes: Option<u32>,
    mark: Option<&(String, Vec<u8>)>,
) -> io::Result<()> {
    if let Some((stream, bytes)) = mark {
        write_download_mark(created, stream, bytes)?;
    }
    crate::object_security::ensure_dacl(&created.file, security)?;
    if let Some(attributes) = attributes {
        crate::object_security::ensure_attributes(&created.file, attributes)?;
    }
    // The new file holds exactly its contents and, when the held file had
    // one, the same download mark: nothing else.
    let inventory = platform_archive_stream_inventory(&created.file)?;
    let profile_matches = if mark.is_some() {
        inventory.matches_download_mark_profile(false)
    } else {
        inventory.matches_final_profile(false)
    };
    if !profile_matches {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the copy's streams don't match the file in the recovery folder",
        ));
    }
    created.stamp = platform_file_stamp(&created.file)?;
    Ok(())
}

/// Read-only, for recovery of an interrupted return copy: is the file at
/// `destination` a FINISHED [`copy_to_new_faithful`] of the held file at
/// `held`? Matching bytes alone are not enough, because an interruption after
/// the bytes were written but before [`finish_faithful_copy`] leaves a file
/// with the right contents and the folder's inherited permissions, no download
/// mark and no attributes. So, as `finish_faithful_copy` proves them:
///
/// - both files hash to `expected_hash`;
/// - when the held file has a permission list, the destination's list and
///   protected flag are exactly it;
/// - the restorable attributes are the held file's;
/// - the destination holds the held file's download mark byte for byte when
///   the held file has one, and no named stream at all when it doesn't.
///
/// Nothing is written to either file. Any error is the caller's "not proved".
pub(crate) fn return_copy_is_finished(
    held: &Path,
    destination: &Path,
    expected_hash: &str,
) -> io::Result<bool> {
    let mut held = BoundFile::open_read_allowing_download_mark(held)?;
    let mut copy = BoundFile::open_read_allowing_download_mark(destination)?;
    if held.hash()? != expected_hash || copy.hash()? != expected_hash {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use crate::object_security::{capture_security, read_attributes, RESTORABLE_ATTRIBUTES};
        let security = capture_security(&held.file);
        if let Some(dacl) = security.dacl.as_deref() {
            if !hangar_fs::windows_dacl_matches_sddl(&copy.file, dacl)? {
                return Ok(false);
            }
        }
        // The copy gives back the held file's attributes whenever they can be
        // read; a held file whose attributes can't be read now proves nothing.
        if read_attributes(&held.file)? & RESTORABLE_ATTRIBUTES
            != read_attributes(&copy.file)? & RESTORABLE_ATTRIBUTES
        {
            return Ok(false);
        }
        let held_mark = platform_read_download_mark(&held.file, &held.path)?;
        let copy_mark = platform_read_download_mark(&copy.file, &copy.path)?;
        let marks_match = match (held_mark, copy_mark) {
            (None, None) => true,
            (Some((_, held_bytes)), Some((_, copy_bytes))) => held_bytes == copy_bytes,
            _ => false,
        };
        if !marks_match {
            return Ok(false);
        }
        // Exactly the unnamed stream, plus the mark when there is one.
        let inventory = platform_archive_stream_inventory(&copy.file)?;
        let profile_matches = if inventory.download_mark_count > 0 {
            inventory.matches_download_mark_profile(false)
        } else {
            inventory.matches_final_profile(false)
        };
        if !profile_matches {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn write_new(destination: &Path, bytes: &[u8]) -> io::Result<FileStamp> {
    let parent = guard_or_create_parent(destination)?;
    let mut created = create_new_bound_file(destination, parent, false)?;
    let result = (|| {
        created.file.write_all(bytes)?;
        injected_write_fault()?;
        created.file.sync_all()?;
        created.stamp = platform_file_stamp(&created.file)?;
        created.hash = hash_open_file(&mut created.file)?;
        Ok(created.stamp.clone())
    })();
    match result {
        Ok(stamp) => Ok(stamp),
        Err(error) => {
            let _ = created.delete_exact();
            Err(error)
        }
    }
}

pub(crate) fn path_matches(
    path: &Path,
    expected_stamp: &FileStamp,
    expected_hash: &str,
) -> io::Result<bool> {
    // A moved file may carry its download mark (the move is a rename), so the
    // read-only identity proof accepts that one stream too.
    let mut bound = match BoundFile::open_read_allowing_download_mark(path) {
        Ok(bound) => bound,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let modified_matches = expected_stamp.modified_unix_seconds.is_none()
        || bound.stamp.modified_unix_seconds == expected_stamp.modified_unix_seconds;
    if !bound.stamp.same_object(expected_stamp)
        || bound.stamp.bytes != expected_stamp.bytes
        || !modified_matches
    {
        return Ok(false);
    }
    Ok(bound.hash()? == expected_hash)
}

fn copy_bound_file(
    source: &mut BoundFile,
    mut destination: CreatedFile,
    expected_hash: &str,
) -> io::Result<CreatedFile> {
    let result = (|| {
        source.file.seek(SeekFrom::Start(0))?;
        destination.file.seek(SeekFrom::Start(0))?;
        io::copy(&mut source.file, &mut destination.file)?;
        injected_fault(RacePoint::AfterDestinationCreated)?;
        destination.file.sync_all()?;
        race_hook(RacePoint::AfterDestinationCreated, &destination.path);
        let destination_hash = hash_open_file(&mut destination.file)?;
        let source_hash_after = source.hash()?;
        if destination_hash != expected_hash || source_hash_after != expected_hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source or destination content changed during the bound copy",
            ));
        }
        destination.stamp = platform_file_stamp(&destination.file)?;
        destination.hash = destination_hash;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(destination),
        Err(error) => {
            let _ = destination.delete_exact();
            Err(error)
        }
    }
}

fn hash_open_file(file: &mut File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = blake3::Hasher::new();
    let result = io::copy(file, &mut hasher);
    let _ = file.seek(SeekFrom::Start(0));
    result?;
    Ok(hasher.finalize().to_hex().to_string())
}

pub fn validate_local_mutation_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mutation paths must be absolute and cannot contain parent traversal",
        ));
    }
    #[cfg(windows)]
    {
        let path_text = path.as_os_str().to_string_lossy();
        let local = if let Some(local) = path_text.strip_prefix(r"\\?\") {
            let bytes = local.as_bytes();
            let is_verbatim_local_disk = bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/');
            if !is_verbatim_local_disk {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "mutation refuses non-local verbatim namespaces",
                ));
            }
            local
        } else if path_text.starts_with(r"\\") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "mutation refuses UNC and device namespaces",
            ));
        } else {
            path_text.as_ref()
        };
        // A colon is legal only in the leading drive designator. Any later
        // colon selects an NTFS alternate data stream and must be rejected
        // before the path is opened, created, queried, or canonicalised.
        if local
            .as_bytes()
            .get(2..)
            .is_some_and(|tail| tail.contains(&b':'))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "mutation refuses alternate-data-stream path syntax",
            ));
        }
        validate_windows_local_drive(local)?;
    }
    Ok(())
}

/// Inspect one path without following the leaf or any ancestor and without
/// recalling cloud content. This is the only path-presence authority used by
/// crash recovery and mutation cleanup.
pub fn direct_local_path_presence(path: &Path) -> DirectLocalPathPresence {
    direct_local_path_presence_with_probe(path, platform_direct_local_path_presence)
}

fn direct_local_path_presence_with_probe(
    path: &Path,
    probe: impl FnOnce(&Path) -> DirectLocalPathPresence,
) -> DirectLocalPathPresence {
    match validate_local_mutation_path(path) {
        Ok(()) => probe(path),
        Err(error) => DirectLocalPathPresence::Ambiguous(format!(
            "path is outside the direct-local mutation boundary ({error})"
        )),
    }
}

#[cfg(windows)]
fn platform_direct_local_path_presence(path: &Path) -> DirectLocalPathPresence {
    let components = match directory_chain_components(path) {
        Ok(components) if !components.is_empty() => components,
        Ok(_) => {
            return DirectLocalPathPresence::Ambiguous(
                "presence path has no local components".to_string(),
            )
        }
        Err(error) => return DirectLocalPathPresence::Ambiguous(error.to_string()),
    };
    let (leaf, ancestors) = components.split_last().expect("checked nonempty");
    let mut pins = Vec::with_capacity(ancestors.len());
    let mut volume_id: Option<String> = None;

    for (index, ancestor) in ancestors.iter().enumerate() {
        let handle = match platform_open_directory(ancestor) {
            Ok(handle) => handle,
            Err(error) if error.kind() == io::ErrorKind::NotFound && index > 0 => {
                return DirectLocalPathPresence::Absent
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return DirectLocalPathPresence::Ambiguous(format!(
                    "the direct-local volume root is unavailable ({error})"
                ))
            }
            Err(error) => {
                return DirectLocalPathPresence::Ambiguous(format!(
                    "a path ancestor could not be pinned safely ({error})"
                ))
            }
        };
        let stamp = match platform_file_stamp(&handle) {
            Ok(stamp) => stamp,
            Err(error) => {
                return DirectLocalPathPresence::Ambiguous(format!(
                    "a pinned path ancestor has no stable identity ({error})"
                ))
            }
        };
        if volume_id
            .as_ref()
            .is_some_and(|expected| expected != &stamp.volume_id)
        {
            return DirectLocalPathPresence::Ambiguous(
                "the presence path crosses a mount or redirected volume".to_string(),
            );
        }
        volume_id.get_or_insert_with(|| stamp.volume_id.clone());
        pins.push(handle);
    }

    race_hook(RacePoint::AfterPresenceAncestorsPinned, leaf);
    let file = match platform_open_presence_leaf(leaf) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !ancestors.is_empty() => {
            return DirectLocalPathPresence::Absent
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DirectLocalPathPresence::Ambiguous(format!(
                "the direct-local volume root is unavailable ({error})"
            ))
        }
        Err(error) => {
            return DirectLocalPathPresence::Ambiguous(format!(
                "the final path could not be opened safely ({error})"
            ))
        }
    };
    let (stamp, is_directory) = match platform_presence_leaf_facts(&file) {
        Ok(facts) => facts,
        Err(error) => {
            return DirectLocalPathPresence::Ambiguous(format!(
                "the final path is linked, cloud-backed, delete-pending, or unprovable ({error})"
            ))
        }
    };
    if volume_id
        .as_ref()
        .is_some_and(|expected| expected != &stamp.volume_id)
    {
        return DirectLocalPathPresence::Ambiguous(
            "the final path is on a different or redirected volume".to_string(),
        );
    }
    drop(pins);
    DirectLocalPathPresence::Present {
        stamp,
        is_directory,
    }
}

#[cfg(windows)]
fn platform_open_presence_leaf(path: &Path) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_handle(handle as _) })
    }
}

#[cfg(windows)]
fn platform_presence_leaf_facts(file: &File) -> io::Result<(FileStamp, bool)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, FileStandardInfo, GetFileInformationByHandleEx,
        FILE_ATTRIBUTE_TAG_INFO, FILE_STANDARD_INFO,
    };

    let handle = file.as_raw_handle() as _;
    let mut attributes = FILE_ATTRIBUTE_TAG_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileAttributeTagInfo,
            (&raw mut attributes).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if !windows_handle_attributes_are_local(attributes.FileAttributes, attributes.ReparseTag) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "presence refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles",
        ));
    }

    let mut standard = FILE_STANDARD_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&raw mut standard).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if standard.DeletePending {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "presence refuses a delete-pending object",
        ));
    }
    Ok((platform_file_stamp(file)?, standard.Directory))
}

#[cfg(not(windows))]
fn platform_direct_local_path_presence(path: &Path) -> DirectLocalPathPresence {
    // Mutation ships on Windows. Keep portable tests conservative: ordinary
    // symlinks are refused and every existing directory is held open while the
    // final metadata is read, but no absence result from this fallback is used
    // by a production mutation build.
    let components = match directory_chain_components(path) {
        Ok(components) if !components.is_empty() => components,
        Ok(_) => {
            return DirectLocalPathPresence::Ambiguous(
                "presence path has no local components".to_string(),
            )
        }
        Err(error) => return DirectLocalPathPresence::Ambiguous(error.to_string()),
    };
    let (leaf, ancestors) = components.split_last().expect("checked nonempty");
    let mut pins = Vec::with_capacity(ancestors.len());
    for (index, ancestor) in ancestors.iter().enumerate() {
        let metadata = match fs::symlink_metadata(ancestor) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound && index > 0 => {
                return DirectLocalPathPresence::Absent
            }
            Err(error) => return DirectLocalPathPresence::Ambiguous(error.to_string()),
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return DirectLocalPathPresence::Ambiguous(
                "presence ancestor is not a plain directory".to_string(),
            );
        }
        match File::open(ancestor) {
            Ok(file) => pins.push(file),
            Err(error) => return DirectLocalPathPresence::Ambiguous(error.to_string()),
        }
    }
    let metadata = match fs::symlink_metadata(leaf) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !ancestors.is_empty() => {
            return DirectLocalPathPresence::Absent
        }
        Err(error) => return DirectLocalPathPresence::Ambiguous(error.to_string()),
    };
    if metadata.file_type().is_symlink() {
        return DirectLocalPathPresence::Ambiguous(
            "presence refuses a linked final path".to_string(),
        );
    }
    let stamp = fallback_stamp(&metadata);
    drop(pins);
    DirectLocalPathPresence::Present {
        stamp,
        is_directory: metadata.is_dir(),
    }
}

#[cfg(windows)]
fn validate_windows_local_drive(local_path: &str) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, QueryDosDeviceW};

    let bytes = local_path.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mutation requires an absolute local drive path",
        ));
    }
    let root = format!("{}:\\", bytes[0] as char);
    let wide = std::ffi::OsStr::new(&root)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let drive_type = unsafe { GetDriveTypeW(wide.as_ptr()) };
    if !windows_drive_type_is_local(drive_type) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation refuses mapped network, remote, optical, or unknown drives",
        ));
    }
    // GetDriveTypeW reports a SUBST letter as a local drive even though it can
    // name a folder inside the source tree. The source and destination then
    // have different spellings, and an identity check against the source root
    // cannot see that the destination is below it. Refuse such DOS aliases
    // before any path beneath the letter is opened or created.
    let device_name: Vec<u16> = format!("{}:", bytes[0] as char)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut device_answer = vec![0u16; 4096];
    let written = unsafe {
        QueryDosDeviceW(
            device_name.as_ptr(),
            device_answer.as_mut_ptr(),
            device_answer.len() as u32,
        )
    };
    if written == 0 || !dos_device_is_volume(&device_answer[..written as usize]) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation refuses drive letters that alias folders or cannot be identified",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn dos_device_is_volume(answer: &[u16]) -> bool {
    let first = answer.split(|unit| *unit == 0).next().unwrap_or_default();
    let Ok(name) = String::from_utf16(first) else {
        return false;
    };
    name.to_ascii_lowercase()
        .strip_prefix(r"\device\")
        .is_some_and(|device| !device.is_empty() && !device.contains(['\\', '/']))
}

#[cfg(windows)]
fn windows_drive_type_is_local(drive_type: u32) -> bool {
    use windows_sys::Win32::System::WindowsProgramming::{
        DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE,
    };

    matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK)
}

pub(crate) fn guard_existing_parent(path: &Path) -> io::Result<DirectoryGuard> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "mutation path has no parent")
    })?;
    guard_directory_chain(parent, false, None)
}

/// Compare two direct-local directory names by native identity while retaining
/// both complete root-to-leaf handle chains. This accepts ordinary Windows
/// spelling aliases, but it never merges case-distinct siblings, mount points,
/// junctions, cloud placeholders or paths whose ancestors can be swapped
/// during the comparison.
#[cfg(windows)]
pub(crate) fn same_direct_local_directory(left: &Path, right: &Path) -> io::Result<bool> {
    validate_local_mutation_path(left)?;
    validate_local_mutation_path(right)?;
    let left_guard = guard_directory_chain(left, false, None)?;
    let right_guard = guard_directory_chain(right, false, None)?;
    Ok(left_guard.stamp.same_object(&right_guard.stamp))
}

fn guard_or_create_parent(path: &Path) -> io::Result<DirectoryGuard> {
    guard_or_create_parent_recreating(path, &RecordedDirectories::none())
}

fn guard_or_create_parent_recreating(
    path: &Path,
    recorded: &RecordedDirectories,
) -> io::Result<DirectoryGuard> {
    guard_or_create_parent_recreating_logged(path, recorded, &mut RecreateLog::default())
}

fn guard_or_create_parent_recreating_logged(
    path: &Path,
    recorded: &RecordedDirectories,
    log: &mut RecreateLog,
) -> io::Result<DirectoryGuard> {
    validate_local_mutation_path(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"))?;
    guard_directory_chain_recreating(parent, true, None, recorded, log)
}

fn guard_or_create_parent_on_volume(
    path: &Path,
    expected_volume: &str,
    recorded: &RecordedDirectories,
) -> io::Result<DirectoryGuard> {
    guard_or_create_parent_on_volume_logged(
        path,
        expected_volume,
        recorded,
        &mut RecreateLog::default(),
    )
}

fn guard_or_create_parent_on_volume_logged(
    path: &Path,
    expected_volume: &str,
    recorded: &RecordedDirectories,
    log: &mut RecreateLog,
) -> io::Result<DirectoryGuard> {
    validate_local_mutation_path(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"))?;
    guard_directory_chain_recreating(parent, true, Some(expected_volume), recorded, log)
}

fn guard_directory_chain(
    path: &Path,
    create: bool,
    required_volume: Option<&str>,
) -> io::Result<DirectoryGuard> {
    guard_directory_chain_recreating(
        path,
        create,
        required_volume,
        &RecordedDirectories::none(),
        &mut RecreateLog::default(),
    )
}

/// What one walk of a restore's folder chain did with folder records, so a
/// failure after it can be undone and the restore made once more exactly as
/// if there were no record (see [`BoundFile::prepare_move_recreating`]).
#[derive(Debug, Default)]
pub(crate) struct RecreateLog {
    /// A missing folder had a record that passed the check again and was
    /// applied (or creating the folder with it was tried). A record that was
    /// refused does not count: that folder was created exactly as without
    /// one, so a failure after it is not one a record caused.
    used_record: bool,
    /// The first folder a record was applied to.
    applied_at: Option<PathBuf>,
    /// Folders whose record was refused because it would no longer let this
    /// process put anything into them; they were created plainly.
    refused: Vec<PathBuf>,
    /// The folders this walk created, in creation order, from the first one
    /// it created from a record downwards, each with the identity it was
    /// created with. Only these are ever removed again.
    created: Vec<(PathBuf, FileStamp)>,
    /// A folder this walk created whose identity couldn't be read: it can't
    /// be removed safely, so nothing is retried into it.
    unidentified: Option<PathBuf>,
}

impl RecreateLog {
    /// The warning for folders created plainly because their record would
    /// not work now, when there were any.
    fn refused_warning(&self, destination: &Path) -> Option<String> {
        let folder = self.refused.first()?;
        Some(format!(
            "Code Hangar put {} back, but couldn't recreate a folder above it ({}) with the permissions, case setting and attributes it had before the move: those permissions would no longer let Code Hangar put anything into it, or remove it again if putting the file back failed. The folder was created as a new folder that takes its permissions from the folder it is in.",
            destination.display(),
            folder.display()
        ))
    }
}

/// The warning for a restore that, after an attempt that applied a folder
/// record failed (`error`), removed the folders that attempt created and
/// succeeded with plain folders. A record that was refused before that is
/// covered by the same words; with no record applied there is nothing to say
/// beyond [`RecreateLog::refused_warning`].
fn plain_folder_warning(
    destination: &Path,
    log: &RecreateLog,
    error: &io::Error,
) -> Option<String> {
    let Some(folder) = log.applied_at.as_ref().filter(|_| log.used_record) else {
        return log.refused_warning(destination);
    };
    let also = log
        .refused
        .first()
        .map(|refused| {
            format!(
                " The record of {} wasn't used either: its permissions would no longer let Code Hangar put anything into it, or remove it again.",
                refused.display()
            )
        })
        .unwrap_or_default();
    Some(format!(
        "Code Hangar put {} back, but couldn't recreate a folder above it ({}) with the permissions, case setting and attributes it had before the move: the attempt that recreated it that way failed ({error}), so the folders it had made were removed again.{also} The folders were created as new folders that take their permissions from the folder they are in.",
        destination.display(),
        folder.display()
    ))
}

/// After an attempt that used folder records failed with `error`: remove the
/// folders it created, deepest first, each only while it is still the very
/// folder it created (same identity) and empty. Ok only when none of them is
/// left, so a plain retry starts from exactly the same place. When
/// one can't be removed, `error` is returned (same kind, so a caller's
/// conflict handling is unchanged) saying which folder stays, and nothing is
/// retried. `nothing_put_in` is what the caller knows: true only when the
/// failed attempt put nothing into the folders it created (the file never
/// moved), so the error may say so.
///
/// Folders made from a record are always removable by this user through
/// their own handle (a record whose list doesn't give this user DELETE is
/// not applied), and a plain folder made below one is proved removable when
/// it is made, so no folder's permissions are ever changed here.
fn undo_recorded_attempt(
    log: &RecreateLog,
    error: &io::Error,
    nothing_put_in: bool,
) -> io::Result<()> {
    if let Some(path) = &log.unidentified {
        // The attempt stopped right where it made this folder: nothing was
        // put into it on either path.
        return Err(io::Error::new(
            error.kind(),
            format!(
                "{error}; the folder Code Hangar had just created at {} couldn't be identified, so it was left as it is and Code Hangar didn't try again. Code Hangar put nothing into it, and the copy in the recovery folder is unchanged.",
                path.display()
            ),
        ));
    }
    let contents = if nothing_put_in {
        "Code Hangar put nothing into it"
    } else {
        "Anything in it was left as it is"
    };
    for (path, stamp) in log.created.iter().rev() {
        if let Err(removal) = remove_created_empty_folder(path, stamp) {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error}; Code Hangar couldn't remove the folder it had just created at {} ({removal}), so it didn't try again. {contents}, and the copy in the recovery folder is unchanged.",
                    path.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Remove one folder [`guard_directory_chain_recreating`] created, through a
/// handle proved to be that folder, only while it is empty. A folder that is
/// already gone counts as removed. Its permissions are never changed: one
/// that can't be opened for removal stays exactly as it is.
#[cfg(windows)]
fn remove_created_empty_folder(path: &Path, created: &FileStamp) -> io::Result<()> {
    let file = match platform_open_existing_directory_for_delete(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !platform_file_stamp(&file)?.same_object(created) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another folder now has its name; it was left as it is",
        ));
    }
    require_empty_bound_directory(&file, path)?;
    platform_delete_directory_handle(file, path, created)
}

#[cfg(not(windows))]
fn remove_created_empty_folder(_path: &Path, _created: &FileStamp) -> io::Result<()> {
    // Off Windows no record is applied, so no folder is ever logged here.
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "folder records are only applied on Windows",
    ))
}

fn directory_chain_components(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut components = Vec::new();
    let mut cursor = path;
    loop {
        if !cursor.as_os_str().is_empty() {
            components.push(cursor.to_path_buf());
        }
        match cursor.parent() {
            Some(parent) if parent != cursor && !parent.as_os_str().is_empty() => cursor = parent,
            _ => break,
        }
    }
    components.reverse();
    if components.len() > 256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mutation path exceeds the bounded ancestor depth",
        ));
    }
    Ok(components)
}

/// Open (and with `create`, make) every directory of `path` from the volume
/// root down, keeping each handle. A missing directory that `recorded` names
/// is one a move removed: it is created with its recorded security
/// descriptor, case-sensitivity flag and attributes, all proved before the
/// next component (and so before any child) is created. A directory that
/// already exists is never changed.
///
/// A record is checked again before it is applied
/// ([`DirectoryMetadata::still_usable`]); one that would not work now is not
/// applied and the folder is created as before. `log` keeps what the walk did
/// with records and every folder it created from the first recorded one down
/// (those below it are created through their parent handle too, so their
/// identity is known), so a caller can remove exactly those again.
#[cfg(windows)]
fn guard_directory_chain_recreating(
    path: &Path,
    create: bool,
    required_volume: Option<&str>,
    recorded: &RecordedDirectories,
    log: &mut RecreateLog,
) -> io::Result<DirectoryGuard> {
    let components = directory_chain_components(path)?;

    let mut handles = Vec::with_capacity(components.len());
    let mut volume_id = None;
    let mut last_stamp = None;
    for component in components {
        let handle = match platform_open_directory(&component) {
            Ok(handle) => handle,
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                let record = recorded.get(&component).filter(|metadata| {
                    let usable = record_still_usable(metadata);
                    if !usable {
                        log.refused.push(component.clone());
                    }
                    usable
                });
                match record {
                    Some(metadata) => {
                        log.used_record = true;
                        if log.applied_at.is_none() {
                            log.applied_at = Some(component.clone());
                        }
                        // Created relative to the parent handle already held
                        // above, so the new folder is a child of exactly the
                        // folder the chain proved.
                        let parent = handles.last().ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::NotFound,
                                "a recorded folder has no guarded parent folder",
                            )
                        })?;
                        match platform_create_recorded_directory(parent, &component, metadata, log)
                        {
                            Ok(created) => {
                                // Logged before anything else can fail, so a
                                // failure from here on can remove it again.
                                log.created.push((component.clone(), created.clone()));
                                let handle = platform_open_directory(&component)?;
                                if !platform_file_stamp(&handle)?.same_object(&created) {
                                    return Err(io::Error::new(
                                        io::ErrorKind::PermissionDenied,
                                        format!(
                                            "the folder Code Hangar recreated at {} was replaced before it could be used",
                                            component.display()
                                        ),
                                    ));
                                }
                                handle
                            }
                            // Someone else made it meanwhile: it is not ours to change.
                            Err(create_error)
                                if create_error.kind() == io::ErrorKind::AlreadyExists =>
                            {
                                platform_open_directory(&component)?
                            }
                            Err(create_error) => return Err(create_error),
                        }
                    }
                    None if log.created.is_empty() => {
                        // Exactly as before records existed.
                        match platform_create_directory(&component) {
                            Ok(()) => {}
                            Err(create_error)
                                if create_error.kind() == io::ErrorKind::AlreadyExists => {}
                            Err(create_error) => return Err(create_error),
                        }
                        platform_open_directory(&component)?
                    }
                    None => {
                        // Below a folder this walk created from a record:
                        // created the same way (inheriting, no descriptor),
                        // but through the parent handle and its creating
                        // handle, so its identity is logged and a failure
                        // can remove it again with the recorded one above.
                        let parent = handles.last().ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::NotFound,
                                "a new folder has no guarded parent folder",
                            )
                        })?;
                        match platform_create_directory_relative(
                            parent,
                            &component,
                            std::ptr::null_mut(),
                        ) {
                            Ok(created) => {
                                let stamp = platform_file_stamp(&created).inspect_err(|_| {
                                    log.unidentified = Some(component.clone());
                                })?;
                                // It takes its permissions from the recorded
                                // folder above, which may not let this user
                                // remove it again if the restore fails. Then
                                // it is removed right now, through the
                                // creating handle (which holds DELETE), and
                                // this attempt fails, so the restore is made
                                // once more with plain folders; its
                                // permissions are never changed to make it
                                // removable.
                                if !crate::object_security::created_folder_removable(
                                    &created, parent,
                                ) {
                                    let left = match platform_delete_directory_handle(
                                        created, &component, &stamp,
                                    ) {
                                        Ok(()) => "it was removed again".to_string(),
                                        Err(removal) => {
                                            log.created.push((component.clone(), stamp.clone()));
                                            format!("it couldn't be removed again ({removal})")
                                        }
                                    };
                                    return Err(io::Error::new(
                                        io::ErrorKind::PermissionDenied,
                                        format!(
                                            "the folder Code Hangar created at {} below a folder recreated from its record wouldn't let Code Hangar remove it again; {left}",
                                            component.display()
                                        ),
                                    ));
                                }
                                // The creating handle holds DELETE; it is
                                // closed before the chain's own open.
                                drop(created);
                                log.created.push((component.clone(), stamp.clone()));
                                let handle = platform_open_directory(&component)?;
                                if !platform_file_stamp(&handle)?.same_object(&stamp) {
                                    return Err(io::Error::new(
                                        io::ErrorKind::PermissionDenied,
                                        format!(
                                            "the folder Code Hangar created at {} was replaced before it could be used",
                                            component.display()
                                        ),
                                    ));
                                }
                                handle
                            }
                            Err(create_error)
                                if create_error.kind() == io::ErrorKind::AlreadyExists =>
                            {
                                platform_open_directory(&component)?
                            }
                            Err(create_error) => return Err(create_error),
                        }
                    }
                }
            }
            Err(error) => return Err(error),
        };
        let stamp = platform_file_stamp(&handle)?;
        if required_volume.is_some_and(|required| required != stamp.volume_id.as_str()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cross-volume quarantine/restore is disabled until metadata-complete backup exists",
            ));
        }
        if let Some(expected_volume) = &volume_id {
            if expected_volume != &stamp.volume_id {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "mutation ancestor chain crosses a mount or redirected volume",
                ));
            }
        } else {
            volume_id = Some(stamp.volume_id.clone());
        }
        last_stamp = Some(stamp);
        handles.push(handle);
    }
    Ok(DirectoryGuard {
        stamp: last_stamp.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "empty mutation ancestor chain")
        })?,
        handles,
    })
}

#[cfg(windows)]
fn platform_create_directory(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

    let wide = wide_path(path);
    let created = unsafe { CreateDirectoryW(wide.as_ptr(), std::ptr::null()) };
    if created == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Create a directory a move removed, as the move recorded it, and return the
/// identity of the directory it created.
///
/// The directory is created WITH its recorded security descriptor (never first
/// with what the parent passes down), so there is no moment in which it is
/// reachable with broader permissions. Then, through one handle on the new,
/// still-empty directory, the case-sensitivity flag is set, the exact
/// permission list and its protected flag are proved (and written again when
/// Windows merged inherited entries into it), and the attributes are given
/// back. Anything that can't be made as recorded removes the new empty
/// directory again through that same handle and fails: a restore never puts
/// files into a folder half-made from a record. (The caller then removes the
/// other folders it made and puts the file back into plain folders, with a
/// warning; a folder that can't be removed is logged so nothing is retried.)
/// `AlreadyExists` passes through unchanged, so the caller treats a folder
/// someone else just made as it always has.
///
/// The folder is created and opened in ONE call (NtCreateFile with
/// FILE_CREATE, relative to the already-guarded `parent` handle), so the
/// handle every step below uses is the folder this call created: there is no
/// moment between creating it and opening it in which another process could
/// swap a different folder or a link in under the same name. The handle
/// refuses delete sharing, so the folder can't be renamed or replaced while it
/// is being made right; it is still proved to be a plain directory and empty
/// before anything is changed.
#[cfg(windows)]
fn platform_create_recorded_directory(
    parent: &File,
    path: &Path,
    recorded: &DirectoryMetadata,
    log: &mut RecreateLog,
) -> io::Result<FileStamp> {
    let file = crate::object_security::with_create_security(&recorded.security, |attributes| {
        let descriptor = if attributes.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: a non-null pointer from with_create_security points at a
            // live SECURITY_ATTRIBUTES for the duration of this call.
            unsafe { (*attributes).lpSecurityDescriptor }
        };
        platform_create_directory_relative(parent, path, descriptor)
    })?;
    race_hook(RacePoint::AfterRecordedDirectoryCreated, path);
    let stamp = match platform_file_stamp(&file) {
        Ok(stamp) => stamp,
        Err(error) => {
            // A folder this call made but can't identify can't be removed
            // safely; the caller must not retry into it either.
            log.unidentified = Some(path.to_path_buf());
            return Err(error);
        }
    };
    let made_right = (|| {
        validate_windows_handle(&file, true, false)?;
        // Brand new, so empty, unless someone put something into it already;
        // the case flag can only be set on an empty folder anyway, and
        // nothing that someone else put there is given these permissions.
        require_empty_bound_directory(&file, path)?;
        if let Some(case_sensitive) = recorded.case_sensitive {
            crate::object_security::ensure_case_sensitive(&file, case_sensitive)?;
        }
        crate::object_security::ensure_dacl(&file, &recorded.security)?;
        // The record was checked to give this user DELETE; proved again on
        // the list the folder actually got, so a failure after this can
        // always remove it without changing its permissions.
        if !crate::object_security::created_folder_removable(&file, parent) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "its permissions wouldn't let Code Hangar remove it again",
            ));
        }
        if let Some(attributes) = recorded.attributes {
            crate::object_security::ensure_attributes(&file, attributes)?;
        }
        Ok::<(), io::Error>(())
    })();
    match made_right {
        Ok(()) => Ok(stamp),
        Err(error) => {
            let removed = platform_delete_directory_handle(file, path, &stamp);
            let left = match removed {
                Ok(()) => "Code Hangar removed that new empty folder again".to_string(),
                Err(removal) => {
                    // Logged, so the caller tries to remove it once more and,
                    // when it still can't, never retries into it.
                    log.created.push((path.to_path_buf(), stamp.clone()));
                    format!("the new empty folder stays there ({removal}); nothing was put into it")
                }
            };
            Err(io::Error::other(format!(
                "Code Hangar couldn't recreate the folder {} with the permissions, case setting and attributes it had before the move ({error}), so it didn't restore into it; {left}. The copy in the recovery folder is unchanged.",
                path.display()
            )))
        }
    }
}

/// Create the directory `path` as a child of the open directory `parent`
/// (which must be `path`'s parent) and return the creating handle: one
/// NtCreateFile with FILE_CREATE, so it fails with `AlreadyExists` rather than
/// open anything that is already there, never follows a link
/// (FILE_OPEN_REPARSE_POINT), and the handle is the object it created.
///
/// The handle holds what the steps after creation need (list, traverse,
/// read/write attributes, read/write the permission list, delete) and shares
/// read and write but not delete. `descriptor` is the security descriptor to
/// create it with, or null to inherit from `parent`.
#[cfg(windows)]
fn platform_create_directory_relative(
    parent: &File,
    path: &Path,
    descriptor: *mut core::ffi::c_void,
) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};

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

    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const FILE_TRAVERSE: u32 = 0x0020;
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    const DELETE: u32 = 0x0001_0000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_CREATE: u32 = 2;
    const FILE_CREATED: usize = 2;
    const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
    const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const OBJ_CASE_INSENSITIVE: u32 = 0x40;

    // One plain name: no separator, stream, NUL, "." or "..".
    let leaf = path
        .file_name()
        .filter(|leaf| {
            let units: Vec<u16> = leaf.encode_wide().collect();
            !units.is_empty()
                && units != [0x2e]
                && units != [0x2e, 0x2e]
                && !units
                    .iter()
                    .any(|unit| matches!(*unit, 0 | 0x2f | 0x3a | 0x5c))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "a recorded folder is not one plain folder name",
            )
        })?;
    let mut wide: Vec<u16> = leaf.encode_wide().collect();
    let byte_len = wide
        .len()
        .checked_mul(2)
        .and_then(|length| u16::try_from(length).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "folder name too long"))?;
    let mut name = UnicodeString {
        length: byte_len,
        maximum_length: byte_len,
        buffer: wide.as_mut_ptr(),
    };
    let mut attributes = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: parent.as_raw_handle() as HANDLE,
        object_name: &mut name,
        attributes: OBJ_CASE_INSENSITIVE,
        security_descriptor: descriptor,
        security_quality_of_service: std::ptr::null_mut(),
    };
    let mut io_status = IoStatusBlock {
        status: 0,
        information: 0,
    };
    let mut handle: HANDLE = std::ptr::null_mut();
    // SAFETY: every pointer is to a live local (or the caller's descriptor,
    // live for this call); `parent` is an open directory handle.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_LIST_DIRECTORY
                | FILE_TRAVERSE
                | FILE_READ_ATTRIBUTES
                | FILE_WRITE_ATTRIBUTES
                | DELETE
                | READ_CONTROL
                | WRITE_DAC
                | SYNCHRONIZE,
            &mut attributes,
            &mut io_status,
            std::ptr::null(),
            FILE_ATTRIBUTE_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_CREATE,
            FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 || handle.is_null() || handle == INVALID_HANDLE_VALUE {
        if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
            // SAFETY: a handle NtCreateFile returned, closed once.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
        }
        // SAFETY: a pure status-code translation.
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: a fresh handle owned by nothing else.
    let file = unsafe { File::from_raw_handle(handle as _) };
    if io_status.information != FILE_CREATED {
        // FILE_CREATE never opens an existing object; anything else is not
        // the folder this call made, so it is left exactly as it is.
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the folder Code Hangar created at {} could not be proved to be the new one",
                path.display()
            ),
        ));
    }
    Ok(file)
}

/// [`DirectoryMetadata::still_usable`], which tests can skip to stand in for
/// a record that stopped working after it was checked.
#[cfg(windows)]
fn record_still_usable(metadata: &DirectoryMetadata) -> bool {
    #[cfg(test)]
    if TEST_FAULT.with(|slot| slot.get()) == Some(FaultPoint::RecordRecheckSkipped) {
        return true;
    }
    metadata.still_usable()
}

#[cfg(not(windows))]
fn guard_directory_chain_recreating(
    path: &Path,
    create: bool,
    required_volume: Option<&str>,
    _recorded: &RecordedDirectories,
    _log: &mut RecreateLog,
) -> io::Result<DirectoryGuard> {
    guard_directory_chain_portable(path, create, required_volume)
}

#[cfg(not(windows))]
fn guard_directory_chain_portable(
    path: &Path,
    create: bool,
    required_volume: Option<&str>,
) -> io::Result<DirectoryGuard> {
    // Prove the nearest existing ancestor is on the source volume before
    // create_dir_all can create a destination component. This is the portable
    // fallback for the Windows handle-chain implementation above.
    if let Some(required) = required_volume {
        let mut existing = path;
        loop {
            match fs::symlink_metadata(existing) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() || !metadata.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "mutation destination ancestor is not a plain directory",
                        ));
                    }
                    if fallback_stamp(&metadata).volume_id != required {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "cross-volume quarantine/restore is disabled until metadata-complete backup exists",
                        ));
                    }
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    existing = existing.parent().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "destination has no existing local ancestor",
                        )
                    })?;
                }
                Err(error) => return Err(error),
            }
        }
    }
    if create {
        fs::create_dir_all(path)?;
    }
    let mut cursor = Some(path);
    while let Some(current) = cursor {
        let metadata = fs::symlink_metadata(current)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "mutation ancestor is not a plain directory",
            ));
        }
        cursor = current
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
    }
    let metadata = fs::metadata(path)?;
    let stamp = fallback_stamp(&metadata);
    Ok(DirectoryGuard { stamp })
}

#[cfg(windows)]
fn platform_open_directory(path: &Path) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    validate_windows_handle(&file, true, false)?;
    Ok(file)
}

#[cfg(windows)]
fn platform_open_existing_directory_for_delete(path: &Path) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, OPEN_EXISTING,
    };

    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | DELETE,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    validate_windows_handle(&file, true, false)?;
    Ok(file)
}

#[cfg(windows)]
fn platform_open_scratch_root(path: &Path) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileStandardInfo, GetFileInformationByHandleEx, FILE_ADD_FILE,
        FILE_ADD_SUBDIRECTORY, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FILE_STANDARD_INFO, OPEN_EXISTING, READ_CONTROL,
    };

    // A lazy final-remove chunk rebinds this same verified-backup directory once
    // per capability and keeps every handle alive until the helper replies.
    // FILE_ADD_* is write access, so FILE_SHARE_READ alone makes the second bind
    // fail with ERROR_SHARING_VIOLATION while the first handle is still held.
    // Source and delete-directory binds stay exclusive; only this scratch root
    // must coexist with sibling binds of the same destination.
    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | READ_CONTROL,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "parent cannot bind writable scratch root: {}",
                io::Error::last_os_error()
            ),
        ));
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    // Attribute/reparse/cloud checks are identical to the legacy directory
    // guard; stream inventory is irrelevant because this root is not archived.
    let mut standard = FILE_STANDARD_INFO::default();
    let standard_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&mut standard as *mut FILE_STANDARD_INFO).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if standard_ok == 0 || !standard.Directory || standard.DeletePending {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch root handle is not a stable directory",
        ));
    }
    validate_windows_archive_root_attributes(&file)?;
    Ok(file)
}

#[cfg(not(windows))]
fn platform_open_scratch_root(path: &Path) -> io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch root is not a plain directory",
        ));
    }
    OpenOptions::new().read(true).open(path)
}

#[cfg(windows)]
fn validate_windows_archive_root_attributes(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_TAG_INFO,
    };
    let mut attributes = FILE_ATTRIBUTE_TAG_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as _,
            FileAttributeTagInfo,
            (&mut attributes as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0
        || !windows_handle_attributes_are_local(attributes.FileAttributes, attributes.ReparseTag)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "scratch root is reparse, offline, recall-on-access, cloud-backed, or ambiguous",
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn platform_open_existing_directory_for_delete(path: &Path) -> io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation cleanup target is not a plain directory",
        ));
    }
    OpenOptions::new().read(true).open(path)
}

#[cfg(windows)]
fn platform_open_existing_file(path: &Path, delete_access: bool) -> io::Result<File> {
    platform_open_existing_file_with(
        path,
        FileOpenMode {
            delete_access,
            exclusive: false,
            allow_named_streams: false,
            allow_download_mark: false,
        },
    )
}

/// [`platform_open_existing_file`] for an in-app text save: read-only, and a
/// file whose only named stream is one download mark is accepted.
#[cfg(windows)]
fn platform_open_existing_file_for_text_edit(path: &Path) -> io::Result<File> {
    platform_open_existing_file_with(path, FileOpenMode::TEXT_EDIT_READ)
}

#[cfg(not(windows))]
fn platform_open_existing_file_for_text_edit(path: &Path) -> io::Result<File> {
    platform_open_existing_file(path, false)
}

/// [`platform_open_existing_file`] that also accepts one download mark and no
/// other named stream (backups, moves, restores and recovery proofs).
#[cfg(windows)]
fn platform_open_existing_file_allowing_download_mark(
    path: &Path,
    delete_access: bool,
) -> io::Result<File> {
    platform_open_existing_file_with(
        path,
        FileOpenMode {
            delete_access,
            exclusive: false,
            allow_named_streams: false,
            allow_download_mark: true,
        },
    )
}

#[cfg(not(windows))]
fn platform_open_existing_file_allowing_download_mark(
    path: &Path,
    delete_access: bool,
) -> io::Result<File> {
    platform_open_existing_file(path, delete_access)
}

/// How `platform_open_existing_file_with` binds a plain file. Every mode is
/// no-follow and no-recall and refuses directories, links, cloud placeholders
/// and delete-pending files.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileOpenMode {
    /// Add DELETE access (needed to rename or dispose through the handle).
    delete_access: bool,
    /// Share mode 0 instead of FILE_SHARE_READ: no other handle may use the
    /// unnamed stream while this one is open, and opening fails with a sharing
    /// violation while another one is.
    exclusive: bool,
    /// Accept named data streams next to the one unnamed stream. The legacy
    /// primitives keep refusing them.
    allow_named_streams: bool,
    /// Without `allow_named_streams`: also accept one download mark
    /// (`Zone.Identifier`, at most [`DOWNLOAD_MARK_MAX_BYTES`]) and nothing else.
    allow_download_mark: bool,
}

#[cfg(windows)]
impl FileOpenMode {
    /// Review & clean delete check: read-only, named streams reported.
    const REVIEW_READ: Self = Self {
        delete_access: false,
        exclusive: false,
        allow_named_streams: true,
        allow_download_mark: false,
    };
    /// Review & clean delete: the exact handle the file is disposed through.
    const EXCLUSIVE_DELETE: Self = Self {
        delete_access: true,
        exclusive: true,
        allow_named_streams: true,
        allow_download_mark: false,
    };
    /// Recycle Bin safety name renamed back to its original path.
    const RENAME_BACK: Self = Self {
        delete_access: true,
        exclusive: false,
        allow_named_streams: true,
        allow_download_mark: false,
    };
    /// In-app text save (and its previous-version copy): read-only, the
    /// unnamed stream plus at most one download mark.
    const TEXT_EDIT_READ: Self = Self {
        delete_access: false,
        exclusive: false,
        allow_named_streams: false,
        allow_download_mark: true,
    };
}

#[cfg(windows)]
fn platform_open_existing_file_with(path: &Path, mode: FileOpenMode) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, OPEN_EXISTING,
    };

    let wide = wide_path(path);
    let access = GENERIC_READ | if mode.delete_access { DELETE } else { 0 };
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            if mode.exclusive { 0 } else { FILE_SHARE_READ },
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    if mode.allow_named_streams {
        validate_windows_handle_kind(&file, false, false)?;
        validate_windows_named_stream_profile(&file)?;
    } else if mode.allow_download_mark {
        validate_windows_handle_kind(&file, false, false)?;
        validate_windows_read_stream_profile(&file)?;
    } else {
        validate_windows_handle(&file, false, false)?;
    }
    Ok(file)
}

/// The text-save read profile: the unnamed stream alone, or with one download
/// mark. Any other named stream fails closed with the same wording as the
/// strict profile, so the save presenter maps both alike.
#[cfg(windows)]
fn validate_windows_read_stream_profile(file: &File) -> io::Result<()> {
    let inventory = platform_archive_stream_inventory(file)?;
    if inventory.matches_read_profile(false, true) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "mutation refuses file stream inventory ({} entries, {} exact default streams, named/non-default={})",
                inventory.count, inventory.default_data_count, inventory.has_non_default
            ),
        ))
    }
}

#[cfg(not(windows))]
fn platform_open_existing_file(path: &Path, _delete_access: bool) -> io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation source is not a plain file",
        ));
    }
    OpenOptions::new().read(true).open(path)
}

#[cfg(windows)]
fn platform_open_archive_object(
    path: &Path,
    delete_access: bool,
    exclusive: bool,
) -> io::Result<(File, bool)> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileAttributeTagInfo, FileStandardInfo, GetFileInformationByHandleEx, DELETE,
        FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_STANDARD_INFO, OPEN_EXISTING,
        READ_CONTROL,
    };

    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | READ_CONTROL | if delete_access { DELETE } else { 0 },
            if exclusive { 0 } else { FILE_SHARE_READ },
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    let mut attributes = FILE_ATTRIBUTE_TAG_INFO::default();
    let attributes_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileAttributeTagInfo,
            (&mut attributes as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if attributes_ok == 0
        || !windows_handle_attributes_are_local(attributes.FileAttributes, attributes.ReparseTag)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "archive proof refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles",
        ));
    }
    let mut standard = FILE_STANDARD_INFO::default();
    let standard_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&mut standard as *mut FILE_STANDARD_INFO).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if standard_ok == 0 || standard.DeletePending {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "archive proof cannot establish object type or object is delete-pending",
        ));
    }
    Ok((file, standard.Directory))
}

#[cfg(not(windows))]
fn platform_open_archive_object(
    path: &Path,
    _delete_access: bool,
    _exclusive: bool,
) -> io::Result<(File, bool)> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !(metadata.is_file() || metadata.is_dir()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "archive proof source is not a plain file or directory",
        ));
    }
    Ok((OpenOptions::new().read(true).open(path)?, metadata.is_dir()))
}

#[derive(Debug)]
struct ObjectStreamInventory {
    logical_bytes: u64,
    count: u32,
    default_data_count: u32,
    has_non_default: bool,
    /// Named streams exactly `:Zone.Identifier:$DATA` (any case) of at most
    /// [`DOWNLOAD_MARK_MAX_BYTES`].
    download_mark_count: u32,
}

/// The most a download mark may hold and still count as one. Windows writes a
/// few hundred bytes; anything larger is treated as other hidden data.
pub const DOWNLOAD_MARK_MAX_BYTES: u64 = 64 * 1024;

impl ObjectStreamInventory {
    fn matches_final_profile(&self, directory: bool) -> bool {
        if directory {
            // A plain directory has no FileStreamInfo entries. Any entry is a
            // named stream or another unsupported stream kind.
            self.count == 0
        } else {
            // A plain file must enumerate exactly the unnamed data stream.
            // ERROR_HANDLE_EOF for a file is deliberately not accepted.
            self.count == 1 && self.default_data_count == 1 && !self.has_non_default
        }
    }

    /// A file whose only stream besides the unnamed one is one download mark
    /// (`Zone.Identifier`, at most [`DOWNLOAD_MARK_MAX_BYTES`]). Directories
    /// and every other named stream stay refused.
    fn matches_download_mark_profile(&self, directory: bool) -> bool {
        !directory
            && self.count == 2
            && self.default_data_count == 1
            && self.download_mark_count == 1
    }

    /// The read profile of an in-app text save: the final profile, or a file
    /// whose only other stream is one download mark. Directories and every
    /// other named stream stay refused.
    fn matches_read_profile(&self, directory: bool, allow_download_mark: bool) -> bool {
        self.matches_final_profile(directory)
            || (allow_download_mark && self.matches_download_mark_profile(directory))
    }
}

#[cfg(windows)]
fn require_empty_bound_directory(file: &File, _path: &Path) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_HANDLE_EOF, ERROR_NO_MORE_FILES};
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, GetFileInformationByHandleEx,
        FILE_ID_BOTH_DIR_INFO,
    };

    // Enumerate through the already-bound share-zero target. Reopening the path
    // here would both self-conflict and reintroduce a pathname TOCTOU window.
    const BUFFER_BYTES: usize = 64 * 1024;
    const MAX_PAGES: usize = 64;
    let handle = file.as_raw_handle() as _;
    let mut restart = true;
    for _ in 0..MAX_PAGES {
        let words = BUFFER_BYTES.div_ceil(std::mem::size_of::<usize>());
        let mut storage = vec![0usize; words];
        let class = if restart {
            FileIdBothDirectoryRestartInfo
        } else {
            FileIdBothDirectoryInfo
        };
        restart = false;
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                class,
                storage.as_mut_ptr().cast(),
                (words * std::mem::size_of::<usize>()) as u32,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if matches!(
                error.raw_os_error().map(|code| code as u32),
                Some(ERROR_NO_MORE_FILES) | Some(ERROR_HANDLE_EOF)
            ) {
                return Ok(());
            }
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("cannot enumerate the bound final directory handle: {error}"),
            ));
        }

        let buffer_len = storage.len() * std::mem::size_of::<usize>();
        let base = storage.as_ptr().cast::<u8>();
        let header_len = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
        let mut offset = 0usize;
        loop {
            if offset
                .checked_add(header_len)
                .is_none_or(|end| end > buffer_len)
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "bound directory enumeration buffer is ambiguous",
                ));
            }
            let info = unsafe { &*(base.add(offset).cast::<FILE_ID_BOTH_DIR_INFO>()) };
            let name_bytes = info.FileNameLength as usize;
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
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "bound directory enumeration entry is ambiguous",
                ));
            }
            let name = unsafe {
                std::slice::from_raw_parts(
                    base.add(offset + header_len).cast::<u16>(),
                    name_bytes / std::mem::size_of::<u16>(),
                )
            };
            let name = String::from_utf16(name).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "bound directory child name is not valid UTF-16",
                )
            })?;
            if name != "." && name != ".." {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("final directory contains an unknown or undisposed child {name:?}"),
                ));
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            if !(info.NextEntryOffset as usize).is_multiple_of(std::mem::align_of::<usize>()) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "bound directory enumeration chain is misaligned",
                ));
            }
            offset = offset
                .checked_add(info.NextEntryOffset as usize)
                .ok_or_else(|| io::Error::other("bound directory offset overflow"))?;
        }
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "bound directory emptiness exceeded the bounded enumeration page count",
    ))
}

#[cfg(not(windows))]
fn require_empty_bound_directory(_file: &File, path: &Path) -> io::Result<()> {
    match std::fs::read_dir(path)?.next() {
        None => Ok(()),
        Some(Ok(entry)) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("final directory contains child {:?}", entry.file_name()),
        )),
        Some(Err(error)) => Err(error),
    }
}

#[cfg(windows)]
fn platform_archive_stream_inventory(file: &File) -> io::Result<ObjectStreamInventory> {
    let mut total = 0u64;
    let mut count = 0u32;
    let mut default_data_count = 0u32;
    let mut has_non_default = false;
    let mut download_mark_count = 0u32;
    for entry in platform_stream_entries(file)? {
        if entry.raw_name == "::$DATA" {
            default_data_count = default_data_count
                .checked_add(1)
                .ok_or_else(|| io::Error::other("archive-source default stream count overflow"))?;
        } else {
            has_non_default = true;
            if entry.bytes <= DOWNLOAD_MARK_MAX_BYTES
                && named_data_stream_name(&entry.raw_name).is_some_and(is_download_mark_stream)
            {
                download_mark_count = download_mark_count.saturating_add(1);
            }
        }
        total = total
            .checked_add(entry.bytes)
            .ok_or_else(|| io::Error::other("archive-source stream size overflow"))?;
        count = count
            .checked_add(1)
            .ok_or_else(|| io::Error::other("archive-source stream count overflow"))?;
    }
    Ok(ObjectStreamInventory {
        logical_bytes: total,
        count,
        default_data_count,
        has_non_default,
        download_mark_count,
    })
}

/// One `FileStreamInfo` entry read from an exact handle.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct StreamEntry {
    /// As Windows reports it: `::$DATA` for the unnamed stream,
    /// `:name:$DATA` for a named data stream.
    raw_name: String,
    bytes: u64,
}

/// Every stream of the exact handle, in the order Windows reports them. A
/// handle with no stream entries (a plain directory) yields an empty list.
/// More than 4096 entries, a malformed buffer or an undecodable name fail
/// closed.
#[cfg(windows)]
fn platform_stream_entries(file: &File) -> io::Result<Vec<StreamEntry>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileStreamInfo, GetFileInformationByHandleEx, FILE_STREAM_INFO,
    };

    const INITIAL_BYTES: usize = 4 * 1024;
    const MAX_BYTES: usize = 1024 * 1024;
    let handle = file.as_raw_handle() as _;
    let mut buffer_bytes = INITIAL_BYTES;
    let storage = loop {
        let words = buffer_bytes.div_ceil(std::mem::size_of::<usize>());
        let mut storage = vec![0usize; words];
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileStreamInfo,
                storage.as_mut_ptr().cast(),
                (words * std::mem::size_of::<usize>()) as u32,
            )
        };
        if ok != 0 {
            break storage;
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error().map(|code| code as u32) == Some(ERROR_HANDLE_EOF) {
            return Ok(Vec::new());
        }
        if matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_INSUFFICIENT_BUFFER) | Some(ERROR_MORE_DATA)
        ) && buffer_bytes < MAX_BYTES
        {
            buffer_bytes = (buffer_bytes * 2).min(MAX_BYTES);
            continue;
        }
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("cannot inventory archive-source streams: {error}"),
        ));
    };

    let buffer_len = storage.len() * std::mem::size_of::<usize>();
    let base = storage.as_ptr().cast::<u8>();
    let header_len = std::mem::offset_of!(FILE_STREAM_INFO, StreamName);
    let mut offset = 0usize;
    let mut entries = Vec::new();
    loop {
        if offset
            .checked_add(header_len)
            .is_none_or(|end| end > buffer_len)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "ambiguous archive-source stream enumeration buffer",
            ));
        }
        let info = unsafe { &*(base.add(offset).cast::<FILE_STREAM_INFO>()) };
        let name_bytes = info.StreamNameLength as usize;
        let entry_span = if info.NextEntryOffset == 0 {
            buffer_len - offset
        } else {
            info.NextEntryOffset as usize
        };
        if !name_bytes.is_multiple_of(2)
            || entry_span < header_len
            || name_bytes > entry_span - header_len
            || offset
                .checked_add(entry_span)
                .is_none_or(|end| end > buffer_len)
            || info.StreamSize < 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "ambiguous archive-source stream entry",
            ));
        }
        let name = unsafe {
            std::slice::from_raw_parts(
                base.add(offset + header_len).cast::<u16>(),
                name_bytes / std::mem::size_of::<u16>(),
            )
        };
        let name = String::from_utf16(name).map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "ambiguous archive-source stream name encoding",
            )
        })?;
        entries.push(StreamEntry {
            raw_name: name,
            bytes: info.StreamSize as u64,
        });
        if entries.len() > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "archive-source stream count exceeds the supported bound",
            ));
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        if !(info.NextEntryOffset as usize).is_multiple_of(std::mem::align_of::<usize>()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "archive-source stream chain is misaligned",
            ));
        }
        offset = offset
            .checked_add(info.NextEntryOffset as usize)
            .ok_or_else(|| io::Error::other("archive-source stream offset overflow"))?;
    }
    Ok(entries)
}

#[cfg(not(windows))]
fn platform_archive_stream_inventory(file: &File) -> io::Result<ObjectStreamInventory> {
    let metadata = file.metadata()?;
    let directory = metadata.is_dir();
    Ok(ObjectStreamInventory {
        logical_bytes: metadata.len(),
        count: u32::from(!directory),
        default_data_count: u32::from(!directory),
        has_non_default: false,
        download_mark_count: 0,
    })
}

#[cfg(windows)]
fn create_new_bound_file(
    path: &Path,
    parent: DirectoryGuard,
    delete_on_close: bool,
) -> io::Result<CreatedFile> {
    create_new_bound_file_with(path, parent, delete_on_close, None)
}

/// [`create_new_bound_file`], optionally created WITH a given security
/// descriptor (see `object_security::with_create_security`). With one, the
/// handle also gets WRITE_DAC so the exact permission list can be proved and,
/// if Windows merged inherited entries into it, written again.
#[cfg(windows)]
fn create_new_bound_file_with(
    path: &Path,
    parent: DirectoryGuard,
    delete_on_close: bool,
    security: Option<&crate::object_security::ObjectSecurity>,
) -> io::Result<CreatedFile> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT,
    };
    const WRITE_DAC: u32 = 0x0004_0000;

    race_hook(RacePoint::BeforeDestinationCreate, path);
    let wide = wide_path(path);
    let open = |access: u32, attributes| {
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                access,
                0,
                attributes,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(handle)
        }
    };
    let handle = match security {
        None => open(GENERIC_READ | GENERIC_WRITE | DELETE, std::ptr::null()),
        Some(security) => crate::object_security::with_create_security(security, |attributes| {
            open(
                GENERIC_READ | GENERIC_WRITE | DELETE | WRITE_DAC,
                attributes,
            )
        }),
    };
    let handle = match handle {
        Ok(handle) => handle,
        Err(error) => return Err(map_destination_occupied(path, error)),
    };
    let file = unsafe { File::from_raw_handle(handle as _) };
    if delete_on_close {
        if let Err(error) = platform_arm_delete_on_close(&file) {
            best_effort_delete_created_handle(file, path);
            return Err(error);
        }
    }
    let stamp = match (|| {
        injected_create_fault()?;
        validate_windows_handle(&file, false, delete_on_close)?;
        platform_file_stamp(&file)
    })() {
        Ok(stamp) => stamp,
        Err(error) => {
            best_effort_delete_created_handle(file, path);
            return Err(error);
        }
    };
    Ok(CreatedFile {
        path: path.to_path_buf(),
        file,
        stamp,
        hash: String::new(),
        delete_on_close_armed: delete_on_close,
        _parent: parent,
    })
}

#[cfg(not(windows))]
fn create_new_bound_file(
    path: &Path,
    parent: DirectoryGuard,
    delete_on_close: bool,
) -> io::Result<CreatedFile> {
    race_hook(RacePoint::BeforeDestinationCreate, path);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    let stamp = match (|| {
        injected_create_fault()?;
        platform_file_stamp(&file)
    })() {
        Ok(stamp) => stamp,
        Err(error) => {
            best_effort_delete_created_handle(file, path);
            return Err(error);
        }
    };
    Ok(CreatedFile {
        path: path.to_path_buf(),
        file,
        stamp,
        hash: String::new(),
        // Non-Windows builds never execute object_archive/2 in production. The
        // Drop guard remains best-effort for portable tests.
        delete_on_close_armed: delete_on_close,
        _parent: parent,
    })
}

#[cfg(windows)]
fn validate_windows_handle(
    file: &File,
    expect_directory: bool,
    allow_delete_pending: bool,
) -> io::Result<()> {
    validate_windows_handle_kind(file, expect_directory, allow_delete_pending)?;
    validate_windows_plain_stream_profile(file, expect_directory)?;
    Ok(())
}

/// Attribute, reparse, type and delete-pending checks of
/// `validate_windows_handle`, without its stream profile.
#[cfg(windows)]
fn validate_windows_handle_kind(
    file: &File,
    expect_directory: bool,
    allow_delete_pending: bool,
) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, FileStandardInfo, GetFileInformationByHandleEx,
        FILE_ATTRIBUTE_TAG_INFO, FILE_STANDARD_INFO,
    };

    let handle = file.as_raw_handle() as _;
    let mut attributes = FILE_ATTRIBUTE_TAG_INFO::default();
    let attribute_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileAttributeTagInfo,
            &mut attributes as *mut FILE_ATTRIBUTE_TAG_INFO as *mut _,
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if attribute_ok == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "cannot prove mutation handle attributes: {}",
                io::Error::last_os_error()
            ),
        ));
    }
    if !windows_handle_attributes_are_local(attributes.FileAttributes, attributes.ReparseTag) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles",
        ));
    }

    let mut standard = FILE_STANDARD_INFO::default();
    let standard_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            &mut standard as *mut FILE_STANDARD_INFO as *mut _,
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if standard_ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if (!allow_delete_pending && standard.DeletePending) || standard.Directory != expect_directory {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation handle has the wrong type or is delete-pending",
        ));
    }
    Ok(())
}

/// A file with exactly one unnamed data stream and any number of named data
/// streams (`:name:$DATA`). Anything else fails closed.
#[cfg(windows)]
fn validate_windows_named_stream_profile(file: &File) -> io::Result<()> {
    let entries = platform_stream_entries(file)?;
    let unnamed = entries
        .iter()
        .filter(|entry| entry.raw_name == "::$DATA")
        .count();
    let unknown = entries
        .iter()
        .filter(|entry| entry.raw_name != "::$DATA")
        .any(|entry| named_data_stream_name(&entry.raw_name).is_none());
    if unnamed == 1 && !unknown {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "mutation refuses file stream inventory ({} entries, {unnamed} unnamed data streams, unknown kinds={unknown})",
                entries.len()
            ),
        ))
    }
}

/// Bind the one download mark of `file` (already proved to be its only named
/// stream): open it by name under the bound ancestors with a share mode that
/// admits no writer, require it to resolve to the same FileId as `file`, and
/// hash its bytes. A final share-zero target keeps the handle until it closes;
/// every other proof drops it after reading.
///
/// NTFS refuses a stream open that does not share DELETE while another handle
/// of the same file holds DELETE access (measured on Windows 11 26200), so the
/// mark's share mode must admit DELETE to coexist with the target's own DELETE
/// access. A DELETE-only opener can never change the mark's bytes: it can at
/// most remove or rename the stream, which leaves nothing that the archive does
/// not already hold, and a rename before the post-arm proof fails the profile.
#[cfg(windows)]
fn platform_bind_download_mark(
    file: &File,
    path: &Path,
    keep_handle: bool,
) -> io::Result<HeldDownloadMark> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, OPEN_EXISTING,
    };

    let stream = platform_stream_entries(file)?
        .into_iter()
        .find_map(|entry| {
            named_data_stream_name(&entry.raw_name)
                .filter(|name| is_download_mark_stream(name))
                .map(str::to_string)
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the held object's download mark disappeared while it was bound",
            )
        })?;
    let mut stream_path = path.as_os_str().to_os_string();
    stream_path.push(":");
    stream_path.push(&stream);
    let wide = wide_path(Path::new(&stream_path));
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mark = unsafe { File::from_raw_handle(handle as _) };
    if !platform_file_stamp(&mark)?.same_object(&platform_file_stamp(file)?) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the download mark stream does not belong to the bound object",
        ));
    }
    let blake3 = hash_download_mark(&mark)?;
    Ok(HeldDownloadMark {
        blake3,
        handle: keep_handle.then_some(mark),
    })
}

#[cfg(not(windows))]
fn platform_bind_download_mark(
    _file: &File,
    _path: &Path,
    _keep_handle: bool,
) -> io::Result<HeldDownloadMark> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "download marks exist only on Windows",
    ))
}

/// Digest of a download mark's bytes, read from the start of its own stream
/// handle. A mark larger than [`DOWNLOAD_MARK_MAX_BYTES`] fails closed.
#[cfg(windows)]
fn hash_download_mark(mark: &File) -> io::Result<String> {
    use std::io::Read;

    let mut reader = mark;
    reader.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    let read = Read::take(mark, DOWNLOAD_MARK_MAX_BYTES + 1).read_to_end(&mut bytes);
    let _ = reader.seek(SeekFrom::Start(0));
    read?;
    if bytes.len() as u64 > DOWNLOAD_MARK_MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the download mark is larger than a download mark can be",
        ));
    }
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// `name` for a `:name:$DATA` entry; `None` for the unnamed stream or any
/// other entry kind.
#[cfg(windows)]
fn named_data_stream_name(raw_name: &str) -> Option<&str> {
    let name = raw_name.strip_prefix(':')?.strip_suffix(":$DATA")?;
    (!name.is_empty() && !name.contains(':')).then_some(name)
}

#[cfg(windows)]
fn validate_windows_plain_stream_profile(file: &File, directory: bool) -> io::Result<()> {
    let inventory = platform_archive_stream_inventory(file)?;
    if inventory.matches_final_profile(directory) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            if directory {
                format!(
                    "mutation refuses directory stream inventory ({} FileStreamInfo entries; expected zero)",
                    inventory.count
                )
            } else {
                format!(
                    "mutation refuses file stream inventory ({} entries, {} exact default streams, named/non-default={})",
                    inventory.count, inventory.default_data_count, inventory.has_non_default
                )
            },
        ))
    }
}

#[cfg(windows)]
fn windows_handle_attributes_are_local(attributes: u32, reparse_tag: u32) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
    };

    let unsafe_attributes = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    reparse_tag == 0 && attributes & unsafe_attributes == 0
}

#[cfg(windows)]
pub(crate) fn platform_file_stamp(file: &File) -> io::Result<FileStamp> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileStandardInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_STANDARD_INFO,
    };

    let handle = file.as_raw_handle() as _;
    // Use the same volume/file-index representation as hangar-fs and the DB:
    // decimal volume serial + decimal 64-bit file index. This lets an identity
    // reviewed during planning be compared directly with the mutation handle.
    let mut id = BY_HANDLE_FILE_INFORMATION::default();
    let id_ok = unsafe { GetFileInformationByHandle(handle, &mut id) };
    if id_ok == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "cannot prove mutation file identity: {}",
                io::Error::last_os_error()
            ),
        ));
    }
    let file_index = ((id.nFileIndexHigh as u64) << 32) | id.nFileIndexLow as u64;
    let mut standard = FILE_STANDARD_INFO::default();
    let standard_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            &mut standard as *mut FILE_STANDARD_INFO as *mut _,
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if standard_ok == 0 || standard.EndOfFile < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileStamp {
        volume_id: id.dwVolumeSerialNumber.to_string(),
        file_id: file_index.to_string(),
        bytes: standard.EndOfFile as u64,
        modified_unix_seconds: filetime_to_unix_seconds(
            id.ftLastWriteTime.dwHighDateTime,
            id.ftLastWriteTime.dwLowDateTime,
        ),
    })
}

#[cfg(windows)]
fn platform_file_modified_100ns(file: &File) -> io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut information) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(((information.ftLastWriteTime.dwHighDateTime as u64) << 32)
        | information.ftLastWriteTime.dwLowDateTime as u64)
}

#[cfg(windows)]
fn filetime_to_unix_seconds(high: u32, low: u32) -> Option<i64> {
    const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;
    let ticks = ((high as u64) << 32) | low as u64;
    ticks
        .checked_sub(WINDOWS_TO_UNIX_EPOCH_100NS)
        .and_then(|ticks| i64::try_from(ticks / 10_000_000).ok())
}

#[cfg(not(windows))]
pub(crate) fn platform_file_stamp(file: &File) -> io::Result<FileStamp> {
    Ok(fallback_stamp(&file.metadata()?))
}

#[cfg(all(unix, not(windows)))]
fn fallback_stamp(metadata: &fs::Metadata) -> FileStamp {
    use std::os::unix::fs::MetadataExt;
    FileStamp {
        volume_id: metadata.dev().to_string(),
        file_id: metadata.ino().to_string(),
        bytes: metadata.len(),
        modified_unix_seconds: metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|duration| i64::try_from(duration.as_secs()).ok()),
    }
}

#[cfg(not(any(unix, windows)))]
fn fallback_stamp(metadata: &fs::Metadata) -> FileStamp {
    FileStamp {
        volume_id: "fallback".to_string(),
        file_id: format!("{}", metadata.len()),
        bytes: metadata.len(),
        modified_unix_seconds: metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|duration| i64::try_from(duration.as_secs()).ok()),
    }
}

#[cfg(windows)]
pub(crate) fn platform_rename_handle_no_replace(
    file: &File,
    _source: &Path,
    destination: &Path,
    parent: &DirectoryGuard,
) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, FileRenameInfoEx, SetFileInformationByHandle, FILE_RENAME_INFO,
    };

    // SetFileInformationByHandle accepts an absolute DOS destination when
    // RootDirectory is NULL. The separately held destination-parent handle is
    // still the ancestor proof/anti-replacement lock; using the absolute name
    // avoids filesystem-dependent rejection of a relative RootDirectory form.
    let destination_name = crate::longpath::to_extended(destination);
    let wide: Vec<u16> = destination_name.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > (u32::MAX as usize / 2) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rename destination leaf is invalid",
        ));
    }
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    let buffer_len = std::mem::size_of::<FILE_RENAME_INFO>()
        + byte_len.saturating_sub(std::mem::size_of::<u16>());
    let words = buffer_len.div_ceil(std::mem::size_of::<usize>());
    let mut storage = vec![0usize; words];
    let info = storage.as_mut_ptr() as *mut FILE_RENAME_INFO;
    let _parent_guard = parent
        .handles
        .last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing destination parent"))?;
    unsafe {
        (*info).Anonymous.Flags = 0;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = byte_len as u32;
        std::ptr::copy_nonoverlapping(wide.as_ptr(), (*info).FileName.as_mut_ptr(), wide.len());
    }
    let handle = file.as_raw_handle() as _;
    let ex_ok = unsafe {
        SetFileInformationByHandle(handle, FileRenameInfoEx, info.cast(), buffer_len as u32)
    };
    if ex_ok != 0 {
        return Ok(());
    }
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
    }
    let fallback_ok = unsafe {
        SetFileInformationByHandle(handle, FileRenameInfo, info.cast(), buffer_len as u32)
    };
    if fallback_ok == 0 {
        Err(map_destination_occupied(
            destination,
            io::Error::last_os_error(),
        ))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn map_destination_occupied(path: &Path, error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::AlreadyExists
        || matches!(error.raw_os_error(), Some(80 | 183))
    {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("destination is occupied: {}", path.display()),
        )
    } else {
        error
    }
}

#[cfg(not(windows))]
fn platform_rename_handle_no_replace(
    file: &File,
    source: &Path,
    destination: &Path,
    _parent: &DirectoryGuard,
) -> io::Result<()> {
    let source_stamp = platform_file_stamp(file)?;
    fs::hard_link(source, destination)?;
    let destination_stamp = fallback_stamp(&fs::metadata(destination)?);
    if !source_stamp.same_object(&destination_stamp) {
        let _ = fs::remove_file(destination);
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "non-Windows no-replace rename could not bind the source identity",
        ));
    }
    let current = BoundFile::open_read(source)?;
    if !current.stamp.same_object(&source_stamp) {
        let _ = fs::remove_file(destination);
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "non-Windows source identity changed before unlink",
        ));
    }
    fs::remove_file(source)
}

#[cfg(windows)]
fn platform_delete_handle(file: File, _path: &Path, expected: &FileStamp) -> io::Result<()> {
    let current = platform_file_stamp(&file)?;
    if !current.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "bound delete identity changed",
        ));
    }
    platform_dispose_handle(file)
}

#[cfg(windows)]
pub(crate) fn platform_dispose_handle(file: File) -> io::Result<()> {
    // An error from the ON_CLOSE arm must not skip the pending-now request
    // below: that arm answers access-denied for every read-only object, and
    // returning it early would mean purge and recovery could never delete a
    // read-only file.
    let armed = match platform_set_delete_on_close(&file) {
        Ok(_) => platform_delete_pending(&file)?,
        Err(_) => false,
    };
    if !armed {
        // object_archive/2 scratch objects are created with FILE_DELETE_ON_CLOSE
        // so a helper crash cannot strand them. On such a handle the extended
        // ON_CLOSE request only re-arms the per-handle flag and DeletePending
        // stays false, so request immediate delete-pending on the same exact
        // handle (ignoring a read-only attribute), then prove it.
        platform_set_delete_pending_now(&file)?;
        if !platform_delete_pending(&file)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "exact handle could not be made delete-pending",
            ));
        }
    }

    // Generic exact-handle cleanup is also used for object_archive/2 scratch
    // objects, whose whole purpose is to round-trip named streams. Do not apply
    // the conservative final-removal profile here; only held-object disposition
    // goes through `platform_dispose_final_object_handle` below.
    drop(file);
    Ok(())
}

/// Request immediate delete-pending on the exact handle, ignoring the
/// read-only attribute where Windows can (1809 and later). The legacy request
/// is the fallback; it cannot ignore the attribute, so a read-only object gets
/// the stable [`READ_ONLY_DISPOSITION_REFUSED`] reason there.
#[cfg(windows)]
fn platform_set_delete_pending_now(file: &File) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };

    if set_disposition_ex(
        file,
        FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    )
    .is_ok()
    {
        return Ok(());
    }
    set_disposition_legacy_delete(file)
}

/// Stable reason carried by a disposition refused only because the object is
/// read-only on a Windows that can't ignore that attribute (before 1809).
/// Nothing was armed and nothing changed; callers keep the object in place.
#[cfg(windows)]
pub(crate) const READ_ONLY_DISPOSITION_REFUSED: &str =
    "read-only object: this Windows can't delete it without first clearing its read-only attribute, so it stays in place";

#[cfg(windows)]
#[derive(Debug)]
struct ReadOnlyDispositionRefused;

#[cfg(windows)]
impl std::fmt::Display for ReadOnlyDispositionRefused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(READ_ONLY_DISPOSITION_REFUSED)
    }
}

#[cfg(windows)]
impl std::error::Error for ReadOnlyDispositionRefused {}

/// True only for the stable read-only refusal. A caller that holds an object
/// for final disposition can keep it held with this reason instead of treating
/// the refusal as an unexplained failure.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))] // for final_remove's keep-held reason
pub(crate) fn is_read_only_disposition_refusal(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<ReadOnlyDispositionRefused>())
}

#[cfg(windows)]
fn set_disposition_ex(file: &File, flags: u32) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfoEx, SetFileInformationByHandle, FILE_DISPOSITION_INFO_EX,
    };

    if extended_disposition_unavailable() {
        // ERROR_INVALID_PARAMETER, what a pre-1809 build returns for flags it
        // doesn't know.
        return Err(io::Error::from_raw_os_error(87));
    }
    let extended = FILE_DISPOSITION_INFO_EX { Flags: flags };
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfoEx,
            (&extended as *const FILE_DISPOSITION_INFO_EX).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Legacy `FileDispositionInfo{DeleteFile: true}`. A read-only refusal is
/// reported with the stable [`READ_ONLY_DISPOSITION_REFUSED`] reason.
#[cfg(windows)]
fn set_disposition_legacy_delete(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };

    let legacy = FILE_DISPOSITION_INFO { DeleteFile: true };
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            (&legacy as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if platform_handle_is_read_only(file) == Some(true) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            ReadOnlyDispositionRefused,
        ));
    }
    Err(error)
}

#[cfg(windows)]
fn platform_handle_is_read_only(file: &File) -> Option<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_READONLY, FILE_BASIC_INFO,
    };

    let mut basic = FILE_BASIC_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as _,
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    (ok != 0).then_some(basic.FileAttributes & FILE_ATTRIBUTE_READONLY != 0)
}

#[cfg(all(windows, test))]
fn platform_dispose_final_object_handle(file: File, expected: &FileStamp) -> io::Result<()> {
    let current = platform_file_stamp(&file)?;
    if !current.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "bound final-disposition identity changed",
        ));
    }

    // The pre-arm proof catches an already-present hardlink/ADS. It cannot be
    // the only proof because those namespace changes are allowed while this
    // handle is merely open; the mode-specific post-arm proof below closes that
    // interval after NTFS starts rejecting new links/stream opens.
    validate_final_disposition_profile(&file, false, None)?;
    let disposition_mode = match platform_set_delete_on_close(&file) {
        Ok(mode) => mode,
        Err(arm_error) => {
            if let Err(cancel_error) = platform_cancel_delete_on_close(&file) {
                // Last in-process containment only. Forgetting prevents this return
                // from closing a possibly armed handle, but process crash/shutdown
                // will still close it. The caller must already have journaled
                // `unprovedFinalProfile` so recovery never converts path absence
                // after this dual failure into a proved deletion.
                std::mem::forget(file);
                return Err(io::Error::other(format!(
                    "final disposition could not arm/prove delete-pending ({arm_error}) or cancel it; the exact handle was retained only for the current process, leaving crash/shutdown as a residual physical risk: {cancel_error}"
                )));
            }
            return Err(arm_error);
        }
    };

    // The helper's archive proof deliberately happens before the medium-integrity
    // parent disposes the held object. Merely retaining a no-write/no-delete-share
    // handle does not freeze NTFS namespace metadata: CreateHardLinkW and a new ADS
    // can both succeed against another stream while that handle is open. Close the
    // race by making this exact file object delete-pending first. New hardlinks and
    // stream opens are then refused by NTFS; while that state is active, re-query the
    // SAME handle and require the conservative final-removal profile:
    //   * delete-pending really is active;
    //   * the mode-specific link count still proves one pre-arm pathname; and
    //   * the only stream is the unnamed/default data stream.
    // Any mismatch is cancelled through the exact handle and must never be reported
    // as a successful disposition.
    if let Err(validation_error) =
        validate_final_disposition_profile(&file, true, Some(disposition_mode))
    {
        if let Err(cancel_error) = platform_cancel_delete_on_close_mode(&file, disposition_mode) {
            // Dropping a handle which may still be delete-pending would immediately
            // turn a failed validation into the deletion it refused. Forgetting is
            // only last-resort in-process containment: crash/shutdown still closes
            // the handle and can physically remove raced, unarchived ADS. The
            // durable `unprovedFinalProfile` marker prevents a false success claim,
            // but does not resolve that dual-fault physical-loss residual.
            std::mem::forget(file);
            return Err(io::Error::other(format!(
                "final disposition proof failed ({validation_error}) and delete-on-close could not be cancelled; the exact handle was retained only for the current process, leaving crash/shutdown as a residual physical risk: {cancel_error}"
            )));
        }
        return Err(validation_error);
    }
    drop(file);
    Ok(())
}

#[cfg(windows)]
pub(crate) fn validate_final_disposition_profile(
    file: &File,
    require_delete_pending: bool,
    disposition_mode: Option<WindowsDeleteDispositionMode>,
) -> io::Result<()> {
    validate_final_disposition_profile_with(file, require_delete_pending, disposition_mode, false)
}

/// [`validate_final_disposition_profile`] that, with `allow_download_mark`,
/// also accepts a file whose only named stream is one download mark. The
/// parent passes it only for a target that holds its mark deny-write and whose
/// mark equals the one recorded in the committed archive; the guardian gets the
/// same flag from its authenticated bind frame and never widens it.
#[cfg(windows)]
pub(crate) fn validate_final_disposition_profile_with(
    file: &File,
    require_delete_pending: bool,
    disposition_mode: Option<WindowsDeleteDispositionMode>,
    allow_download_mark: bool,
) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileStandardInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_STANDARD_INFO,
    };

    let handle = file.as_raw_handle() as _;
    let mut standard = FILE_STANDARD_INFO::default();
    let standard_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&mut standard as *mut FILE_STANDARD_INFO).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if standard_ok == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "cannot prove delete-pending disposition state: {}",
                io::Error::last_os_error()
            ),
        ));
    }
    if standard.DeletePending != require_delete_pending {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            if require_delete_pending {
                "exact handle did not enter delete-pending state"
            } else {
                "exact handle was already delete-pending before final disposition"
            },
        ));
    }

    let mut identity = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut identity) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "cannot prove final hardlink topology: {}",
                io::Error::last_os_error()
            ),
        ));
    }
    let expected_links = match disposition_mode {
        None => 1,
        Some(WindowsDeleteDispositionMode::ExtendedOnClose) => 1,
        Some(WindowsDeleteDispositionMode::Legacy) => 0,
    };
    if identity.nNumberOfLinks != expected_links {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "final disposition refuses incomplete hardlink topology (link count {}, expected {expected_links} for {disposition_mode:?})",
                identity.nNumberOfLinks,
            ),
        ));
    }

    // The parent cannot prove that an already-open ADS writer did not change a
    // stream after the helper's final recapture, so the release profile keeps
    // every named/non-default stream held, with one exception: a single
    // download mark (Zone.Identifier, at most DOWNLOAD_MARK_MAX_BYTES) that the
    // parent holds deny-write on this exact target and has compared with the
    // mark recorded in the committed object_archive/2 payload. The deny-write
    // handle excludes every writer; delete-pending then refuses new streams.
    if allow_download_mark
        && platform_archive_stream_inventory(file)?
            .matches_download_mark_profile(standard.Directory)
    {
        return Ok(());
    }
    validate_windows_plain_stream_profile(file, standard.Directory)
}

/// Arm the exact handle for deletion and report which link-count semantics
/// apply while it is armed. Three requests, in order:
///
/// 1. `FileDispositionInfoEx(DELETE | ON_CLOSE | IGNORE_READONLY_ATTRIBUTE)`.
///    Windows accepts ON_CLOSE only on a handle opened with delete-on-close;
///    an ordinary handle gets ERROR_NOT_SUPPORTED (measured on 26200).
/// 2. `FileDispositionInfoEx(DELETE | IGNORE_READONLY_ATTRIBUTE)`: immediate
///    delete-pending that ignores the read-only attribute (Windows 1809+). It
///    has the legacy link-count semantics, so it reports `Legacy`.
/// 3. Legacy `FileDispositionInfo`. It can't ignore the read-only attribute;
///    a read-only object gets the stable [`READ_ONLY_DISPOSITION_REFUSED`].
///
/// Without request 2, an ordinary handle would go straight from 1 to 3, and
/// every read-only object would fail to arm (os error 5).
#[cfg(windows)]
fn platform_set_delete_on_close(file: &File) -> io::Result<WindowsDeleteDispositionMode> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_FLAG_ON_CLOSE,
    };

    if set_disposition_ex(
        file,
        FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_ON_CLOSE
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    )
    .is_ok()
    {
        return Ok(WindowsDeleteDispositionMode::ExtendedOnClose);
    }
    if set_disposition_ex(
        file,
        FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    )
    .is_ok()
    {
        return Ok(WindowsDeleteDispositionMode::Legacy);
    }
    set_disposition_legacy_delete(file)?;
    Ok(WindowsDeleteDispositionMode::Legacy)
}

#[cfg(windows)]
fn platform_delete_pending(file: &File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileStandardInfo, GetFileInformationByHandleEx, FILE_STANDARD_INFO,
    };

    let handle = file.as_raw_handle() as _;
    let mut standard = FILE_STANDARD_INFO::default();
    let queried = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&mut standard as *mut FILE_STANDARD_INFO).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if queried == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(standard.DeletePending)
}

#[cfg(windows)]
fn platform_arm_delete_on_close(file: &File) -> io::Result<WindowsDeleteDispositionMode> {
    let disposition_mode = platform_set_delete_on_close(file)?;
    if !platform_delete_pending(file)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "exact archive handle could not be made crash-disposable",
        ));
    }
    Ok(disposition_mode)
}

#[cfg(all(test, windows))]
fn platform_arm_legacy_delete_on_close_for_test(
    file: &File,
) -> io::Result<WindowsDeleteDispositionMode> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };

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
    if !platform_delete_pending(file)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "legacy test disposition did not enter delete-pending state",
        ));
    }
    Ok(WindowsDeleteDispositionMode::Legacy)
}

#[cfg(windows)]
fn platform_cancel_delete_on_close(file: &File) -> io::Result<()> {
    platform_cancel_delete_on_close_with_preference(file, None)
}

#[cfg(windows)]
pub(crate) fn platform_cancel_delete_on_close_mode(
    file: &File,
    disposition_mode: WindowsDeleteDispositionMode,
) -> io::Result<()> {
    platform_cancel_delete_on_close_with_preference(file, Some(disposition_mode))
}

/// Guardian-side cancellation accepts a missing preferred mode because the
/// parent can die in the narrow interval after the kernel arm but before it
/// durably records which API succeeded. Both API forms are tried and the exact
/// duplicated handle must finally report DeletePending=false.
#[cfg(windows)]
pub(crate) fn guardian_cancel_delete_on_close(
    file: &File,
    preferred_mode: Option<WindowsDeleteDispositionMode>,
) -> io::Result<()> {
    if !platform_delete_pending(file)? {
        return Ok(());
    }
    platform_cancel_delete_on_close_with_preference(file, preferred_mode)
}

#[cfg(all(test, windows))]
pub(crate) fn guardian_delete_pending(file: &File) -> io::Result<bool> {
    platform_delete_pending(file)
}

#[cfg(windows)]
fn platform_cancel_delete_on_close_with_preference(
    file: &File,
    preferred_mode: Option<WindowsDeleteDispositionMode>,
) -> io::Result<()> {
    injected_cancel_delete_on_close_fault()?;
    let attempts = match preferred_mode {
        Some(WindowsDeleteDispositionMode::Legacy) => [
            WindowsDeleteDispositionMode::Legacy,
            WindowsDeleteDispositionMode::ExtendedOnClose,
            WindowsDeleteDispositionMode::Legacy,
        ],
        Some(WindowsDeleteDispositionMode::ExtendedOnClose) | None => [
            WindowsDeleteDispositionMode::ExtendedOnClose,
            WindowsDeleteDispositionMode::Legacy,
            WindowsDeleteDispositionMode::ExtendedOnClose,
        ],
    };
    let mut last_error = None;
    for mode in attempts {
        match platform_cancel_delete_on_close_once(file, mode) {
            Ok(()) => match platform_delete_pending(file) {
                Ok(false) => return Ok(()),
                Ok(true) => {
                    last_error = Some(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("{mode:?} cancellation left the exact handle delete-pending"),
                    ));
                }
                Err(error) => last_error = Some(error),
            },
            Err(error) => last_error = Some(error),
        }
        std::thread::yield_now();
    }
    Err(io::Error::other(format!(
        "delete-on-close cancellation failed after mode-aware fallback/retry: {}",
        last_error.unwrap_or_else(|| io::Error::other("no cancellation attempt completed"))
    )))
}

#[cfg(windows)]
fn platform_cancel_delete_on_close_once(
    file: &File,
    mode: WindowsDeleteDispositionMode,
) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, FileDispositionInfoEx, SetFileInformationByHandle,
        FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    };

    let handle = file.as_raw_handle() as _;
    let cancelled = match mode {
        WindowsDeleteDispositionMode::ExtendedOnClose => {
            let extended = FILE_DISPOSITION_INFO_EX { Flags: 0 };
            unsafe {
                SetFileInformationByHandle(
                    handle,
                    FileDispositionInfoEx,
                    (&extended as *const FILE_DISPOSITION_INFO_EX).cast(),
                    std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
                )
            }
        }
        WindowsDeleteDispositionMode::Legacy => {
            let legacy = FILE_DISPOSITION_INFO { DeleteFile: false };
            unsafe {
                SetFileInformationByHandle(
                    handle,
                    FileDispositionInfo,
                    (&legacy as *const FILE_DISPOSITION_INFO).cast(),
                    std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            }
        }
    };
    if cancelled == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn platform_cancel_delete_on_close(_file: &File) -> io::Result<()> {
    Ok(())
}

fn best_effort_delete_created_handle(file: File, path: &Path) {
    #[cfg(windows)]
    {
        // The handle came directly from CREATE_NEW with no sharing, so it is the
        // exact object this call created even if attribute/identity initialization
        // failed. Disposition through it cannot target a raced path replacement.
        let _ = platform_dispose_handle(file);
        let _ = path;
    }
    #[cfg(not(windows))]
    {
        // The portable fallback cannot dispose by handle. Re-read both identities
        // while the parent guard is retained and only unlink a matching pathname.
        if let Ok(stamp) = platform_file_stamp(&file) {
            let _ = platform_delete_handle(file, path, &stamp);
        }
    }
}

#[cfg(windows)]
fn platform_delete_directory_handle(
    file: File,
    path: &Path,
    expected: &FileStamp,
) -> io::Result<()> {
    platform_delete_handle(file, path, expected)
}

#[cfg(not(windows))]
fn platform_delete_handle(file: File, path: &Path, expected: &FileStamp) -> io::Result<()> {
    let current_handle = platform_file_stamp(&file)?;
    let current_path = BoundFile::open_read(path)?;
    if !current_handle.same_object(expected) || !current_path.stamp.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "non-Windows delete identity changed",
        ));
    }
    fs::remove_file(path)
}

#[cfg(not(windows))]
fn platform_delete_directory_handle(
    file: File,
    path: &Path,
    expected: &FileStamp,
) -> io::Result<()> {
    let current_handle = platform_file_stamp(&file)?;
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "non-Windows cleanup target changed type",
        ));
    }
    let current_path = fallback_stamp(&metadata);
    if !current_handle.same_object(expected) || !current_path.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "non-Windows cleanup identity changed",
        ));
    }
    fs::remove_dir(path)
}

#[cfg(windows)]
pub(crate) fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    crate::longpath::to_extended(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

// ---------------------------------------------------------------------------
// Review & clean delete primitives
//
// Used by the Review & clean delete modes the person chooses: `review_delete` (Back
// up, then delete; Delete permanently, no backup) and `recycle` (Send to the
// Recycle Bin). Everything here is additive and runs in the signed-in user's
// own process: no elevated helper, no recovery-folder entry, no network.
// ---------------------------------------------------------------------------

/// Named stream Windows adds to downloaded files (the download mark). A backup
/// keeps only a file's unnamed stream, so this is the one named stream that
/// Back up, then delete may delete along with a file.
pub const DOWNLOAD_MARK_STREAM: &str = "Zone.Identifier";

fn is_download_mark_stream(name: &str) -> bool {
    name.eq_ignore_ascii_case(DOWNLOAD_MARK_STREAM)
}

/// What the Review & clean delete check reads for one file, all through one
/// no-follow, no-recall, read-only handle with every ancestor bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteFacts {
    pub stamp: FileStamp,
    pub blake3: String,
    /// How many names (hard links) the file has. Only a file with one name can
    /// be deleted by a Review & clean delete mode.
    pub link_count: u32,
    /// Named data streams as bare names (`Zone.Identifier`, not
    /// `:Zone.Identifier:$DATA`), in the order Windows reports them.
    pub named_streams: Vec<String>,
    /// File system of the file's drive as Windows names it ("NTFS", "ReFS",
    /// ...), read on the same handle. Empty where it isn't measured (not
    /// Windows, where no delete runs).
    pub file_system: String,
}

/// Short-lived, handle-bound evidence used only while handing a reviewed file
/// to a pathname-based native API. Unlike [`FileStamp`], this retains the full
/// Windows `FILETIME`; the digest binds same-size rewrites even when a writer
/// restores that timestamp.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EphemeralFileEvidence {
    pub(crate) stamp: FileStamp,
    pub(crate) modified_100ns: u64,
    pub(crate) blake3: String,
}

impl ReviewDeleteFacts {
    /// True when a Review & clean delete of this file could be settled after a
    /// crash: only on NTFS can Recovery tell a deleted FileId from a failed
    /// lookup. A file on any other drive stays in the project.
    pub fn on_delete_provable_drive(&self) -> bool {
        cfg!(not(windows)) || delete_provable_file_system(&self.file_system)
    }

    /// True when the file carries a named stream other than the download mark.
    /// Back up, then delete keeps such a file: its backup can't hold that data.
    pub fn has_extra_data(&self) -> bool {
        self.named_streams
            .iter()
            .any(|name| !is_download_mark_stream(name))
    }
}

/// Read one file's facts for the Review & clean delete check. Unlike
/// [`inspect_local_mutation_file`] it accepts a file with named streams (and
/// reports them) and reports the link count. Like it, it refuses directories,
/// links, cloud placeholders and delete-pending files, holds every ancestor
/// while it reads, takes no delete access and changes nothing.
pub fn inspect_review_delete_file(path: &Path) -> io::Result<ReviewDeleteFacts> {
    validate_local_mutation_path(path)?;
    #[cfg(windows)]
    {
        let _ancestors = guard_existing_parent(path)?;
        let mut file = platform_open_existing_file_with(path, FileOpenMode::REVIEW_READ)?;
        let stamp = platform_file_stamp(&file)?;
        let blake3 = hash_open_file(&mut file)?;
        let link_count = platform_link_count(&file)?;
        let named_streams = named_streams(&file)?;
        let (_, file_system) = platform_volume_facts(&file)?;
        Ok(ReviewDeleteFacts {
            stamp,
            blake3,
            link_count,
            named_streams,
            file_system,
        })
    }
    #[cfg(not(windows))]
    {
        let mut bound = BoundFile::open_read(path)?;
        let stamp = bound.stamp().clone();
        let blake3 = bound.hash()?;
        #[cfg(unix)]
        let link_count = {
            use std::os::unix::fs::MetadataExt;
            u32::try_from(bound.file.metadata()?.nlink()).unwrap_or(u32::MAX)
        };
        #[cfg(not(unix))]
        let link_count = 1;
        Ok(ReviewDeleteFacts {
            stamp,
            blake3,
            link_count,
            named_streams: Vec::new(),
            file_system: String::new(),
        })
    }
}

/// Re-open a reviewed file through the same direct-local, no-follow,
/// no-recall profile used by Review & clean and bind the full native write
/// time plus its default-stream bytes. The read handle denies write/delete
/// sharing for the duration of the proof.
#[cfg(windows)]
pub(crate) fn inspect_ephemeral_file_evidence(path: &Path) -> io::Result<EphemeralFileEvidence> {
    validate_local_mutation_path(path)?;
    let _ancestors = guard_existing_parent(path)?;
    let mut file = platform_open_existing_file_with(path, FileOpenMode::REVIEW_READ)?;
    Ok(EphemeralFileEvidence {
        stamp: platform_file_stamp(&file)?,
        modified_100ns: platform_file_modified_100ns(&file)?,
        blake3: hash_open_file(&mut file)?,
    })
}

/// True for the errors Windows gives when another program has the file open
/// in a way that conflicts (ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION).
/// Review & clean keeps such a file as "in use by another program".
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn is_in_use_error(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33))
}

/// The file systems a Review & clean delete runs on. Recovery settles an
/// interrupted delete only where a missing FileId can be told apart from a
/// failed lookup, which is NTFS (see `lookup_file_id`); anywhere else a crash
/// would leave the delete unsettled and every file action paused.
pub fn delete_provable_file_system(file_system: &str) -> bool {
    file_system.eq_ignore_ascii_case("NTFS")
}

/// Carried inside the error [`ExclusiveBoundFile::open`] returns for a file on
/// a drive where a delete couldn't be settled after a crash.
#[derive(Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct UnprovableDrive(pub(crate) String);

impl std::fmt::Display for UnprovableDrive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the drive uses {}, where Code Hangar can't confirm a delete after a crash",
            if self.0.is_empty() {
                "an unknown file system"
            } else {
                self.0.as_str()
            }
        )
    }
}

impl std::error::Error for UnprovableDrive {}

/// True for the error [`ExclusiveBoundFile::open`] returns off NTFS.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn is_unprovable_drive_error(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<UnprovableDrive>())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn require_delete_provable_drive(file_system: &str) -> io::Result<()> {
    if delete_provable_file_system(file_system) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            UnprovableDrive(file_system.to_string()),
        ))
    }
}

/// Named data streams of the exact handle, as bare names.
#[cfg(windows)]
pub(crate) fn named_streams(file: &File) -> io::Result<Vec<String>> {
    Ok(platform_stream_entries(file)?
        .into_iter()
        .filter(|entry| entry.raw_name != "::$DATA")
        .map(|entry| {
            named_data_stream_name(&entry.raw_name)
                .map(str::to_string)
                .unwrap_or(entry.raw_name)
        })
        .collect())
}

#[cfg(windows)]
fn platform_link_count(file: &File) -> io::Result<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut identity = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut identity) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(identity.nNumberOfLinks)
}

/// The reviewed stamp still describes the bound object: same volume and FileId,
/// same size, and the same modified time when the review recorded one.
#[cfg(windows)]
fn stamp_matches_reviewed(actual: &FileStamp, reviewed: &FileStamp) -> bool {
    actual.same_object(reviewed)
        && actual.bytes == reviewed.bytes
        && (reviewed.modified_unix_seconds.is_none()
            || actual.modified_unix_seconds == reviewed.modified_unix_seconds)
}

/// A leaf name Code Hangar creates itself: no separators, no stream syntax, no
/// wildcard or reserved characters, no trailing dot or space.
#[cfg(windows)]
fn validate_owned_leaf_name(name: &str) -> io::Result<()> {
    let bad_character = name.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            )
    });
    if name.is_empty()
        || name.len() > 200
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || bad_character
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Code Hangar's own file or folder name is not a plain leaf name",
        ));
    }
    Ok(())
}

/// Which named streams [`ExclusiveBoundFile::dispose_confirmed`] may delete
/// together with the file.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamPolicy {
    /// Delete permanently, no backup: every stream goes with the file.
    AnyStreams,
    /// Back up, then delete: the backup holds only the unnamed stream, so only
    /// the download mark may go along. Any other named stream keeps the file.
    DownloadMarkOnly,
}

/// Why [`ExclusiveBoundFile::dispose_confirmed`] left a file in place.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DisposeKeptReason {
    /// FileId, size, modified time or bytes differ from the reviewed ones.
    ChangedSinceCheck,
    /// The file has, or gained, more than one name.
    MultiName,
    /// A named stream the stream policy doesn't allow.
    ExtraData,
    /// Windows refused to mark the file for deletion.
    Refused,
    /// A query on the exact handle failed, so nothing could be proved.
    NotConfirmed,
}

/// Result of [`ExclusiveBoundFile::dispose_confirmed`].
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DisposeOutcome {
    /// Delete-pending with the expected link count and stream profile was
    /// proved on the only handle to the file's unnamed stream, then that
    /// handle was closed. The file is gone, or doomed until a stray
    /// attributes-only or named-stream handle closes; nobody can cancel it.
    Deleted,
    /// Nothing was disposed: either the disposition was never set, or it was
    /// cancelled and DeletePending=false was proved on the same handle.
    Kept {
        reason: DisposeKeptReason,
        detail: String,
    },
    /// A post-arm check failed and the cancel couldn't be proved. The handle
    /// was closed, the FileId now reads as not found on its volume and the
    /// original path is missing: the file was deleted.
    DeletedAfterFailedCancel {
        reason: DisposeKeptReason,
        detail: String,
    },
    /// A post-arm check failed and the cancel couldn't be proved. The handle
    /// was closed and the object still exists under these names (a raced
    /// second name survives when the reviewed name goes).
    PresentAfterFailedCancel {
        reason: DisposeKeptReason,
        detail: String,
        names: Vec<PathBuf>,
    },
    /// Anything else. Non-terminal: never report it as deleted or kept.
    Unknown { detail: String },
}

/// A plain local file bound for a Review & clean delete: one share-zero,
/// no-follow, no-recall handle with DELETE access, and every ancestor
/// directory held without delete sharing. While it lives no other handle can
/// use the file's unnamed stream, and neither the file nor an ancestor can be
/// renamed or replaced, so its path keeps naming this exact FileId. Named
/// streams are allowed and reported; the caller's mode decides what they mean.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct ExclusiveBoundFile {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    ancestors: DirectoryGuard,
}

#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
impl ExclusiveBoundFile {
    /// Bind `path`. While another program has the file open this fails with a
    /// sharing violation ([`is_in_use_error`]). Nothing changes either way.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        validate_local_mutation_path(path)?;
        let ancestors = guard_existing_parent(path)?;
        let file = platform_open_existing_file_with(path, FileOpenMode::EXCLUSIVE_DELETE)?;
        // Checked again here, on the handle that will delete: the review may
        // have read another drive than the one this path names now.
        let (_, file_system) = platform_volume_facts(&file)?;
        require_delete_provable_drive(&file_system)?;
        let stamp = platform_file_stamp(&file)?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
            stamp,
            ancestors,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Stamp read from the handle when it was bound.
    pub(crate) fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    /// Full Windows LastWriteTime of the exact share-zero review handle.
    /// This is process-local hand-off evidence and is deliberately not added
    /// to the durable, backwards-compatible [`FileStamp`] format.
    pub(crate) fn modified_100ns(&self) -> io::Result<u64> {
        platform_file_modified_100ns(&self.file)
    }

    /// Same rule as [`BoundFile::verify_stamp`].
    pub(crate) fn verify_stamp(&self, reviewed: &FileStamp) -> io::Result<()> {
        if stamp_matches_reviewed(&self.stamp, reviewed) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "file identity changed since the review: {}",
                    self.path.display()
                ),
            ))
        }
    }

    pub(crate) fn hash(&mut self) -> io::Result<String> {
        hash_open_file(&mut self.file)
    }

    pub(crate) fn verify_hash(&mut self, reviewed: &str) -> io::Result<()> {
        if self.hash()? == reviewed {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "file content changed since the review: {}",
                    self.path.display()
                ),
            ))
        }
    }

    pub(crate) fn link_count(&self) -> io::Result<u32> {
        platform_link_count(&self.file)
    }

    pub(crate) fn named_streams(&self) -> io::Result<Vec<String>> {
        named_streams(&self.file)
    }

    /// Delete the bound file through its exact handle, and only if it is still
    /// the reviewed file:
    ///
    /// 1. before arming, the handle's stamp matches `reviewed_stamp`, its bytes
    ///    hash to `reviewed_hash`, it has one name and its named streams fit
    ///    `streams`;
    /// 2. the disposition is set on this handle, ignoring the read-only
    ///    attribute (FileDispositionInfoEx DELETE | IGNORE_READONLY);
    /// 3. on the same handle, DeletePending is true, the link count is the one
    ///    the disposition mode leaves for a single name, and the named streams
    ///    still fit `streams`;
    /// 4. then the handle is closed.
    ///
    /// Any failed check in step 3 cancels the disposition on the same handle
    /// and proves DeletePending=false, so the file stays. If that cancel fails,
    /// the handle is closed and the FileId probed (see [`DisposeOutcome`]).
    pub(crate) fn dispose_confirmed(
        mut self,
        reviewed_stamp: &FileStamp,
        reviewed_hash: &str,
        streams: StreamPolicy,
    ) -> DisposeOutcome {
        if let Err((reason, detail)) =
            self.prove_before_disposition(reviewed_stamp, reviewed_hash, streams)
        {
            return DisposeOutcome::Kept { reason, detail };
        }
        race_hook(RacePoint::BeforeConfirmedDisposition, &self.path);
        let mode = match platform_set_delete_on_close(&self.file) {
            Ok(mode) => mode,
            Err(error) => {
                let detail = format!("Windows refused to mark it for deletion ({error})");
                return match platform_delete_pending(&self.file) {
                    Ok(false) => DisposeOutcome::Kept {
                        reason: DisposeKeptReason::Refused,
                        detail,
                    },
                    // A refused request that still left the handle pending is
                    // cancelled like any other failed proof.
                    _ => self.cancel_or_probe(None, DisposeKeptReason::Refused, detail),
                };
            }
        };
        match self.prove_after_arm(mode, streams) {
            Ok(()) => {
                let Self {
                    file, ancestors, ..
                } = self;
                drop(file);
                drop(ancestors);
                DisposeOutcome::Deleted
            }
            Err((reason, detail)) => self.cancel_or_probe(Some(mode), reason, detail),
        }
    }

    fn prove_before_disposition(
        &mut self,
        reviewed_stamp: &FileStamp,
        reviewed_hash: &str,
        streams: StreamPolicy,
    ) -> Result<(), (DisposeKeptReason, String)> {
        let not_confirmed = |what: &str, error: io::Error| {
            (
                DisposeKeptReason::NotConfirmed,
                format!("couldn't read the file's {what} ({error})"),
            )
        };
        let current =
            platform_file_stamp(&self.file).map_err(|error| not_confirmed("identity", error))?;
        if !stamp_matches_reviewed(&current, reviewed_stamp)
            || !stamp_matches_reviewed(&self.stamp, reviewed_stamp)
        {
            return Err((
                DisposeKeptReason::ChangedSinceCheck,
                "a different file, size or last-changed time than the review".to_string(),
            ));
        }
        let actual =
            hash_open_file(&mut self.file).map_err(|error| not_confirmed("bytes", error))?;
        if actual != reviewed_hash {
            return Err((
                DisposeKeptReason::ChangedSinceCheck,
                "its contents changed since the review".to_string(),
            ));
        }
        let links =
            platform_link_count(&self.file).map_err(|error| not_confirmed("names", error))?;
        if links != 1 {
            return Err((
                DisposeKeptReason::MultiName,
                format!("it has {links} names"),
            ));
        }
        if let Some(name) = disallowed_named_stream(&self.file, streams)
            .map_err(|error| not_confirmed("named streams", error))?
        {
            return Err((
                DisposeKeptReason::ExtraData,
                format!("it carries a named stream ({name}) its backup doesn't hold"),
            ));
        }
        Ok(())
    }

    fn prove_after_arm(
        &self,
        mode: WindowsDeleteDispositionMode,
        streams: StreamPolicy,
    ) -> Result<(), (DisposeKeptReason, String)> {
        let not_confirmed = |what: &str, error: io::Error| {
            (
                DisposeKeptReason::NotConfirmed,
                format!("couldn't re-read the file's {what} after marking it ({error})"),
            )
        };
        match platform_delete_pending(&self.file) {
            Ok(true) => {}
            Ok(false) => {
                return Err((
                    DisposeKeptReason::Refused,
                    "Windows didn't mark it for deletion".to_string(),
                ))
            }
            Err(error) => return Err(not_confirmed("state", error)),
        }
        let expected_links = match mode {
            WindowsDeleteDispositionMode::ExtendedOnClose => 1,
            WindowsDeleteDispositionMode::Legacy => 0,
        };
        let links =
            platform_link_count(&self.file).map_err(|error| not_confirmed("names", error))?;
        if links != expected_links {
            return Err((
                DisposeKeptReason::MultiName,
                format!(
                    "it gained another name while it was being deleted (link count {links}, expected {expected_links} for {mode:?})"
                ),
            ));
        }
        if let Some(name) = disallowed_named_stream(&self.file, streams)
            .map_err(|error| not_confirmed("named streams", error))?
        {
            return Err((
                DisposeKeptReason::ExtraData,
                format!("a named stream ({name}) appeared while it was being deleted"),
            ));
        }
        Ok(())
    }

    fn cancel_or_probe(
        self,
        mode: Option<WindowsDeleteDispositionMode>,
        reason: DisposeKeptReason,
        detail: String,
    ) -> DisposeOutcome {
        let cancelled = match mode {
            Some(mode) => platform_cancel_delete_on_close_mode(&self.file, mode),
            None => guardian_cancel_delete_on_close(&self.file, None),
        };
        let Self {
            path,
            file,
            stamp,
            ancestors,
        } = self;
        let cancel_error = match cancelled {
            Ok(()) => {
                drop(file);
                return DisposeOutcome::Kept { reason, detail };
            }
            Err(error) => error,
        };
        // The handle may still be delete-pending. It is the only handle to the
        // unnamed stream, so closing it deletes the file, or removes only this
        // name when a raced second name exists. Close it, then measure which.
        drop(file);
        let detail = format!("{detail}; cancelling the delete failed ({cancel_error})");
        let presence = probe_file_identity(&path, &stamp);
        drop(ancestors);
        match presence {
            FileIdPresence::Absent => DisposeOutcome::DeletedAfterFailedCancel { reason, detail },
            FileIdPresence::AtOriginalPath => DisposeOutcome::PresentAfterFailedCancel {
                reason,
                detail,
                names: vec![path],
            },
            FileIdPresence::ElsewhereOnly { names } => DisposeOutcome::PresentAfterFailedCancel {
                reason,
                detail,
                names,
            },
            FileIdPresence::Unknown(why) => DisposeOutcome::Unknown {
                detail: format!("{detail}; {why}"),
            },
        }
    }

    /// Give the bound file a second name `leaf` inside `net_directory` (the
    /// Recycle Bin safety net) with CreateHardLinkW, then prove the new name
    /// resolves to this exact FileId. The share-zero handle and the held
    /// ancestors keep this path naming the bound file while the link is made.
    pub(crate) fn create_net_link(
        &self,
        net_directory: &OwnedDirectory,
        leaf: &str,
    ) -> io::Result<PathBuf> {
        use windows_sys::Win32::Storage::FileSystem::CreateHardLinkW;

        validate_owned_leaf_name(leaf)?;
        if net_directory.stamp.volume_id != self.stamp.volume_id {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the safety folder is on another drive than the file",
            ));
        }
        let link = net_directory.path.join(leaf);
        validate_local_mutation_path(&link)?;
        let link_wide = wide_path(&link);
        let source_wide = wide_path(&self.path);
        let created =
            unsafe { CreateHardLinkW(link_wide.as_ptr(), source_wide.as_ptr(), std::ptr::null()) };
        if created == 0 {
            return Err(map_destination_occupied(&link, io::Error::last_os_error()));
        }
        match direct_local_path_presence(&link) {
            DirectLocalPathPresence::Present {
                stamp,
                is_directory: false,
            } if stamp.same_object(&self.stamp) => {}
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "the new safety name doesn't resolve to the bound file ({other:?}); it was left for recovery: {}",
                        link.display()
                    ),
                ))
            }
        }
        let links = self.link_count()?;
        if links < 2 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("the bound file reports {links} names after its safety name was made"),
            ));
        }
        Ok(link)
    }
}

/// A folder Code Hangar created for itself (the Recycle Bin safety net),
/// hidden and not content-indexed, held by a no-follow handle without delete
/// sharing so it can't be renamed or replaced while it's in use.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct OwnedDirectory {
    path: PathBuf,
    file: File,
    stamp: FileStamp,
    _ancestors: DirectoryGuard,
}

#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
impl OwnedDirectory {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Identity of the created folder (volume serial and FileId).
    pub(crate) fn stamp(&self) -> &FileStamp {
        &self.stamp
    }

    /// Remove the folder through an exact handle, only while it is empty and
    /// still the folder that was created.
    pub(crate) fn remove_if_empty(self) -> io::Result<()> {
        let Self {
            path,
            file,
            stamp,
            _ancestors,
        } = self;
        drop(file);
        let removed = remove_owned_directory(&path, &stamp);
        drop(_ancestors);
        removed
    }
}

#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
impl BoundDirectory {
    /// Create `parent\name` as a new folder (never reusing an existing one),
    /// mark it hidden and not content-indexed, and bind it. `parent` and every
    /// ancestor are bound no-follow first; missing parent folders are created
    /// as plain folders (for `%LOCALAPPDATA%\CodeHangar\recycle-safety`), and
    /// an existing link or cloud placeholder anywhere on the way is refused.
    pub(crate) fn create_owned_hidden(parent: &Path, name: &str) -> io::Result<OwnedDirectory> {
        validate_local_mutation_path(parent)?;
        validate_owned_leaf_name(name)?;
        let parent_guard = guard_directory_chain(parent, true, None)?;
        let path = parent.join(name);
        validate_local_mutation_path(&path)?;
        platform_create_directory(&path)?;
        let bound = platform_open_directory(&path).and_then(|file| {
            let stamp = platform_file_stamp(&file)?;
            platform_mark_owned_directory_hidden(&path, &stamp)?;
            require_empty_bound_directory(&file, &path)?;
            Ok((file, stamp))
        });
        match bound {
            Ok((file, stamp)) => Ok(OwnedDirectory {
                path,
                file,
                stamp,
                _ancestors: parent_guard,
            }),
            Err(error) => {
                // Remove only the folder this call just created, and only while
                // it is still empty.
                if let Ok(created) = BoundDirectory::open_for_delete(&path) {
                    if require_empty_bound_directory(&created.file, &path).is_ok() {
                        let _ = created.delete_exact();
                    }
                }
                Err(error)
            }
        }
    }
}

#[cfg(windows)]
fn platform_mark_owned_directory_hidden(path: &Path, expected: &FileStamp) -> io::Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileBasicInfo, GetFileInformationByHandleEx, SetFileInformationByHandle,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
        FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FILE_WRITE_ATTRIBUTES, OPEN_EXISTING,
    };

    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let attributes_handle = unsafe { File::from_raw_handle(handle as _) };
    if !platform_file_stamp(&attributes_handle)?.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the new folder was replaced before it could be marked hidden",
        ));
    }
    let mut basic = FILE_BASIC_INFO::default();
    let raw = attributes_handle.as_raw_handle() as _;
    if unsafe {
        GetFileInformationByHandleEx(
            raw,
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // Zero timestamps mean "leave unchanged".
    let update = FILE_BASIC_INFO {
        CreationTime: 0,
        LastAccessTime: 0,
        LastWriteTime: 0,
        ChangeTime: 0,
        FileAttributes: (basic.FileAttributes & !FILE_ATTRIBUTE_DIRECTORY)
            | FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
    };
    if unsafe {
        SetFileInformationByHandle(
            raw,
            FileBasicInfo,
            (&update as *const FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Remove a folder Code Hangar created (for example a safety folder left by a
/// crash) through an exact handle: it must still be the recorded FileId, a
/// plain folder reached without links, and empty.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn remove_owned_directory(path: &Path, expected: &FileStamp) -> io::Result<()> {
    let directory = BoundDirectory::open_for_delete(path)?;
    if !directory.stamp.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the folder is no longer the one Code Hangar created",
        ));
    }
    require_empty_bound_directory(&directory.file, path)?;
    directory.delete_exact()
}

/// Remove one safety name of a file that has other names (after the Recycle
/// Bin proof). The name must be a plain file (not a link), must still be the
/// expected FileId, and the file must have at least two names before and
/// after the name is marked; otherwise nothing is removed. The last name of a
/// file is never removed here.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn remove_net_name(path: &Path, expected: &FileStamp) -> io::Result<()> {
    remove_net_name_inner(path, expected, None)
}

/// [`remove_net_name`] with the name that must survive: `keeper` (the file's
/// Recycle Bin name or its original path) must open, no-follow, to the same
/// FileId and not be delete-pending, both before the safety name is marked
/// and again before that mark is committed; otherwise the mark is cancelled
/// and the safety name stays. A delete-pending other name never counts as
/// the file's surviving name.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn remove_net_name_keeping(
    path: &Path,
    expected: &FileStamp,
    keeper: &Path,
) -> io::Result<()> {
    if paths_equal_ignoring_ascii_case(
        &strip_verbatim_drive_prefix(path),
        &strip_verbatim_drive_prefix(keeper),
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the name to keep is the safety name itself",
        ));
    }
    remove_net_name_inner(path, expected, Some(keeper))
}

/// True only when `path` opens (no-follow, attributes-only, share-all) to
/// `expected`'s FileId and that file object is not delete-pending. Missing,
/// another object, delete-pending or unreadable are all false.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn path_names_live_file(path: &Path, expected: &FileStamp) -> bool {
    matches!(
        direct_local_path_presence(path),
        DirectLocalPathPresence::Present { stamp, is_directory: false }
            if stamp.same_object(expected)
    )
}

#[cfg(windows)]
fn remove_net_name_inner(
    path: &Path,
    expected: &FileStamp,
    keeper: Option<&Path>,
) -> io::Result<()> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    validate_local_mutation_path(path)?;
    let _ancestors = guard_existing_parent(path)?;
    let wide = wide_path(path);
    // Only this name is removed, never the bytes: other handles to the same
    // file (the Recycle Bin copy, for example) may stay open.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            DELETE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_handle(handle as _) };
    validate_windows_handle_kind(&file, false, false)?;
    if !platform_file_stamp(&file)?.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the safety name no longer names the recorded file",
        ));
    }
    let links = platform_link_count(&file)?;
    if links < 2 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to remove the last name of a file",
        ));
    }
    if keeper.is_some_and(|keeper| !path_names_live_file(keeper, expected)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the file's other name can't be proved to stay (missing, another file or delete-pending); the safety name stays",
        ));
    }
    let mode = platform_set_delete_on_close(&file)?;
    let minimum_links = match mode {
        WindowsDeleteDispositionMode::ExtendedOnClose => 2,
        WindowsDeleteDispositionMode::Legacy => 1,
    };
    let proved = platform_delete_pending(&file).unwrap_or(false)
        && platform_link_count(&file).is_ok_and(|links| links >= minimum_links)
        && keeper.is_none_or(|keeper| path_names_live_file(keeper, expected));
    if !proved {
        return match platform_cancel_delete_on_close_mode(&file, mode) {
            Ok(()) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file's other names disappeared while its safety name was being removed; the safety name stays",
            )),
            Err(cancel_error) => Err(io::Error::other(format!(
                "the file's other names disappeared while its safety name was being removed, and cancelling failed ({cancel_error}); the safety name may have been the last one"
            ))),
        };
    }
    drop(file);
    Ok(())
}

/// Put a file back from its safety name after Windows deleted its original
/// name outright: rename `net_path` (through its own handle, never replacing
/// anything) to `original_path`, recreating missing folders below
/// `create_below`. The file object keeps its FileId, ACL, timestamps and
/// streams. `create_below` must exist and contain `original_path`.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn rename_back_no_replace(
    net_path: &Path,
    original_path: &Path,
    expected: &FileStamp,
    create_below: &Path,
) -> io::Result<()> {
    validate_local_mutation_path(net_path)?;
    validate_local_mutation_path(original_path)?;
    validate_local_mutation_path(create_below)?;
    if original_path == create_below || !original_path.starts_with(create_below) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the original path is not inside the folder Code Hangar may recreate",
        ));
    }
    // Held for the whole call: without delete sharing, the folder can't be
    // removed or replaced, so only folders below it can be missing.
    let below = guard_directory_chain(create_below, false, None)?;
    let _net_ancestors = guard_existing_parent(net_path)?;
    let file = platform_open_existing_file_with(net_path, FileOpenMode::RENAME_BACK)?;
    let stamp = platform_file_stamp(&file)?;
    if !stamp.same_object(expected) || stamp.volume_id != below.stamp.volume_id {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the safety name no longer names the recorded file on this drive",
        ));
    }
    let parent = guard_or_create_parent_on_volume(
        original_path,
        &stamp.volume_id,
        &RecordedDirectories::none(),
    )?;
    platform_rename_handle_no_replace(&file, net_path, original_path, &parent)?;
    if !platform_file_stamp(&file)?.same_object(expected) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the put-back file no longer reports its recorded identity",
        ));
    }
    drop(file);
    drop(parent);
    drop(below);
    Ok(())
}

/// `OpenFileById` result for a FileId its volume doesn't hold, measured on
/// Windows 11 build 26200, NTFS
/// (`open_file_by_id_not_found_code_is_measured_and_pinned`):
/// ERROR_INVALID_PARAMETER for (a) a deleted file, and (b) a stale reference
/// whose MFT record was reused, a sequence number that was never issued and a
/// record number past the end of the MFT. The same code comes back for (c) a
/// valid hint handle on another volume, so the code alone is ambiguous
/// (invalid, event and pipe hints give 6 and 123). It counts as not found only
/// on a hint proved to be on the expected NTFS volume, and
/// [`probe_file_identity`] also requires the original path to be missing or
/// to name another object.
#[cfg(windows)]
const OPEN_FILE_BY_ID_NOT_FOUND: i32 = 87;

/// Result of looking a FileId up on its volume.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileIdLookup {
    /// The object exists; every current name, as drive paths.
    Found { names: Vec<PathBuf> },
    /// The measured not-found result on a hint proved to be on the expected
    /// NTFS volume. Ambiguous alone: combine it with path evidence, as
    /// [`probe_file_identity`] does, before calling anything deleted.
    NotFoundOnVolume,
    /// Anything else, with the reason.
    Unknown(String),
}

/// Where a file with a recorded identity is now.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileIdPresence {
    /// The recorded FileId is at the original path (leaf opened no-follow).
    AtOriginalPath,
    /// The FileId exists, but not at the original path. Its current names.
    ElsewhereOnly { names: Vec<PathBuf> },
    /// The volume reports the measured not-found result for the FileId and the
    /// original path is missing or names another object.
    Absent,
    /// Anything else. Non-terminal: never treat it as deleted or present.
    Unknown(String),
}

/// Where a folder recorded at `original_path` with this Windows identity is now.
/// Refresh uses it to follow a project folder moved or renamed on the same drive;
/// it reads metadata only and never authorizes anything on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedFolderPlace {
    /// The same folder is still at its path.
    AtOriginalPath,
    /// The same folder, under one or more other names on the same drive.
    MovedTo(Vec<PathBuf>),
    /// Proven gone from its drive: its path is missing and the drive no longer
    /// holds an object with that identity.
    Gone,
    /// Anything that can't be proved (another file system, a lookup error).
    Unknown(String),
}

/// See [`RecordedFolderPlace`]. `volume_id` and `file_id` are the decimal forms
/// the scanner records (`dwVolumeSerialNumber`, 64-bit file index).
#[cfg(windows)]
pub fn locate_recorded_folder(
    original_path: &Path,
    volume_id: &str,
    file_id: &str,
) -> RecordedFolderPlace {
    let expected = FileStamp {
        volume_id: volume_id.to_string(),
        file_id: file_id.to_string(),
        bytes: 0,
        modified_unix_seconds: None,
    };
    match probe_file_identity(original_path, &expected) {
        FileIdPresence::AtOriginalPath => RecordedFolderPlace::AtOriginalPath,
        FileIdPresence::ElsewhereOnly { names } => RecordedFolderPlace::MovedTo(
            names
                .into_iter()
                .map(|name| strip_verbatim_drive_prefix(&name))
                .collect(),
        ),
        FileIdPresence::Absent => RecordedFolderPlace::Gone,
        FileIdPresence::Unknown(why) => RecordedFolderPlace::Unknown(why),
    }
}

#[cfg(not(windows))]
pub fn locate_recorded_folder(
    _original_path: &Path,
    _volume_id: &str,
    _file_id: &str,
) -> RecordedFolderPlace {
    RecordedFolderPlace::Unknown("following a moved folder needs Windows".to_string())
}

/// Look `expected`'s FileId up on its volume. `volume_hint` is any path on
/// that volume (the nearest existing folder at or above it is bound
/// no-follow and must report `expected.volume_id` and NTFS).
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn open_by_file_id(volume_hint: &Path, expected: &FileStamp) -> FileIdLookup {
    match nearest_existing_directory(volume_hint) {
        Ok(hint) => match hint.innermost_handle() {
            Some(handle) => lookup_file_id(handle, expected),
            None => FileIdLookup::Unknown("the volume hint has no bound directory".to_string()),
        },
        Err(error) => FileIdLookup::Unknown(format!(
            "no folder on that drive could be bound to look the file up ({error})"
        )),
    }
}

/// Where the file recorded as `expected` at `original_path` is now. Used after
/// a crash or an unproved cancel, never to authorize a delete.
#[cfg(windows)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn probe_file_identity(original_path: &Path, expected: &FileStamp) -> FileIdPresence {
    let path = match direct_local_path_presence(original_path) {
        DirectLocalPathPresence::Present { stamp, .. } if stamp.same_object(expected) => {
            return FileIdPresence::AtOriginalPath
        }
        DirectLocalPathPresence::Present { .. } => PathEvidence::Different,
        DirectLocalPathPresence::Absent => PathEvidence::Missing,
        DirectLocalPathPresence::Ambiguous(why) => return FileIdPresence::Unknown(why),
    };
    let hint_start = original_path.parent().unwrap_or(original_path);
    match nearest_existing_directory(hint_start) {
        Ok(hint) => match hint.innermost_handle() {
            Some(handle) => classify_file_identity(handle, expected, path),
            None => FileIdPresence::Unknown("the volume hint has no bound directory".to_string()),
        },
        Err(error) => FileIdPresence::Unknown(format!(
            "no folder on that drive could be bound to look the file up ({error})"
        )),
    }
}

#[cfg(windows)]
fn classify_file_identity(hint: &File, expected: &FileStamp, path: PathEvidence) -> FileIdPresence {
    match lookup_file_id(hint, expected) {
        // The direct no-follow presence probe above is the sole authority for
        // `AtOriginalPath`. If it saw a different object or absence, a FileId
        // name whose spelling merely folds to the original can be a real
        // case-sensitive sibling and must remain "elsewhere".
        FileIdLookup::Found { names } => FileIdPresence::ElsewhereOnly { names },
        FileIdLookup::NotFoundOnVolume => match path {
            PathEvidence::Missing | PathEvidence::Different => FileIdPresence::Absent,
        },
        FileIdLookup::Unknown(why) => FileIdPresence::Unknown(why),
    }
}

#[cfg(windows)]
fn paths_equal_ignoring_ascii_case(left: &Path, right: &Path) -> bool {
    left.as_os_str()
        .to_string_lossy()
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(right.as_os_str().to_string_lossy().trim_end_matches('\\'))
}

#[cfg(windows)]
fn strip_verbatim_drive_prefix(path: &Path) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 2
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && rest.as_bytes()[1] == b':' =>
        {
            PathBuf::from(rest)
        }
        _ => path.to_path_buf(),
    }
}

/// What the original path holds now, opened attributes-only with its leaf
/// not followed.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum PathEvidence {
    Missing,
    Different,
}

/// Bind the nearest existing folder at or above `path`, no-follow, walking
/// down from the drive root. A component that exists but isn't a plain local
/// folder is an error, never skipped.
#[cfg(windows)]
fn nearest_existing_directory(path: &Path) -> io::Result<DirectoryGuard> {
    validate_local_mutation_path(path)?;
    let mut handles = Vec::new();
    let mut volume_id: Option<String> = None;
    let mut last_stamp = None;
    for (index, component) in directory_chain_components(path)?.into_iter().enumerate() {
        match platform_open_directory(&component) {
            Ok(handle) => {
                let stamp = platform_file_stamp(&handle)?;
                if volume_id
                    .as_ref()
                    .is_some_and(|expected| expected != &stamp.volume_id)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "volume hint crosses a mount or redirected volume",
                    ));
                }
                volume_id.get_or_insert_with(|| stamp.volume_id.clone());
                last_stamp = Some(stamp);
                handles.push(handle);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound && index > 0 => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("the direct-local volume root is unavailable ({error})"),
                ))
            }
            Err(error) => return Err(error),
        }
    }
    Ok(DirectoryGuard {
        stamp: last_stamp.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no existing local folder at or above this path",
            )
        })?,
        handles,
    })
}

/// Whether the volume holding `file` can hold named streams at all (NTFS and
/// ReFS can; FAT and exFAT, typical on USB drives, can't). Unknown counts as
/// "can't".
#[cfg(windows)]
fn platform_volume_holds_named_streams(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
    const FILE_NAMED_STREAMS: u32 = 0x0004_0000;

    let mut flags = 0u32;
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            std::ptr::null_mut(),
            0,
        )
    };
    ok != 0 && flags & FILE_NAMED_STREAMS != 0
}

/// Serial number and file system name of the volume holding `file`.
#[cfg(windows)]
fn platform_volume_facts(file: &File) -> io::Result<(u32, String)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;

    let mut serial = 0u32;
    let mut file_system = [0u16; 64];
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            file_system.as_mut_ptr(),
            file_system.len() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let end = file_system
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(file_system.len());
    Ok((serial, String::from_utf16_lossy(&file_system[..end])))
}

/// `OpenFileById` for a 64-bit NTFS file reference with an attributes-only,
/// share-everything, no-follow open. `Err` carries the raw Win32 error.
#[cfg(windows)]
fn platform_open_file_by_id(hint: &File, file_id: u64) -> Result<File, i32> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdType, OpenFileById, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_DESCRIPTOR, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    let mut descriptor = FILE_ID_DESCRIPTOR {
        dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        ..Default::default()
    };
    descriptor.Anonymous.FileId = file_id as i64;
    let handle = unsafe {
        OpenFileById(
            hint.as_raw_handle() as _,
            &descriptor,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().raw_os_error().unwrap_or(-1));
    }
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

#[cfg(windows)]
fn lookup_file_id(hint: &File, expected: &FileStamp) -> FileIdLookup {
    let Ok(file_id) = expected.file_id.parse::<u64>() else {
        return FileIdLookup::Unknown("the recorded FileId isn't a 64-bit number".to_string());
    };
    match platform_volume_facts(hint) {
        Ok((serial, _)) if serial.to_string() != expected.volume_id => {
            return FileIdLookup::Unknown(
                "the folder used to look the file up is on another drive".to_string(),
            )
        }
        Ok((_, file_system)) if !file_system.eq_ignore_ascii_case("NTFS") => {
            return FileIdLookup::Unknown(format!(
                "the drive uses {file_system}, where a missing file can't be told apart from a lookup error"
            ))
        }
        Ok(_) => {}
        Err(error) => {
            return FileIdLookup::Unknown(format!("the drive can't be identified ({error})"))
        }
    }
    let found = match platform_open_file_by_id(hint, file_id) {
        Ok(found) => found,
        Err(OPEN_FILE_BY_ID_NOT_FOUND) => return FileIdLookup::NotFoundOnVolume,
        Err(code) => {
            return FileIdLookup::Unknown(format!(
                "Windows couldn't look the file up (error {code})"
            ))
        }
    };
    match platform_file_stamp(&found) {
        Ok(stamp) if stamp.same_object(expected) => {}
        Ok(_) | Err(_) => {
            return FileIdLookup::Unknown("the volume answered with a different object".to_string())
        }
    }
    match platform_handle_names(&found) {
        Ok(names) => FileIdLookup::Found { names },
        Err(error) => FileIdLookup::Unknown(format!(
            "the file exists but its names can't be listed ({error})"
        )),
    }
}

#[cfg(windows)]
fn platform_final_path(file: &File, flags: u32) -> io::Result<Vec<u16>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let mut buffer = vec![0u16; 32_768];
    let written = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle() as _,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            flags,
        )
    };
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    if written as usize >= buffer.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "path exceeds the local path bound",
        ));
    }
    buffer.truncate(written as usize);
    Ok(buffer)
}

/// Every name (hard link) of the object behind `file`, as drive paths
/// (`C:\dir\file`), using the handle's own volume-relative and drive paths
/// and FindFirstFileNameW / FindNextFileNameW. At most 1024 names (the NTFS
/// link limit).
#[cfg(windows)]
fn platform_handle_names(file: &File) -> io::Result<Vec<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_HANDLE_EOF, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileNameW, FindNextFileNameW, VOLUME_NAME_DOS, VOLUME_NAME_NONE,
    };

    let drive_form = platform_final_path(file, VOLUME_NAME_DOS)?;
    let volume_relative = platform_final_path(file, VOLUME_NAME_NONE)?;
    if volume_relative.is_empty() || !drive_form.ends_with(&volume_relative) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file's drive path and volume path don't agree",
        ));
    }
    let root = drive_form[..drive_form.len() - volume_relative.len()].to_vec();
    let mut query = drive_form.clone();
    query.push(0);

    struct FindGuard(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for FindGuard {
        fn drop(&mut self) {
            unsafe {
                FindClose(self.0);
            }
        }
    }

    let to_path = |name: &[u16]| {
        let end = name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(name.len());
        let mut full = root.clone();
        full.extend_from_slice(&name[..end]);
        strip_verbatim_drive_prefix(&PathBuf::from(std::ffi::OsString::from_wide(&full)))
    };
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let find = unsafe { FindFirstFileNameW(query.as_ptr(), 0, &mut length, buffer.as_mut_ptr()) };
    if find == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let find = FindGuard(find);
    let mut names = vec![to_path(&buffer)];
    loop {
        buffer.iter_mut().for_each(|unit| *unit = 0);
        let mut length = buffer.len() as u32;
        if unsafe { FindNextFileNameW(find.0, &mut length, buffer.as_mut_ptr()) } == 0 {
            if unsafe { GetLastError() } == ERROR_HANDLE_EOF {
                break;
            }
            return Err(io::Error::last_os_error());
        }
        names.push(to_path(&buffer));
        if names.len() > 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the file reports more names than NTFS allows",
            ));
        }
    }
    Ok(names)
}

/// The first named stream `streams` doesn't allow, if any.
#[cfg(windows)]
fn disallowed_named_stream(file: &File, streams: StreamPolicy) -> io::Result<Option<String>> {
    match streams {
        StreamPolicy::AnyStreams => Ok(None),
        StreamPolicy::DownloadMarkOnly => Ok(named_streams(file)?
            .into_iter()
            .find(|name| !is_download_mark_stream(name))),
    }
}

#[cfg(test)]
mod tests {

    /// Refresh follows a project folder moved and renamed on the same drive, and
    /// calls it gone only once its drive holds no object with that identity.
    #[cfg(windows)]
    #[test]
    fn locate_recorded_folder_follows_a_move_and_proves_a_delete() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("a").join("proj");
        std::fs::create_dir_all(&original).unwrap();
        let stamp = match direct_local_path_presence(&original) {
            DirectLocalPathPresence::Present {
                stamp,
                is_directory: true,
            } => stamp,
            other => panic!("expected a folder, got {other:?}"),
        };
        assert_eq!(
            locate_recorded_folder(&original, &stamp.volume_id, &stamp.file_id),
            RecordedFolderPlace::AtOriginalPath
        );
        let moved = dir.path().join("b").join("renamed");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&original, &moved).unwrap();
        match locate_recorded_folder(&original, &stamp.volume_id, &stamp.file_id) {
            RecordedFolderPlace::MovedTo(names) => assert!(
                names
                    .iter()
                    .any(|name| paths_equal_ignoring_ascii_case(name, &moved)),
                "{names:?} should name {moved:?}"
            ),
            other => panic!("expected the move to be followed, got {other:?}"),
        }
        std::fs::remove_dir(&moved).unwrap();
        assert_eq!(
            locate_recorded_folder(&original, &stamp.volume_id, &stamp.file_id),
            RecordedFolderPlace::Gone
        );
    }

    use super::*;

    #[cfg(windows)]
    fn bound_final_object(path: &Path) -> BoundObjectProof {
        let (mut file, directory) = platform_open_archive_object(path, false, false).unwrap();
        let stamp = platform_file_stamp(&file).unwrap();
        let hash = if directory {
            blake3::hash(&[]).to_hex().to_string()
        } else {
            hash_open_file(&mut file).unwrap()
        };
        drop(file);
        BoundObjectProof::open_for_archive_delete(path, &stamp, &hash).unwrap()
    }

    #[cfg(windows)]
    fn bound_helper_object(path: &Path) -> BoundObjectProof {
        let (mut file, directory) = platform_open_archive_object(path, false, false).unwrap();
        let stamp = platform_file_stamp(&file).unwrap();
        let hash = if directory {
            blake3::hash(&[]).to_hex().to_string()
        } else {
            hash_open_file(&mut file).unwrap()
        };
        drop(file);
        BoundObjectProof::open_for_archive(path, &stamp, &hash)
            .unwrap()
            .release_ancestors_for_helper()
            .unwrap()
    }

    #[test]
    fn file_stamp_object_identity_ignores_size_but_full_verify_does_not() {
        let a = FileStamp {
            volume_id: "v".to_string(),
            file_id: "i".to_string(),
            bytes: 1,
            modified_unix_seconds: Some(1),
        };
        let mut b = a.clone();
        b.bytes = 2;
        assert!(a.same_object(&b));
        assert_ne!(a, b);
    }

    #[cfg(windows)]
    #[test]
    fn direct_local_presence_rejects_remote_device_and_stream_paths_before_probe() {
        use std::cell::Cell;

        let probes = Cell::new(0usize);
        let local = tempfile::tempdir().unwrap();
        let ads = PathBuf::from(format!(
            "{}:secret",
            local.path().join("file.txt").display()
        ));
        let paths = [
            PathBuf::from(r"\\server\share\secret.txt"),
            PathBuf::from(r"\\?\UNC\server\share\secret.txt"),
            PathBuf::from(r"\\.\GLOBALROOT\Device\HarddiskVolumeShadowCopy1\secret.txt"),
            PathBuf::from(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy1\secret.txt"),
            PathBuf::from(r"\\wsl.localhost\Ubuntu\home\secret.txt"),
            PathBuf::from(r"\\wsl$\Ubuntu\home\secret.txt"),
            ads,
        ];

        for path in paths {
            let presence = direct_local_path_presence_with_probe(&path, |_| {
                probes.set(probes.get() + 1);
                DirectLocalPathPresence::Absent
            });
            assert!(
                matches!(presence, DirectLocalPathPresence::Ambiguous(_)),
                "{path:?}: {presence:?}"
            );
        }
        assert_eq!(
            probes.get(),
            0,
            "an unsafe path reached the filesystem probe"
        );
    }

    #[cfg(windows)]
    #[test]
    fn direct_local_presence_pins_every_ancestor_until_the_leaf_is_opened() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let temp = tempfile::tempdir().unwrap();
        let outer = temp.path().join("outer");
        let inner = outer.join("inner");
        fs::create_dir_all(&inner).unwrap();
        let leaf = inner.join("reviewed.txt");
        fs::write(&leaf, b"reviewed bytes").unwrap();
        let moved = temp.path().join("moved");
        let attempted = std::sync::Arc::new(AtomicBool::new(false));
        let blocked = std::sync::Arc::new(AtomicBool::new(false));
        let hook_outer = outer.clone();
        let hook_moved = moved.clone();
        let hook_attempted = attempted.clone();
        let hook_blocked = blocked.clone();
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::AfterPresenceAncestorsPinned {
                hook_attempted.store(true, Ordering::SeqCst);
                hook_blocked.store(
                    fs::rename(&hook_outer, &hook_moved).is_err(),
                    Ordering::SeqCst,
                );
            }
        })));

        let presence = direct_local_path_presence(&leaf);
        set_test_hook(None);
        assert!(matches!(
            presence,
            DirectLocalPathPresence::Present {
                is_directory: false,
                ..
            }
        ));
        assert!(attempted.load(Ordering::SeqCst));
        assert!(
            blocked.load(Ordering::SeqCst),
            "an outer ancestor was renameable while the presence probe was live"
        );
        assert_eq!(fs::read(&leaf).unwrap(), b"reviewed bytes");

        // The pins belong only to the observation and are released afterwards.
        fs::rename(&outer, &moved).unwrap();
        assert_eq!(
            fs::read(moved.join("inner").join("reviewed.txt")).unwrap(),
            b"reviewed bytes"
        );
    }

    #[cfg(windows)]
    #[test]
    fn direct_local_presence_is_ambiguous_below_a_junction_and_never_follows_it() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let outside = temp.path().join("outside");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&outside).unwrap();
        let outside_file = outside.join("secret.txt");
        fs::write(&outside_file, b"outside bytes").unwrap();
        let linked = project.join("linked");
        create_test_junction(&outside, &linked);

        let presence = direct_local_path_presence(&linked.join("secret.txt"));
        assert!(
            matches!(presence, DirectLocalPathPresence::Ambiguous(_)),
            "{presence:?}"
        );
        assert_eq!(fs::read(&outside_file).unwrap(), b"outside bytes");
        fs::remove_dir(&linked).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn direct_local_presence_proves_absence_only_below_a_pinned_local_parent() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing").join("leaf.txt");
        assert_eq!(
            direct_local_path_presence(&missing),
            DirectLocalPathPresence::Absent
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_directory_comparison_accepts_an_alias_but_rejects_another_object() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("RecycleBinAuthority");
        let other = temp.path().join("OtherDirectory");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&other).unwrap();
        let alias = temp.path().join("recyclebinauthority");

        assert!(same_direct_local_directory(&bin, &alias).unwrap());
        assert!(!same_direct_local_directory(&bin, &other).unwrap());
    }

    #[test]
    fn create_initialization_failure_removes_the_exact_new_object() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("create-fault.bin");
        set_test_fault(Some(FaultPoint::CreateAfterHandle));
        let result = write_new(&destination, b"never committed");
        set_test_fault(None);
        assert!(result.is_err());
        assert!(!destination.exists());
    }

    #[test]
    fn copy_failure_after_create_removes_the_exact_new_object() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("source.bin");
        let destination = dir.path().join("copy-fault.bin");
        fs::write(&source_path, b"reviewed source").unwrap();
        let mut source = BoundFile::open_read(&source_path).unwrap();
        let hash = source.hash().unwrap();
        set_test_fault(Some(FaultPoint::CopyAfterCreate));
        let result = copy_to_new(&mut source, &destination, &hash);
        set_test_fault(None);
        assert!(result.is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read(source_path).unwrap(), b"reviewed source");
    }

    #[test]
    fn write_failure_after_create_removes_the_exact_new_object() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("write-fault.bin");
        set_test_fault(Some(FaultPoint::WriteAfterCreate));
        let result = write_new(&destination, b"partially written");
        set_test_fault(None);
        assert!(result.is_err());
        assert!(!destination.exists());
    }

    #[test]
    fn archive_container_promotes_exact_create_new_object_without_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let partial = dir.path().join("object.partial");
        let final_path = dir.path().join("object.chobj");
        let mut container = ObjectArchiveContainer::create_new(&partial).unwrap();
        let created = container.created.as_mut().unwrap();
        created.file.write_all(b"object archive v2").unwrap();
        created.file.sync_all().unwrap();
        let expected_stamp = platform_file_stamp(&created.file).unwrap();
        let expected_hash = hash_open_file(&mut created.file).unwrap();
        let committed = container
            .verify_and_commit(&final_path, &expected_stamp, &expected_hash)
            .unwrap();
        assert_eq!(committed.hash(), expected_hash);
        assert_eq!(committed.stamp(), &expected_stamp);
        let committed_path = committed.path().to_path_buf();
        // The archive authority deliberately retains a no-sharing proof handle.
        // Close it before reopening the pathname as an ordinary reader.
        drop(committed);
        assert_eq!(fs::read(committed_path).unwrap(), b"object archive v2");
        assert!(!partial.exists());

        let raced_partial = dir.path().join("raced.partial");
        let occupied_final = dir.path().join("occupied.chobj");
        fs::write(&occupied_final, b"occupant").unwrap();
        let mut raced = ObjectArchiveContainer::create_new(&raced_partial).unwrap();
        let created = raced.created.as_mut().unwrap();
        created.file.write_all(b"must be cleaned").unwrap();
        created.file.sync_all().unwrap();
        let stamp = platform_file_stamp(&created.file).unwrap();
        let hash = hash_open_file(&mut created.file).unwrap();
        assert!(raced
            .verify_and_commit(&occupied_final, &stamp, &hash)
            .is_err());
        assert_eq!(fs::read(occupied_final).unwrap(), b"occupant");
        assert!(!raced_partial.exists());
    }

    #[cfg(windows)]
    #[test]
    fn abandoned_archive_partial_is_removed_by_its_create_handle_close() {
        let dir = tempfile::tempdir().unwrap();
        let partial = dir.path().join("abandoned.partial");
        let mut container = ObjectArchiveContainer::create_new(&partial).unwrap();
        let mut created = container.created.take().unwrap();
        created.file.write_all(b"unproved archive bytes").unwrap();
        created.file.sync_all().unwrap();

        // Bypass ObjectArchiveContainer::drop's explicit cleanup. Closing the
        // CREATE_NEW file object alone models the OS closing handles after a
        // parent/helper crash and must still remove the partial.
        drop(created);
        drop(container);
        assert!(!partial.exists());
    }

    #[test]
    fn local_path_validation_rejects_parent_traversal_before_touch() {
        let dir = tempfile::tempdir().unwrap();
        let unsafe_path = dir.path().join("safe").join("..").join("outside.bin");
        assert_eq!(
            validate_local_mutation_path(&unsafe_path)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!dir.path().join("outside.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn local_path_validation_rejects_remote_and_device_namespaces_without_probing() {
        for path in [
            Path::new(r"\\server\share\must-not-probe.bin"),
            Path::new(r"\\?\UNC\server\share\must-not-probe.bin"),
            Path::new(r"\\.\C:\must-not-probe.bin"),
            Path::new(r"\\?\GLOBALROOT\Device\HarddiskVolume1\must-not-probe.bin"),
        ] {
            assert!(
                validate_local_mutation_path(path).is_err(),
                "{}",
                path.display()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn local_path_validation_rejects_ads_syntax_before_touch() {
        let dir = tempfile::tempdir().unwrap();
        let ordinary = dir.path().join("ordinary.bin");
        fs::write(&ordinary, b"ordinary").unwrap();
        let ads = PathBuf::from(format!("{}:secret", ordinary.display()));
        assert_eq!(
            validate_local_mutation_path(&ads).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(!PathBuf::from(format!("{}:secret", ordinary.display())).exists());
    }

    #[cfg(windows)]
    #[test]
    fn bound_handles_reject_real_file_and_directory_ads() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let directory = dir.path().join("folder");
        fs::write(&source, b"ordinary").unwrap();
        fs::create_dir(&directory).unwrap();

        for ads in [
            format!("{}:secret", source.display()),
            format!("{}:secret", directory.display()),
        ] {
            let mut stream = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(ads)
                .unwrap();
            stream
                .write_all(b"metadata not represented by manifest")
                .unwrap();
        }

        let file_error = BoundFile::open_read(&source).unwrap_err();
        assert_eq!(file_error.kind(), io::ErrorKind::PermissionDenied);
        assert!(file_error.to_string().contains("stream"));

        let directory_error = BoundDirectory::open_for_delete(&directory).unwrap_err();
        assert_eq!(directory_error.kind(), io::ErrorKind::PermissionDenied);
        assert!(directory_error.to_string().contains("stream"));
        assert!(source.exists());
        assert!(directory.exists());
    }

    #[cfg(windows)]
    #[test]
    fn object_archive_proof_separately_binds_and_inventories_ads() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let directory = dir.path().join("folder");
        fs::write(&source, b"ordinary").unwrap();
        fs::create_dir(&directory).unwrap();
        for ads in [
            format!("{}:secret", source.display()),
            format!("{}:secret", directory.display()),
        ] {
            let mut stream = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(ads)
                .unwrap();
            stream.write_all(b"preserved ADS payload").unwrap();
        }

        let (file, _) = platform_open_archive_object(&source, false, false).unwrap();
        let file_stamp = platform_file_stamp(&file).unwrap();
        let file_hash = hash_open_file(&mut file.try_clone().unwrap()).unwrap();
        drop(file);
        let file_proof =
            BoundObjectProof::open_for_archive(&source, &file_stamp, &file_hash).unwrap();
        assert!(!file_proof.is_directory());
        assert!(file_proof.stream_count() >= 2);
        assert!(file_proof.stream_logical_bytes() > file_stamp.bytes);

        let (directory_file, _) = platform_open_archive_object(&directory, false, false).unwrap();
        let directory_stamp = platform_file_stamp(&directory_file).unwrap();
        drop(directory_file);
        let directory_proof = BoundObjectProof::open_for_archive(
            &directory,
            &directory_stamp,
            blake3::hash(&[]).to_hex().as_ref(),
        )
        .unwrap();
        assert!(directory_proof.is_directory());
        assert!(directory_proof.stream_count() >= 1);
        assert!(directory_proof.stream_logical_bytes() > 0);

        // The legacy/content-only primitive remains fail-closed for the same
        // source: archive support did not relax its global ADS invariant.
        assert!(BoundFile::open_read(&source).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn final_disposition_refuses_preexisting_hardlink_before_arming() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let raced_link = dir.path().join("raced-link.bin");
        fs::write(&source, b"must remain through both links").unwrap();
        let proof = bound_final_object(&source);

        // NTFS permits this even though the exact source handle is already open
        // with no write/delete sharing. This is the race the final post-arm proof
        // must close.
        // `std::fs::hard_link` is the Rust standard library's CreateHardLinkW
        // path on Windows. Before delete-pending it succeeds on this held object.
        fs::hard_link(&source, &raced_link).unwrap();
        let error = proof.delete_exact().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("hardlink topology"));
        assert_eq!(
            fs::read(&source).unwrap(),
            b"must remain through both links"
        );
        assert_eq!(
            fs::read(&raced_link).unwrap(),
            b"must remain through both links"
        );
    }

    #[cfg(windows)]
    #[test]
    fn final_disposition_post_arm_proof_catches_a_hardlink_won_after_precheck() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let raced_link = dir.path().join("raced-link.bin");
        fs::write(&source, b"must remain through both links").unwrap();
        let proof = bound_final_object(&source);

        validate_final_disposition_profile(&proof.file, false, None).unwrap();
        fs::hard_link(&source, &raced_link).unwrap();
        let disposition_mode = platform_arm_delete_on_close(&proof.file).unwrap();
        let error = validate_final_disposition_profile(&proof.file, true, Some(disposition_mode))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("hardlink topology"));
        // Extended disposition retains both names (2, expected 1); legacy
        // disposition removes the armed name from the live count (1, expected 0).
        // Either mode therefore detects the raced second link on the same handle.
        platform_cancel_delete_on_close_mode(&proof.file, disposition_mode).unwrap();
        drop(proof);

        assert_eq!(
            fs::read(&source).unwrap(),
            b"must remain through both links"
        );
        assert_eq!(
            fs::read(&raced_link).unwrap(),
            b"must remain through both links"
        );
    }

    #[cfg(windows)]
    #[test]
    fn delete_pending_blocks_late_hardlink_and_ads_creation_on_the_bound_object() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let late_link = dir.path().join("late-link.bin");
        let late_ads = PathBuf::from(format!("{}:late", source.display()));
        fs::write(&source, b"reviewed bytes").unwrap();
        let proof = bound_final_object(&source);

        let disposition_mode = platform_arm_delete_on_close(&proof.file).unwrap();
        // The matching CreateHardLinkW path must now be refused.
        assert!(fs::hard_link(&source, &late_link).is_err());
        assert!(std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&late_ads)
            .and_then(|mut stream| stream.write_all(b"late metadata"))
            .is_err());
        validate_final_disposition_profile(&proof.file, true, Some(disposition_mode)).unwrap();
        platform_cancel_delete_on_close_mode(&proof.file, disposition_mode).unwrap();
        drop(proof);

        assert_eq!(fs::read(&source).unwrap(), b"reviewed bytes");
        assert!(!late_link.exists());
        assert!(fs::read(&late_ads).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn cancel_failure_fault_keeps_the_exact_handle_delete_pending_until_retried() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        fs::write(&source, b"reviewed bytes").unwrap();
        let proof = bound_final_object(&source);

        let disposition_mode = platform_arm_delete_on_close(&proof.file).unwrap();
        set_test_fault(Some(FaultPoint::CancelDeleteOnClose));
        let error =
            platform_cancel_delete_on_close_mode(&proof.file, disposition_mode).unwrap_err();
        set_test_fault(None);
        assert!(error.to_string().contains("cancellation fault"));
        validate_final_disposition_profile(&proof.file, true, Some(disposition_mode)).unwrap();

        // The deterministic fault models the dangerous branch without leaking the
        // handle from the test process. A real caller cannot treat the earlier error
        // as preservation; only a proved retry returns the object to a safe state.
        platform_cancel_delete_on_close_mode(&proof.file, disposition_mode).unwrap();
        validate_final_disposition_profile(&proof.file, false, None).unwrap();
        drop(proof);
        assert_eq!(fs::read(&source).unwrap(), b"reviewed bytes");
    }

    #[cfg(windows)]
    #[test]
    fn exclusive_final_rebind_refuses_an_existing_compatible_reader() {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        fs::write(&source, b"reviewed bytes").unwrap();
        let (stamp, hash) = inspect_local_mutation_file(&source).unwrap();
        let proof = BoundObjectProof::open_for_archive_delete(&source, &stamp, &hash).unwrap();
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&source)
            .unwrap();

        let error = proof.detach_exclusive_for_final_disposition().unwrap_err();
        assert!(matches!(error.raw_os_error(), Some(32 | 33)));
        drop(reader);

        let proof = BoundObjectProof::open_for_archive_delete(&source, &stamp, &hash).unwrap();
        let exclusive = proof.detach_exclusive_for_final_disposition().unwrap();
        exclusive.validate_final_disposition_prearm().unwrap();
        drop(exclusive);
        assert_eq!(fs::read(&source).unwrap(), b"reviewed bytes");
    }

    #[cfg(windows)]
    #[test]
    fn detached_share_zero_child_and_parent_handles_coexist_without_error_32() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let child = root.join("child.bin");
        fs::create_dir(&root).unwrap();
        fs::write(&child, b"bottom-up topology").unwrap();

        // Direct-chunk topology: both helper sources are share-compatible and
        // ancestor-free, and the child permits the helper's privileged read
        // reopen. Final target rebinds then coexist without error 32.
        let child_helper = bound_helper_object(&child);
        let helper_reopen = platform_open_archive_object(&child, false, false)
            .unwrap()
            .0;
        drop(helper_reopen);
        let root_helper = bound_helper_object(&root);
        let child_final = child_helper.detach_exclusive_target().unwrap();
        let root_final = root_helper.detach_exclusive_target().unwrap();
        child_final.validate_final_disposition_prearm().unwrap();
        root_final.validate_final_disposition_prearm().unwrap();
        assert_ne!(
            child_final.raw_handle_value(),
            root_final.raw_handle_value()
        );
        drop(child_final);
        drop(root_final);

        // Production direct-chunk order: keep the parent's helper source,
        // acquire and dispose the child target first, then permit only that
        // internally caused directory drift before acquiring the empty parent
        // target. This exercises the real bottom-up transition, not only the
        // ability to hold two different FILE_OBJECTs simultaneously.
        let direct_root = dir.path().join("direct-root");
        let direct_child = direct_root.join("child.bin");
        fs::create_dir(&direct_root).unwrap();
        fs::write(&direct_child, b"direct chunk").unwrap();
        let child_helper = bound_helper_object(&direct_child);
        let mut root_helper = bound_helper_object(&direct_root);
        child_helper
            .detach_exclusive_for_final_disposition()
            .unwrap()
            .delete_exact()
            .unwrap();
        assert!(!direct_child.exists());
        root_helper
            .authorize_internal_directory_time_drift()
            .unwrap();
        root_helper
            .detach_exclusive_for_final_disposition()
            .unwrap()
            .delete_exact()
            .unwrap();
        assert!(!direct_root.exists());

        // Split-chunk topology: the child proof is fully released before the
        // parent is rebound later. This must use the same detached primitive.
        let child_final = bound_helper_object(&child)
            .detach_exclusive_target()
            .unwrap();
        child_final.validate_final_disposition_prearm().unwrap();
        drop(child_final);
        let root_final = bound_helper_object(&root)
            .detach_exclusive_target()
            .unwrap();
        root_final.validate_final_disposition_prearm().unwrap();
        drop(root_final);
    }

    #[cfg(windows)]
    #[test]
    fn production_empty_directory_proof_enumerates_the_exclusive_bound_handle() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty");
        fs::create_dir(&empty).unwrap();
        let mut proof = bound_final_object(&empty);
        proof.authorize_internal_directory_time_drift().unwrap();

        // `detach` opens the target share-zero before checking emptiness. This
        // succeeds only if production enumerates that handle, never the path.
        let exclusive = proof.detach_exclusive_for_final_disposition().unwrap();
        exclusive.validate_final_disposition_prearm().unwrap();
        drop(exclusive);

        let nonempty = dir.path().join("nonempty");
        fs::create_dir(&nonempty).unwrap();
        fs::write(nonempty.join("unknown.bin"), b"unknown child").unwrap();
        let mut proof = bound_final_object(&nonempty);
        proof.authorize_internal_directory_time_drift().unwrap();
        let error = proof.detach_exclusive_for_final_disposition().unwrap_err();
        assert!(error.to_string().contains("unknown or undisposed child"));
        assert_ne!(error.raw_os_error(), Some(32));
    }

    #[cfg(windows)]
    #[test]
    fn guardian_receipt_reader_rejects_a_reparse_path_before_fileid_trust() {
        use std::os::windows::fs::symlink_file;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("receipt-target.bin");
        let redirected = dir.path().join("receipt-reparse.bin");
        fs::write(&target, b"synthetic durable receipt").unwrap();
        let target_file = platform_open_existing_file(&target, false).unwrap();
        let stamp = platform_file_stamp(&target_file).unwrap();
        drop(target_file);

        match symlink_file(&target, &redirected) {
            Ok(()) => {
                let error = read_exact_guardian_receipt(&redirected, &stamp, 4096).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                assert!(error.to_string().contains("reparse"));
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
                ) || error.raw_os_error() == Some(1314) =>
            {
                // Windows may disable unprivileged symlink creation. The exact
                // production attribute predicate used by the receipt reader is
                // still deterministic and must reject the symlink reparse tag.
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                assert!(!windows_handle_attributes_are_local(
                    FILE_ATTRIBUTE_REPARSE_POINT,
                    0xA000_000C,
                ));
            }
            Err(error) => panic!("unexpected symlink fixture failure: {error}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn guardian_duplicate_cancels_after_parent_drop_and_parent_cancel_fault() {
        use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _};
        use windows_sys::Win32::Foundation::{
            DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let raced_link = dir.path().join("raced-link.bin");
        fs::write(&source, b"must survive parent death").unwrap();
        let (stamp, hash) = inspect_local_mutation_file(&source).unwrap();
        let proof = BoundObjectProof::open_for_archive_delete(&source, &stamp, &hash)
            .unwrap()
            .detach_exclusive_for_final_disposition()
            .unwrap();
        proof.validate_final_disposition_prearm().unwrap();

        let mut duplicate = std::ptr::null_mut();
        let duplicated = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                proof.file.as_raw_handle() as HANDLE,
                GetCurrentProcess(),
                &mut duplicate,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        assert_ne!(duplicated, 0);
        assert!(!duplicate.is_null() && duplicate != INVALID_HANDLE_VALUE);
        let guardian = unsafe { File::from_raw_handle(duplicate as _) };
        assert_eq!(platform_file_stamp(&guardian).unwrap(), stamp);

        // CreateHardLinkW can win despite the exclusive default-stream handle;
        // the same-handle post-arm proof must reject it.
        fs::hard_link(&source, &raced_link).unwrap();
        let mode = proof.arm_final_disposition().unwrap();
        assert!(proof.validate_armed_final_disposition(mode).is_err());

        set_test_fault(Some(FaultPoint::CancelDeleteOnClose));
        assert!(proof.cancel_final_disposition(mode).is_err());
        set_test_fault(None);

        // Model abrupt parent termination: its armed handle closes, but the
        // independently duplicated guardian handle keeps the FILE_OBJECT live.
        drop(proof);
        guardian_cancel_delete_on_close(&guardian, Some(mode)).unwrap();
        assert!(!guardian_delete_pending(&guardian).unwrap());
        drop(guardian);

        assert_eq!(fs::read(&source).unwrap(), b"must survive parent death");
        assert_eq!(fs::read(&raced_link).unwrap(), b"must survive parent death");
    }

    #[cfg(windows)]
    #[test]
    fn final_disposition_cancels_when_an_ads_writer_wins_the_pre_arm_race() {
        use std::io::Write as _;
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.bin");
        let raced_ads = PathBuf::from(format!("{}:raced", source.display()));
        fs::write(&source, b"reviewed bytes").unwrap();
        let proof = bound_final_object(&source);

        // Model the exact pre-arm interval: the initial same-handle profile is
        // clean, then another stream wins the race before disposition is armed.
        validate_final_disposition_profile(&proof.file, false, None).unwrap();
        let mut writer = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&raced_ads)
            .unwrap();
        writer.write_all(b"before delete-pending").unwrap();

        let disposition_mode = platform_arm_delete_on_close(&proof.file).unwrap();
        // An already-open stream handle can remain writable even though NTFS now
        // refuses new stream opens. That is why re-checking only the default stream
        // bytes is insufficient and the post-arm stream inventory is mandatory.
        writer.write_all(b"; after delete-pending").unwrap();
        let error = validate_final_disposition_profile(&proof.file, true, Some(disposition_mode))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("stream"));
        platform_cancel_delete_on_close_mode(&proof.file, disposition_mode).unwrap();
        drop(proof);
        drop(writer);

        assert_eq!(fs::read(&source).unwrap(), b"reviewed bytes");
        assert_eq!(
            fs::read(&raced_ads).unwrap(),
            b"before delete-pending; after delete-pending"
        );
    }

    #[cfg(windows)]
    #[test]
    fn final_disposition_keeps_named_stream_objects_but_deletes_plain_files_and_directories() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().unwrap();
        let with_ads = dir.path().join("with-ads.bin");
        let ads = PathBuf::from(format!("{}:preserved", with_ads.display()));
        fs::write(&with_ads, b"default stream").unwrap();
        let mut stream = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&ads)
            .unwrap();
        stream.write_all(b"named stream").unwrap();
        drop(stream);

        let error = bound_final_object(&with_ads).delete_exact().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("stream"));
        assert_eq!(fs::read(&with_ads).unwrap(), b"default stream");
        assert_eq!(fs::read(&ads).unwrap(), b"named stream");

        let directory_with_ads = dir.path().join("directory-with-ads");
        fs::create_dir(&directory_with_ads).unwrap();
        let directory_ads = PathBuf::from(format!("{}:preserved", directory_with_ads.display()));
        let mut stream = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&directory_ads)
            .unwrap();
        stream.write_all(b"directory named stream").unwrap();
        drop(stream);

        let error = bound_final_object(&directory_with_ads)
            .delete_exact()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("stream"));
        assert!(directory_with_ads.is_dir());
        assert_eq!(fs::read(&directory_ads).unwrap(), b"directory named stream");

        let plain = dir.path().join("plain.bin");
        fs::write(&plain, b"plain").unwrap();
        bound_final_object(&plain).delete_exact().unwrap();
        assert!(!plain.exists());

        let empty_directory = dir.path().join("empty-directory");
        fs::create_dir(&empty_directory).unwrap();
        bound_final_object(&empty_directory).delete_exact().unwrap();
        assert!(!empty_directory.exists());
    }

    #[cfg(windows)]
    #[test]
    fn object_archive_scratch_cleanup_still_disposes_an_object_with_ads() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("roundtrip-scratch.bin");
        let ads = PathBuf::from(format!("{}:roundtrip", scratch.display()));
        fs::write(&scratch, b"restored default stream").unwrap();
        let mut stream = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&ads)
            .unwrap();
        stream.write_all(b"restored named stream").unwrap();
        drop(stream);

        let (scratch_handle, directory) =
            platform_open_archive_object(&scratch, true, false).unwrap();
        assert!(!directory);
        platform_dispose_handle(scratch_handle).unwrap();
        assert!(!scratch.exists());
        assert!(fs::read(&ads).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn mapped_remote_drive_types_are_not_local_mutation_drives() {
        use windows_sys::Win32::System::WindowsProgramming::{
            DRIVE_CDROM, DRIVE_FIXED, DRIVE_NO_ROOT_DIR, DRIVE_RAMDISK, DRIVE_REMOTE,
            DRIVE_REMOVABLE, DRIVE_UNKNOWN,
        };

        assert!(windows_drive_type_is_local(DRIVE_FIXED));
        assert!(windows_drive_type_is_local(DRIVE_REMOVABLE));
        assert!(windows_drive_type_is_local(DRIVE_RAMDISK));
        for drive_type in [DRIVE_REMOTE, DRIVE_CDROM, DRIVE_UNKNOWN, DRIVE_NO_ROOT_DIR] {
            assert!(!windows_drive_type_is_local(drive_type));
        }
    }

    #[cfg(windows)]
    #[test]
    fn folder_alias_drive_letters_are_not_local_mutation_drives() {
        let volume: Vec<u16> = r"\Device\HarddiskVolume3"
            .encode_utf16()
            .chain([0, 0])
            .collect();
        let folder: Vec<u16> = r"\??\C:\project\subdir"
            .encode_utf16()
            .chain([0, 0])
            .collect();
        let device_subfolder: Vec<u16> = r"\Device\HarddiskVolume3\project"
            .encode_utf16()
            .chain([0, 0])
            .collect();
        assert!(dos_device_is_volume(&volume));
        assert!(!dos_device_is_volume(&folder));
        assert!(!dos_device_is_volume(&device_subfolder));
        assert!(!dos_device_is_volume(&[]));
        assert!(!dos_device_is_volume(&[0]));
    }

    #[cfg(windows)]
    #[test]
    fn cloud_recall_and_reparse_attributes_are_rejected_individually() {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
        };

        assert!(windows_handle_attributes_are_local(0, 0));
        for attributes in [
            FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            assert!(!windows_handle_attributes_are_local(attributes, 0));
        }
        assert!(!windows_handle_attributes_are_local(0, 0xA000_000C));
    }

    #[cfg(windows)]
    #[test]
    fn scratch_root_allows_sibling_writable_binds_of_the_same_directory() {
        let dir = tempfile::tempdir().unwrap();
        let first = BoundScratchRoot::open(dir.path()).unwrap();
        let second = BoundScratchRoot::open(dir.path()).expect(
            "a second scratch bind of the same backup destination must succeed while the first handle is still held",
        );
        assert!(first.stamp().same_object(second.stamp()));
        drop(second);
        drop(first);
    }

    #[cfg(windows)]
    #[test]
    fn prepare_like_sibling_binds_share_one_backup_destination() {
        let destination = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        fs::write(source.path().join("held.bin"), b"held").unwrap();
        let first_containment =
            bind_destination_outside_directory(destination.path(), source.path()).unwrap();
        let first_scratch = BoundScratchRoot::open(destination.path()).unwrap();
        let archive_root = destination.path().join(".codehangar-object-archive-v2");
        let first_archive =
            ObjectArchiveContainer::create_new(&archive_root.join("entry-0000000000000001.chobj"))
                .unwrap();
        let second_containment =
            bind_destination_outside_directory(destination.path(), source.path()).unwrap();
        let second_scratch = BoundScratchRoot::open(destination.path()).expect(
            "a second prepared item must rebind the same verified-backup destination while the first item still holds it",
        );
        let second_archive =
            ObjectArchiveContainer::create_new(&archive_root.join("entry-0000000000000002.chobj"))
                .unwrap();
        assert!(first_scratch.stamp().same_object(second_scratch.stamp()));
        drop((
            second_archive,
            second_scratch,
            second_containment,
            first_archive,
            first_scratch,
            first_containment,
        ));
    }

    /// Code Hangar writes into the destination folder itself after binding it, so its
    /// LastWriteTime is not part of the scratch-root stamp.
    /// A rebind after those writes must yield the identical stamp, or every
    /// capability after the first write and every later lazy chunk is refused.
    #[cfg(windows)]
    #[test]
    fn scratch_root_stamp_is_identity_only_and_survives_the_pipelines_own_writes() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("backup");
        fs::create_dir(&destination).unwrap();
        let aged = age_directory_for_test(&destination).unwrap();

        let first = BoundScratchRoot::open(&destination).unwrap();
        assert_eq!(first.stamp().volume_id, aged.volume_id);
        assert_eq!(first.stamp().file_id, aged.file_id);
        assert_eq!(first.stamp().bytes, 0);
        assert_eq!(first.stamp().modified_unix_seconds, None);

        // What one run writes into the destination: the archive folder on first
        // use, then roundtrip leaves. Holding many leaves at once also grows the
        // directory index, the way a destination with existing content does.
        let archive_partial = destination
            .join(".codehangar-object-archive-v2")
            .join("entry-0000000000000001.chobj");
        let archive = ObjectArchiveContainer::create_new(&archive_partial).unwrap();
        let leaves = (0..64u32)
            .map(|index| {
                destination.join(crate::elevated_protocol::scratch_leaf_for_capability(
                    &"ab".repeat(32),
                    index,
                ))
            })
            .collect::<Vec<_>>();
        for leaf in &leaves {
            fs::write(leaf, b"").unwrap();
        }
        for leaf in &leaves {
            fs::remove_file(leaf).unwrap();
        }
        let moved = raw_directory_stamp_for_test(&destination).unwrap();
        assert!(moved.same_object(&aged));
        assert_ne!(
            moved.modified_unix_seconds, aged.modified_unix_seconds,
            "the pipeline's own writes must move the destination's LastWriteTime"
        );
        assert_ne!(
            moved.bytes, aged.bytes,
            "64 leaf names must grow the destination's directory index"
        );

        let second = BoundScratchRoot::open(&destination).unwrap();
        assert_eq!(
            second.stamp(),
            first.stamp(),
            "a rebind after the pipeline's own writes must authorize the same directory"
        );
        drop((archive, second, first));
    }

    #[cfg(windows)]
    #[test]
    fn create_new_refuses_a_destination_raced_in_at_the_hook() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("source.bin");
        let destination = dir.path().join("destination.bin");
        fs::write(&source_path, b"source").unwrap();
        let mut source = BoundFile::open_read(&source_path).unwrap();
        let hash = source.hash().unwrap();
        let raced = destination.clone();
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::BeforeDestinationCreate {
                fs::write(&raced, b"raced occupant").unwrap();
            }
        })));
        let result = copy_to_new(&mut source, &destination, &hash);
        set_test_hook(None);
        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"raced occupant");
    }

    #[cfg(windows)]
    #[test]
    fn bound_source_denies_path_replacement_after_hash() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("source.bin");
        let destination = dir.path().join("destination.bin");
        let displaced = dir.path().join("displaced.bin");
        fs::write(&source_path, b"reviewed").unwrap();
        let mut source = BoundFile::open_for_move(&source_path).unwrap();
        let hash = source.hash().unwrap();
        let raced_source = source_path.clone();
        let raced_displaced = displaced.clone();
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::AfterSourceBoundAndHashed {
                assert!(fs::rename(&raced_source, &raced_displaced).is_err());
                assert!(!raced_displaced.exists());
            }
        })));
        let prepared = source.prepare_move(&destination, &hash).unwrap();
        set_test_hook(None);
        assert_eq!(prepared.kind(), MoveKind::Rename);
        assert_eq!(fs::read(destination).unwrap(), b"reviewed");
    }

    #[cfg(windows)]
    fn set_read_only_for_test(path: &Path, read_only: bool) {
        let mut permissions = fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(read_only);
        fs::set_permissions(path, permissions).unwrap();
    }

    /// `platform_dispose_handle` must not return the ON_CLOSE arm's access-denied
    /// error for a read-only file before its pending-now fallback runs, or purge and
    /// recovery's exact-handle delete could never remove a read-only object.
    #[cfg(windows)]
    #[test]
    fn read_only_file_deleted_by_delete_exact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ro.txt");
        fs::write(&path, b"read-only reviewed bytes").unwrap();
        set_read_only_for_test(&path, true);
        let mut held = BoundFile::open_for_move(&path).unwrap();
        let hash = held.hash().unwrap();
        let result = held.delete_exact(&hash);
        if path.exists() {
            set_read_only_for_test(&path, false);
        }
        result.unwrap();
        assert!(!path.exists());
    }

    /// The kernel's own long spelling of `path` (no `\\?\` prefix), so names
    /// Windows reports can be compared with paths the test builds.
    #[cfg(windows)]
    fn long_path(path: &Path) -> PathBuf {
        strip_verbatim_drive_prefix(&fs::canonicalize(path).unwrap())
    }

    /// Recovery's "Delete permanently" accepts downloaded
    /// files. A file whose only named stream is its download mark
    /// reaches final disposition; the share-zero target holds the mark
    /// deny-write from its final bind until it closes.
    #[cfg(windows)]
    #[test]
    fn final_target_holds_its_download_mark_deny_write_through_disposition() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloaded.zip");
        fs::write(&path, b"downloaded bytes").unwrap();
        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        write_named_stream(&path, "Zone.Identifier", mark);
        let (stamp, hash, _) = inspect_local_mutation_object_for_test(&path).unwrap();
        let expected = blake3::hash(mark).to_hex().to_string();

        let helper_source = BoundObjectProof::open_for_archive(&path, &stamp, &hash).unwrap();
        assert!(helper_source.matches_final_stream_profile());
        assert_eq!(
            helper_source.download_mark_blake3(),
            Some(expected.as_str())
        );
        drop(helper_source);

        let proof = BoundObjectProof::open_for_archive_delete(&path, &stamp, &hash)
            .unwrap()
            .detach_exclusive_for_final_disposition()
            .unwrap();
        assert!(proof.matches_final_stream_profile());
        assert_eq!(proof.download_mark_blake3(), Some(expected.as_str()));
        let writer = fs::OpenOptions::new()
            .write(true)
            .open(format!("{}:Zone.Identifier", path.display()));
        assert_eq!(
            writer.unwrap_err().raw_os_error(),
            Some(32),
            "no other handle may write the held mark"
        );
        assert_eq!(read_named_stream(&path, "Zone.Identifier").unwrap(), mark);
        // Without the explicit allowance (a guardian bound without it, or the
        // strict profile) the same target is still refused.
        assert!(validate_final_disposition_profile(&proof.file, false, None).is_err());

        proof.validate_final_disposition_prearm().unwrap();
        let mode = proof.arm_final_disposition().unwrap();
        proof.validate_armed_final_disposition(mode).unwrap();
        assert!(validate_final_disposition_profile(&proof.file, true, Some(mode)).is_err());
        proof.close_proved_final_disposition();
        assert!(!path.exists());
    }

    /// Only one download mark of at most 64 KiB is released. Any other named
    /// stream, alone or next to a mark, and an oversized mark keep the object.
    #[cfg(windows)]
    #[test]
    fn final_target_refuses_every_named_stream_but_one_download_mark() {
        let dir = tempfile::tempdir().unwrap();
        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n".to_vec();
        let oversized = vec![b'x'; DOWNLOAD_MARK_MAX_BYTES as usize + 1];
        let cases = [
            ("other", vec![("secret", b"hidden".to_vec())]),
            (
                "mark-and-other",
                vec![("Zone.Identifier", mark), ("secret", b"hidden".to_vec())],
            ),
            ("oversized-mark", vec![("Zone.Identifier", oversized)]),
        ];
        for (label, streams) in cases {
            let path = dir.path().join(format!("{label}.bin"));
            fs::write(&path, label.as_bytes()).unwrap();
            for (name, bytes) in &streams {
                write_named_stream(&path, name, bytes);
            }
            let (stamp, hash, _) = inspect_local_mutation_object_for_test(&path).unwrap();
            let proof = BoundObjectProof::open_for_archive_delete(&path, &stamp, &hash).unwrap();
            assert!(!proof.matches_final_stream_profile(), "{label}");
            assert_eq!(proof.download_mark_blake3(), None, "{label}");
            assert!(
                proof.detach_exclusive_for_final_disposition().is_err(),
                "{label}"
            );
            assert_eq!(fs::read(&path).unwrap(), label.as_bytes());
            for (name, bytes) in &streams {
                assert_eq!(&read_named_stream(&path, name).unwrap(), bytes, "{label}");
            }
        }
    }

    /// The mark is bound deny-write, so a writer that already holds it open
    /// keeps the object held: it could otherwise change the mark after the
    /// proof.
    #[cfg(windows)]
    #[test]
    fn download_mark_bind_refuses_an_already_open_mark_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloaded.bin");
        fs::write(&path, b"downloaded bytes").unwrap();
        write_named_stream(&path, "Zone.Identifier", b"[ZoneTransfer]\r\nZoneId=3\r\n");
        let (stamp, hash, _) = inspect_local_mutation_object_for_test(&path).unwrap();
        let writer = fs::OpenOptions::new()
            .write(true)
            .open(format!("{}:Zone.Identifier", path.display()))
            .unwrap();
        let error = BoundObjectProof::open_for_archive_delete(&path, &stamp, &hash).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "{error}");
        drop(writer);
        let proof = BoundObjectProof::open_for_archive_delete(&path, &stamp, &hash)
            .unwrap()
            .detach_exclusive_for_final_disposition()
            .unwrap();
        assert!(proof.download_mark_blake3().is_some());
    }

    /// A mark rewritten after the helper-side bind is not the mark the archive
    /// proved, so the final rebind refuses it before anything is armed.
    #[cfg(windows)]
    #[test]
    fn final_target_refuses_a_download_mark_changed_after_its_bind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloaded.bin");
        fs::write(&path, b"downloaded bytes").unwrap();
        write_named_stream(&path, "Zone.Identifier", b"[ZoneTransfer]\r\nZoneId=3\r\n");
        let (mut stamp, hash, _) = inspect_local_mutation_object_for_test(&path).unwrap();
        // Rewriting a named stream may move the object time; the identity
        // check under test here is the mark, so use the optional timestamp.
        stamp.modified_unix_seconds = None;
        let proof = BoundObjectProof::open_for_archive_delete(&path, &stamp, &hash).unwrap();
        // Same length, written in place: only the mark's bytes change.
        {
            use std::io::Write as _;
            fs::OpenOptions::new()
                .write(true)
                .open(format!("{}:Zone.Identifier", path.display()))
                .unwrap()
                .write_all(b"[ZoneTransfer]\r\nZoneId=4\r\n")
                .unwrap();
        }
        let error = proof.detach_exclusive_for_final_disposition().unwrap_err();
        assert!(error.to_string().contains("download mark"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"downloaded bytes");
    }

    #[cfg(windows)]
    fn write_named_stream(path: &Path, stream: &str, bytes: &[u8]) {
        use std::io::Write as _;
        let mut handle = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(format!("{}:{stream}", path.display()))
            .unwrap();
        handle.write_all(bytes).unwrap();
    }

    #[cfg(windows)]
    fn read_named_stream(path: &Path, stream: &str) -> io::Result<Vec<u8>> {
        fs::read(format!("{}:{stream}", path.display()))
    }

    #[cfg(windows)]
    fn is_read_only(path: &Path) -> bool {
        fs::metadata(path).unwrap().permissions().readonly()
    }

    #[cfg(windows)]
    fn create_test_junction(target: &Path, link: &Path) {
        use std::process::{Command, Stdio};
        let status = Command::new("cmd.exe")
            .arg("/d")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed with {status}");
    }

    #[test]
    fn exact_plain_tree_delete_removes_nested_files_and_directories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("owned-snapshot");
        fs::create_dir_all(root.join("nested").join("deeper")).unwrap();
        fs::write(root.join("manifest.json"), b"{}").unwrap();
        fs::write(root.join("nested").join("copy.md"), b"old text").unwrap();
        fs::write(
            root.join("nested").join("deeper").join("copy.txt"),
            b"bytes",
        )
        .unwrap();

        delete_plain_local_tree_exact(&root).unwrap();
        assert!(!root.exists());
    }

    #[cfg(windows)]
    #[test]
    fn exact_plain_tree_delete_refuses_a_junction_without_touching_its_target() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("owned-snapshot");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let outside_file = outside.join("keep.txt");
        fs::write(&outside_file, b"must stay").unwrap();
        let junction = root.join("redirect");
        create_test_junction(&outside, &junction);

        assert!(delete_plain_local_tree_exact(&root).is_err());
        assert_eq!(fs::read(&outside_file).unwrap(), b"must stay");
        assert!(root.is_dir());
        fs::remove_dir(&junction).unwrap();
        delete_plain_local_tree_exact(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn exact_plain_tree_delete_keeps_recovery_tree_when_a_file_is_open() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("owned-snapshot");
        fs::create_dir_all(&root).unwrap();
        let held_path = root.join("copy.md");
        fs::write(&held_path, b"old text").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&held_path)
            .unwrap();

        assert!(delete_plain_local_tree_exact(&root).is_err());
        assert_eq!(fs::read(&held_path).unwrap(), b"old text");
        assert!(root.is_dir());
        drop(held);
        delete_plain_local_tree_exact(&root).unwrap();
        assert!(!root.exists());
    }

    /// Reviewed facts of a plain file, as the Review & clean check records them.
    #[cfg(windows)]
    fn reviewed(path: &Path) -> ReviewDeleteFacts {
        inspect_review_delete_file(path).unwrap()
    }

    #[cfg(windows)]
    fn file_id_of(path: &Path) -> u64 {
        reviewed(path).stamp.file_id.parse().unwrap()
    }

    /// Measured before anything relies on it. Which Win32 error does
    /// `OpenFileById` return for (a) a deleted file, (b) a FileId whose MFT
    /// record was reused, and (c) a bogus volume handle? Only a code that shows
    /// up for (a) and (b) and never for (c) may mean "not found". On Windows 11
    /// 26200 NTFS it is ERROR_INVALID_PARAMETER (87) for (a) and (b), and for
    /// a valid hint on another volume too, so it is ambiguous alone: the
    /// lookup accepts it only on a hint proved to be on the expected NTFS
    /// volume, and `probe_file_identity` also needs the original path to be
    /// missing or to name another object.
    #[cfg(windows)]
    #[test]
    fn open_file_by_id_not_found_code_is_measured_and_pinned() {
        use std::os::windows::io::FromRawHandle as _;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Pipes::CreatePipe;
        use windows_sys::Win32::System::Threading::CreateEventW;

        const RECORD: u64 = 0x0000_FFFF_FFFF_FFFF;
        let dir = tempfile::tempdir().unwrap();
        let hint = platform_open_directory(dir.path()).unwrap();

        let live = dir.path().join("live.bin");
        fs::write(&live, b"live").unwrap();
        let live_stamp = reviewed(&live).stamp;
        let live_id = file_id_of(&live);
        let opened = platform_open_file_by_id(&hint, live_id).unwrap();
        assert!(platform_file_stamp(&opened)
            .unwrap()
            .same_object(&live_stamp));
        drop(opened);

        // (a) A deleted file.
        let deleted = dir.path().join("deleted.bin");
        fs::write(&deleted, b"deleted").unwrap();
        let deleted_id = file_id_of(&deleted);
        fs::remove_file(&deleted).unwrap();
        assert_eq!(
            platform_open_file_by_id(&hint, deleted_id).err(),
            Some(OPEN_FILE_BY_ID_NOT_FOUND)
        );

        // (b) NTFS usually hands the freed MFT record to the next new file, so
        // the stale reference differs from the live one only in its sequence
        // number. That reuse is typical, not guaranteed; the deterministic
        // forms below always run.
        for index in 0..256 {
            let candidate = dir.path().join(format!("reuse-{index}.bin"));
            fs::write(&candidate, b"reuse").unwrap();
            let id = file_id_of(&candidate);
            if id & RECORD == deleted_id & RECORD {
                assert_ne!(id, deleted_id);
                assert_eq!(
                    platform_open_file_by_id(&hint, deleted_id).err(),
                    Some(OPEN_FILE_BY_ID_NOT_FOUND),
                    "a reused MFT record must not open for its stale reference"
                );
                break;
            }
        }
        let sequence = live_id >> 48;
        for step in [1u64, 7] {
            let other_sequence = (sequence + step) & 0xFFFF;
            if other_sequence == 0 {
                continue;
            }
            let stale = (live_id & RECORD) | (other_sequence << 48);
            assert_eq!(
                platform_open_file_by_id(&hint, stale).err(),
                Some(OPEN_FILE_BY_ID_NOT_FOUND),
                "live record, sequence {other_sequence} instead of {sequence}"
            );
        }
        assert_eq!(
            platform_open_file_by_id(&hint, (1 << 48) | 0x0000_FFFF_FFFF_FFF0).err(),
            Some(OPEN_FILE_BY_ID_NOT_FOUND),
            "a record number past the end of the MFT"
        );

        // (c) Bogus hint handles never produce that code.
        let invalid = std::mem::ManuallyDrop::new(unsafe {
            File::from_raw_handle(INVALID_HANDLE_VALUE as _)
        });
        let invalid_code = platform_open_file_by_id(&invalid, deleted_id).err();
        assert!(invalid_code.is_some());
        assert_ne!(invalid_code, Some(OPEN_FILE_BY_ID_NOT_FOUND));

        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        assert!(!event.is_null());
        let event = unsafe { File::from_raw_handle(event as _) };
        for id in [live_id, deleted_id] {
            let code = platform_open_file_by_id(&event, id).err();
            assert!(code.is_some());
            assert_ne!(code, Some(OPEN_FILE_BY_ID_NOT_FOUND));
        }
        drop(event);

        let mut read_end = std::ptr::null_mut();
        let mut write_end = std::ptr::null_mut();
        assert_ne!(
            unsafe { CreatePipe(&mut read_end, &mut write_end, std::ptr::null(), 0) },
            0
        );
        let (read_end, write_end) = unsafe {
            (
                File::from_raw_handle(read_end as _),
                File::from_raw_handle(write_end as _),
            )
        };
        for id in [live_id, deleted_id] {
            let code = platform_open_file_by_id(&read_end, id).err();
            assert!(code.is_some());
            assert_ne!(code, Some(OPEN_FILE_BY_ID_NOT_FOUND));
        }
        drop((read_end, write_end));

        // The NUL device answers any FileId with a handle of its own; the
        // identity check refuses it.
        let nul = std::fs::OpenOptions::new()
            .read(true)
            .open(r"\\.\NUL")
            .unwrap();
        if let Ok(answer) = platform_open_file_by_id(&nul, deleted_id) {
            assert!(!platform_file_stamp(&answer)
                .map(|stamp| stamp.file_id == deleted_id.to_string())
                .unwrap_or(false));
        }
        assert!(matches!(
            lookup_file_id(&nul, &live_stamp),
            FileIdLookup::Unknown(_)
        ));

        // A valid hint on another volume: its code is not trusted, because
        // the lookup refuses any hint off the recorded volume first.
        for drive in ["D:\\", "E:\\", "F:\\"] {
            let Ok(other) = platform_open_directory(Path::new(drive)) else {
                continue;
            };
            let Ok((serial, _)) = platform_volume_facts(&other) else {
                continue;
            };
            if serial.to_string() == live_stamp.volume_id {
                continue;
            }
            let _measured = platform_open_file_by_id(&other, deleted_id).err();
            assert!(matches!(
                lookup_file_id(&other, &live_stamp),
                FileIdLookup::Unknown(_)
            ));
        }

        // What callers get.
        let deleted_stamp = FileStamp {
            volume_id: live_stamp.volume_id.clone(),
            file_id: deleted_id.to_string(),
            bytes: 7,
            modified_unix_seconds: None,
        };
        assert_eq!(
            lookup_file_id(&hint, &deleted_stamp),
            FileIdLookup::NotFoundOnVolume
        );
        let other_volume = if live_stamp.volume_id == "1" {
            "2"
        } else {
            "1"
        };
        let off_volume = FileStamp {
            volume_id: other_volume.to_string(),
            ..deleted_stamp.clone()
        };
        assert!(matches!(
            lookup_file_id(&hint, &off_volume),
            FileIdLookup::Unknown(_)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn open_by_file_id_absent_after_delete() {
        let dir = tempfile::tempdir().unwrap();
        let root = long_path(dir.path());
        let path = root.join("gone.bin");
        fs::write(&path, b"reviewed bytes").unwrap();
        let stamp = reviewed(&path).stamp;

        assert_eq!(
            open_by_file_id(&root, &stamp),
            FileIdLookup::Found {
                names: vec![path.clone()]
            }
        );
        assert_eq!(
            probe_file_identity(&path, &stamp),
            FileIdPresence::AtOriginalPath
        );

        fs::remove_file(&path).unwrap();
        assert_eq!(
            open_by_file_id(&root, &stamp),
            FileIdLookup::NotFoundOnVolume
        );
        assert_eq!(probe_file_identity(&path, &stamp), FileIdPresence::Absent);

        // A new file at the same path is another object: still absent.
        fs::write(&path, b"a new occupant").unwrap();
        assert_eq!(probe_file_identity(&path, &stamp), FileIdPresence::Absent);
        assert_eq!(fs::read(&path).unwrap(), b"a new occupant");

        // A missing parent folder is not a reason to guess.
        let deep = root.join("removed").join("deep.bin");
        fs::create_dir(root.join("removed")).unwrap();
        fs::write(&deep, b"deep").unwrap();
        let deep_stamp = reviewed(&deep).stamp;
        fs::remove_file(&deep).unwrap();
        fs::remove_dir(root.join("removed")).unwrap();
        assert_eq!(
            probe_file_identity(&deep, &deep_stamp),
            FileIdPresence::Absent
        );
    }

    #[cfg(windows)]
    #[test]
    fn probe_finds_a_renamed_or_hard_linked_file_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let root = long_path(dir.path());
        let original = root.join("original.bin");
        let renamed = root.join("renamed.bin");
        let second = root.join("second-name.bin");
        fs::write(&original, b"moved, not deleted").unwrap();
        let stamp = reviewed(&original).stamp;

        fs::rename(&original, &renamed).unwrap();
        assert_eq!(
            probe_file_identity(&original, &stamp),
            FileIdPresence::ElsewhereOnly {
                names: vec![renamed.clone()]
            }
        );

        fs::hard_link(&renamed, &second).unwrap();
        match probe_file_identity(&original, &stamp) {
            FileIdPresence::ElsewhereOnly { mut names } => {
                names.sort();
                let mut expected = vec![renamed.clone(), second.clone()];
                expected.sort();
                assert_eq!(names, expected);
            }
            other => panic!("expected both names, got {other:?}"),
        }
        assert_eq!(
            probe_file_identity(&renamed, &stamp),
            FileIdPresence::AtOriginalPath
        );
    }

    #[cfg(windows)]
    #[test]
    fn probe_never_confuses_case_sensitive_siblings_as_the_original_path() {
        use std::process::{Command, Stdio};

        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("case-sensitive-parent");
        fs::create_dir(&parent).unwrap();
        let enabled = Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&parent)
            .arg("enable")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }

        let expected_name = parent.join("file.txt");
        let occupied_original = parent.join("File.txt");
        fs::write(&expected_name, b"expected object elsewhere").unwrap();
        fs::write(&occupied_original, b"different object at original").unwrap();
        let expected = reviewed(&expected_name).stamp;

        match probe_file_identity(&occupied_original, &expected) {
            FileIdPresence::ElsewhereOnly { names } => {
                assert_eq!(names, vec![expected_name.clone()]);
            }
            other => panic!("case-distinct name must remain elsewhere, got {other:?}"),
        }
        assert_eq!(
            fs::read(&occupied_original).unwrap(),
            b"different object at original"
        );
        assert_eq!(
            fs::read(&expected_name).unwrap(),
            b"expected object elsewhere"
        );
    }

    #[cfg(windows)]
    #[test]
    fn probe_keeps_a_delete_pending_or_off_volume_file_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending.bin");
        fs::write(&path, b"held by someone else").unwrap();
        let stamp = reviewed(&path).stamp;

        // Another handle marked it for deletion but hasn't closed yet. It is
        // neither present nor gone, so the probe doesn't guess.
        let other = platform_open_existing_file(&path, true).unwrap();
        platform_set_delete_pending_now(&other).unwrap();
        assert!(matches!(
            probe_file_identity(&path, &stamp),
            FileIdPresence::Unknown(_)
        ));
        platform_cancel_delete_on_close_mode(&other, WindowsDeleteDispositionMode::Legacy).unwrap();
        drop(other);
        assert_eq!(fs::read(&path).unwrap(), b"held by someone else");

        // A recorded volume that isn't the hint's volume is never looked up.
        let other_volume = if stamp.volume_id == "1" { "2" } else { "1" };
        let off_volume = FileStamp {
            volume_id: other_volume.to_string(),
            ..stamp.clone()
        };
        fs::remove_file(&path).unwrap();
        assert!(matches!(
            probe_file_identity(&path, &off_volume),
            FileIdPresence::Unknown(_)
        ));
    }

    /// Read-only (purge.rs): the exact sequence purge runs on its held
    /// copy, on a read-only file.
    #[cfg(windows)]
    #[test]
    fn purge_sequence_deletes_a_read_only_held_copy() {
        let dir = tempfile::tempdir().unwrap();
        let held_path = dir.path().join("held.bin");
        fs::write(&held_path, b"held copy").unwrap();
        set_read_only_for_test(&held_path, true);
        let (expected_stamp, expected_hash) = inspect_local_mutation_file(&held_path).unwrap();

        let mut held = BoundFile::open_for_move(&held_path).unwrap();
        held.verify_stamp(&expected_stamp).unwrap();
        held.verify_hash(&expected_hash).unwrap();
        let removal = held.delete_exact(&expected_hash);
        if held_path.exists() {
            set_read_only_for_test(&held_path, false);
        }
        removal.unwrap();
        assert!(!held_path.exists());
    }

    /// Read-only (rollback): a CREATE_NEW copy that became read-only
    /// before its failure cleanup is still removed through its exact handle.
    #[cfg(windows)]
    #[test]
    fn rollback_of_a_created_copy_disposes_it_after_it_became_read_only() {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, SetFileInformationByHandle, FILE_ATTRIBUTE_READONLY, FILE_BASIC_INFO,
        };

        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("partial-copy.bin");
        let parent = guard_existing_parent(&destination).unwrap();
        let mut created = create_new_bound_file(&destination, parent, false).unwrap();
        created.file.write_all(b"partial bytes").unwrap();
        let read_only = FILE_BASIC_INFO {
            FileAttributes: FILE_ATTRIBUTE_READONLY,
            ..Default::default()
        };
        assert_ne!(
            unsafe {
                SetFileInformationByHandle(
                    created.file.as_raw_handle() as _,
                    FileBasicInfo,
                    (&read_only as *const FILE_BASIC_INFO).cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                )
            },
            0
        );
        let cleanup = created.delete_exact();
        if destination.exists() {
            set_read_only_for_test(&destination, false);
        }
        cleanup.unwrap();
        assert!(!destination.exists());
    }

    /// Read-only (object_archive/2 scratch cleanup and recovery's partial
    /// disposal, which share `platform_dispose_handle`).
    #[cfg(windows)]
    #[test]
    fn object_archive_scratch_cleanup_disposes_a_read_only_object() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("roundtrip-scratch.bin");
        fs::write(&scratch, b"replayed read-only attribute").unwrap();
        write_named_stream(&scratch, "roundtrip", b"named");
        set_read_only_for_test(&scratch, true);

        let (scratch_handle, directory) =
            platform_open_archive_object(&scratch, true, false).unwrap();
        assert!(!directory);
        let disposal = platform_dispose_handle(scratch_handle);
        if scratch.exists() {
            set_read_only_for_test(&scratch, false);
        }
        disposal.unwrap();
        assert!(!scratch.exists());
    }

    /// Read-only (guardian arm): Recovery's final removal arms the exact
    /// handle through `platform_arm_delete_on_close`, which must not fail with
    /// os error 5 on a read-only object and stop the batch.
    #[cfg(windows)]
    #[test]
    fn read_only_object_arms_final_disposition_on_the_guardian_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ro-held.bin");
        fs::write(&path, b"read-only held object").unwrap();
        set_read_only_for_test(&path, true);
        let (stamp, hash) = inspect_local_mutation_file(&path).unwrap();
        let bind = || {
            BoundObjectProof::open_for_archive_delete(&path, &stamp, &hash)
                .unwrap()
                .detach_exclusive_for_final_disposition()
                .unwrap()
        };

        // Armed, proved, then cancelled: the object and its attribute stay.
        let proof = bind();
        proof.validate_final_disposition_prearm().unwrap();
        let mode = proof.arm_final_disposition();
        let mode = match mode {
            Ok(mode) => mode,
            Err(error) => {
                drop(proof);
                set_read_only_for_test(&path, false);
                panic!("a read-only object must arm: {error}");
            }
        };
        proof.validate_armed_final_disposition(mode).unwrap();
        guardian_cancel_delete_on_close(&proof.file, Some(mode)).unwrap();
        proof.validate_final_disposition_prearm().unwrap();
        drop(proof);
        assert_eq!(fs::read(&path).unwrap(), b"read-only held object");
        assert!(is_read_only(&path));

        // Armed, proved and closed: deleted.
        let proof = bind();
        let mode = proof.arm_final_disposition().unwrap();
        proof.validate_armed_final_disposition(mode).unwrap();
        proof.close_proved_final_disposition();
        assert!(!path.exists());
    }

    /// On a Windows without IGNORE_READONLY (before 1809) only the legacy
    /// request remains. A read-only object then gets one stable reason and
    /// stays exactly as it was; a writable object still arms.
    #[cfg(windows)]
    #[test]
    fn legacy_only_windows_keeps_a_read_only_object_with_a_stable_reason() {
        let dir = tempfile::tempdir().unwrap();
        let read_only = dir.path().join("ro.bin");
        fs::write(&read_only, b"stays").unwrap();
        set_read_only_for_test(&read_only, true);
        let (stamp, hash) = inspect_local_mutation_file(&read_only).unwrap();
        let proof = BoundObjectProof::open_for_archive_delete(&read_only, &stamp, &hash)
            .unwrap()
            .detach_exclusive_for_final_disposition()
            .unwrap();

        set_test_fault(Some(FaultPoint::ExtendedDispositionUnavailable));
        let arm = proof.arm_final_disposition();
        let pending = platform_delete_pending(&proof.file).unwrap();
        drop(proof);
        let purge = BoundFile::open_for_move(&read_only).and_then(|mut file| {
            let hash = file.hash()?;
            file.delete_exact(&hash)
        });
        set_test_fault(None);

        let error = arm.unwrap_err();
        assert!(is_read_only_disposition_refusal(&error), "{error}");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(error.to_string(), READ_ONLY_DISPOSITION_REFUSED);
        assert!(!pending);
        let purge_error = purge.unwrap_err();
        assert!(
            is_read_only_disposition_refusal(&purge_error),
            "{purge_error}"
        );
        assert_eq!(fs::read(&read_only).unwrap(), b"stays");
        assert!(is_read_only(&read_only));
        assert!(!is_read_only_disposition_refusal(&io::Error::other(
            READ_ONLY_DISPOSITION_REFUSED
        )));
        set_read_only_for_test(&read_only, false);

        let writable = dir.path().join("plain.bin");
        fs::write(&writable, b"plain").unwrap();
        let proof = bound_final_object(&writable)
            .detach_exclusive_for_final_disposition()
            .unwrap();
        set_test_fault(Some(FaultPoint::ExtendedDispositionUnavailable));
        let mode = proof.arm_final_disposition();
        set_test_fault(None);
        let mode = mode.unwrap();
        assert_eq!(mode, WindowsDeleteDispositionMode::Legacy);
        proof.validate_armed_final_disposition(mode).unwrap();
        proof.cancel_final_disposition(mode).unwrap();
        drop(proof);
        assert_eq!(fs::read(&writable).unwrap(), b"plain");
    }

    #[cfg(windows)]
    #[test]
    fn dispose_confirmed_deletes_exact_fileid_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = long_path(dir.path());
        let target = root.join("target.bin");
        let neighbour = root.join("neighbour.bin");
        fs::write(&target, b"same bytes").unwrap();
        fs::write(&neighbour, b"same bytes").unwrap();
        let facts = reviewed(&target);

        let bound = ExclusiveBoundFile::open(&target).unwrap();
        bound.verify_stamp(&facts.stamp).unwrap();
        assert_eq!(
            bound.dispose_confirmed(&facts.stamp, &facts.blake3, StreamPolicy::AnyStreams),
            DisposeOutcome::Deleted
        );
        assert!(!target.exists());
        assert_eq!(fs::read(&neighbour).unwrap(), b"same bytes");
        assert_eq!(
            probe_file_identity(&target, &facts.stamp),
            FileIdPresence::Absent
        );
    }

    #[cfg(windows)]
    #[test]
    fn dispose_confirmed_deletes_a_read_only_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ro.txt");
        fs::write(&path, b"read-only").unwrap();
        set_read_only_for_test(&path, true);
        let facts = reviewed(&path);
        let outcome = ExclusiveBoundFile::open(&path).unwrap().dispose_confirmed(
            &facts.stamp,
            &facts.blake3,
            StreamPolicy::DownloadMarkOnly,
        );
        if path.exists() {
            set_read_only_for_test(&path, false);
        }
        assert_eq!(outcome, DisposeOutcome::Deleted);
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn share_zero_open_fails_while_other_handle_open() {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("open-elsewhere.bin");
        fs::write(&path, b"in use").unwrap();

        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        let error = ExclusiveBoundFile::open(&path).unwrap_err();
        assert!(is_in_use_error(&error), "{error}");
        drop(reader);

        let bound = ExclusiveBoundFile::open(&path).unwrap();
        // While bound, nobody else can read, write, rename or delete it.
        let refused = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap_err();
        assert!(is_in_use_error(&refused), "{refused}");
        assert!(fs::rename(&path, dir.path().join("renamed.bin")).is_err());
        assert!(fs::remove_file(&path).is_err());
        drop(bound);
        assert_eq!(fs::read(&path).unwrap(), b"in use");
    }

    #[cfg(windows)]
    #[test]
    fn second_hardlink_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.bin");
        let other_name = dir.path().join("other-project-name.bin");
        fs::write(&path, b"shared bytes").unwrap();

        // A second name that already exists keeps the file before anything is
        // armed.
        fs::hard_link(&path, &other_name).unwrap();
        let facts = reviewed(&path);
        assert_eq!(facts.link_count, 2);
        let bound = ExclusiveBoundFile::open(&path).unwrap();
        assert_eq!(bound.link_count().unwrap(), 2);
        match bound.dispose_confirmed(&facts.stamp, &facts.blake3, StreamPolicy::AnyStreams) {
            DisposeOutcome::Kept {
                reason: DisposeKeptReason::MultiName,
                ..
            } => {}
            other => panic!("expected a kept multi-name file, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), b"shared bytes");
        assert_eq!(fs::read(&other_name).unwrap(), b"shared bytes");
        fs::remove_file(&other_name).unwrap();

        // A second name made after the checks but before the arm is caught on
        // the same handle, and the arm is cancelled.
        let raced_name = dir.path().join("raced-name.bin");
        let facts = reviewed(&path);
        assert_eq!(facts.link_count, 1);
        let (hook_source, hook_link) = (path.clone(), raced_name.clone());
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::BeforeConfirmedDisposition {
                fs::hard_link(&hook_source, &hook_link).unwrap();
            }
        })));
        let outcome = ExclusiveBoundFile::open(&path).unwrap().dispose_confirmed(
            &facts.stamp,
            &facts.blake3,
            StreamPolicy::AnyStreams,
        );
        set_test_hook(None);
        match outcome {
            DisposeOutcome::Kept {
                reason: DisposeKeptReason::MultiName,
                ..
            } => {}
            other => panic!("expected the raced name to keep the file, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), b"shared bytes");
        assert_eq!(fs::read(&raced_name).unwrap(), b"shared bytes");
    }

    #[cfg(windows)]
    #[test]
    fn replaced_file_new_fileid_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("swapped.bin");
        fs::write(&path, b"reviewed").unwrap();
        let facts = reviewed(&path);

        // Same name and bytes, different object.
        let keep_old = dir.path().join("keep-old.bin");
        fs::rename(&path, &keep_old).unwrap();
        fs::write(&path, b"reviewed").unwrap();
        let bound = ExclusiveBoundFile::open(&path).unwrap();
        assert!(bound.verify_stamp(&facts.stamp).is_err());
        match bound.dispose_confirmed(&facts.stamp, &facts.blake3, StreamPolicy::AnyStreams) {
            DisposeOutcome::Kept {
                reason: DisposeKeptReason::ChangedSinceCheck,
                ..
            } => {}
            other => panic!("a swapped file must stay, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), b"reviewed");
        assert_eq!(fs::read(&keep_old).unwrap(), b"reviewed");
    }

    #[cfg(windows)]
    #[test]
    fn same_size_same_mtime_changed_bytes_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("edited.bin");
        fs::write(&path, b"reviewed bytes").unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let facts = reviewed(&path);

        fs::write(&path, b"REVIEWED BYTES").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let edited = reviewed(&path);
        assert_eq!(
            edited.stamp, facts.stamp,
            "size, FileId and mtime all match"
        );
        assert_ne!(edited.blake3, facts.blake3);

        let mut bound = ExclusiveBoundFile::open(&path).unwrap();
        bound.verify_stamp(&facts.stamp).unwrap();
        assert!(bound.verify_hash(&facts.blake3).is_err());
        match bound.dispose_confirmed(&facts.stamp, &facts.blake3, StreamPolicy::AnyStreams) {
            DisposeOutcome::Kept {
                reason: DisposeKeptReason::ChangedSinceCheck,
                detail,
            } => assert!(detail.contains("contents"), "{detail}"),
            other => panic!("changed bytes must stay, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), b"REVIEWED BYTES");
    }

    #[cfg(windows)]
    #[test]
    fn junction_leaf_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("inner.bin"), b"outside bytes").unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let link = project.join("linked");
        create_test_junction(&outside, &link);

        // The junction itself, and a file reached through it.
        assert!(ExclusiveBoundFile::open(&link).is_err());
        assert!(inspect_review_delete_file(&link).is_err());
        assert!(ExclusiveBoundFile::open(&link.join("inner.bin")).is_err());
        assert!(inspect_review_delete_file(&link.join("inner.bin")).is_err());
        assert!(matches!(
            probe_file_identity(
                &link.join("inner.bin"),
                &reviewed(&outside.join("inner.bin")).stamp
            ),
            FileIdPresence::Unknown(_) | FileIdPresence::AtOriginalPath
        ));
        assert_eq!(
            fs::read(outside.join("inner.bin")).unwrap(),
            b"outside bytes"
        );
        fs::remove_dir(&link).unwrap();
    }

    /// A named stream that appears between the checks and the arm is caught on
    /// the same handle; the arm is cancelled and the file stays, unchanged.
    #[cfg(windows)]
    #[test]
    fn cancel_after_pending_keeps_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late-stream.bin");
        fs::write(&path, b"reviewed bytes").unwrap();
        let facts = reviewed(&path);
        assert!(facts.named_streams.is_empty());

        let hook_path = path.clone();
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::BeforeConfirmedDisposition {
                write_named_stream(&hook_path, "extra", b"not in the backup");
            }
        })));
        let outcome = ExclusiveBoundFile::open(&path).unwrap().dispose_confirmed(
            &facts.stamp,
            &facts.blake3,
            StreamPolicy::DownloadMarkOnly,
        );
        set_test_hook(None);
        match outcome {
            DisposeOutcome::Kept {
                reason: DisposeKeptReason::ExtraData,
                ..
            } => {}
            other => panic!("expected the late stream to keep the file, got {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), b"reviewed bytes");
        assert_eq!(
            read_named_stream(&path, "extra").unwrap(),
            b"not in the backup"
        );
    }

    /// When a failed post-arm proof can't be cancelled, the handle is closed
    /// and the outcome is measured, never assumed.
    #[cfg(windows)]
    #[test]
    fn cancel_failure_after_pending_measures_what_happened() {
        let dir = tempfile::tempdir().unwrap();
        let root = long_path(dir.path());

        // A raced second name survives; only the reviewed name goes.
        let path = root.join("raced.bin");
        let raced_name = root.join("raced-second-name.bin");
        fs::write(&path, b"survives under its other name").unwrap();
        let facts = reviewed(&path);
        let (hook_source, hook_link) = (path.clone(), raced_name.clone());
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::BeforeConfirmedDisposition {
                fs::hard_link(&hook_source, &hook_link).unwrap();
                set_test_fault(Some(FaultPoint::CancelDeleteOnClose));
            }
        })));
        let outcome = ExclusiveBoundFile::open(&path).unwrap().dispose_confirmed(
            &facts.stamp,
            &facts.blake3,
            StreamPolicy::AnyStreams,
        );
        set_test_hook(None);
        set_test_fault(None);
        match outcome {
            DisposeOutcome::PresentAfterFailedCancel {
                reason: DisposeKeptReason::MultiName,
                names,
                ..
            } => assert_eq!(names, vec![raced_name.clone()]),
            other => panic!("expected the surviving name, got {other:?}"),
        }
        assert!(!path.exists());
        assert_eq!(
            fs::read(&raced_name).unwrap(),
            b"survives under its other name"
        );

        // A raced named stream: the whole file went when the handle closed.
        let path = root.join("streamed.bin");
        fs::write(&path, b"deleted with its late stream").unwrap();
        let facts = reviewed(&path);
        let hook_path = path.clone();
        set_test_hook(Some(std::sync::Arc::new(move |point, _| {
            if point == RacePoint::BeforeConfirmedDisposition {
                write_named_stream(&hook_path, "extra", b"late");
                set_test_fault(Some(FaultPoint::CancelDeleteOnClose));
            }
        })));
        let outcome = ExclusiveBoundFile::open(&path).unwrap().dispose_confirmed(
            &facts.stamp,
            &facts.blake3,
            StreamPolicy::DownloadMarkOnly,
        );
        set_test_hook(None);
        set_test_fault(None);
        match outcome {
            DisposeOutcome::DeletedAfterFailedCancel {
                reason: DisposeKeptReason::ExtraData,
                ..
            } => {}
            other => panic!("expected a measured deletion, got {other:?}"),
        }
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn named_streams_follow_the_delete_mode() {
        let dir = tempfile::tempdir().unwrap();

        // Delete permanently, no backup: every stream goes with the file.
        let extra = dir.path().join("extra.bin");
        fs::write(&extra, b"bytes").unwrap();
        write_named_stream(&extra, "extra", b"hidden extra data");
        let facts = reviewed(&extra);
        assert!(facts.has_extra_data());
        assert_eq!(
            ExclusiveBoundFile::open(&extra)
                .unwrap()
                .named_streams()
                .unwrap(),
            vec!["extra".to_string()]
        );
        match ExclusiveBoundFile::open(&extra).unwrap().dispose_confirmed(
            &facts.stamp,
            &facts.blake3,
            StreamPolicy::DownloadMarkOnly,
        ) {
            DisposeOutcome::Kept {
                reason: DisposeKeptReason::ExtraData,
                ..
            } => {}
            other => panic!("Back up, then delete must keep extra data, got {other:?}"),
        }
        assert_eq!(
            read_named_stream(&extra, "extra").unwrap(),
            b"hidden extra data"
        );
        assert_eq!(
            ExclusiveBoundFile::open(&extra).unwrap().dispose_confirmed(
                &facts.stamp,
                &facts.blake3,
                StreamPolicy::AnyStreams,
            ),
            DisposeOutcome::Deleted
        );
        assert!(!extra.exists());
        assert!(read_named_stream(&extra, "extra").is_err());

        // Back up, then delete: the download mark alone goes with the file.
        let downloaded = dir.path().join("downloaded.bin");
        fs::write(&downloaded, b"downloaded").unwrap();
        write_named_stream(
            &downloaded,
            "Zone.Identifier",
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        );
        let facts = reviewed(&downloaded);
        assert!(!facts.has_extra_data());
        assert_eq!(
            ExclusiveBoundFile::open(&downloaded)
                .unwrap()
                .dispose_confirmed(&facts.stamp, &facts.blake3, StreamPolicy::DownloadMarkOnly,),
            DisposeOutcome::Deleted
        );
        assert!(!downloaded.exists());
    }

    /// The in-app text save accepts exactly one download mark of at most
    /// 64 KiB; the strict profile and every other named stream stay refused.
    #[cfg(windows)]
    #[test]
    fn text_edit_read_profile_accepts_only_a_single_small_download_mark() {
        let dir = tempfile::tempdir().unwrap();

        let plain = dir.path().join("plain.md");
        fs::write(&plain, b"# plain").unwrap();
        let (strict_stamp, strict_hash) = inspect_local_mutation_file(&plain).unwrap();
        let (edit_stamp, edit_hash) = inspect_local_edit_file(&plain).unwrap();
        assert!(edit_stamp.same_object(&strict_stamp));
        assert_eq!(edit_hash, strict_hash);

        let marked = dir.path().join("downloaded.md");
        fs::write(&marked, b"# downloaded").unwrap();
        write_named_stream(
            &marked,
            "Zone.Identifier",
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        );
        assert!(inspect_local_mutation_file(&marked).is_err());
        assert!(BoundFile::open_read(&marked).is_err());
        let (_, hash) = inspect_local_edit_file(&marked).unwrap();
        assert_eq!(hash, blake3::hash(b"# downloaded").to_hex().to_string());

        // Any case of the stream name is the same download mark on NTFS.
        let upper = dir.path().join("upper.md");
        fs::write(&upper, b"# upper").unwrap();
        write_named_stream(&upper, "ZONE.IDENTIFIER", b"[ZoneTransfer]\r\nZoneId=3\r\n");
        assert!(inspect_local_edit_file(&upper).is_ok());

        let too_big = dir.path().join("too-big.md");
        fs::write(&too_big, b"# too big").unwrap();
        write_named_stream(
            &too_big,
            "Zone.Identifier",
            &vec![b'x'; DOWNLOAD_MARK_MAX_BYTES as usize + 1],
        );
        let error = inspect_local_edit_file(&too_big).unwrap_err();
        assert!(
            error.to_string().contains("file stream inventory"),
            "{error}"
        );

        let other = dir.path().join("other.md");
        fs::write(&other, b"# other").unwrap();
        write_named_stream(&other, "secret", b"hidden");
        assert!(inspect_local_edit_file(&other).is_err());

        let both = dir.path().join("both.md");
        fs::write(&both, b"# both").unwrap();
        write_named_stream(&both, "Zone.Identifier", b"[ZoneTransfer]\r\nZoneId=3\r\n");
        write_named_stream(&both, "secret", b"hidden");
        assert!(inspect_local_edit_file(&both).is_err());
        assert!(inspect_local_mutation_file(&both).is_err());

        assert!(inspect_local_edit_file(dir.path()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn inspect_review_delete_file_reports_streams_links_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("inspected.bin");
        fs::write(&path, b"inspected bytes").unwrap();
        write_named_stream(&path, "Zone.Identifier", b"[ZoneTransfer]\r\nZoneId=3\r\n");
        let facts = reviewed(&path);
        assert_eq!(
            facts.blake3,
            blake3::hash(b"inspected bytes").to_hex().to_string()
        );
        assert_eq!(facts.stamp.bytes, 15);
        assert!(facts.stamp.modified_unix_seconds.is_some());
        assert_eq!(facts.link_count, 1);
        assert_eq!(facts.named_streams, vec!["Zone.Identifier".to_string()]);
        assert!(!facts.has_extra_data());
        // The legacy content-only primitive still refuses any named stream.
        assert!(inspect_local_mutation_file(&path).is_err());

        write_named_stream(&path, "extra", b"x");
        let facts = reviewed(&path);
        let mut names = facts.named_streams.clone();
        names.sort();
        assert_eq!(
            names,
            vec!["Zone.Identifier".to_string(), "extra".to_string()]
        );
        assert!(facts.has_extra_data());

        fs::hard_link(&path, dir.path().join("second.bin")).unwrap();
        assert_eq!(reviewed(&path).link_count, 2);

        assert!(inspect_review_delete_file(dir.path()).is_err());
        assert_eq!(
            inspect_review_delete_file(&dir.path().join("missing.bin"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn review_delete_runs_only_on_ntfs_drives() {
        assert!(delete_provable_file_system("NTFS"));
        assert!(delete_provable_file_system("ntfs"));
        assert!(require_delete_provable_drive("NTFS").is_ok());
        for other in ["ReFS", "FAT32", "exFAT", ""] {
            assert!(!delete_provable_file_system(other), "{other}");
            let error = require_delete_provable_drive(other).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
            assert!(is_unprovable_drive_error(&error), "{other}");
        }
        assert!(!is_unprovable_drive_error(&io::Error::from(
            io::ErrorKind::NotFound
        )));
        let facts = ReviewDeleteFacts {
            stamp: FileStamp {
                volume_id: "1".to_string(),
                file_id: "2".to_string(),
                bytes: 3,
                modified_unix_seconds: Some(4),
            },
            blake3: String::new(),
            link_count: 1,
            named_streams: Vec::new(),
            file_system: "ReFS".to_string(),
        };
        assert_eq!(facts.on_delete_provable_drive(), cfg!(not(windows)));
    }

    #[cfg(windows)]
    #[test]
    fn review_facts_and_exclusive_bind_agree_on_the_drive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drive.bin");
        fs::write(&path, b"drive").unwrap();
        let facts = reviewed(&path);
        assert!(!facts.file_system.is_empty());
        // The exclusive bind accepts exactly the drives the review accepts.
        let bound = ExclusiveBoundFile::open(&path);
        assert_eq!(bound.is_ok(), facts.on_delete_provable_drive());
        if let Err(error) = bound {
            assert!(is_unprovable_drive_error(&error));
        }
    }

    #[cfg(windows)]
    #[test]
    fn owned_hidden_directory_is_created_fresh_hidden_and_removable() {
        use std::os::windows::fs::MetadataExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
        };

        let dir = tempfile::tempdir().unwrap();
        let name = ".codehangar-recycle-safety-7";
        let owned = BoundDirectory::create_owned_hidden(dir.path(), name).unwrap();
        let path = owned.path().to_path_buf();
        assert_eq!(path, dir.path().join(name));
        let attributes = fs::metadata(&path).unwrap().file_attributes();
        assert_ne!(attributes & FILE_ATTRIBUTE_HIDDEN, 0);
        assert_ne!(attributes & FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, 0);
        assert!(fs::read_dir(&path).unwrap().next().is_none());
        // The held folder can't be renamed away while it's in use.
        assert!(fs::rename(&path, dir.path().join("moved")).is_err());

        // Never reuses an existing folder.
        assert_eq!(
            BoundDirectory::create_owned_hidden(dir.path(), name)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        for bad in [
            "",
            ".",
            "..",
            "a\\b",
            "a/b",
            "x:y",
            "trailing.",
            "trailing ",
            "a*b",
        ] {
            assert_eq!(
                BoundDirectory::create_owned_hidden(dir.path(), bad)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput,
                "{bad:?}"
            );
        }

        // Not empty: stays. A different recorded identity: stays.
        let stamp = owned.stamp().clone();
        fs::write(path.join("left.bin"), b"left").unwrap();
        assert!(owned.remove_if_empty().is_err());
        assert!(path.is_dir());
        fs::remove_file(path.join("left.bin")).unwrap();
        let wrong = FileStamp {
            file_id: "1".to_string(),
            ..stamp.clone()
        };
        assert!(remove_owned_directory(&path, &wrong).is_err());
        assert!(path.is_dir());
        remove_owned_directory(&path, &stamp).unwrap();
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn owned_hidden_directory_creates_missing_parents_but_never_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir
            .path()
            .join("AppData")
            .join("CodeHangar")
            .join("recycle-safety");
        let owned = BoundDirectory::create_owned_hidden(&parent, "op-9").unwrap();
        assert!(parent.is_dir());
        assert_eq!(owned.path(), parent.join("op-9").as_path());
        owned.remove_if_empty().unwrap();
        assert!(parent.is_dir());

        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let linked = dir.path().join("linked");
        create_test_junction(&outside, &linked);
        assert!(BoundDirectory::create_owned_hidden(&linked, "op-10").is_err());
        assert!(BoundDirectory::create_owned_hidden(&linked.join("below"), "op-11").is_err());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        fs::remove_dir(&linked).unwrap();
    }

    /// Pinned on purpose: an empty folder
    /// that carries the read-only attribute (Windows sets it on customized
    /// folders) is removed, as Explorer removes it. The legacy request alone
    /// refuses it.
    #[cfg(windows)]
    #[test]
    fn empty_read_only_directory_is_removed_by_its_exact_handle() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("customized");
        fs::create_dir(&folder).unwrap();
        set_read_only_for_test(&folder, true);
        assert!(is_read_only(&folder));

        set_test_fault(Some(FaultPoint::ExtendedDispositionUnavailable));
        let legacy =
            BoundDirectory::open_for_delete(&folder).and_then(BoundDirectory::delete_exact);
        set_test_fault(None);
        let legacy_error = legacy.unwrap_err();
        assert!(
            is_read_only_disposition_refusal(&legacy_error),
            "{legacy_error}"
        );
        assert!(folder.is_dir());

        BoundDirectory::open_for_delete(&folder)
            .and_then(BoundDirectory::delete_exact)
            .unwrap();
        assert!(!folder.exists());
    }

    #[cfg(windows)]
    #[test]
    fn net_link_names_the_exact_file() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let path = project.join("sent.bin");
        fs::write(&path, b"sent bytes").unwrap();
        let net = BoundDirectory::create_owned_hidden(dir.path(), ".codehangar-recycle-safety-1")
            .unwrap();

        let bound = ExclusiveBoundFile::open(&path).unwrap();
        assert_eq!(bound.path(), path.as_path());
        let link = bound.create_net_link(&net, "000001.bin").unwrap();
        assert_eq!(link, net.path().join("000001.bin"));
        assert_eq!(bound.link_count().unwrap(), 2);
        assert_eq!(
            bound
                .create_net_link(&net, "000001.bin")
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(bound.create_net_link(&net, "..").is_err());
        let stamp = bound.stamp().clone();
        drop(bound);
        assert!(reviewed(&link).stamp.same_object(&stamp));
        assert_eq!(fs::read(&link).unwrap(), b"sent bytes");
        assert_eq!(fs::read(&path).unwrap(), b"sent bytes");
    }

    #[cfg(windows)]
    #[test]
    fn remove_net_name_refuses_single_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("only-name.bin");
        fs::write(&path, b"only name").unwrap();
        let stamp = reviewed(&path).stamp;
        let error = remove_net_name(&path, &stamp).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&path).unwrap(), b"only name");

        // Two names: only the safety name goes, the other keeps the bytes.
        let net = BoundDirectory::create_owned_hidden(dir.path(), ".codehangar-recycle-safety-2")
            .unwrap();
        let bound = ExclusiveBoundFile::open(&path).unwrap();
        let link = bound.create_net_link(&net, "000001.bin").unwrap();
        drop(bound);
        set_read_only_for_test(&path, true);

        // A name that now points at another object is refused.
        let wrong = FileStamp {
            file_id: "1".to_string(),
            ..stamp.clone()
        };
        assert!(remove_net_name(&link, &wrong).is_err());
        assert!(link.exists());

        remove_net_name(&link, &stamp).unwrap();
        assert!(!link.exists());
        assert_eq!(fs::read(&path).unwrap(), b"only name");
        let facts = reviewed(&path);
        assert_eq!(facts.link_count, 1);
        assert!(facts.stamp.same_object(&stamp));
        assert!(remove_net_name(&path, &stamp).is_err());
        assert!(path.exists());
        set_read_only_for_test(&path, false);
        net.remove_if_empty().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn rename_back_restores_same_fileid() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let deep = root.join("src").join("deep");
        fs::create_dir_all(&deep).unwrap();
        let original = deep.join("sent.bin");
        fs::write(&original, b"put back exactly").unwrap();
        write_named_stream(
            &original,
            "Zone.Identifier",
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        );
        let stamp = reviewed(&original).stamp;
        let net = BoundDirectory::create_owned_hidden(dir.path(), ".codehangar-recycle-safety-3")
            .unwrap();
        let bound = ExclusiveBoundFile::open(&original).unwrap();
        let link = bound.create_net_link(&net, "000001.bin").unwrap();
        drop(bound);

        // Windows deleted the item outright: the original name and its folders
        // are gone, only the safety name remains.
        fs::remove_file(&original).unwrap();
        fs::remove_dir(&deep).unwrap();
        fs::remove_dir(root.join("src")).unwrap();

        // Refused outside the folder it may recreate.
        assert_eq!(
            rename_back_no_replace(&link, &original, &stamp, &deep)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            rename_back_no_replace(&link, &dir.path().join("elsewhere.bin"), &stamp, &root)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(link.exists());

        rename_back_no_replace(&link, &original, &stamp, &root).unwrap();
        assert!(!link.exists());
        let facts = reviewed(&original);
        assert!(facts.stamp.same_object(&stamp));
        assert_eq!(fs::read(&original).unwrap(), b"put back exactly");
        assert_eq!(facts.named_streams, vec!["Zone.Identifier".to_string()]);
        assert_eq!(facts.link_count, 1);

        // Never replaces something at the original path.
        let bound = ExclusiveBoundFile::open(&original).unwrap();
        let link = bound.create_net_link(&net, "000002.bin").unwrap();
        drop(bound);
        let occupant = root.join("occupied.bin");
        fs::write(&occupant, b"occupant").unwrap();
        assert_eq!(
            rename_back_no_replace(&link, &occupant, &stamp, &root)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&occupant).unwrap(), b"occupant");
        assert!(link.exists());
        remove_net_name(&link, &stamp).unwrap();
        net.remove_if_empty().unwrap();
    }
}
