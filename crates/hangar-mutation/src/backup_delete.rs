//! Recovery › Backups › Delete backup…
//!
//! A backup stays until the person deletes it here. Two steps, each its own
//! call, so nothing is deleted on a single call:
//!
//! 1. [`inspect`] reads the backup's record and its list of files (the
//!    manifest) and works out, from the journal, what deleting it would mean:
//!    its folder, size and file count, and how many files deleted by "Back
//!    up, then delete" or a recorded permanent delete of matching content
//!    (or moved to a recovery folder and later deleted
//!    permanently, or restored with contents that no longer matched) have
//!    this backup as their **only** copy, grouped by the
//!    folder they were deleted from. A file counts as having another copy only
//!    when another checked backup lists the same file with the same content
//!    and that copy is still on disk. A safety archive kept by permanent
//!    delete doesn't count: Code Hangar can't put a file back from one. When
//!    the backup's folder can't be found (moved or renamed), every deleted
//!    file the journal says it held still counts, so the tick is still
//!    needed. Nothing is written. The result carries a digest of what it
//!    showed.
//! 2. [`delete`] recomputes the facts, refuses unless the digest still
//!    matches, refuses without the "I understand" tick when the backup is the
//!    only copy of any deleted file, and then deletes.
//!
//! Refused, with the reason, while:
//!
//! - files in a recovery folder still point at this backup (a held file needs
//!   it to be restored or deleted permanently);
//! - it holds previous versions of edited files (those are deleted from
//!   Previous versions);
//! - an action that uses it hasn't finished;
//! - its list of files is missing or can't be read while its folder is still
//!   there (Code Hangar can't tell which files are its own).
//!
//! How the files go:
//!
//! - First, in one transaction, the backup is marked unusable (`verified =
//!   0`), so nothing can rely on it again, and a `backup_deletion` row records
//!   that its delete started. An interrupted delete leaves that row and the
//!   list of files in place; opening Delete backup… again finishes it.
//! - Only the files its manifest records are deleted, each only when its path
//!   is inside the backup folder. Each is bound through one no-follow handle
//!   with every ancestor folder held (so a link is never followed, in the path
//!   or at the file), checked against the identity the manifest recorded and
//!   its BLAKE3, and deleted through that same handle. A file that changed,
//!   is open elsewhere or can't be proved stays and is reported.
//! - The list of files itself is deleted last, only when every listed file is
//!   gone, and only if it is still the list that was read.
//! - A delete interrupted after its list was deleted is finished by removing
//!   the empty folders left in the backup folder, deepest first, each through
//!   its exact handle (a folder that holds anything, or is a link, stays).
//! - Folders the delete emptied are removed through their exact handle,
//!   deepest first, never above the backup folder; a folder that holds
//!   anything else (such as permanent delete's safety archives) stays.
//! - A `backup_delete` operation (always finished, never pending) records
//!   every file with its outcome.
//!
//! Only the person in the app reaches this: no connected-app request,
//! approval or tool maps to it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Component, Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::backup::{is_inside, MANIFEST_NAME};
use crate::bound_fs::{
    direct_local_path_presence, BoundDirectory, BoundFile, DirectLocalPathPresence, FileStamp,
};

/// `operation.kind` of a finished backup delete.
pub const OPERATION_KIND_BACKUP_DELETE: &str = "backup_delete";
/// The journal's record of "Forget this backup" (CV-5): nothing deleted.
pub const OPERATION_KIND_BACKUP_FORGET: &str = "backup_forget";
/// `operation_item.action` of one file of a backup delete.
pub const ITEM_ACTION_BACKUP_DELETE_FILE: &str = "backup_delete_file";
/// Domain separator hashed first into every backup-delete digest.
pub const BACKUP_DELETE_DIGEST_DOMAIN: &str = "codehangar/backup-delete/2";

/// Why a backup can't be deleted right now. Serialized names are the IPC
/// names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupDeleteBlockerCode {
    /// Files in a recovery folder still need it.
    HeldFiles,
    /// It holds previous versions of edited files.
    PreviousVersions,
    /// An action that uses it hasn't finished.
    UnfinishedAction,
    /// Its list of files is missing or unreadable, and its folder is there.
    ListUnreadable,
}

impl BackupDeleteBlockerCode {
    pub fn as_str(self) -> &'static str {
        match self {
            BackupDeleteBlockerCode::HeldFiles => "heldFiles",
            BackupDeleteBlockerCode::PreviousVersions => "previousVersions",
            BackupDeleteBlockerCode::UnfinishedAction => "unfinishedAction",
            BackupDeleteBlockerCode::ListUnreadable => "listUnreadable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupDeleteBlocker {
    pub code: BackupDeleteBlockerCode,
    /// Plain words for the screen: what stops it and what to do instead.
    pub message: String,
}

/// Deleted files whose only copy is this backup, from one folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupOnlyCopy {
    /// The folder they were deleted from (the checked folder or project).
    pub folder: String,
    /// Its last path segment, for the sentence on screen.
    pub name: String,
    pub files: u64,
    /// Of these files, versions an older deletion record could not identify.
    #[serde(default)]
    pub unverified_deleted_versions: u64,
    /// Of these files, ones sent to the Recycle Bin: the last copy once it is emptied.
    #[serde(default)]
    pub recycled_files: u64,
}

/// What deleting one backup would mean (`mutation_delete_backup_check`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupDeleteFacts {
    pub backup_id: i64,
    /// The backup folder, from Code Hangar's own records.
    pub folder: String,
    /// Bytes its list of files records.
    pub bytes: u64,
    /// Files its list of files records.
    pub files: u64,
    /// Deleted files whose only copy is this backup, all folders together.
    pub only_copy_files: u64,
    /// Included in only_copy_files. Their original path matches but their deleted version is unknown.
    #[serde(default)]
    pub unverified_deleted_versions: u64,
    /// Included in only_copy_files. Sent to the Recycle Bin: the last copy once it is emptied.
    #[serde(default)]
    pub recycled_files: u64,
    pub only_copy: Vec<BackupOnlyCopy>,
    /// Of those, files another backup also lists, made by an older version
    /// of Code Hangar that didn't record enough to check its copy: that copy
    /// can't be verified, so it doesn't count.
    #[serde(default)]
    pub unverifiable_other_copies: u64,
    /// An earlier delete of this backup didn't finish.
    pub unfinished: bool,
    /// Its list of files and its folder are already gone: deleting only
    /// removes it from Recovery.
    pub already_gone: bool,
    /// Its folder is proved absent and no delete of this backup started:
    /// the person moved, renamed or deleted it outside Code Hangar, so its
    /// copies may still exist somewhere Code Hangar can't find.
    #[serde(default)]
    pub folder_missing: bool,
    pub blocker: Option<BackupDeleteBlocker>,
    /// Its list of files is proved gone (never just unreadable) while its folder is
    /// there and readable, and nothing else needs it: Recovery offers "Forget this
    /// backup" (CV-5, DV-1). Bound by the digest.
    #[serde(default)]
    pub can_forget: bool,
    /// Binds the delete to exactly these facts.
    pub digest: String,
}

