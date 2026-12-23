//! Restore — the journaled inverse of quarantine.
//!
//! Never overwrites: if the original path is occupied it reports a `Conflict`
//! (the UI resolves it) instead of clobbering. Otherwise it moves the
//! quarantined copy back, verifying it byte-identical for cross-volume moves,
//! and marks the entry `restored`.

use std::path::{Component, Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use thiserror::Error;

use crate::bound_fs::{self, BoundFile, FileStamp, MoveKind};

#[derive(Debug, Error)]
pub enum RestoreError {
    #[error("A file couldn't be restored ({0}).")]
    Io(#[from] std::io::Error),
    #[error("Code Hangar couldn't record the restore ({0}).")]
    Sqlite(#[from] rusqlite::Error),
    #[error("The restored copy of {path} didn't match when checked.")]
    ChecksumMismatch { path: String },
    #[error("Code Hangar has no item #{0} in a recovery folder.")]
    NotFound(i64),
    #[error("Item #{0} can't be restored right now (its state is {1}). Refresh Recovery to see where it is.")]
    NotRestorable(i64, String),
    #[error("Code Hangar won't restore into a protected or private location: {0}")]
    ProtectedDestination(String),
    #[error("Something is already at {path}, and Code Hangar never overwrites. Nothing was restored there.")]
    DestinationOccupied { path: String },
    #[error("The copy in the recovery folder is synced by a cloud service, so Code Hangar won't move it back: {0}")]
    CloudSourceRefused(String),
    #[error("The copy in the recovery folder is a link, so Code Hangar won't follow it: {0}")]
    SourceIsReparse(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    Restored {
        original_path: String,
        restored_path: String,
    },
    /// The original path is occupied; nothing was overwritten.
    Conflict {
        original_path: String,
        conflict_path: String,
    },
}

/// What a stop-time return-to-origin did. Unlike a restore, the held copy is
/// deliberately left in place, so both copies exist afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyBackOutcome {
    /// The bytes are back at the original path AND still held.
    ReturnedAndStillHeld { original_path: String },
    /// Something already occupies the original path, so nothing was written.
    /// The held copy is untouched and still restorable by hand.
    OriginalOccupied { original_path: String },
}

/// Put a held copy's bytes back at their original path **without giving up the
/// held copy**, for a move the user stopped part-way.
///
/// This is not `restore_entry`. A restore is the journaled inverse of the move:
/// it renames the held payload back and the entry becomes `restored`. That is
/// right when the user asks to undo a finished operation, and wrong here.
///
/// Stopping a move is a different question. The user asked the operation to
/// stop, not to be undone, and the files that already moved are theirs either
/// way. Windows answers this badly - cancel a folder move and the half that
/// already moved just stays moved - so the project is left split across two
/// places with no statement about it.
///
/// Returning the source WHILE KEEPING the held copy is strictly safer than
/// either alternative, and the reason is that they stop being alternatives:
/// because nothing is given up, a return that fails part-way cannot lose
/// anything. Every byte still exists in the holding area throughout, and a
/// partial return leaves exactly the state the journal already describes and
/// Recover already shows - "both the original and held copies exist, neither is
/// discarded" (SECURITY_INVARIANTS.md). A rollback that MOVED the bytes
/// back would be a second destructive operation running after the user asked
/// for the destruction to stop, and its own failure would be unrecoverable.
///
/// The copy uses the same verified CREATE_NEW primitive as the backup engine, so
/// it can never overwrite whatever now sits at the original path: if anything is
/// there, this reports `OriginalOccupied` and writes nothing.
pub fn copy_back_keeping_held(
    conn: &Connection,
    entry_id: i64,
) -> Result<CopyBackOutcome, RestoreError> {
    let row = conn
        .query_row(
            "SELECT original_path, quarantine_path, status, operation_id FROM quarantine_entry WHERE id = ?1",
            [entry_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .optional()?;
    let (original_path, quarantine_path, status, quarantine_operation_id) =
        row.ok_or(RestoreError::NotFound(entry_id))?;
    if status != "quarantined" {
        return Err(RestoreError::NotRestorable(entry_id, status));
    }

    let original = PathBuf::from(&original_path);
    let from = Path::new(&quarantine_path);
    // Every journal-controlled path is validated before the first probe, exactly
    // as in restore: a malformed row must not turn this into a UNC or
    // device-namespace writer.
    bound_fs::validate_local_mutation_path(from)?;
    bound_fs::validate_local_mutation_path(&original)?;

    // Bind and prove the held copy before creating any operation row, so a
    // corrupt proof is an ordinary error rather than a zero-item `executing`
    // operation that wedges startup recovery.
    let (expected_stamp, checksum_before) =
        load_held_identity(conn, quarantine_operation_id, &quarantine_path)?;
    // A held file may carry its download mark (a move is a rename).
    let mut held = BoundFile::open_read_allowing_download_mark(from)?;
    held.verify_stamp(&expected_stamp)?;
    held.verify_hash(&checksum_before)?;
    // Folders a move removed (this one or a later one) come back with the
    // permissions, case setting and attributes recorded before removing them
    // (see `RecordedDirectories::load_for` for which records count). Read
    // before the operation row exists, so a journal error here leaves
    // nothing to reconcile.
    let recorded = match quarantine_operation_id {
        Some(moved_by) => bound_fs::RecordedDirectories::load_for(conn, &original, moved_by)?,
        None => bound_fs::RecordedDirectories::none(),
    };

    let started_at = chrono::Utc::now().to_rfc3339();
    let transaction = conn.unchecked_transaction()?;
    transaction.execute(
        "INSERT INTO operation(kind, status, plan_json, created_at, started_at)
         VALUES('restore', 'executing', ?1, ?2, ?2)",
        params![
            serde_json::json!({
                "return_to_origin_keeping_held": entry_id,
                "destination": original_path,
            })
            .to_string(),
            started_at
        ],
    )?;
    let operation_id = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO operation_item(
            operation_id, action, from_path, to_path, bytes, checksum_before,
            expected_volume_id, expected_file_id, expected_blake3, status
         ) VALUES(?1, 'return_copy', ?2, ?3, ?4, ?5, ?6, ?7, ?5, 'pending')",
        params![
            operation_id,
            quarantine_path,
            original_path,
            expected_stamp.bytes as i64,
            checksum_before,
            expected_stamp.volume_id,
            expected_stamp.file_id,
        ],
    )?;
    let item_id = transaction.last_insert_rowid();
    transaction.commit()?;

    // The copy is created with the held file's own security descriptor,
    // carries its download mark and basic attributes, and is verified; a copy
    // that cannot be made faithful is removed again and reported, never kept
    // with the folder's inherited permissions.
    let copied = bound_fs::copy_to_new_faithful(&mut held, &original, &checksum_before, &recorded);
    // Each outcome closes the item and its operation in ONE transaction. Two
    // separate statements could leave a terminal item under an `executing`
    // operation, which blocks every later move, restore and permanent delete.
    let terminal = conn.unchecked_transaction()?;
    let outcome = match copied {
        Ok((created, folder_warning)) => {
            terminal.execute(
                "UPDATE operation_item
                 SET status = 'done', bytes = ?2, checksum_after = ?3,
                     result_volume_id = ?4, result_file_id = ?5, result_blake3 = ?3
                 WHERE id = ?1",
                params![
                    item_id,
                    created.stamp().bytes as i64,
                    created.hash().to_string(),
                    created.stamp().volume_id,
                    created.stamp().file_id,
                ],
            )?;
            // The entry stays `quarantined` ON PURPOSE. Both copies now exist,
            // which is the state already counted as safe, and Recover keeps
            // offering the held one until the user decides. A folder that
            // came back plain instead of as recorded is said on the
            // operation, as a rollback says it.
            terminal.execute(
                "UPDATE operation SET status = 'done', finished_at = ?2, error = ?3 WHERE id = ?1",
                params![
                    operation_id,
                    chrono::Utc::now().to_rfc3339(),
                    folder_warning
                ],
            )?;
            Ok(CopyBackOutcome::ReturnedAndStillHeld { original_path })
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            terminal.execute(
                "UPDATE operation_item SET status = 'skipped' WHERE id = ?1",
                [item_id],
            )?;
            terminal.execute(
                "UPDATE operation SET status = 'done', finished_at = ?2, error = ?3 WHERE id = ?1",
                params![
                    operation_id,
                    chrono::Utc::now().to_rfc3339(),
                    format!("{original_path} is occupied; nothing was written")
                ],
            )?;
            Ok(CopyBackOutcome::OriginalOccupied { original_path })
        }
        Err(error) => {
            let message = error.to_string();
            terminal.execute(
                "UPDATE operation_item SET status = 'failed' WHERE id = ?1",
                [item_id],
            )?;
            // Terminal `failed`, not an interrupted state: nothing was given up,
            // so there is nothing for startup recovery to reconcile. The held
            // copy is exactly as it was.
            terminal.execute(
                "UPDATE operation SET status = 'failed', finished_at = ?2, error = ?3 WHERE id = ?1",
                params![operation_id, chrono::Utc::now().to_rfc3339(), message]
            )?;
            Err(RestoreError::Io(error))
        }
    };
    terminal.commit()?;
    outcome
}

/// Restore a quarantined entry to its original path.
pub fn restore_entry(conn: &Connection, entry_id: i64) -> Result<RestoreOutcome, RestoreError> {
    restore_entry_inner(conn, entry_id, None)
}

/// Restore a quarantined entry under a user-selected destination folder,
/// preserving the stored relative layout from the journal manifest. The target
/// path is never overwritten.
pub fn restore_entry_to_folder(
    conn: &Connection,
    entry_id: i64,
    destination_root: &Path,
) -> Result<RestoreOutcome, RestoreError> {
    restore_entry_inner(conn, entry_id, Some(destination_root))
}

/// Operation Plan JSON that originated the held copy, if the journal still has it.
pub fn restore_entry_origin_plan_json(
    conn: &Connection,
    entry_id: i64,
) -> Result<Option<String>, RestoreError> {
    Ok(conn
        .query_row(
            "SELECT o.plan_json
             FROM quarantine_entry qe
             LEFT JOIN operation o ON o.id = qe.operation_id
             WHERE qe.id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .optional()?)
}

fn restore_entry_inner(
    conn: &Connection,
    entry_id: i64,
    destination_root: Option<&Path>,
) -> Result<RestoreOutcome, RestoreError> {
    let row = conn
        .query_row(
            "SELECT original_path, quarantine_path, status, manifest_json, operation_id FROM quarantine_entry WHERE id = ?1",
            [entry_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .optional()?;
    let (original_path, quarantine_path, status, manifest_json, quarantine_operation_id) =
        row.ok_or(RestoreError::NotFound(entry_id))?;
    if status != "quarantined" {
        return Err(RestoreError::NotRestorable(entry_id, status));
    }

    let original = PathBuf::from(&original_path);
    let destination = match destination_root {
        Some(root) => destination_for_folder(root, &manifest_json, &original),
        None => original.clone(),
    };
    let destination_path = destination.to_string_lossy().to_string();
    // Restoring to the recorded original path is the journaled inverse of our own
    // quarantine move: the entry legitimately came from there under the user's
    // explicit confirmation (including the include_protected opt-in), so putting
    // the same verified bytes back is always allowed — otherwise a quarantined
    // secret (.env, credentials.json, .git/*) could never be restored while
    // final-remove stayed available, making deletion the only offered action.
    // The protected/sensitive refusal below only guards NEW destinations chosen
    // at restore time; the no-overwrite Conflict rule applies to both.
    if let Some(root) = destination_root {
        let root_str = root.to_string_lossy();
        // The chosen root gets the full protected/sensitive screening; the joined
        // destination gets LOCATION rules only (.git/.ssh components) — the entry's
        // own file name (e.g. credentials.json) is exactly what is being restored
        // and must not block it (protected_level_for_path folds the name heuristic
        // in, so it cannot be used on the joined path).
        if hangar_protect::is_sensitive_path(&root_str)
            || hangar_protect::protected_level_for_path(&root_str).is_some()
            || hangar_protect::is_strong_protected_path(&root_str)
            || has_protected_location_component(&destination_path)
        {
            return Err(RestoreError::ProtectedDestination(destination_path));
        }
    }
    let from = Path::new(&quarantine_path);
    // Validate every journal-controlled filesystem path before the first probe or
    // open. In particular, a legacy/malformed row must not turn recovery into a UNC,
    // device-namespace or non-local-volume reader.
    bound_fs::validate_local_mutation_path(from)?;
    bound_fs::validate_local_mutation_path(&destination)?;
    // Bind and prove the exact held copy before creating any restore operation. A
    // corrupt/legacy proof must return an ordinary error, not leave a zero-item
    // `executing` operation that wedges startup recovery.
    let (expected_stamp, checksum_before) =
        load_held_identity(conn, quarantine_operation_id, &quarantine_path)?;
    // A held file may carry its download mark; the rename back takes it along.
    let mut held = BoundFile::open_for_move_allowing_download_mark(from)?;
    held.verify_stamp(&expected_stamp)?;
    held.verify_hash(&checksum_before)?;
    // Folders a move removed come back as the latest move that removed each
    // one recorded them, whichever move that was (the entry's own, or a later
    // one that emptied the same folder; see `RecordedDirectories::load_for`).
    // Only a missing folder at exactly a path a move removed it from is
    // affected: existing folders, and folders no move removed, are created or
    // used exactly as before. A restore to another folder the person chose
    // never uses a record: those folders are new places, not the folders the
    // move removed, even where a path happens to match.
    let recorded = match (destination_root, quarantine_operation_id) {
        (None, Some(moved_by)) => {
            bound_fs::RecordedDirectories::load_for(conn, &destination, moved_by)?
        }
        _ => bound_fs::RecordedDirectories::none(),
    };

    // The operation row and its identity-bound pending item are one durable intent.
    // Commit both before the first filesystem mutation, so recovery can never observe
    // a newly-created restore operation without the proof needed to reconcile it.
    let started_at = chrono::Utc::now().to_rfc3339();
    let transaction = conn.unchecked_transaction()?;
    transaction.execute(
        "INSERT INTO operation(kind, status, plan_json, created_at, started_at)
         VALUES('restore', 'executing', ?1, ?2, ?2)",
        params![
            serde_json::json!({
                "restore_entry": entry_id,
                "destination": destination_path,
            })
            .to_string(),
            started_at
        ],
    )?;
    let operation_id = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO operation_item(
            operation_id, action, from_path, to_path, bytes, checksum_before,
            expected_volume_id, expected_file_id, expected_blake3, status
         ) VALUES(?1, 'restore_bound', ?2, ?3, ?4, ?5, ?6, ?7, ?5, 'pending')",
        params![
            operation_id,
            quarantine_path,
            destination_path,
            expected_stamp.bytes as i64,
            checksum_before,
            expected_stamp.volume_id,
            expected_stamp.file_id,
        ],
    )?;
    let item_id = transaction.last_insert_rowid();
    transaction.commit()?;

    match held.prepare_move_recreating(&destination, &checksum_before, &recorded) {
        Ok(mut prepared) => {
            let bytes = prepared.bytes();
            let action = match prepared.kind() {
                MoveKind::Rename => "move",
            };
            // The held copy has physically moved. From this point on, any journal error
            // must remain an interrupted state so startup recovery can reconcile the
            // destination instead of treating the entry as a terminal failed move.
            conn.execute(
                "UPDATE operation SET status = 'verifying' WHERE id = ?1",
                [operation_id],
            )?;
            let checksum_after = prepared.hash().to_string();
            conn.execute(
                "UPDATE operation_item
                 SET action = ?2, bytes = ?3, checksum_after = ?4,
                     result_volume_id = ?5, result_file_id = ?6, result_blake3 = ?4
                 WHERE id = ?1",
                params![
                    item_id,
                    action,
                    bytes as i64,
                    checksum_after,
                    prepared.destination_stamp().volume_id,
                    prepared.destination_stamp().file_id,
                ],
            )?;
            // On a cross-volume restore, keep the held source until the exact
            // destination identity is durable in the journal, then dispose the
            // original through its still-open handle.
            if let Err(error) = prepared.finalize_source_removal() {
                conn.execute(
                    "UPDATE operation SET error = ?2 WHERE id = ?1",
                    params![operation_id, error.to_string()],
                )?;
                return Err(RestoreError::Io(error));
            }
            conn.execute(
                "UPDATE operation_item SET status = 'done' WHERE id = ?1",
                [item_id],
            )?;
            conn.execute(
                "UPDATE quarantine_entry SET status = 'restored' WHERE id = ?1",
                [entry_id],
            )?;
            // A folder that came back plain instead of as recorded is said
            // on the operation, as a rollback says it.
            conn.execute(
                "UPDATE operation SET status = 'done', finished_at = ?2, error = ?3 WHERE id = ?1",
                params![
                    operation_id,
                    chrono::Utc::now().to_rfc3339(),
                    prepared.folder_warning()
                ],
            )?;
            Ok(RestoreOutcome::Restored {
                original_path,
                restored_path: destination_path,
            })
        }
        // The file was renamed back, but couldn't be read there. It isn't in the recovery folder
        // any more, so this isn't a failed restore: the operation stays open with the identity
        // and bytes the file must have, and Recovery settles it by checking them at that place.
        Err(error) if bound_fs::failed_after_rename(&error) => {
            conn.execute(
                "UPDATE operation_item
                 SET action = 'move', checksum_after = ?2, result_volume_id = ?3,
                     result_file_id = ?4, result_blake3 = ?2
                 WHERE id = ?1",
                params![
                    item_id,
                    checksum_before,
                    expected_stamp.volume_id,
                    expected_stamp.file_id,
                ],
            )?;
            let message = format!(
                "{}{destination_path}, but Code Hangar couldn't check it there: {error}",
                crate::recover::BACK_BUT_NOT_CHECKED
            );
            conn.execute(
                "UPDATE operation SET status = 'verifying', error = ?2 WHERE id = ?1",
                params![operation_id, message],
            )?;
            Err(RestoreError::Io(std::io::Error::new(error.kind(), message)))
        }
        Err(error) => {
            let message = error.to_string();
            conn.execute(
                "UPDATE operation_item SET status = 'failed' WHERE id = ?1",
                [item_id],
            )?;
            conn.execute(
                "UPDATE operation SET status = 'failed', finished_at = ?2, error = ?3 WHERE id = ?1",
                params![operation_id, chrono::Utc::now().to_rfc3339(), message],
            )?;
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                // No pre-probe: the handle-bound no-replace rename is the
                // authoritative conflict check. The held copy is untouched.
                Ok(RestoreOutcome::Conflict {
                    original_path,
                    conflict_path: destination_path,
                })
            } else {
                Err(error.into())
            }
        }
    }
}

fn load_held_identity(
    conn: &Connection,
    operation_id: Option<i64>,
    quarantine_path: &str,
) -> Result<(FileStamp, String), RestoreError> {
    let operation_id = operation_id.ok_or_else(|| {
        RestoreError::SourceIsReparse(
            "held copy has no identity-bound originating operation".to_string(),
        )
    })?;
    let row = conn
        .query_row(
            "SELECT result_volume_id, result_file_id, bytes,
                    COALESCE(result_blake3, checksum_after)
             FROM operation_item
             WHERE operation_id = ?1 AND to_path = ?2 AND status = 'done'
             ORDER BY id DESC LIMIT 1",
            params![operation_id, quarantine_path],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    let (volume_id, file_id, bytes, hash) = row.ok_or_else(|| {
        RestoreError::SourceIsReparse("held copy has no identity-bound journal proof".to_string())
    })?;
    Ok((
        FileStamp {
            volume_id: volume_id.ok_or_else(|| {
                RestoreError::SourceIsReparse("held copy has no volume identity".to_string())
            })?,
            file_id: file_id.ok_or_else(|| {
                RestoreError::SourceIsReparse("held copy has no file identity".to_string())
            })?,
            bytes: bytes.unwrap_or(0).max(0) as u64,
            modified_unix_seconds: None,
        },
        hash.ok_or_else(|| {
            RestoreError::SourceIsReparse("held copy has no content identity".to_string())
        })?,
    ))
}

fn destination_for_folder(root: &Path, manifest_json: &str, original: &Path) -> PathBuf {
    let relative = serde_json::from_str::<serde_json::Value>(manifest_json)
        .ok()
        .and_then(|value| {
            value
                .get("relative")
                .and_then(|relative| relative.as_str())
                .map(safe_relative_path)
        })
        .filter(|relative| !relative.as_os_str().is_empty())
        .or_else(|| original.file_name().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("restored-entry"));
    root.join(relative)
}

fn safe_relative_path(relative: &str) -> PathBuf {
    let normalized = relative.replace('\\', "/");
    let mut out = PathBuf::new();
    for component in Path::new(&normalized).components() {
        if let Component::Normal(part) = component {
            out.push(part);
        }
    }
    out
}

/// Location-based screen for restore-to-folder destinations: any `.git` / `.ssh`
/// path component refuses the write. Deliberately ignores name-based secret
/// heuristics — those describe the file being restored, not where it lands.
fn has_protected_location_component(path: &str) -> bool {
    path.replace('\\', "/")
        .split('/')
        .any(|part| part.eq_ignore_ascii_case(".git") || part.eq_ignore_ascii_case(".ssh"))
}

/// A post-move validation warning is terminal only after the journal reflects the
/// physical truth: the held copy is gone and the destination now owns the entry. The
/// caller still receives an error and the activity log records `failed`, but Recover
/// must not offer a held copy that no longer exists.
#[cfg(test)]
fn mark_restore_validation_failure_complete(
    conn: &Connection,
    operation_id: i64,
    item_id: i64,
    entry_id: i64,
    bytes: u64,
    checksum_after: Option<&str>,
    message: &str,
) -> Result<(), RestoreError> {
    conn.execute(
        "UPDATE operation_item
         SET status = 'done', bytes = ?2, checksum_after = ?3
         WHERE id = ?1",
        params![item_id, bytes as i64, checksum_after],
    )?;
    conn.execute(
        "UPDATE quarantine_entry SET status = 'restored' WHERE id = ?1",
        [entry_id],
    )?;
    conn.execute(
        "UPDATE operation SET status = 'failed', finished_at = ?2, error = ?3 WHERE id = ?1",
        params![operation_id, chrono::Utc::now().to_rfc3339(), message],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {

    /// Build a quarantined entry the same way a real move does, so these tests
    /// exercise the journal shape the product actually writes.
    fn held_entry(conn: &Connection, dir: &Path, body: &[u8]) -> (i64, PathBuf, PathBuf) {
        let project = dir.join("project");
        let holding = dir.join("holding");
        std::fs::create_dir_all(&project).unwrap();
        let source = project.join("artifact.bin");
        std::fs::write(&source, body).unwrap();
        let stamp = crate::bound_fs::inspect_local_mutation_file(&source).unwrap();
        let result = crate::quarantine(
            conn,
            crate::QuarantineRequest {
                quarantine_root: &holding,
                items: vec![crate::QuarantineItem {
                    source: source.clone(),
                    relative: "artifact.bin".to_string(),
                    expected_source_stamp: stamp.0.clone(),
                    backup_hash: stamp.1.clone(),
                }],
                plan_json: "{}".to_string(),
                target_node_id: Some(1),
                target_fingerprint: Some("fp".to_string()),
                backup_id: 0,
                cleanup_root: None,
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(result.moved, 1, "fixture move must succeed");
        let entry_id: i64 = conn
            .query_row(
                "SELECT id FROM quarantine_entry WHERE status = 'quarantined'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let held: String = conn
            .query_row(
                "SELECT quarantine_path FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        (entry_id, source, PathBuf::from(held))
    }

    #[test]
    fn returning_a_stopped_move_puts_the_bytes_back_and_keeps_the_held_copy() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, source, held) = held_entry(&conn, dir.path(), b"stopped move fixture");
        assert!(!source.exists(), "the move took the source");

        let outcome = copy_back_keeping_held(&conn, entry_id).unwrap();
        assert_eq!(
            outcome,
            CopyBackOutcome::ReturnedAndStillHeld {
                original_path: source.to_string_lossy().to_string()
            }
        );

        // BOTH copies exist. That is the whole point: nothing was given up, so a
        // failure at any moment could not have lost anything.
        assert_eq!(
            std::fs::read(&source).unwrap(),
            b"stopped move fixture".to_vec()
        );
        assert_eq!(
            std::fs::read(&held).unwrap(),
            b"stopped move fixture".to_vec()
        );

        // The entry stays offered in Recover; it is not silently consumed.
        let status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "quarantined");

        // And it left a terminal journal row, so startup recovery has nothing to
        // reconcile and no new mutation is blocked.
        let op: String = conn
            .query_row(
                "SELECT status FROM operation WHERE id = (SELECT MAX(id) FROM operation)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(op, "done");
    }

    #[test]
    fn returning_never_overwrites_something_that_reappeared_at_the_original_path() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, source, held) = held_entry(&conn, dir.path(), b"original bytes");

        // The user (or another tool) put something back there meanwhile.
        std::fs::write(&source, b"SOMETHING ELSE ENTIRELY").unwrap();

        let outcome = copy_back_keeping_held(&conn, entry_id).unwrap();
        assert_eq!(
            outcome,
            CopyBackOutcome::OriginalOccupied {
                original_path: source.to_string_lossy().to_string()
            }
        );

        // Their file is untouched and the held copy is still there to restore by hand.
        assert_eq!(
            std::fs::read(&source).unwrap(),
            b"SOMETHING ELSE ENTIRELY".to_vec()
        );
        assert_eq!(std::fs::read(&held).unwrap(), b"original bytes".to_vec());
        let status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "quarantined");
    }

    #[test]
    fn a_return_that_cannot_run_leaves_the_held_copy_exactly_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _source, held) = held_entry(&conn, dir.path(), b"unharmed");
        let before = std::fs::read(&held).unwrap();

        // Corrupt the journal's idea of where the held copy is. The bind must fail
        // before anything is written, and must not touch the payload.
        conn.execute(
            "UPDATE quarantine_entry SET quarantine_path = ?2 WHERE id = ?1",
            params![
                entry_id,
                dir.path()
                    .join("nowhere")
                    .join("gone.bin")
                    .to_string_lossy()
            ],
        )
        .unwrap();

        assert!(copy_back_keeping_held(&conn, entry_id).is_err());
        assert_eq!(
            std::fs::read(&held).unwrap(),
            before,
            "the payload must be untouched"
        );
    }

    #[test]
    fn a_return_refuses_an_entry_that_is_no_longer_held() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _source, _held) = held_entry(&conn, dir.path(), b"already gone");
        conn.execute(
            "UPDATE quarantine_entry SET status = 'restored' WHERE id = ?1",
            [entry_id],
        )
        .unwrap();

        assert!(matches!(
            copy_back_keeping_held(&conn, entry_id),
            Err(RestoreError::NotRestorable(_, _))
        ));
    }
    use super::*;
    use crate::{quarantine, QuarantineItem, QuarantineRequest};
    use std::fs;

    fn journaled_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        conn
    }

    fn quarantine_one(conn: &Connection, dir: &Path) -> (i64, PathBuf) {
        quarantine_named(conn, dir, "output/render.bin", false)
    }

    fn quarantine_named(
        conn: &Connection,
        dir: &Path,
        relative: &str,
        include_protected: bool,
    ) -> (i64, PathBuf) {
        let source = dir.join("project").join(relative);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"render payload").unwrap();
        let mut reviewed = BoundFile::open_read(&source).unwrap();
        let expected_source_stamp = reviewed.stamp().clone();
        let backup_hash = reviewed.hash().unwrap();
        drop(reviewed);
        quarantine(
            conn,
            QuarantineRequest {
                quarantine_root: &dir.join("quarantine"),
                items: vec![QuarantineItem {
                    source: source.clone(),
                    relative: relative.to_string(),
                    expected_source_stamp,
                    backup_hash,
                }],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: None,
                include_protected,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();
        let entry_id: i64 = conn
            .query_row(
                "SELECT id FROM quarantine_entry ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (entry_id, source)
    }

    #[test]
    fn post_move_validation_failure_records_the_physical_restore() {
        let conn = journaled_conn();
        conn.execute(
            "INSERT INTO operation(kind, status, plan_json, created_at)
             VALUES('restore', 'verifying', '{}', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let operation_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO operation_item(operation_id, action, from_path, to_path, status)
             VALUES(?1, 'move', 'held.bin', 'restored.bin', 'pending')",
            [operation_id],
        )
        .unwrap();
        let item_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO quarantine_entry(operation_id, original_path, quarantine_path, status, manifest_json)
             VALUES(?1, 'restored.bin', 'held.bin', 'quarantined', '{}')",
            [operation_id],
        )
        .unwrap();
        let entry_id = conn.last_insert_rowid();

        mark_restore_validation_failure_complete(
            &conn,
            operation_id,
            item_id,
            entry_id,
            17,
            Some("changed-after-move"),
            "post-move validation failed",
        )
        .unwrap();

        let operation: (String, Option<String>) = conn
            .query_row(
                "SELECT status, error FROM operation WHERE id = ?1",
                [operation_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let item: (String, i64, Option<String>) = conn
            .query_row(
                "SELECT status, bytes, checksum_after FROM operation_item WHERE id = ?1",
                [item_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        let entry_status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();

        assert_eq!(operation.0, "failed");
        assert_eq!(operation.1.as_deref(), Some("post-move validation failed"));
        assert_eq!(
            item,
            (
                "done".to_string(),
                17,
                Some("changed-after-move".to_string())
            )
        );
        assert_eq!(entry_status, "restored");
    }

    #[test]
    fn restore_entry_origin_plan_json_reads_the_held_entry_plan() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _original) = quarantine_one(&conn, dir.path());
        assert_eq!(
            restore_entry_origin_plan_json(&conn, entry_id)
                .unwrap()
                .as_deref(),
            Some("{}")
        );
        assert!(restore_entry_origin_plan_json(&conn, entry_id + 1)
            .unwrap()
            .is_none());
    }

    #[test]
    fn restore_moves_back_and_marks_restored() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, original) = quarantine_one(&conn, dir.path());
        assert!(!original.exists()); // quarantined away

        let outcome = restore_entry(&conn, entry_id).unwrap();
        assert_eq!(
            outcome,
            RestoreOutcome::Restored {
                original_path: original.to_string_lossy().to_string(),
                restored_path: original.to_string_lossy().to_string()
            }
        );
        assert!(original.exists());
        assert_eq!(fs::read(&original).unwrap(), b"render payload");

        let status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "restored");
    }

    #[test]
    fn a_file_put_back_but_not_checked_is_settled_by_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, original) = quarantine_one(&conn, dir.path());

        bound_fs::set_test_fault(Some(bound_fs::FaultPoint::AfterRenameBeforeProof));
        let outcome = restore_entry(&conn, entry_id);
        bound_fs::set_test_fault(None);
        let error = outcome.unwrap_err().to_string();
        assert!(error.contains("The file is back at"), "{error}");
        assert_eq!(fs::read(&original).unwrap(), b"render payload");

        let operation = || -> (String, Option<String>) {
            conn.query_row(
                "SELECT status, error FROM operation WHERE kind = 'restore' ORDER BY id DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(operation().0, "verifying");
        crate::recover::recover_interrupted(&conn).unwrap();
        // It has been checked now, so nothing says any more that it couldn't be.
        assert_eq!(operation(), ("done".to_string(), None));
        assert_eq!(fs::read(&original).unwrap(), b"render payload");
        let entry: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(entry, "restored");
    }

    #[test]
    fn restore_records_verified_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _original) = quarantine_one(&conn, dir.path());

        restore_entry(&conn, entry_id).unwrap();

        let (status, checksum_before, checksum_after, bytes): (
            String,
            Option<String>,
            Option<String>,
            i64,
        ) = conn
            .query_row(
                "SELECT status, checksum_before, checksum_after, COALESCE(bytes, 0)
                 FROM operation_item
                 WHERE action IN ('move', 'copy_delete')
                 ORDER BY id DESC
                 LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();

        assert_eq!(status, "done");
        assert_eq!(checksum_before, checksum_after);
        assert!(checksum_before.unwrap().len() >= 64);
        assert!(bytes > 0);
    }

    #[test]
    fn restore_proves_the_held_copy_before_creating_an_operation() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _original) = quarantine_one(&conn, dir.path());
        let held: String = conn
            .query_row(
                "SELECT quarantine_path FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        fs::write(&held, b"changed after quarantine proof").unwrap();

        let error = restore_entry(&conn, entry_id).unwrap_err();
        assert!(matches!(error, RestoreError::Io(_)));
        let restore_operations: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM operation WHERE kind = 'restore'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(restore_operations, 0);
        assert_eq!(fs::read(held).unwrap(), b"changed after quarantine proof");
    }

    #[test]
    fn restore_operation_and_pending_item_are_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _original) = quarantine_one(&conn, dir.path());
        let held: String = conn
            .query_row(
                "SELECT quarantine_path FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        conn.execute_batch(
            "CREATE TRIGGER reject_restore_item
             BEFORE INSERT ON operation_item
             WHEN NEW.action = 'restore_bound'
             BEGIN
                 SELECT RAISE(ABORT, 'deterministic restore item failure');
             END;",
        )
        .unwrap();

        let error = restore_entry(&conn, entry_id).unwrap_err();
        assert!(matches!(error, RestoreError::Sqlite(_)));
        let restore_operations: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM operation WHERE kind = 'restore'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(restore_operations, 0);
        assert_eq!(fs::read(held).unwrap(), b"render payload");
    }

    #[test]
    fn restore_destination_raced_after_held_bind_never_overwrites() {
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, original) = quarantine_one(&conn, dir.path());
        let held: String = conn
            .query_row(
                "SELECT quarantine_path FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        let raced = original.clone();
        crate::bound_fs::set_test_hook(Some(Arc::new(move |point, _path| {
            if point == crate::bound_fs::RacePoint::AfterSourceBoundAndHashed {
                let _ = fs::create_dir_all(raced.parent().unwrap());
                fs::write(&raced, b"occupant").unwrap();
            }
        })));
        let outcome = restore_entry(&conn, entry_id);
        crate::bound_fs::set_test_hook(None);
        let outcome = outcome.unwrap();
        assert!(matches!(outcome, RestoreOutcome::Conflict { .. }));
        assert_eq!(fs::read(&original).unwrap(), b"occupant");
        assert_eq!(fs::read(&held).unwrap(), b"render payload");
        let status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "quarantined");
    }

    #[test]
    fn restore_never_overwrites_an_occupied_original() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, original) = quarantine_one(&conn, dir.path());

        // Something now occupies the original path.
        fs::write(&original, b"newer content").unwrap();

        let outcome = restore_entry(&conn, entry_id).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Conflict { .. }));
        // Original untouched; entry still quarantined.
        assert_eq!(fs::read(&original).unwrap(), b"newer content");
        let status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "quarantined");
    }

    #[test]
    fn restore_returns_protected_entry_to_its_original_path() {
        // A secret quarantined under the include_protected opt-in must be
        // restorable to the exact place it came from — otherwise the only
        // action offered on it would be final removal.
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, original) = quarantine_named(&conn, dir.path(), "credentials.json", true);
        assert!(!original.exists());

        let outcome = restore_entry(&conn, entry_id).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
        assert_eq!(fs::read(&original).unwrap(), b"render payload");
    }

    #[test]
    fn restore_to_folder_allows_sensitive_file_name_in_neutral_root() {
        // The entry's own name (credentials.json) is exactly what is being
        // restored; only the chosen root is screened for sensitivity.
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _original) = quarantine_named(&conn, dir.path(), "credentials.json", true);
        let restore_root = dir.path().join("elsewhere");

        let outcome = restore_entry_to_folder(&conn, entry_id, &restore_root).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
        assert!(restore_root.join("credentials.json").exists());
    }

    #[test]
    fn restore_to_folder_still_refuses_protected_root() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, _original) = quarantine_one(&conn, dir.path());
        let protected_root = dir.path().join(".ssh");

        let error = restore_entry_to_folder(&conn, entry_id, &protected_root).unwrap_err();
        assert!(matches!(error, RestoreError::ProtectedDestination(_)));
        // Entry untouched — still restorable elsewhere.
        let status: String = conn
            .query_row(
                "SELECT status FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "quarantined");
    }

    #[test]
    fn restore_to_folder_preserves_safe_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let (entry_id, original) = quarantine_one(&conn, dir.path());
        let restore_root = dir.path().join("elsewhere");

        let outcome = restore_entry_to_folder(&conn, entry_id, &restore_root).unwrap();
        let restored = restore_root.join("output").join("render.bin");

        assert_eq!(
            outcome,
            RestoreOutcome::Restored {
                original_path: original.to_string_lossy().to_string(),
                restored_path: restored.to_string_lossy().to_string()
            }
        );
        assert!(!original.exists());
        assert_eq!(fs::read(restored).unwrap(), b"render payload");
    }

    /// The operation predicate of hangar-api's `ensure_no_pending_recovery`:
    /// while any operation is in one of these states, every backup, move,
    /// restore and permanent delete is refused.
    fn nothing_blocks(conn: &Connection) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM operation
             WHERE status IN ('executing', 'backup_running', 'verifying')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
            == 0
    }

    fn return_operation(conn: &Connection) -> (i64, String, String, Option<String>) {
        conn.query_row(
            "SELECT o.id, o.status, i.status, o.error
             FROM operation o JOIN operation_item i ON i.operation_id = o.id
             WHERE i.action = 'return_copy'
             ORDER BY o.id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
    }

    /// Interrupt a return copy after its file is written, at the write that
    /// closes the operation: the state a crash or a failed journal write there
    /// leaves.
    fn interrupted_return(dir: &Path, body: &[u8]) -> (Connection, i64, PathBuf, PathBuf) {
        let conn = journaled_conn();
        let (entry_id, source, held) = held_entry(&conn, dir, body);
        conn.execute_batch(
            "CREATE TEMP TRIGGER interrupt_return_close
             BEFORE UPDATE OF status ON operation
             WHEN OLD.kind = 'restore' AND NEW.status IN ('done', 'failed')
             BEGIN
                 SELECT RAISE(ABORT, 'injected interruption while closing the return');
             END;",
        )
        .unwrap();
        let error = copy_back_keeping_held(&conn, entry_id).unwrap_err();
        assert!(matches!(error, RestoreError::Sqlite(_)), "{error}");
        conn.execute_batch("DROP TRIGGER interrupt_return_close;")
            .unwrap();
        (conn, entry_id, source, held)
    }

    fn entry_status(conn: &Connection, entry_id: i64) -> String {
        conn.query_row(
            "SELECT status FROM quarantine_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// An interrupted return copy (the return of a stopped move) stayed
    /// `executing` forever: startup recovery looked for a restore's
    /// `restore_entry`, found none, and left it there, so every later backup,
    /// move, restore and permanent delete was refused. Its close is now one
    /// transaction, and recovery settles it from what is on disk without ever
    /// touching the held copy or its entry.
    #[test]
    fn an_interrupted_return_copy_settles_from_disk_and_never_blocks() {
        // The file was written; only the close was lost.
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"returned bytes");
        let (op_id, op_status, item_status, _) = return_operation(&conn);
        // One transaction: the item never closes without its operation.
        assert_eq!(
            (op_status.as_str(), item_status.as_str()),
            ("executing", "pending")
        );
        assert!(!nothing_blocks(&conn), "fixture: the interruption blocks");
        assert_eq!(fs::read(&source).unwrap(), b"returned bytes");

        crate::recover_interrupted(&conn).unwrap();
        let (same_op, op_status, item_status, error) = return_operation(&conn);
        assert_eq!(same_op, op_id);
        assert_eq!((op_status.as_str(), item_status.as_str()), ("done", "done"));
        assert_eq!(error, None);
        assert!(nothing_blocks(&conn));
        assert_eq!(
            fs::read(&held).unwrap(),
            b"returned bytes",
            "held copy kept"
        );
        assert_eq!(entry_status(&conn, entry_id), "quarantined");
        // Settled once: a second pass changes nothing.
        crate::recover_interrupted(&conn).unwrap();
        assert_eq!(return_operation(&conn).1, "done");

        // Nothing at the destination: nothing was written. Terminal, nothing
        // rolled back.
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"never written");
        fs::remove_file(&source).unwrap();
        crate::recover_interrupted(&conn).unwrap();
        let (_, op_status, item_status, error) = return_operation(&conn);
        assert_eq!(
            (op_status.as_str(), item_status.as_str()),
            ("failed", "failed")
        );
        assert_eq!(
            error.as_deref(),
            Some(crate::recover::RETURN_COPY_NOT_WRITTEN)
        );
        assert!(nothing_blocks(&conn));
        assert!(!source.exists(), "recovery writes nothing");
        assert_eq!(fs::read(&held).unwrap(), b"never written");
        assert_eq!(entry_status(&conn, entry_id), "quarantined");

        // Something else at the destination: left alone, visible, not blocking.
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"held bytes");
        fs::write(&source, b"someone else's file").unwrap();
        crate::recover_interrupted(&conn).unwrap();
        let (_, op_status, item_status, error) = return_operation(&conn);
        assert_eq!(
            (op_status.as_str(), item_status.as_str()),
            ("failed", "failed")
        );
        assert_eq!(error.as_deref(), Some(crate::recover::RETURN_COPY_MISMATCH));
        assert!(nothing_blocks(&conn));
        assert_eq!(fs::read(&source).unwrap(), b"someone else's file");
        assert_eq!(fs::read(&held).unwrap(), b"held bytes");
        assert_eq!(entry_status(&conn, entry_id), "quarantined");

        // The held copy is gone, so the file at the destination can't be
        // proved: that case says so instead of claiming something else is
        // there and the held copy is unchanged. Still terminal, nothing
        // written or removed.
        let dir = tempfile::tempdir().unwrap();
        let (conn, _entry_id, source, held) = interrupted_return(dir.path(), b"returned bytes");
        fs::remove_file(&held).unwrap();
        crate::recover_interrupted(&conn).unwrap();
        let (_, op_status, item_status, error) = return_operation(&conn);
        assert_eq!(
            (op_status.as_str(), item_status.as_str()),
            ("failed", "failed")
        );
        assert_eq!(
            error.as_deref(),
            Some(crate::recover::RETURN_COPY_HELD_GONE)
        );
        assert!(nothing_blocks(&conn));
        assert_eq!(
            fs::read(&source).unwrap(),
            b"returned bytes",
            "left as it is"
        );
        assert!(!held.exists());
    }

    /// The folder read each restore makes is one point read per folder level
    /// through the partial `remove_dir` path index, not a scan of every item
    /// of every move, however large the journal is.
    #[test]
    fn the_recorded_folder_read_uses_the_folder_path_index() {
        let conn = journaled_conn();
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT from_path, operation_id, status, directory_metadata FROM operation_item
                 WHERE action = 'remove_dir' AND from_path = ?1
                 ORDER BY id DESC LIMIT 1",
            )
            .unwrap()
            .query_map(["C:\\p"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("idx_opitem_remove_dir_path")),
            "{plan:?}"
        );
        // Idempotent on an existing journal.
        crate::ensure_journal_schema(&conn).unwrap();
    }

    /// An interruption after the return copy's bytes were written but before
    /// it was given the held file's download mark, permissions and attributes
    /// left a file whose bytes match. Recovery marked it `done`, so the
    /// unfinished copy (no mark, the folder's inherited permissions) passed as
    /// the returned file. It is now proved against the held file and, when any
    /// of it differs, settled as a mismatch: terminal, not blocking, both
    /// files left exactly as they are.
    #[cfg(windows)]
    #[test]
    fn an_interrupted_return_copy_with_matching_bytes_but_unfinished_metadata_is_not_done() {
        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        let assert_mismatch = |conn: &Connection, entry_id: i64, source: &Path, held: &Path| {
            crate::recover_interrupted(conn).unwrap();
            let (_, op_status, item_status, error) = return_operation(conn);
            assert_eq!(
                (op_status.as_str(), item_status.as_str()),
                ("failed", "failed")
            );
            assert_eq!(error.as_deref(), Some(crate::recover::RETURN_COPY_MISMATCH));
            assert!(nothing_blocks(conn));
            assert_eq!(fs::read(source).unwrap(), b"returned bytes");
            assert_eq!(fs::read(held).unwrap(), b"returned bytes");
            assert_eq!(entry_status(conn, entry_id), "quarantined");
        };

        // The held file has a download mark the destination never got (the
        // crash came before the mark was written).
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"returned bytes");
        fs::write(format!("{}:Zone.Identifier", held.display()), mark).unwrap();
        assert_mismatch(&conn, entry_id, &source, &held);
        assert!(
            fs::read(format!("{}:Zone.Identifier", source.display())).is_err(),
            "recovery wrote no mark"
        );
        assert_eq!(
            fs::read(format!("{}:Zone.Identifier", held.display())).unwrap(),
            mark,
            "the held mark is untouched"
        );

        // A destination with a stream the held file doesn't have.
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"returned bytes");
        fs::write(format!("{}:Zone.Identifier", source.display()), mark).unwrap();
        assert_mismatch(&conn, entry_id, &source, &held);

        // The destination's permissions are not the held file's.
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"returned bytes");
        set_dacl(&source, "D:P(A;;FA;;;WD)");
        assert_mismatch(&conn, entry_id, &source, &held);
        assert_eq!(dacl_of(&source), "D:P(A;;FA;;;WD)", "left as it is");

        // The attributes were not given back yet.
        let dir = tempfile::tempdir().unwrap();
        let (conn, entry_id, source, held) = interrupted_return(dir.path(), b"returned bytes");
        hide(&held);
        assert_mismatch(&conn, entry_id, &source, &held);
        assert_eq!(attributes_of(&source) & 0x2, 0, "recovery set no attribute");
    }

    #[cfg(windows)]
    fn open_for_security(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        const FILE_SHARE_ALL: u32 = 0x0000_0007;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        fs::OpenOptions::new()
            .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .unwrap()
    }

    #[cfg(windows)]
    fn dacl_of(path: &Path) -> String {
        hangar_fs::capture_windows_dacl_sddl(&open_for_security(path))
            .unwrap()
            .unwrap()
    }

    #[cfg(windows)]
    fn set_dacl(path: &Path, sddl: &str) {
        hangar_fs::apply_windows_dacl_sddl(&open_for_security(path), sddl).unwrap();
    }

    /// The SID (or alias) that owns what this test process creates: the user,
    /// or Administrators when the tests run elevated.
    #[cfg(windows)]
    fn owner_of(path: &Path) -> String {
        crate::object_security::capture_security(&open_for_security(path))
            .owner
            .unwrap()
            .trim_start_matches("O:")
            .to_string()
    }

    #[cfg(windows)]
    fn attributes_of(path: &Path) -> u32 {
        use std::os::windows::fs::MetadataExt;
        fs::symlink_metadata(path).unwrap().file_attributes()
    }

    #[cfg(windows)]
    fn hide(path: &Path) {
        use windows_sys::Win32::Storage::FileSystem::SetFileAttributesW;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
        let wide = crate::bound_fs::wide_path(path);
        let attributes = (attributes_of(path) & !FILE_ATTRIBUTE_DIRECTORY) | FILE_ATTRIBUTE_HIDDEN;
        // SAFETY: `wide` is a NUL-terminated path.
        assert_ne!(
            unsafe { SetFileAttributesW(wide.as_ptr(), attributes) },
            0,
            "{}",
            std::io::Error::last_os_error()
        );
        assert_ne!(
            attributes_of(path) & FILE_ATTRIBUTE_HIDDEN,
            0,
            "fixture: hidden"
        );
    }

    /// Make an empty folder case-sensitive, as `fsutil` does. Some PCs can't
    /// (the feature isn't installed); the case part of a test is then skipped.
    #[cfg(windows)]
    fn try_case_sensitive(path: &Path) -> bool {
        std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(path)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(windows)]
    fn case_sensitive(path: &Path) -> Option<bool> {
        crate::object_security::read_case_sensitive(&open_for_security(path))
    }

    /// A project folder whose parent lets everyone in, while the project
    /// folder itself is the owner's alone (protected), hidden, and holds a
    /// case-sensitive subfolder (when this PC can make one). Returns the
    /// project folder, its subfolder and the file in it.
    #[cfg(windows)]
    fn guarded_project(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let open = root.join("open");
        fs::create_dir(&open).unwrap();
        set_dacl(&open, "D:P(A;OICI;FA;;;WD)");
        let project = open.join("project");
        fs::create_dir(&project).unwrap();
        let owner = owner_of(&project);
        set_dacl(&project, &format!("D:PAI(A;OICI;FA;;;{owner})"));
        hide(&project);
        let sub = project.join("sub");
        fs::create_dir(&sub).unwrap();
        let file = sub.join("render.bin");
        (project, sub, file)
    }

    #[cfg(windows)]
    fn move_project(conn: &Connection, root: &Path, project: &Path, file: &Path) -> i64 {
        let (expected_source_stamp, backup_hash) =
            crate::inspect_local_mutation_file_allowing_download_mark(file).unwrap();
        let result = quarantine(
            conn,
            QuarantineRequest {
                quarantine_root: &root.join("holding"),
                items: vec![QuarantineItem {
                    source: file.to_path_buf(),
                    relative: "sub/render.bin".to_string(),
                    expected_source_stamp,
                    backup_hash,
                }],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: Some(project.to_path_buf()),
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            (result.moved, result.failed, result.removed_dirs),
            (1, 0, 2),
            "{:?}",
            result.entries
        );
        assert!(!project.exists(), "the move removed the emptied folders");
        conn.query_row(
            "SELECT id FROM quarantine_entry WHERE operation_id = ?1",
            [result.operation_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// A restore that recreated the folders a move had removed with plain
    /// CreateDirectoryW would give them their parent's permissions: an
    /// owner-only, protected project folder under an Everyone-full-control
    /// parent would come back open to Everyone, and a case-sensitive folder
    /// case-insensitive. The move records each folder before
    /// removing it and the restore recreates it as recorded.
    #[cfg(windows)]
    #[test]
    fn a_restored_folder_gets_back_its_permissions_case_setting_and_attributes() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, file) = guarded_project(dir.path());
        let case_flag = try_case_sensitive(&sub);
        fs::write(&file, b"guarded payload").unwrap();
        let project_dacl = dacl_of(&project);
        let sub_dacl = dacl_of(&sub);
        assert!(project_dacl.starts_with("D:P"), "{project_dacl}");
        assert!(!project_dacl.contains(";WD)"), "{project_dacl}");

        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let recorded: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM operation_item
                 WHERE action = 'remove_dir' AND status = 'done'
                   AND directory_metadata IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recorded, 2, "both removed folders were recorded first");

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"guarded payload");
        assert_eq!(
            dacl_of(&project),
            project_dacl,
            "owner-only and protected again"
        );
        assert_eq!(dacl_of(&sub), sub_dacl);
        assert_ne!(attributes_of(&project) & 0x2, 0, "hidden again");
        if case_flag {
            assert_eq!(case_sensitive(&sub), Some(true), "case-sensitive again");
        } else {
            eprintln!("case part skipped: this PC cannot make a case-sensitive test folder");
        }
    }

    /// The copy of an owner-only, protected folder in the recovery folder must
    /// not be created plainly: it would take the recovery folder's
    /// permissions, and while it was in Recovery
    /// anyone could list it. A move creates the copy of a private
    /// folder with that folder's own descriptor; an ordinary folder above it
    /// still takes what the recovery folder gives it, as before. Restore then
    /// puts the file back into the same private folder.
    #[cfg(windows)]
    #[test]
    fn a_private_folder_stays_private_while_in_the_recovery_folder() {
        let dir = tempfile::tempdir().unwrap();
        let open = dir.path().join("open");
        fs::create_dir(&open).unwrap();
        set_dacl(&open, "D:P(A;OICI;FA;;;WD)");
        let project = open.join("project");
        let owner_only = project.join("owneronly");
        fs::create_dir_all(&owner_only).unwrap();
        let owner = owner_of(&owner_only);
        set_dacl(&owner_only, &format!("D:PAI(A;OICI;FA;;;{owner})"));
        let source_dacl = dacl_of(&owner_only);
        assert!(source_dacl.starts_with("D:P"), "{source_dacl}");
        assert!(!source_dacl.contains(";WD)"), "{source_dacl}");
        let file = owner_only.join("payload.bin");
        fs::write(&file, b"owner-only payload").unwrap();
        // A second file in the same folder, and one in a subfolder that takes
        // its permissions from the private folder.
        let second = owner_only.join("second.bin");
        fs::write(&second, b"second").unwrap();
        let deeper = owner_only.join("deeper");
        fs::create_dir(&deeper).unwrap();
        let deep_file = deeper.join("deep.bin");
        fs::write(&deep_file, b"deep").unwrap();
        // The recovery folder lets everyone in.
        let shared = dir.path().join("shared");
        fs::create_dir(&shared).unwrap();
        set_dacl(&shared, "D:P(A;OICI;FA;;;WD)");
        let holding = shared.join("holding");

        let item = |source: &Path, relative: &str| {
            let (expected_source_stamp, backup_hash) =
                crate::inspect_local_mutation_file_allowing_download_mark(source).unwrap();
            QuarantineItem {
                source: source.to_path_buf(),
                relative: relative.to_string(),
                expected_source_stamp,
                backup_hash,
            }
        };
        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &holding,
                items: vec![
                    item(&file, "project/owneronly/payload.bin"),
                    item(&second, "project/owneronly/second.bin"),
                    item(&deep_file, "project/owneronly/deeper/deep.bin"),
                ],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: None,
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            (result.moved, result.failed),
            (3, 0),
            "{:?}",
            result.entries
        );
        let operation_folder = holding.join(format!("op-{}", result.operation_id));
        let held_private = operation_folder.join("project").join("owneronly");
        assert!(held_private.join("payload.bin").is_file());
        assert!(held_private.join("second.bin").is_file());
        assert_eq!(
            dacl_of(&held_private),
            source_dacl,
            "the private folder's copy in Recovery is exactly as private"
        );
        // Its subfolder takes its permissions from the private folder, as at
        // the source: nobody else gets in there either.
        let held_deeper = dacl_of(&held_private.join("deeper"));
        assert!(!held_deeper.contains(";WD)"), "{held_deeper}");
        assert!(held_private.join("deeper").join("deep.bin").is_file());
        // An ordinary folder is created as before: it takes what the
        // recovery folder gives it.
        let held_project = dacl_of(&operation_folder.join("project"));
        assert!(held_project.contains(";WD)"), "{held_project}");
        assert!(dacl_of(&operation_folder).contains(";WD)"));

        let entry_ids: Vec<i64> = conn
            .prepare("SELECT id FROM quarantine_entry WHERE operation_id = ?1")
            .unwrap()
            .query_map([result.operation_id], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(entry_ids.len(), 3);
        for entry_id in entry_ids {
            assert!(matches!(
                restore_entry(&conn, entry_id).unwrap(),
                RestoreOutcome::Restored { .. }
            ));
        }
        assert_eq!(fs::read(&file).unwrap(), b"owner-only payload");
        assert_eq!(fs::read(&deep_file).unwrap(), b"deep");
        assert_eq!(
            dacl_of(&owner_only),
            source_dacl,
            "the source folder is untouched"
        );
    }

    /// If a folder whose own permissions deny its owner adding children (a
    /// Cygwin `chmod 555` deny entry) were recorded and recreated exactly,
    /// the restore couldn't recreate the subfolder in it and would fail,
    /// where recreating it inheriting succeeds. Such a folder is
    /// not recorded: it is recreated plainly, and the folders inside it
    /// that can be recorded still come back as they were.
    #[cfg(windows)]
    #[test]
    fn a_folder_its_owner_cannot_add_to_is_restored_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let open = dir.path().join("open");
        fs::create_dir(&open).unwrap();
        set_dacl(&open, "D:P(A;OICI;FA;;;WD)");
        let project = open.join("project");
        let sub = project.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let file = sub.join("render.bin");
        fs::write(&file, b"read-only tree").unwrap();
        let owner = owner_of(&project);
        let deny_add = format!("D:P(D;;0x6;;;{owner})(A;OICI;FA;;;{owner})");
        set_dacl(&project, &deny_add);
        // Windows writes 0x6 on a folder as DCLC.
        assert!(dacl_of(&project).starts_with("D:P(D;;DCLC;;;"), "fixture");
        let sub_dacl = dacl_of(&sub);

        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let records: Vec<(String, String)> = {
            let mut statement = conn
                .prepare(
                    "SELECT from_path, directory_metadata FROM operation_item
                     WHERE action = 'remove_dir' AND status = 'done'",
                )
                .unwrap();
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let recorded = crate::bound_fs::RecordedDirectories::from_journal(records);
        assert!(
            recorded.get(&project).is_none(),
            "the deny-add folder is not recorded"
        );
        assert!(recorded.get(&sub).is_some(), "its subfolder still is");

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"read-only tree");
        let restored = dacl_of(&project);
        assert!(
            restored.contains(";WD)"),
            "inherited, as before: {restored}"
        );
        assert!(!restored.contains("(D;"), "{restored}");
        assert_eq!(dacl_of(&sub), sub_dacl, "the subfolder as it was");
        assert!(nothing_blocks(&conn));
    }

    /// Rows written before folders were recorded keep working exactly as
    /// before: the folder comes back with what its parent gives it.
    #[cfg(windows)]
    #[test]
    fn a_folder_removed_before_recording_existed_is_recreated_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"older move").unwrap();
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        conn.execute(
            "UPDATE operation_item SET directory_metadata = NULL WHERE action = 'remove_dir'",
            [],
        )
        .unwrap();

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"older move");
        assert!(
            dacl_of(&project).contains(";WD)"),
            "inherited from the parent"
        );
    }

    /// The error (warning) the latest restore operation finished with.
    #[cfg(windows)]
    fn last_restore(conn: &Connection) -> (String, Option<String>) {
        conn.query_row(
            "SELECT status, error FROM operation WHERE kind = 'restore' ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    /// Clears an injected fault even when the test fails.
    #[cfg(windows)]
    struct FaultReset;

    #[cfg(windows)]
    impl Drop for FaultReset {
        fn drop(&mut self) {
            crate::bound_fs::set_test_fault(None);
        }
    }

    #[cfg(windows)]
    fn inject(fault: crate::bound_fs::FaultPoint) -> FaultReset {
        crate::bound_fs::set_test_fault(Some(fault));
        FaultReset
    }

    /// Give the record of the removed folder at `folder` the security
    /// `owner`/`dacl`, as a record written by another build, or one that
    /// stopped working after it was written, would hold.
    #[cfg(windows)]
    fn craft_record(conn: &Connection, folder: &Path, owner: &str, dacl: &str) {
        let json = serde_json::json!({
            "version": 1,
            "security": {
                "owner": format!("O:{owner}"),
                "group": format!("G:{owner}"),
                "dacl": dacl,
            },
        })
        .to_string();
        let changed = conn
            .execute(
                "UPDATE operation_item SET directory_metadata = ?2
                 WHERE action = 'remove_dir' AND from_path = ?1",
                params![folder.to_string_lossy().to_string(), json],
            )
            .unwrap();
        assert_eq!(changed, 1, "fixture: one record of {}", folder.display());
    }

    #[cfg(windows)]
    fn held_path(conn: &Connection, entry_id: i64) -> String {
        conn.query_row(
            "SELECT quarantine_path FROM quarantine_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// A record Windows can't use (here: a permission list it can't read,
    /// with no owner) must not fail the restore where one without records
    /// succeeds. The record is checked before use and not applied: the
    /// folder is created as before, inheriting, and the restore says so.
    #[cfg(windows)]
    #[test]
    fn a_folder_record_windows_cannot_use_is_restored_as_before_with_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"kept safe").unwrap();
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let held = held_path(&conn, entry_id);
        conn.execute(
            "UPDATE operation_item
             SET directory_metadata = '{\"version\":1,\"security\":{\"dacl\":\"D:(A;;ZZ;;;nobody)\"}}'
             WHERE action = 'remove_dir'",
            [],
        )
        .unwrap();

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"kept safe");
        assert!(!Path::new(&held).exists());
        assert!(dacl_of(&project).contains(";WD)"), "inherited, as before");
        let (status, warning) = last_restore(&conn);
        assert_eq!(status, "done");
        let warning = warning.expect("a visible warning");
        assert!(
            warning.contains("couldn't recreate a folder above it"),
            "{warning}"
        );
        assert_eq!(entry_status(&conn, entry_id), "restored");
        assert!(nothing_blocks(&conn));
    }

    /// (a) A record that denies this user adding children (one written by
    /// an earlier build, which checked only the elevated token, or one whose
    /// group membership changed since) would make the restore create a folder it
    /// couldn't fill: the next step would fail, the empty folder would stay, and
    /// every retry would hit AlreadyExists. Checked again before use, it is not
    /// applied: plain create, a warning, and nothing left behind.
    #[cfg(windows)]
    #[test]
    fn a_record_that_no_longer_lets_this_user_add_children_is_not_applied() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, file) = guarded_project(dir.path());
        fs::write(&file, b"deny add").unwrap();
        let owner = owner_of(&project);
        let sub_dacl = dacl_of(&sub);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        craft_record(
            &conn,
            &project,
            &owner,
            &format!("D:P(D;;0x6;;;{owner})(A;OICI;FA;;;{owner})"),
        );

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"deny add");
        let restored = dacl_of(&project);
        assert!(restored.contains(";WD)"), "inherited: {restored}");
        assert!(!restored.contains("(D;"), "{restored}");
        assert_eq!(dacl_of(&sub), sub_dacl, "the usable record still applied");
        let warning = last_restore(&conn).1.expect("a visible warning");
        assert!(
            warning.contains(&project.display().to_string()),
            "{warning}"
        );
        assert!(nothing_blocks(&conn));
    }

    /// (a) The same record when it passed the check and only failed once
    /// applied (the check is skipped here to stand in for that): the folder
    /// it created is removed again through a handle proved to be it, and the
    /// restore runs once more with plain folders. Before, the empty folder
    /// stayed and every later restore failed with AlreadyExists.
    #[cfg(windows)]
    #[test]
    fn a_record_that_fails_once_applied_is_undone_and_the_restore_retried_plainly() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"undone").unwrap();
        let owner = owner_of(&project);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        craft_record(
            &conn,
            &project,
            &owner,
            &format!("D:P(D;;0x6;;;{owner})(A;OICI;FA;;;{owner})"),
        );

        let outcome = {
            let _fault = inject(crate::bound_fs::FaultPoint::RecordRecheckSkipped);
            restore_entry(&conn, entry_id)
        };
        assert!(matches!(outcome.unwrap(), RestoreOutcome::Restored { .. }));
        assert_eq!(fs::read(&file).unwrap(), b"undone");
        let restored = dacl_of(&project);
        assert!(
            restored.contains(";WD)") && !restored.contains("(D;"),
            "the recorded folder was removed and made again plainly: {restored}"
        );
        let warning = last_restore(&conn).1.expect("a visible warning");
        assert!(
            warning.contains("couldn't recreate a folder above it"),
            "{warning}"
        );
        assert_eq!(entry_status(&conn, entry_id), "restored");
        assert!(nothing_blocks(&conn));
    }

    /// A record whose list doesn't give this user DELETE (under a parent that
    /// doesn't give delete-child) is not applied: a folder made from it could
    /// only be removed after a failure by replacing its permissions first,
    /// and if that removal then failed the folder would stay locked down with
    /// its recorded permissions gone. The folder is created plainly
    /// and no folder's permissions are ever replaced. Here the
    /// attempt still fails after the (usable) record of `sub` was applied:
    /// `sub` is removed again through its own handle and the retry is plain.
    #[cfg(windows)]
    #[test]
    fn a_record_that_would_not_let_this_user_remove_the_folder_is_not_applied() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, file) = guarded_project(dir.path());
        fs::write(&file, b"no delete").unwrap();
        let owner = owner_of(&project);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        // Everything a restore needs to fill the folder, but not DELETE.
        let no_delete = format!("D:P(A;;0x1601af;;;{owner})");
        craft_record(&conn, &project, &owner, &no_delete);
        // The parent: everything but delete-child.
        set_dacl(&dir.path().join("open"), "D:P(A;OICI;0x1f01bf;;;WD)");

        let outcome = {
            let _fault = inject(crate::bound_fs::FaultPoint::AfterRecordedChainGuarded);
            restore_entry(&conn, entry_id)
        };
        assert!(matches!(outcome.unwrap(), RestoreOutcome::Restored { .. }));
        assert_eq!(fs::read(&file).unwrap(), b"no delete");
        for folder in [&project, &sub] {
            let restored = dacl_of(folder);
            assert!(restored.contains(";WD)"), "made plainly: {restored}");
            assert!(!restored.contains("0x1601af"), "{restored}");
            assert!(
                !restored.starts_with("D:P"),
                "never given a replacement list: {restored}"
            );
        }
        let warning = last_restore(&conn).1.expect("a visible warning");
        assert!(
            warning.contains(&format!(
                "couldn't recreate a folder above it ({})",
                sub.display()
            )),
            "the applied-then-undone folder is named: {warning}"
        );
        assert!(
            warning.contains(&format!("The record of {} wasn't used", project.display())),
            "the refused record is named: {warning}"
        );
        assert!(nothing_blocks(&conn));
    }

    /// The same record with nothing failing: not applied, a plain folder, and
    /// the warning says why.
    #[cfg(windows)]
    #[test]
    fn a_record_without_delete_is_refused_with_an_accurate_warning() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"refused").unwrap();
        let owner = owner_of(&project);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        craft_record(
            &conn,
            &project,
            &owner,
            &format!("D:P(A;;0x1601af;;;{owner})"),
        );

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"refused");
        let restored = dacl_of(&project);
        assert!(restored.contains(";WD)"), "made plainly: {restored}");
        let warning = last_restore(&conn).1.expect("a visible warning");
        assert!(
            warning.contains(&format!(
                "couldn't recreate a folder above it ({})",
                project.display()
            )) && warning.contains("remove it again"),
            "{warning}"
        );
        assert!(nothing_blocks(&conn));
    }

    /// A plain folder made below a folder recreated from its record takes its
    /// permissions from that record. When those wouldn't let this user remove
    /// it again (no DELETE on it, no delete-child on the recorded folder), it
    /// is removed at once through the handle that created it, the recorded
    /// folder is removed through its own handle, and the restore is made
    /// plainly: no folder is ever given a replacement list.
    #[cfg(windows)]
    #[test]
    fn a_plain_folder_below_a_record_that_could_not_be_removed_is_never_used() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, file) = guarded_project(dir.path());
        fs::write(&file, b"child").unwrap();
        let owner = owner_of(&project);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        // The project: everything a restore needs (DELETE included) but not
        // delete-child; what its children inherit has no DELETE.
        craft_record(
            &conn,
            &project,
            &owner,
            &format!("D:P(A;;0x1701af;;;{owner})(A;OICIIO;0x1601af;;;{owner})"),
        );
        // `sub` has no record, so it is made plainly below the project.
        conn.execute(
            "UPDATE operation_item SET directory_metadata = NULL
             WHERE action = 'remove_dir' AND from_path = ?1",
            [sub.to_string_lossy().to_string()],
        )
        .unwrap();

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"child");
        for folder in [&project, &sub] {
            let restored = dacl_of(folder);
            assert!(restored.contains(";WD)"), "made plainly: {restored}");
            assert!(!restored.contains("0x1601af"), "{restored}");
        }
        let warning = last_restore(&conn).1.expect("a visible warning");
        assert!(
            warning.contains(&format!(
                "couldn't recreate a folder above it ({})",
                project.display()
            )) && warning.contains("wouldn't let Code Hangar remove it again"),
            "{warning}"
        );
        assert!(nothing_blocks(&conn));
    }

    /// (c) "Restore to another folder" never uses a folder record, even when
    /// the chosen folder makes the destination the very path the move removed
    /// folders at: those folders are created as new folders, inheriting.
    #[cfg(windows)]
    #[test]
    fn a_restore_to_another_folder_never_uses_folder_records() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"elsewhere").unwrap();
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);

        // The relative layout is sub/render.bin, so choosing the project
        // folder puts it back at exactly its original path.
        assert!(matches!(
            restore_entry_to_folder(&conn, entry_id, &project).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"elsewhere");
        assert!(
            dacl_of(&project).contains(";WD)"),
            "not the recorded owner-only list"
        );
        assert_eq!(
            attributes_of(&project) & 0x2,
            0,
            "not the recorded hidden flag"
        );
        assert_eq!(last_restore(&conn).1, None, "nothing to warn about");
    }

    /// (e) A folder record from an operation OLDER than the entry's own move
    /// describes an earlier folder at that path (the entry's file was in the
    /// folder when its move ran, so the folder had been made again since):
    /// it is not used, and the folder is created as before.
    #[cfg(windows)]
    #[test]
    fn a_folder_record_older_than_the_entrys_move_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, first) = guarded_project(dir.path());
        fs::write(&first, b"first").unwrap();
        let conn = journaled_conn();
        // The first move removes the folders and records them.
        let first_entry = move_project(&conn, dir.path(), &project, &first);
        // Someone makes the folder again (plainly) and a second file is moved
        // out of it; that move removes nothing.
        fs::create_dir_all(&sub).unwrap();
        let second = sub.join("second.bin");
        fs::write(&second, b"second").unwrap();
        let second_entry = move_one_file(&conn, dir.path(), &second, "sub/second.bin", None);
        // Then the folder is removed by hand.
        fs::remove_dir(&sub).unwrap();
        fs::remove_dir(&project).unwrap();

        assert!(matches!(
            restore_entry(&conn, second_entry).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert!(
            dacl_of(&project).contains(";WD)"),
            "the first move's record of an earlier folder was not used"
        );
        assert_eq!(attributes_of(&project) & 0x2, 0);
        assert_eq!(last_restore(&conn).1, None);
        // The first entry, moved by that operation, still uses it.
        fs::remove_file(&second).unwrap();
        fs::remove_dir(&sub).unwrap();
        fs::remove_dir(&project).unwrap();
        assert!(matches!(
            restore_entry(&conn, first_entry).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert!(!dacl_of(&project).contains(";WD)"), "as recorded");
    }

    /// The return of a stopped move must not create its copy with
    /// FILE_ATTRIBUTE_NORMAL and no security descriptor, nor copy only the
    /// file's contents: an owner-only file would come back with its folder's
    /// Everyone permissions, without its download mark and attributes, and so
    /// would the folder the move had removed. The copy
    /// gets all of them and is checked.
    #[cfg(windows)]
    #[test]
    fn a_return_copy_keeps_the_permissions_download_mark_and_attributes() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"downloaded payload").unwrap();
        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        fs::write(format!("{}:Zone.Identifier", file.display()), mark).unwrap();
        let owner = owner_of(&file);
        set_dacl(&file, &format!("D:P(A;;FA;;;{owner})"));
        hide(&file);
        let file_dacl = dacl_of(&file);
        let project_dacl = dacl_of(&project);
        assert!(!file_dacl.contains(";WD)"), "{file_dacl}");

        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let held: String = conn
            .query_row(
                "SELECT quarantine_path FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();

        assert!(matches!(
            copy_back_keeping_held(&conn, entry_id).unwrap(),
            CopyBackOutcome::ReturnedAndStillHeld { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"downloaded payload");
        assert_eq!(dacl_of(&file), file_dacl, "the file's own permissions");
        assert_eq!(
            fs::read(format!("{}:Zone.Identifier", file.display())).unwrap(),
            mark,
            "the download mark came back"
        );
        assert_ne!(attributes_of(&file) & 0x2, 0, "hidden again");
        assert_eq!(
            dacl_of(&project),
            project_dacl,
            "the folder came back as it was"
        );
        // The held copy is untouched and still offered.
        assert_eq!(fs::read(&held).unwrap(), b"downloaded payload");
        assert_eq!(fs::read(format!("{held}:Zone.Identifier")).unwrap(), mark);
        assert_eq!(entry_status(&conn, entry_id), "quarantined");
        assert_eq!(return_operation(&conn).1, "done");
    }

    #[cfg(windows)]
    fn move_one_file(
        conn: &Connection,
        root: &Path,
        file: &Path,
        relative: &str,
        cleanup_root: Option<&Path>,
    ) -> i64 {
        let (expected_source_stamp, backup_hash) =
            crate::inspect_local_mutation_file_allowing_download_mark(file).unwrap();
        let result = quarantine(
            conn,
            QuarantineRequest {
                quarantine_root: &root.join("holding"),
                items: vec![QuarantineItem {
                    source: file.to_path_buf(),
                    relative: relative.to_string(),
                    expected_source_stamp,
                    backup_hash,
                }],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: cleanup_root.map(Path::to_path_buf),
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            (result.moved, result.failed),
            (1, 0),
            "{:?}",
            result.entries
        );
        conn.query_row(
            "SELECT id FROM quarantine_entry WHERE operation_id = ?1",
            [result.operation_id],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// The folders above an entry may have been removed by a LATER move (one
    /// that emptied the same folder), not by the entry's own move. The restore
    /// read only its own move's records, so those folders came back with the
    /// parent's permissions. It now uses the latest record of each folder,
    /// whichever move made it.
    #[cfg(windows)]
    #[test]
    fn a_folder_removed_by_a_different_move_is_recreated_as_that_move_recorded_it() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, first) = guarded_project(dir.path());
        let second = sub.join("second.bin");
        fs::write(&first, b"first payload").unwrap();
        fs::write(&second, b"second payload").unwrap();
        let project_dacl = dacl_of(&project);
        let sub_dacl = dacl_of(&sub);

        let conn = journaled_conn();
        // The first move removes no folder (its folder still holds a file).
        let first_entry = move_one_file(&conn, dir.path(), &first, "sub/render.bin", None);
        assert!(project.exists());
        // The second move empties the folders and removes them.
        let _second_entry =
            move_one_file(&conn, dir.path(), &second, "sub/second.bin", Some(&project));
        assert!(!project.exists(), "the second move removed the folders");

        assert!(matches!(
            restore_entry(&conn, first_entry).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&first).unwrap(), b"first payload");
        assert_eq!(
            dacl_of(&project),
            project_dacl,
            "as the second move recorded it"
        );
        assert_eq!(dacl_of(&sub), sub_dacl);
        assert_ne!(attributes_of(&project) & 0x2, 0, "hidden again");
        assert!(nothing_blocks(&conn));
    }

    /// The window between creating a recorded folder and opening it is gone:
    /// it is created and opened in one call, through a handle that refuses
    /// delete sharing, so nothing can rename or swap it while it is made
    /// right. A rename attempted at that moment fails and the restore still
    /// gives the folder back as recorded.
    #[cfg(windows)]
    #[test]
    fn a_recreated_folder_cannot_be_swapped_while_it_is_made_right() {
        use std::sync::{Arc, Mutex};
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"guarded payload").unwrap();
        let project_dacl = dacl_of(&project);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);

        let attempts: Arc<Mutex<Vec<(PathBuf, bool)>>> = Arc::default();
        let seen = attempts.clone();
        crate::bound_fs::set_test_hook(Some(Arc::new(move |point, path: &Path| {
            if point == crate::bound_fs::RacePoint::AfterRecordedDirectoryCreated {
                let swapped = path.with_extension("swapped");
                let renamed = fs::rename(path, &swapped).is_ok();
                if renamed {
                    // Put it back so the rest of the test reports the race,
                    // not a missing folder.
                    let _ = fs::rename(&swapped, path);
                }
                seen.lock().unwrap().push((path.to_path_buf(), renamed));
            }
        })));
        let outcome = restore_entry(&conn, entry_id);
        crate::bound_fs::set_test_hook(None);

        let attempts = attempts.lock().unwrap().clone();
        assert_eq!(attempts.len(), 2, "both recorded folders: {attempts:?}");
        assert!(
            attempts.iter().all(|(_, renamed)| !renamed),
            "the new folder could be renamed while it was being made right: {attempts:?}"
        );
        assert!(matches!(outcome.unwrap(), RestoreOutcome::Restored { .. }));
        assert_eq!(fs::read(&file).unwrap(), b"guarded payload");
        assert_eq!(dacl_of(&project), project_dacl);
    }

    /// A folder whose own list gives its owner everything a restore needs to
    /// fill it but not DELETE is not recorded (a folder made from that list
    /// couldn't be removed again by this user if the restore then failed):
    /// it is recreated as before, inheriting, with nothing to warn about.
    #[cfg(windows)]
    #[test]
    fn a_folder_its_owner_may_not_delete_is_not_recorded_and_comes_back_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, file) = guarded_project(dir.path());
        fs::write(&file, b"no delete right").unwrap();
        let owner = owner_of(&sub);
        // Read, list, add file/subfolder, traverse, write attributes and
        // WRITE_DAC: no DELETE, not inherited by the file.
        set_dacl(&sub, &format!("D:P(A;;0x1601af;;;{owner})"));
        let sub_dacl = dacl_of(&sub);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let recorded = crate::bound_fs::RecordedDirectories::load_for(&conn, &file, 0).unwrap();
        assert!(
            recorded
                .get(&sub)
                .and_then(|metadata| metadata.security.dacl.as_deref())
                .is_none(),
            "the folder's list was not recorded"
        );

        assert!(matches!(
            restore_entry(&conn, entry_id).unwrap(),
            RestoreOutcome::Restored { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"no delete right");
        let restored = dacl_of(&sub);
        assert_ne!(restored, sub_dacl);
        // What the (recorded, owner full control) project passes down, not
        // the folder's own list.
        assert!(
            restored.contains(";FA;") && !restored.contains("0x1601af"),
            "from its parent: {restored}"
        );
        assert_eq!(last_restore(&conn).1, None, "nothing to warn about");
    }

    /// Make a finished move look interrupted (the state a crash during it
    /// leaves), so startup recovery rolls it back.
    #[cfg(windows)]
    fn interrupt_move(conn: &Connection, entry_id: i64) -> i64 {
        let operation_id: i64 = conn
            .query_row(
                "SELECT operation_id FROM quarantine_entry WHERE id = ?1",
                [entry_id],
                |row| row.get(0),
            )
            .unwrap();
        conn.execute(
            "UPDATE operation SET status = 'executing', finished_at = NULL WHERE id = ?1",
            [operation_id],
        )
        .unwrap();
        operation_id
    }

    #[cfg(windows)]
    fn operation_state(conn: &Connection, operation_id: i64) -> (String, Option<String>) {
        conn.query_row(
            "SELECT status, error FROM operation WHERE id = ?1",
            [operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    /// Startup rollback of an interrupted move recreated the folders the move
    /// had removed with their parent's permissions. It now recreates them as
    /// recorded.
    #[cfg(windows)]
    #[test]
    fn a_rolled_back_move_recreates_its_folders_as_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let (project, sub, file) = guarded_project(dir.path());
        fs::write(&file, b"rolled back").unwrap();
        let project_dacl = dacl_of(&project);
        let sub_dacl = dacl_of(&sub);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let operation_id = interrupt_move(&conn, entry_id);

        crate::recover_interrupted(&conn).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"rolled back");
        assert_eq!(dacl_of(&project), project_dacl, "as recorded");
        assert_eq!(dacl_of(&sub), sub_dacl);
        assert_ne!(attributes_of(&project) & 0x2, 0, "hidden again");
        assert_eq!(
            operation_state(&conn, operation_id),
            ("rolled_back".to_string(), None)
        );
        assert_eq!(entry_status(&conn, entry_id), "restored");
        assert!(nothing_blocks(&conn));
    }

    /// A rollback is never held up by a folder record: when a recorded folder
    /// can't be made as it was, the file still goes back exactly as before
    /// recording existed (folders inheriting) and the operation says so.
    #[cfg(windows)]
    #[test]
    fn a_rollback_whose_folder_cannot_be_recreated_as_recorded_still_rolls_back_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"rolled back anyway").unwrap();
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let operation_id = interrupt_move(&conn, entry_id);
        // A record whose permission list Windows can't accept.
        conn.execute(
            "UPDATE operation_item
             SET directory_metadata = '{\"version\":1,\"security\":{\"dacl\":\"D:(A;;ZZ;;;nobody)\"}}'
             WHERE action = 'remove_dir'",
            [],
        )
        .unwrap();

        crate::recover_interrupted(&conn).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"rolled back anyway");
        assert!(
            dacl_of(&project).contains(";WD)"),
            "created as before, inheriting"
        );
        let (status, error) = operation_state(&conn, operation_id);
        assert_eq!(status, "rolled_back");
        let error = error.expect("a visible warning");
        assert!(
            error.contains("couldn't recreate a folder above it"),
            "{error}"
        );
        assert_eq!(entry_status(&conn, entry_id), "restored");
        assert!(nothing_blocks(&conn));
    }

    /// (b) The rollback's fallback must not reuse the
    /// folder the recorded attempt already created: a plain create would fail too and
    /// the item would end Unresolved. When the recorded folders were made and the
    /// next step fails, they are removed again and the plain retry starts
    /// from the same place: the rollback completes.
    #[cfg(windows)]
    #[test]
    fn a_rollback_whose_step_after_the_recorded_folders_fails_removes_them_and_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"rolled back plainly").unwrap();
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let operation_id = interrupt_move(&conn, entry_id);

        {
            let _fault = inject(crate::bound_fs::FaultPoint::AfterRecordedChainGuarded);
            crate::recover_interrupted(&conn).unwrap();
        }
        assert_eq!(fs::read(&file).unwrap(), b"rolled back plainly");
        assert!(
            dacl_of(&project).contains(";WD)"),
            "the recorded folder was removed and made again plainly"
        );
        let (status, error) = operation_state(&conn, operation_id);
        assert_eq!(status, "rolled_back");
        let error = error.expect("a visible warning");
        assert!(
            error.contains("couldn't recreate a folder above it"),
            "{error}"
        );
        assert_eq!(entry_status(&conn, entry_id), "restored");
        assert!(nothing_blocks(&conn));
    }

    /// (b) The same for a record that only fails once applied (deny adding
    /// children; the check is skipped to stand in for a record that stopped
    /// working after it was checked).
    #[cfg(windows)]
    #[test]
    fn a_rollback_whose_recorded_folder_cannot_be_filled_is_undone_and_rolled_back() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"deny add rollback").unwrap();
        let owner = owner_of(&project);
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let operation_id = interrupt_move(&conn, entry_id);
        craft_record(
            &conn,
            &project,
            &owner,
            &format!("D:P(D;;0x6;;;{owner})(A;OICI;FA;;;{owner})"),
        );

        {
            let _fault = inject(crate::bound_fs::FaultPoint::RecordRecheckSkipped);
            crate::recover_interrupted(&conn).unwrap();
        }
        assert_eq!(fs::read(&file).unwrap(), b"deny add rollback");
        let restored = dacl_of(&project);
        assert!(
            restored.contains(";WD)") && !restored.contains("(D;"),
            "{restored}"
        );
        let (status, error) = operation_state(&conn, operation_id);
        assert_eq!(status, "rolled_back");
        assert!(error.is_some(), "a visible warning");
        assert_eq!(entry_status(&conn, entry_id), "restored");
        assert!(nothing_blocks(&conn));
    }

    /// The return of a stopped move gets the same fallback: folders made
    /// from records are removed again when the copy can't be made into them,
    /// and the copy is made into plain folders, with a warning.
    #[cfg(windows)]
    #[test]
    fn a_return_copy_whose_recorded_folders_fail_is_made_into_plain_folders() {
        let dir = tempfile::tempdir().unwrap();
        let (project, _sub, file) = guarded_project(dir.path());
        fs::write(&file, b"returned plainly").unwrap();
        let conn = journaled_conn();
        let entry_id = move_project(&conn, dir.path(), &project, &file);
        let held = held_path(&conn, entry_id);

        let outcome = {
            let _fault = inject(crate::bound_fs::FaultPoint::AfterRecordedChainGuarded);
            copy_back_keeping_held(&conn, entry_id)
        };
        assert!(matches!(
            outcome.unwrap(),
            CopyBackOutcome::ReturnedAndStillHeld { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"returned plainly");
        assert!(dacl_of(&project).contains(";WD)"), "made again plainly");
        let (_, status, _, error) = return_operation(&conn);
        assert_eq!(status, "done");
        let error = error.expect("a visible warning");
        assert!(
            error.contains("couldn't recreate a folder above it"),
            "{error}"
        );
        assert_eq!(fs::read(&held).unwrap(), b"returned plainly", "still held");
        assert_eq!(entry_status(&conn, entry_id), "quarantined");
    }
}