/// A backup file that stayed, and why (plain words).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupDeleteKept {
    pub path: String,
    pub reason: String,
}

/// The result of `mutation_delete_backup_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupDeleteSummary {
    pub operation_id: i64,
    pub backup_id: i64,
    pub folder: String,
    pub deleted_files: u64,
    pub deleted_bytes: u64,
    /// Listed files that were already gone before this delete.
    pub already_gone_files: u64,
    pub kept: Vec<BackupDeleteKept>,
    /// Every listed file and the list itself are gone; the backup is no
    /// longer shown in Recovery.
    pub complete: bool,
    /// The backup folder itself was removed (it held nothing else).
    pub folder_removed: bool,
}

#[derive(Debug, Error)]
pub enum BackupDeleteError {
    #[error("Code Hangar can't find this backup any more. Nothing was deleted.")]
    NotFound,
    #[error("{0}")]
    Refused(String),
    #[error("Recovery changed since you opened this, so nothing was deleted. Review the updated facts and confirm again.")]
    Changed,
    #[error("Tick the box to confirm you understand those files can't be recovered after this. Nothing was deleted.")]
    NotAcknowledged,
    #[error("Code Hangar couldn't read its records ({0}). Nothing was deleted.")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Code Hangar couldn't finish recording this delete ({0}). Some of the backup's files may be gone. Open Delete backup… again to finish.")]
    Record(String),
}

/// One file the backup's manifest records.
#[derive(Debug, Clone, Deserialize)]
struct ManifestFile {
    original_path: String,
    backup_path: String,
    #[serde(default)]
    bytes: Option<u64>,
    blake3: String,
    #[serde(default)]
    backup_stamp: Option<FileStamp>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    files: Vec<ManifestFile>,
}

/// The manifest as read, with the hash of its exact bytes.
struct ReadManifest {
    files: Vec<ManifestFile>,
    hash: String,
}

/// Everything [`delete`] needs, read once.
struct Inspected {
    facts: BackupDeleteFacts,
    destination: PathBuf,
    manifest_path: PathBuf,
    manifest: Option<ReadManifest>,
    /// The other backups' copies counted as another copy of a deleted
    /// file. Each is read, checked and held open while [`delete`] runs.
    _other_copies: Vec<BoundFile>,
    /// Keep each counted backup's verified manifest open too. Holding only its payload would
    /// allow another process to remove the manifest that says what the payload restores.
    _other_manifests: Vec<BoundFile>,
}

#[cfg(test)]
thread_local! {
    /// How many other-backup copies this test thread read in full.
    static FULL_PROOFS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Where every file in backup `backup_id` came from, read from its list of files on disk
/// with the same no-follow checks the delete uses. Read-only. Used to tell whose files a
/// backup holds.
pub fn original_paths(conn: &Connection, backup_id: i64) -> Result<Vec<String>, BackupDeleteError> {
    let (destination, manifest_path): (String, String) = conn
        .query_row(
            "SELECT destination, manifest_path FROM backup WHERE id = ?1",
            [backup_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(BackupDeleteError::NotFound)?;
    let manifest =
        read_manifest(Path::new(&destination), Path::new(&manifest_path)).map_err(|error| {
            BackupDeleteError::Refused(format!(
                "Code Hangar can't read this backup's list of files ({error})."
            ))
        })?;
    Ok(manifest
        .files
        .into_iter()
        .map(|file| file.original_path)
        .collect())
}

/// The facts shown before deleting backup `backup_id`. Reads only. Another
/// backup's copy counts only after its contents match the recorded BLAKE3.
pub fn inspect(conn: &Connection, backup_id: i64) -> Result<BackupDeleteFacts, BackupDeleteError> {
    Ok(inspect_inner(conn, backup_id)?.facts)
}

fn inspect_inner(conn: &Connection, backup_id: i64) -> Result<Inspected, BackupDeleteError> {
    let row: Option<(String, String, Option<i64>)> = conn
        .query_row(
            "SELECT destination, manifest_path, total_bytes FROM backup WHERE id = ?1",
            [backup_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (destination, manifest_path, total_bytes) = row.ok_or(BackupDeleteError::NotFound)?;
    let state: Option<String> = conn
        .query_row(
            "SELECT status FROM backup_deletion WHERE backup_id = ?1",
            [backup_id],
            |row| row.get(0),
        )
        .optional()?;
    if state.as_deref() == Some("deleted") {
        return Err(BackupDeleteError::NotFound);
    }
    let unfinished = state.is_some();
    let destination = PathBuf::from(destination);
    let manifest_path = PathBuf::from(manifest_path);

    let mut blocker = blocker_from_journal(conn, backup_id)?;

    // The list of files. Only a proved absence counts as gone.
    let mut folder_missing = false;
    // DV-1: the list is proved absent from a folder proved present and readable. Only
    // this offers "Forget this backup"; a list that can't be read right now (unplugged
    // drive, access denied, a locked or damaged list, an offline share, a cloud
    // placeholder) never does, because it may come back.
    let mut list_proved_gone = false;
    let (manifest, already_gone) = match read_manifest(&destination, &manifest_path) {
        Ok(manifest) => (Some(manifest), false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let presence = direct_local_path_presence(&destination);
            let folder_gone = matches!(presence, DirectLocalPathPresence::Absent);
            // An interrupted delete removes the list last, after every file.
            // A folder that is gone without one was moved, renamed or
            // deleted outside Code Hangar.
            folder_missing = folder_gone && !unfinished;
            // A retry may have crashed after removing the last listed copy and
            // manifest, leaving only empty directories. Without the manifest,
            // however, a file still in this folder could be a backup copy.
            // Never mark that backup deleted merely because a prior attempt
            // started. An unreadable directory is equally unproved.
            let proved_empty = unfinished
                && !folder_gone
                && matches!(only_empty_directories(&destination), Ok(true));
            if folder_gone || proved_empty {
                (None, true)
            } else {
                list_proved_gone = matches!(
                    presence,
                    DirectLocalPathPresence::Present {
                        is_directory: true,
                        ..
                    }
                ) && list_proved_absent(&destination, &manifest_path);
                blocker.get_or_insert_with(|| {
                    if list_proved_gone {
                        list_missing(&destination)
                    } else {
                        list_unreadable(&destination)
                    }
                });
                (None, false)
            }
        }
        Err(_) => {
            blocker.get_or_insert_with(|| list_unreadable(&destination));
            (None, false)
        }
    };
    // Only when the missing list is all that stops it: anything the journal says still
    // needs this backup (held files, previous versions, an unfinished action) comes first.
    let can_forget = list_proved_gone
        && blocker
            .as_ref()
            .is_some_and(|blocker| blocker.code == BackupDeleteBlockerCode::ListUnreadable);

    let (files, bytes) = match &manifest {
        Some(manifest) => (
            manifest.files.len() as u64,
            manifest.files.iter().fold(0u64, |total, file| {
                total.saturating_add(file.bytes.unwrap_or(0))
            }),
        ),
        None => (0, total_bytes.unwrap_or(0).max(0) as u64),
    };
    // A file with no byte count would make this receipt understate what is freed, and a number the
    // person is shown has to be true. Refuse instead of printing a smaller one: the folder can
    // still be deleted by hand in File Explorer, which the message says.
    if let Some(manifest) = &manifest {
        if manifest.files.iter().any(|file| file.bytes.is_none()) {
            blocker.get_or_insert_with(|| BackupDeleteBlocker {
                code: BackupDeleteBlockerCode::ListUnreadable,
                message: "This backup's list of files doesn't record every file's size, so Code Hangar can't say how much space deleting it frees. Nothing was deleted. You can delete that folder yourself in File Explorer.".to_string(),
            });
        }
    }
    let listed = match (&manifest, folder_missing || can_forget) {
        (Some(manifest), _) => Listed::Manifest(manifest),
        // Code Hangar can't tell what the moved folder still holds, so every
        // deleted file this backup held counts. DV-2: the same for a list proved gone
        // (Forget is offered): the journal still knows which deleted files have this
        // backup as their only copy, and forgetting it loses that way back.
        (None, true) => Listed::Unknown,
        (None, false) => Listed::Nothing,
    };
    let copies = only_copy_groups(conn, backup_id, listed)?;
    let only_copy = copies.groups;
    let only_copy_files = only_copy.iter().map(|group| group.files).sum();
    let folder = destination.to_string_lossy().to_string();
    let mut facts = BackupDeleteFacts {
        backup_id,
        folder,
        bytes,
        files,
        only_copy_files,
        unverified_deleted_versions: only_copy
            .iter()
            .map(|g| g.unverified_deleted_versions)
            .sum(),
        recycled_files: only_copy.iter().map(|g| g.recycled_files).sum(),
        only_copy,
        unverifiable_other_copies: copies.unverifiable,
        unfinished,
        already_gone,
        folder_missing,
        blocker,
        can_forget,
        digest: String::new(),
    };
    facts.digest = digest(
        &facts,
        manifest.as_ref().map(|manifest| manifest.hash.as_str()),
    );
    Ok(Inspected {
        facts,
        destination,
        manifest_path,
        manifest,
        _other_copies: copies.held,
        _other_manifests: copies.held_manifests,
    })
}

/// What "Forget this backup" did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupForgotten {
    pub operation_id: i64,
    pub backup_id: i64,
    pub folder: String,
}

/// Recovery › "Forget this backup" (CV-5): the only exit for a backup whose list of
/// files is gone for good. Code Hangar stops protecting the files in its folder and
/// deletes nothing: the backup is recorded as gone (`backup_deletion` = `deleted`, so
/// it is no longer listed or held, as after a finished delete) and the journal says it
/// was forgotten, with no file deleted. Allowed only for the facts the person saw
/// (`digest`) and only while the missing list is all that stops a delete.
///
/// DV-2: when the journal says this backup is the only copy of files deleted earlier
/// (`facts.only_copy_files`, counted from the journal because the list is gone), the
/// person must acknowledge exactly that count, as Delete backup requires: after this,
/// Code Hangar can't put those files back.
pub fn forget(
    conn: &Connection,
    backup_id: i64,
    digest: &str,
    acknowledged_only_copy_files: u64,
) -> Result<BackupForgotten, BackupDeleteError> {
    let inspected = inspect_inner(conn, backup_id)?;
    let facts = &inspected.facts;
    if facts.digest != digest {
        return Err(BackupDeleteError::Changed);
    }
    if !facts.can_forget {
        return Err(BackupDeleteError::Refused(
            "Only a backup whose list of files is gone can be forgotten. Nothing changed."
                .to_string(),
        ));
    }
    // EV-7: the count must equal the one found here, as the desktop's check requires.
    // A tick for files that no longer lose their only copy was never shown for these
    // facts, so it is never recorded as acknowledged.
    if acknowledged_only_copy_files != facts.only_copy_files {
        if facts.only_copy_files == 0 {
            return Err(BackupDeleteError::Changed);
        }
        return Err(BackupDeleteError::Refused(
            "Tick the box to confirm you understand Code Hangar can't put those files back after this. Nothing changed.".to_string(),
        ));
    }
    let now = Utc::now().to_rfc3339();
    let plan_json = serde_json::json!({
        "backupId": backup_id,
        "folder": facts.folder,
        "deletedFiles": 0,
        "onlyCopyFiles": facts.only_copy_files,
        "acknowledgedOnlyCopyFiles": acknowledged_only_copy_files,
    })
    .to_string();
    let transaction = conn.unchecked_transaction()?;
    transaction.execute("UPDATE backup SET verified = 0 WHERE id = ?1", [backup_id])?;
    transaction.execute(
        "INSERT INTO backup_deletion(backup_id, status, started_at, finished_at,
                                     only_copy_files, acknowledged)
         VALUES (?1, 'deleted', ?2, ?2, ?3, ?4)
         ON CONFLICT(backup_id) DO UPDATE SET
             status = 'deleted', finished_at = ?2,
             only_copy_files = MAX(only_copy_files, excluded.only_copy_files),
             acknowledged = MAX(acknowledged, excluded.acknowledged)",
        params![
            backup_id,
            now,
            i64::try_from(facts.only_copy_files).unwrap_or(i64::MAX),
            acknowledged_only_copy_files > 0
        ],
    )?;
    transaction.execute(
        "INSERT INTO operation(kind, status, plan_json, backup_id, recovered_bytes,
                               created_at, started_at, finished_at, error)
         VALUES (?1, 'done', ?2, ?3, 0, ?4, ?4, ?4, NULL)",
        params![OPERATION_KIND_BACKUP_FORGET, plan_json, backup_id, now],
    )?;
    let operation_id = transaction.last_insert_rowid();
    transaction.commit()?;
    Ok(BackupForgotten {
        operation_id,
        backup_id,
        folder: facts.folder.clone(),
    })
}

/// The list of files is proved gone from a folder that is there and readable.
fn list_missing(destination: &Path) -> BackupDeleteBlocker {
    BackupDeleteBlocker {
        code: BackupDeleteBlockerCode::ListUnreadable,
        message: format!(
            "This backup's list of files is gone, so Code Hangar can't tell which files in {} are its own. Nothing was deleted. Until the list is back, Code Hangar keeps the files in that folder that aren't in one of your projects. Put the list back to delete the backup here. If it is gone for good, use Forget this backup.",
            destination.display()
        ),
    }
}

/// The list of files can't be read right now: it may come back, so Forget isn't offered.
fn list_unreadable(destination: &Path) -> BackupDeleteBlocker {
    BackupDeleteBlocker {
        code: BackupDeleteBlockerCode::ListUnreadable,
        message: format!(
            "Code Hangar can't read this backup's list of files right now. It can't tell which files in {} are its own. Nothing was deleted. Code Hangar keeps the files in that folder that aren't in one of your projects. If its drive is unplugged or offline, connect it again. Then open Delete backup again. If the list is damaged or the folder is in a cloud folder, this backup stays in Recovery.",
            destination.display()
        ),
    }
}

/// DV-1: the list of files is proved absent, never just "not seen". The folder can be
/// listed (so it is there and readable) and holds no entry by the list's name in any
/// letter case, and both the recorded and the expected list paths are proved absent
/// by the no-follow presence probe (every ancestor pinned, no cloud recall). Any read
/// error, link, placeholder or doubt answers false. Reads names only, never contents.
fn list_proved_absent(destination: &Path, manifest_path: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(destination) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        if entry
            .file_name()
            .to_str()
            .is_none_or(|name| name.eq_ignore_ascii_case(MANIFEST_NAME))
        {
            return false;
        }
    }
    let expected = destination.join(MANIFEST_NAME);
    [manifest_path, expected.as_path()].iter().all(|path| {
        matches!(
            direct_local_path_presence(path),
            DirectLocalPathPresence::Absent
        )
    })
}

/// A manifest-less retry may clean up only directories proved empty. Bind each
/// directory through the same no-follow path guard used for deletion before
/// enumerating it. Any file, link, junction, cloud placeholder or read error
/// prevents the retry from claiming completion.
fn only_empty_directories(root: &Path) -> io::Result<bool> {
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let _bound = BoundDirectory::open_for_delete(&dir)?;
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                return Ok(false);
            }
            pending.push(entry.path());
        }
    }
    Ok(true)
}

/// Reasons from the journal alone, most important first.
fn blocker_from_journal(
    conn: &Connection,
    backup_id: i64,
) -> Result<Option<BackupDeleteBlocker>, BackupDeleteError> {
    let held: i64 = conn.query_row(
        "SELECT COUNT(*) FROM quarantine_entry
         WHERE backup_id = ?1
           AND status NOT IN ('restored', 'restore_content_mismatch', 'purged', 'final_removed', 'permanently_deleted')",
        [backup_id],
        |row| row.get(0),
    )?;
    if held > 0 {
        let files = if held == 1 {
            "1 file".to_string()
        } else {
            format!("{held} files")
        };
        let verb = if held == 1 { "is" } else { "are" };
        return Ok(Some(BackupDeleteBlocker {
            code: BackupDeleteBlockerCode::HeldFiles,
            message: format!(
                "{files} you moved to a recovery folder {verb} still waiting in Recovery, and Code Hangar checks this backup before it restores them or deletes them permanently. Restore or delete those files first, then delete this backup. Nothing was deleted."
            ),
        }));
    }
    let versions: i64 = conn.query_row(
        "SELECT COUNT(*) FROM edit_snapshot WHERE backup_id = ?1",
        [backup_id],
        |row| row.get(0),
    )?;
    if versions > 0 {
        return Ok(Some(BackupDeleteBlocker {
            code: BackupDeleteBlockerCode::PreviousVersions,
            message: "This backup holds previous versions of files you edited. Delete those in Previous versions instead. Nothing was deleted.".to_string(),
        }));
    }
    let running: i64 = conn.query_row(
        "SELECT COUNT(*) FROM operation
         WHERE backup_id = ?1 AND status IN ('executing', 'backup_running', 'verifying')",
        [backup_id],
        |row| row.get(0),
    )?;
    if running > 0 {
        return Ok(Some(BackupDeleteBlocker {
            code: BackupDeleteBlockerCode::UnfinishedAction,
            message: "An action that uses this backup didn't finish. Decide what to do with it in Recovery first. Nothing was deleted.".to_string(),
        }));
    }
    Ok(None)
}

/// The bytes of a backup's list of files, read exactly as [`delete`] reads
/// the list (the same place check, the same guarded no-follow handle). For
/// the held-copy guard ([`crate::HeldCopyRoots`]), which reads them on every
/// check and parses them with [`manifest_backup_paths_from_bytes`].
pub(crate) fn read_manifest_bytes(destination: &Path, manifest_path: &Path) -> io::Result<Vec<u8>> {
    // Code Hangar writes the list at a fixed name directly in the folder. A
    // differently-cased ordinary Windows alias is accepted only when native
    // identity proves it is that exact file. A case-sensitive sibling with the
    // same folded spelling never gains authority over this backup.
    let expected_manifest = destination.join(MANIFEST_NAME);
    let fixed_name = manifest_path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(MANIFEST_NAME));
    if !fixed_name || !crate::backup::same_path_object(manifest_path, &expected_manifest) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the list of files isn't where Code Hangar writes it",
        ));
    }
    let mut file = BoundFile::open_read(manifest_path)?;
    file.read_all()
}

/// The copies a list of files names (where each copy was written), parsed
/// and checked from its exact bytes as [`delete`] does. A pure function of
/// the bytes, so equal bytes always give the same answer.
pub(crate) fn manifest_backup_paths_from_bytes(bytes: &[u8]) -> io::Result<Vec<String>> {
    Ok(parse_manifest_files(bytes)?
        .into_iter()
        .map(|file| file.backup_path)
        .collect())
}

/// Read the manifest through one no-follow handle, with the hash of its bytes.
fn read_manifest(destination: &Path, manifest_path: &Path) -> io::Result<ReadManifest> {
    let bytes = read_manifest_bytes(destination, manifest_path)?;
    let hash = blake3::hash(&bytes).to_hex().to_string();
    Ok(ReadManifest {
        files: parse_manifest_files(&bytes)?,
        hash,
    })
}

/// The manifest's entries, from its exact bytes. Each source path and each
/// payload path may be named once.
fn parse_manifest_files(bytes: &[u8]) -> io::Result<Vec<ManifestFile>> {
    let manifest: Manifest = serde_json::from_slice(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut original_paths = HashSet::with_capacity(manifest.files.len());
    let mut backup_paths = HashSet::with_capacity(manifest.files.len());
    for entry in &manifest.files {
        if !original_paths.insert(source_key(&entry.original_path)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the backup list names one exact source path more than once",
            ));
        }
        if !backup_paths.insert(source_key(&entry.backup_path)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the backup list names one exact payload path more than once",
            ));
        }
    }
    Ok(manifest.files)
}

/// Normalise separators while preserving exact letter case. Case-distinct NTFS
/// siblings are different recovery authorities and must be counted separately.
fn source_key(path: &str) -> String {
    path.replace('\\', "/")
}

/// What this backup is known to hold, for the only-copy count.
enum Listed<'a> {
    /// Its list of files, as read.
    Manifest(&'a ReadManifest),
    /// Its folder can't be found: what it held is known only from the
    /// journal, so every deleted file recorded against it counts.
    Unknown,
    /// Its own interrupted delete already removed its files and list: there
    /// is no copy left to lose.
    Nothing,
}

/// The only-copy count of one backup.
#[derive(Default)]
struct OnlyCopies {
    /// Deleted files whose only copy is this backup, by folder, after
    /// reading every eligible other copy in full.
    groups: Vec<BackupOnlyCopy>,
    /// Of those, files another backup also lists without a recorded
    /// identity (an older version of Code Hangar made it).
    unverifiable: u64,
    /// The counted copies, still open.
    held: Vec<BoundFile>,
    /// One verified manifest handle per counted other backup, still open.
    held_manifests: Vec<BoundFile>,
}

/// Deleted files whose only copy is this backup, grouped by the folder they
/// were deleted from. Another backup's copy counts when its record names the
/// same BLAKE3 and its file is still the one recorded. Every eligible copy
/// is read in full against that BLAKE3 and returned still open so the delete
/// can hold it.
fn only_copy_groups(
    conn: &Connection,
    backup_id: i64,
    listed: Listed<'_>,
) -> Result<OnlyCopies, BackupDeleteError> {
    let covered: Option<HashMap<String, &str>> = match listed {
        Listed::Nothing => return Ok(OnlyCopies::default()),
        Listed::Unknown => None,
        Listed::Manifest(manifest) => Some(
            manifest
                .files
                .iter()
                .map(|file| (source_key(&file.original_path), file.blake3.as_str()))
                .collect(),
        ),
    };

    // A deleted file can outlive the backup originally attached to its action.
    // Limit unrelated journal rows to paths present in this manifest, in any letter case
    // (SQLite lower() folds ASCII only, which can only fetch more rows: the code below
    // decides, and exact case still wins for NTFS directories with case-sensitive siblings).
    let paths: Vec<&str> = covered
        .iter()
        .flat_map(|files| files.keys().map(String::as_str))
        .collect();
    let paths_json = serde_json::json!(paths).to_string();
    let mut deleted = BTreeMap::new();
    let mut consider = |path: String,
                        folder: String,
                        owner: Option<i64>,
                        recorded: Option<String>,
                        recycled: bool| {
        let key = source_key(&path);
        let linked = owner == Some(backup_id);
        let recorded = recorded.filter(|hash| !hash.is_empty());
        let mut key = key;
        let (hash, uncertain) = match &covered {
            Some(files) => {
                // The backup may list the file under another letter case: coverage
                // accepts such an alias by its file stamp (backup.rs
                // copy_for_live_source), so the count must find it too. Exact spelling
                // wins; an alias is used only when it is unambiguous, or when the
                // recorded hash picks it out. Case-distinct NTFS twins both have an
                // exact entry, so they never reach this.
                let hash = match files.get(&key) {
                    Some(&hash) => hash,
                    None => {
                        let folded = key.to_lowercase();
                        let aliases: Vec<(&String, &&str)> = files
                            .iter()
                            .filter(|(listed, _)| listed.to_lowercase() == folded)
                            .collect();
                        let chosen = match recorded.as_deref() {
                            Some(value) => aliases.iter().find(|(_, &hash)| hash == value),
                            None if aliases.len() == 1 => aliases.first(),
                            None => None,
                        };
                        let Some(&(listed, &hash)) = chosen else {
                            return;
                        };
                        key = listed.clone();
                        hash
                    }
                };
                let mismatch = recorded.as_deref().is_some_and(|value| value != hash);
                if mismatch && !linked {
                    return; // Same name, different version.
                }
                // A deletion recorded against this very backup always counted; one whose
                // hash names another version is odd (an old record), so it still counts,
                // as uncertain, never silently drops out of the last-copy warning.
                (
                    Some(hash.to_owned()),
                    mismatch || (!linked && recorded.is_none()),
                )
            }
            None if linked => (recorded, false),
            None => return, // Missing manifest: only the journal's own backup ID establishes coverage.
        };
        // One file in this backup counts once. A matching deletion with proof takes
        // precedence over a Recycle Bin send, which takes precedence over an older event
        // for the same path without a hash.
        let rank = |uncertain: bool, recycled: bool| u8::from(uncertain) * 2 + u8::from(recycled);
        let entry = deleted
            .entry(key)
            .or_insert_with(|| (folder.clone(), hash.clone(), uncertain, recycled));
        if rank(uncertain, recycled) < rank(entry.2, entry.3) {
            *entry = (folder, hash, uncertain, recycled);
        }
    };
    {
        let mut statement = conn.prepare(
            "SELECT oi.from_path, o.plan_json, o.backup_id, oi.expected_blake3, o.kind
             FROM operation_item oi JOIN operation o ON o.id = oi.operation_id
             WHERE ((o.kind = 'delete_after_backup'
                     AND oi.action = 'review_delete_file' AND oi.status = 'deleted')
                    OR (o.kind = 'delete_no_backup'
                        AND oi.action = 'review_delete_file' AND oi.status = 'deleted'
                        AND NULLIF(oi.expected_blake3, '') IS NOT NULL)
                    -- Sent to the Recycle Bin: once it is emptied, a backup of that exact
                    -- version is the last copy. Code Hangar can't see the bin, so it counts.
                    OR (o.kind = 'recycle'
                        AND oi.action = 'recycle_file' AND oi.status = 'done'
                        AND NULLIF(oi.expected_blake3, '') IS NOT NULL))
               AND (o.backup_id = ?1 OR lower(replace(oi.from_path, char(92), '/')) IN (SELECT lower(value) FROM json_each(?2)))
               AND oi.from_path IS NOT NULL",
        )?;
        let mut rows = statement.query(params![backup_id, paths_json])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let folder = json_string(&row.get::<_, String>(1)?, &["targetRoot"])
                .unwrap_or_else(|| parent_of(&path));
            let recycled = row.get::<_, String>(4)? == "recycle";
            consider(path, folder, row.get(2)?, row.get(3)?, recycled);
        }
    }
    {
        // Permanent removal and a restore-content mismatch both leave a backup
        // as a potential last good copy. A safety archive cannot restore it.
        let mut statement = conn.prepare(
            "SELECT qe.original_path, o.plan_json, qe.backup_id, qe.manifest_json
             FROM quarantine_entry qe LEFT JOIN operation o ON o.id = qe.operation_id
             WHERE qe.status IN ('purged', 'final_removed', 'permanently_deleted', 'restore_content_mismatch')
               AND (qe.backup_id = ?1 OR lower(replace(qe.original_path, char(92), '/')) IN (SELECT lower(value) FROM json_each(?2)))",
        )?;
        let mut rows = statement.query(params![backup_id, paths_json])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let folder = row
                .get::<_, Option<String>>(1)?
                .and_then(|plan| json_string(&plan, &["target", "path"]))
                .unwrap_or_else(|| parent_of(&path));
            let hash = json_string(&row.get::<_, String>(3)?, &["backup_blake3"]);
            consider(path, folder, row.get(2)?, hash, false);
        }
    }

    // Other checked backups, read only when some deleted file needs them.
    let mut others: Option<Vec<crate::VerifiedBackup>> = None;
    let mut groups = BTreeMap::<String, (u64, u64, u64)>::new();
    let mut held: Vec<BoundFile> = Vec::new();
    let mut held_manifests: Vec<BoundFile> = Vec::new();
    let mut held_manifest_ids: BTreeSet<i64> = BTreeSet::new();
    let mut unverifiable = 0u64;
    for (path, (folder, hash, uncertain, recycled)) in deleted {
        // Another copy counts only when its record names the same BLAKE3 and
        // its file on disk is still that exact file (never just "a file is
        // there"). Both the check and delete read every byte. The delete
        // keeps proved copies open while it runs.
        let elsewhere = match &hash {
            None => false,
            Some(hash) => {
                let others = match &others {
                    Some(others) => others,
                    None => others.insert(other_backups(conn, backup_id)?),
                };
                let matching: Vec<(&crate::VerifiedBackup, &crate::BackupCopy)> = others
                    .iter()
                    .filter_map(|other| {
                        other
                            .copy_for(&path)
                            .filter(|copy| copy.blake3 == *hash)
                            .map(|copy| (other, copy))
                    })
                    .collect();
                let legacy_unverifiable =
                    matching.iter().any(|(_, copy)| copy.backup_stamp.is_none());
                let proved = matching.iter().find_map(|(other, copy)| {
                    copy.backup_stamp.as_ref()?;
                    #[cfg(test)]
                    FULL_PROOFS.with(|count| count.set(count.get() + 1));
                    let manifest = if held_manifest_ids.contains(&other.backup_id) {
                        None
                    } else {
                        Some(other.bind_manifest().ok()?)
                    };
                    let payload = other.bind_payload(&path).ok()?;
                    Some((other.backup_id, manifest, payload))
                });
                let elsewhere = match proved {
                    Some((other_id, manifest, payload)) => {
                        if let Some(manifest) = manifest {
                            held_manifest_ids.insert(other_id);
                            held_manifests.push(manifest);
                        }
                        held.push(payload);
                        true
                    }
                    None => false,
                };
                if !elsewhere && legacy_unverifiable {
                    unverifiable += 1;
                }
                elsewhere
            }
        };
        if !elsewhere {
            let counts = groups.entry(folder).or_default();
            counts.0 += 1;
            counts.1 += u64::from(uncertain);
            counts.2 += u64::from(recycled);
        }
    }
    let groups = groups
        .into_iter()
        .map(
            |(folder, (files, unverified_deleted_versions, recycled_files))| BackupOnlyCopy {
                name: Path::new(&folder)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| folder.clone()),
                folder,
                files,
                unverified_deleted_versions,
                recycled_files,
            },
        )
        .collect();
    Ok(OnlyCopies {
        groups,
        unverifiable,
        held,
        held_manifests,
    })
}

/// Every other backup that is still checked and can be read.
fn other_backups(
    conn: &Connection,
    backup_id: i64,
) -> Result<Vec<crate::VerifiedBackup>, BackupDeleteError> {
    let ids: Vec<i64> = {
        let mut statement = conn.prepare(
            "SELECT id FROM backup WHERE id <> ?1 AND verified = 1
               AND id NOT IN (SELECT backup_id FROM backup_deletion)
             ORDER BY id",
        )?;
        let rows = statement.query_map([backup_id], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    Ok(ids
        .into_iter()
        .filter_map(|id| crate::load_verified_backup(conn, id).ok())
        .collect())
}

fn json_string(json: &str, keys: &[&str]) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut value = &root;
    for key in keys {
        value = value.get(*key)?;
    }
    value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}

fn parent_of(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|parent| parent.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn digest(facts: &BackupDeleteFacts, manifest_hash: Option<&str>) -> String {
    let mut hasher = blake3::Hasher::new();
    let mut put = |bytes: &[u8]| {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    put(BACKUP_DELETE_DIGEST_DOMAIN.as_bytes());
    put(&facts.backup_id.to_le_bytes());
    put(facts.folder.as_bytes());
    put(manifest_hash.unwrap_or("").as_bytes());
    put(&facts.files.to_le_bytes());
    put(&facts.bytes.to_le_bytes());
    put(&facts.only_copy_files.to_le_bytes());
    put(&facts.unverified_deleted_versions.to_le_bytes());
    put(&facts.recycled_files.to_le_bytes());
    put(&(facts.only_copy.len() as u64).to_le_bytes());
    for group in &facts.only_copy {
        put(group.folder.as_bytes());
        put(group.name.as_bytes());
        put(&group.files.to_le_bytes());
        put(&group.unverified_deleted_versions.to_le_bytes());
        put(&group.recycled_files.to_le_bytes());
    }
    put(&facts.unverifiable_other_copies.to_le_bytes());
    put(&[u8::from(facts.unfinished)]);
    put(&[u8::from(facts.already_gone)]);
    put(&[u8::from(facts.folder_missing)]);
    put(&[u8::from(facts.can_forget)]);
    put(facts
        .blocker
        .as_ref()
        .map_or("", |blocker| blocker.code.as_str())
        .as_bytes());
    put(facts
        .blocker
        .as_ref()
        .map_or("", |blocker| blocker.message.as_str())
        .as_bytes());
    format!("bd2:{}", hasher.finalize().to_hex())
}

/// `path` is strictly inside `root` and names it only through plain
/// components.
fn strictly_inside(path: &Path, root: &Path) -> bool {
    is_inside(path, root)
        && !crate::backup::same_path_object(path, root)
        && !path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
}

/// Delete backup `backup_id` after the person confirmed the facts with this
/// `digest`. `acknowledged_only_copy_files` is how many only-copy files the
/// person ticked "I understand" for (0 when there was no tick). The digest
/// binds the exact per-folder groups shown by the full check, and the count
/// must still equal the count found here.
pub fn delete(
    conn: &Connection,
    backup_id: i64,
    digest: &str,
    acknowledged_only_copy_files: u64,
) -> Result<BackupDeleteSummary, BackupDeleteError> {
    let inspected = inspect_inner(conn, backup_id)?;
    let facts = &inspected.facts;
    if facts.digest != digest {
        return Err(BackupDeleteError::Changed);
    }
    if let Some(blocker) = &facts.blocker {
        return Err(BackupDeleteError::Refused(blocker.message.clone()));
    }
    // The check and delete both read other copies in full. The digest binds
    // every per-folder group; this count separately binds the tick shown in
    // the dialog. Any changed group or count requires a fresh check and tick.
    // EV-7: equal always, as the desktop's check requires; a tick sent when no file
    // loses its only copy belongs to other facts.
    if acknowledged_only_copy_files != facts.only_copy_files {
        if facts.only_copy_files == 0 {
            return Err(BackupDeleteError::Changed);
        }
        return Err(BackupDeleteError::NotAcknowledged);
    }
    let acknowledged = acknowledged_only_copy_files > 0;

    // 1. Nothing can rely on this backup again, and the start is recorded,
    //    before the first file is touched.
    let started_at = Utc::now().to_rfc3339();
    {
        let transaction = conn.unchecked_transaction()?;
        transaction.execute("UPDATE backup SET verified = 0 WHERE id = ?1", [backup_id])?;
        transaction.execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at, only_copy_files, acknowledged)
             VALUES (?1, 'deleting', ?2, ?3, ?4)
             ON CONFLICT(backup_id) DO UPDATE SET
                 status = 'deleting',
                 only_copy_files = MAX(only_copy_files, excluded.only_copy_files),
                 acknowledged = MAX(acknowledged, excluded.acknowledged)",
            params![
                backup_id,
                started_at,
                i64::try_from(facts.only_copy_files).unwrap_or(i64::MAX),
                acknowledged
            ],
        )?;
        transaction.commit()?;
    }

    // 2. Only the files the list records, each through its exact handle.
    let destination = &inspected.destination;
    let mut outcomes: Vec<(String, &'static str, Option<String>)> = Vec::new();
    let mut kept: Vec<BackupDeleteKept> = Vec::new();
    let mut deleted_paths: Vec<PathBuf> = Vec::new();
    let mut deleted_bytes = 0u64;
    let mut already_gone_files = 0u64;
    if let Some(manifest) = &inspected.manifest {
        for file in &manifest.files {
            let path = PathBuf::from(&file.backup_path);
            let shown = file.backup_path.clone();
            if !strictly_inside(&path, destination) {
                let reason =
                    "it isn't inside the backup folder, so Code Hangar didn't touch it".to_string();
                kept.push(BackupDeleteKept {
                    path: shown.clone(),
                    reason: reason.clone(),
                });
                outcomes.push((shown, "kept", Some(reason)));
                continue;
            }
            match delete_one(&path, file) {
                Ok(bytes) => {
                    deleted_bytes = deleted_bytes.saturating_add(bytes);
                    deleted_paths.push(path);
                    outcomes.push((shown, "deleted", None));
                }
                Err(FileStays::Gone) => {
                    already_gone_files += 1;
                    outcomes.push((shown, "already_gone", None));
                }
                Err(FileStays::Kept(reason)) => {
                    kept.push(BackupDeleteKept {
                        path: shown.clone(),
                        reason: reason.clone(),
                    });
                    outcomes.push((shown, "kept", Some(reason)));
                }
            }
        }
    }

    // 3. The list itself, last, and only when every listed file is gone.
    let mut list_gone = inspected.manifest.is_none();
    if let Some(manifest) = &inspected.manifest {
        if kept.is_empty() {
            match BoundFile::open_for_move(&inspected.manifest_path)
                .and_then(|bound| bound.delete_exact(&manifest.hash))
            {
                Ok(()) => {
                    list_gone = true;
                    deleted_paths.push(inspected.manifest_path.clone());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => list_gone = true,
                Err(error) => kept.push(BackupDeleteKept {
                    path: inspected.manifest_path.to_string_lossy().to_string(),
                    reason: format!(
                        "Code Hangar couldn't delete the backup's list of files ({error})"
                    ),
                }),
            }
        }
    }

    // 4. Folders this delete emptied, deepest first, never above the folder.
    //    An earlier delete interrupted after it removed the list left its
    //    emptied folders behind: they go now, the same way.
    if inspected.manifest.is_none() && facts.unfinished {
        remove_empty_folders_left(destination);
    }
    remove_emptied_folders(destination, &deleted_paths);
    let folder_removed = matches!(
        direct_local_path_presence(destination),
        DirectLocalPathPresence::Absent
    );
    // A directory can gain a file between the manifest-less read-only check and
    // cleanup. BoundDirectory refuses to remove a nonempty folder, so require
    // the folder itself to be gone before calling this retry complete.
    let manifestless_retry_finished =
        inspected.manifest.is_some() || !facts.unfinished || folder_removed;
    let complete = kept.is_empty() && list_gone && manifestless_retry_finished;

    // 5. Record what happened: a finished operation with every file.
    let finished_at = Utc::now().to_rfc3339();
    let plan_json = serde_json::json!({
        "schema": "codehangar/backup-delete/1",
        "backupId": backup_id,
        "folder": facts.folder,
        "files": facts.files,
        "onlyCopyFiles": facts.only_copy_files,
        "unverifiedDeletedVersions": facts.unverified_deleted_versions,
        "acknowledged": acknowledged,
        "acknowledgedOnlyCopyFiles": acknowledged_only_copy_files,
        "digest": facts.digest,
    })
    .to_string();
    let record = || -> Result<i64, rusqlite::Error> {
        let transaction = conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO operation(kind, status, plan_json, backup_id, recovered_bytes,
                                   created_at, started_at, finished_at, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8)",
            params![
                OPERATION_KIND_BACKUP_DELETE,
                if complete { "done" } else { "failed" },
                plan_json,
                backup_id,
                i64::try_from(deleted_bytes).unwrap_or(i64::MAX),
                started_at,
                finished_at,
                kept.first()
                    .map(|kept| format!("{}: {}", kept.path, kept.reason)),
            ],
        )?;
        let operation_id = transaction.last_insert_rowid();
        for (path, status, detail) in &outcomes {
            transaction.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, status, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    operation_id,
                    ITEM_ACTION_BACKUP_DELETE_FILE,
                    path,
                    status,
                    detail
                ],
            )?;
        }
        transaction.execute(
            "UPDATE backup_deletion
             SET status = ?2, finished_at = ?3,
                 deleted_files = deleted_files + ?4, kept_files = ?5
             WHERE backup_id = ?1",
            params![
                backup_id,
                if complete { "deleted" } else { "partial" },
                finished_at,
                deleted_paths
                    .iter()
                    .filter(|path| **path != inspected.manifest_path)
                    .count() as i64,
                kept.len() as i64,
            ],
        )?;
        transaction.commit()?;
        Ok(operation_id)
    };
    let operation_id = record().map_err(|error| BackupDeleteError::Record(error.to_string()))?;
    Ok(BackupDeleteSummary {
        operation_id,
        backup_id,
        folder: facts.folder.clone(),
        deleted_files: deleted_paths
            .iter()
            .filter(|path| **path != inspected.manifest_path)
            .count() as u64,
        deleted_bytes,
        already_gone_files,
        kept,
        complete,
        folder_removed,
    })
}

/// Why one listed file wasn't deleted by this call.
#[derive(Debug)]
enum FileStays {
    /// Proved absent before this delete.
    Gone,
    /// It stays, for this reason.
    Kept(String),
}

/// Delete one listed backup copy through its exact handle. Returns its bytes.
fn delete_one(path: &Path, file: &ManifestFile) -> Result<u64, FileStays> {
    // A backup copy of a downloaded file carries its download mark; that one
    // stream goes with the copy. Any other named stream still keeps it.
    let bound = match BoundFile::open_for_move_allowing_download_mark(path) {
        Ok(bound) => bound,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(FileStays::Gone),
        Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) => {
            return Err(FileStays::Kept("it's open in another program".to_string()))
        }
        Err(error) => {
            return Err(FileStays::Kept(format!(
                "Code Hangar couldn't open it safely ({error})"
            )))
        }
    };
    if let Some(stamp) = &file.backup_stamp {
        if bound.verify_stamp(stamp).is_err() {
            return Err(FileStays::Kept(
                "it was replaced or changed after the backup was made".to_string(),
            ));
        }
    }
    let bytes = bound.stamp().bytes;
    match bound.delete_exact(&file.blake3) {
        Ok(()) => Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(FileStays::Kept(
            "its contents changed after the backup was made".to_string(),
        )),
        Err(error) => Err(FileStays::Kept(format!(
            "Code Hangar couldn't delete it ({error})"
        ))),
    }
}

/// Remove the folders at or below `root` that held a deleted path and are now
/// empty, deepest first, each through its exact handle. A folder that holds
/// anything else, or is a link, stays.
fn remove_emptied_folders(root: &Path, deleted: &[PathBuf]) {
    let mut folders: Vec<PathBuf> = Vec::new();
    for path in deleted {
        let mut cursor = path.parent();
        while let Some(dir) = cursor {
            if !is_inside(dir, root) {
                break;
            }
            if !folders
                .iter()
                .any(|known| crate::backup::same_path_object(known, dir))
            {
                folders.push(dir.to_path_buf());
            }
            cursor = dir.parent();
        }
    }
    folders.sort_by(|left, right| {
        right
            .components()
            .count()
            .cmp(&left.components().count())
            .then_with(|| left.cmp(right))
    });
    for dir in folders {
        let _ = BoundDirectory::open_for_delete(&dir).and_then(BoundDirectory::delete_exact);
    }
}

/// Remove every empty folder at or below `root` (the folder itself last),
/// deepest first, each through its exact handle, which refuses a folder that
/// holds anything or is a link. Links are never listed into: a folder is
/// walked only when its own no-follow read says it is a plain folder.
fn remove_empty_folders_left(root: &Path) {
    if !matches!(
        direct_local_path_presence(root),
        DirectLocalPathPresence::Present {
            is_directory: true,
            ..
        }
    ) {
        return;
    }
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut pending: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        // Keep the exact directory and its complete ancestor chain pinned while
        // reading its names. A replacement, link, cloud placeholder or mount
        // makes this bind fail closed instead of becoming a traversal root.
        let Ok(_bound) = BoundDirectory::open_for_delete(&dir) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if is_inside(&path, root) && path != root && kind.is_dir() && !kind.is_symlink() {
                pending.push(path.clone());
                folders.push(path);
            }
        }
    }
    folders.sort_by(|left, right| {
        right
            .components()
            .count()
            .cmp(&left.components().count())
            .then_with(|| left.cmp(right))
    });
    folders.push(root.to_path_buf());
    for dir in folders {
        let _ = BoundDirectory::open_for_delete(&dir).and_then(BoundDirectory::delete_exact);
    }
}

#[cfg(test)]
mod tests;
