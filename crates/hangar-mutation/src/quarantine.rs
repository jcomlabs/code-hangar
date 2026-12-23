//! Quarantine executor — the first operation that **moves** files.
//!
//! Quarantine relocates files into a quarantine root, preserving their relative
//! layout. It is reversible (see `restore`) and journaled, so an
//! interrupted run can be recovered. Safety is enforced *in the executor*,
//! independent of whatever the plan claims:
//!
//! - **Protected Zones / sensitive files are never moved** (re-checked here).
//! - **Reparse points are never followed** (no-follow): symlinks/junctions are
//!   skipped rather than traversed.
//! - **Journal-first:** each item is recorded `pending` before it is touched.
//! - **Cross-volume safety:** the source is deleted only after its copy is
//!   re-verified with blake3.
//! - **Per-item isolation:** a locked/failed item is flagged and skipped; it
//!   does not abort the other items.
//!
//! `space_recovered` is truthful: a same-volume rename frees nothing until a
//! later permanent delete, so it reports `0`; a cross-volume copy+delete frees
//! the source-volume bytes.

#[cfg(test)]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde::Serialize;
use thiserror::Error;

use crate::bound_fs::{self, BoundDirectory, BoundFile, FileStamp, MoveKind};
use crate::progress::{MutationPhase, MutationStep, MutationWatcher, SilentWatcher};

#[derive(Debug, Error)]
pub enum QuarantineError {
    #[error("A file couldn't be moved ({0}).")]
    Io(#[from] io::Error),
    #[error("Code Hangar couldn't record the move to the recovery folder ({0}).")]
    Sqlite(#[from] rusqlite::Error),
    #[error("The copy of {path} in the recovery folder didn't match the original when checked.")]
    ChecksumMismatch { path: String },
    #[error("The recovery folder already has a file at {path}, and Code Hangar never overwrites.")]
    DestinationOccupied { path: String },
    #[error("Code Hangar won't move a file synced by a cloud service such as OneDrive: {path}")]
    CloudFileRefused { path: String, kind: String },
    #[error("Code Hangar won't move a link or junction: {path}")]
    SourceIsReparse { path: String, kind: String },
    #[error("The recovery folder {path} is inside the folder being emptied. Choose a recovery folder somewhere else.")]
    HoldingInsideTarget { path: String },
    #[error("Code Hangar can't move links (junctions or symlinks) in a way it could undo yet.")]
    ReparseRemovalDisabled,
    /// A file to move is one of Code Hangar's own backups or held recovery
    /// copies ([`crate::HeldCopyRoots`]): moving it would leave Recovery
    /// listing a copy that is no longer where it says.
    #[error("{path} is a Code Hangar backup or is in a recovery folder Code Hangar keeps, so nothing was moved. Press Check again.")]
    HeldCopy { path: String },
    #[error("Code Hangar couldn't read its list of backups and recovery folders ({0}), so nothing was moved.")]
    HeldCopiesUnreadable(String),
}

#[derive(Debug, Clone)]
pub struct QuarantineItem {
    pub source: PathBuf,
    pub relative: String,
    pub expected_source_stamp: FileStamp,
    /// blake3 of the verified backup copy of this exact reviewed file.
    pub backup_hash: String,
}

pub struct QuarantineRequest<'a> {
    pub quarantine_root: &'a Path,
    pub items: Vec<QuarantineItem>,
    /// Operation Plan JSON that authorised this quarantine (recorded verbatim).
    pub plan_json: String,
    pub target_node_id: Option<i64>,
    pub target_fingerprint: Option<String>,
    /// The verified backup (`backup.id`) that covers every item — the mutation
    /// precondition for ever permanently deleting the held copies. Recorded on
    /// each `quarantine_entry`.
    pub backup_id: i64,
    /// When set, after the files are moved out, remove the now-empty directories of
    /// this subtree (deepest-first) so a whole project folder is actually gone from
    /// disk. Reparse-point dirs and dirs still holding skipped content are left
    /// intact; rollback recreates any removed dir when it moves a file back.
    pub cleanup_root: Option<PathBuf>,
    /// When true the user explicitly opted into emptying the folder: sensitive/protected
    /// files are moved (they were backed up first), instead of being skipped. Reparse
    /// points remain forbidden until reversible link journaling exists.
    pub include_protected: bool,
    /// Reparse points discovered by the caller. Any non-empty value rejects the
    /// entire request before journaling or touching an ordinary file.
    pub reparse_links: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemOutcome {
    /// Same-volume rename (frees no space until permanent delete).
    Moved,
    /// Cross-volume copy + verified delete (frees source-volume bytes).
    Copied,
    SkippedProtected,
    SkippedReparse,
    Failed,
}

#[derive(Debug, Clone)]
pub struct QuarantineEntryResult {
    pub original_path: String,
    pub quarantine_path: Option<String>,
    pub outcome: ItemOutcome,
    pub bytes: u64,
    pub space_recovered: u64,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QuarantineResult {
    pub operation_id: i64,
    pub entries: Vec<QuarantineEntryResult>,
    pub space_recovered: u64,
    pub moved: usize,
    pub skipped: usize,
    pub failed: usize,
    /// Empty source directories removed after the move (recursive folder cleanup).
    pub removed_dirs: usize,
    /// Reparse points (junction/symlink) removed as links during an opt-in empty.
    pub removed_links: usize,
    /// The user stopped the move at an item boundary. Everything reported above
    /// actually happened and is journaled and restorable; the remaining plan
    /// items were never touched.
    pub cancelled: bool,
    /// Items the move never reached because it was stopped.
    pub not_reached: usize,
    /// Failed items whose file no longer matched the reviewed identity or the
    /// backup's content. When this is 0 and nothing moved, every file is still
    /// exactly what the backup copied, so that backup can serve a retry.
    pub sources_changed: usize,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveStrategy {
    CopyDelete,
}

/// Execute a quarantine over `request.items`, journaling the operation and each
/// item. Protected/sensitive paths and reparse points are refused here even if
/// the plan listed them. Returns per-item outcomes and the truthful recovered
/// bytes.
pub fn quarantine(
    conn: &Connection,
    request: QuarantineRequest<'_>,
) -> Result<QuarantineResult, QuarantineError> {
    quarantine_watched(conn, request, &SilentWatcher)
}

/// `quarantine` with a place to report progress to and a way to stop.
///
/// Stopping is checked at the top of an item, before that item is journaled or
/// touched, and it does NOT fail the operation: the loop breaks, the operation
/// row reaches its normal terminal status, and every item already moved keeps
/// its journal entry and stays restorable. Failing instead would leave the
/// operation `executing` and block every later mutation behind the recovery
/// gate for work that completed cleanly.
///
/// A stopped move also skips the empty-folder cleanup. That is a destructive
/// step which only makes sense once the whole plan has run, and "stop" should
/// mean no further destruction.
pub fn quarantine_watched(
    conn: &Connection,
    request: QuarantineRequest<'_>,
    watcher: &dyn MutationWatcher,
) -> Result<QuarantineResult, QuarantineError> {
    // Link deletion is intentionally disabled until the journal can recreate the
    // exact symlink/junction type and target. Refuse the whole request before even
    // inspecting a supplied path, journaling, or moving an ordinary file.
    if !request.reparse_links.is_empty() {
        return Err(QuarantineError::ReparseRemovalDisabled);
    }
    bound_fs::validate_local_mutation_path(request.quarantine_root)?;
    if let Some(cleanup_root) = &request.cleanup_root {
        bound_fs::validate_local_mutation_path(cleanup_root)?;
    }
    for item in &request.items {
        bound_fs::validate_local_mutation_path(&item.source)?;
    }

    // Containment guard, symmetric to the backup engine's is_inside check: when the move will
    // recursively empty `cleanup_root` (a project/directory target), a holding root inside
    // that tree would relocate the held copies into the very folder being emptied — leaving it
    // non-empty and the holding area exposed to a later external delete. Refuse before
    // journaling anything.
    if let Some(cleanup_root) = &request.cleanup_root {
        if crate::backup::is_inside(request.quarantine_root, cleanup_root) {
            return Err(QuarantineError::HoldingInsideTarget {
                path: request.quarantine_root.to_string_lossy().to_string(),
            });
        }
    }
    // Code Hangar's own backups and held recovery copies never move with a
    // folder: Recovery would keep listing them where they no longer are.
    // Refused as a whole, before anything is journaled.
    let held = crate::HeldCopyRoots::read(conn)
        .map_err(|error| QuarantineError::HeldCopiesUnreadable(error.to_string()))?;
    // The folder every item is in, resolved once, so a held copy recorded
    // under another spelling of it still matches.
    let held = match common_folder(request.items.iter().map(|item| item.source.as_path())) {
        Some(folder) => held.for_target(&folder),
        None => held,
    };
    if let Some(item) = request.items.iter().find(|item| held.holds(&item.source)) {
        return Err(QuarantineError::HeldCopy {
            path: item.source.to_string_lossy().to_string(),
        });
    }
    let started_at = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO operation(kind, status, plan_json, target_node_id, target_fingerprint, backup_id, created_at, started_at)
         VALUES('quarantine', 'executing', ?1, ?2, ?3, ?4, ?5, ?5)",
        params![
            request.plan_json,
            request.target_node_id,
            request.target_fingerprint,
            (request.backup_id > 0).then_some(request.backup_id),
            started_at
        ],
    )?;
    let operation_id = conn.last_insert_rowid();

    let mut entries = Vec::with_capacity(request.items.len());
    let mut moved = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let mut space_recovered = 0u64;
    let mut moved_originals: Vec<PathBuf> = Vec::new();
    // The first failed item's reason, word for word (see `note_failure`).
    let mut first_failure: Option<String> = None;
    let mut sources_changed = 0usize;

    let item_total = request.items.len() as u64;
    let mut cancelled = false;
    let mut handled = 0usize;
    // Recovery folders a file of this move already went into (see
    // `private_folder_records`).
    let mut made_folders = std::collections::HashSet::new();
    let mut moved_bytes = 0u64;
    let plan_bytes: u64 = request
        .items
        .iter()
        .map(|item| item.expected_source_stamp.bytes)
        .sum();

    for item in &request.items {
        // Ask before this item is journaled or touched. Stopping here leaves the
        // same journal a run of `handled` items would have left.
        if watcher.cancelled() {
            cancelled = true;
            break;
        }
        watcher.step(&MutationStep {
            phase: MutationPhase::Move,
            done_items: handled as u64,
            total_items: item_total,
            done_bytes: moved_bytes,
            total_bytes: plan_bytes,
            current: item.relative.clone(),
        });
        handled += 1;
        let original = item.source.to_string_lossy().to_string();

        // Defense-in-depth: never move a Protected Zone or sensitive file UNLESS the
        // user explicitly opted into emptying the folder (in which case it was backed up
        // first — the move-time backup-coverage check enforces that upstream).
        if !request.include_protected && is_protected_or_sensitive(&item.source) {
            record_item(conn, operation_id, &original, None, "noop", "skipped")?;
            entries.push(skipped_entry(
                original,
                ItemOutcome::SkippedProtected,
                "protected or sensitive path",
            ));
            skipped += 1;
            continue;
        }

        // Namespace each operation's holding files under a per-operation subdir so two
        // moves of files that share a project-relative path (e.g. two projects each with
        // `output/render.bin`) into the same holding folder can never collide — a
        // collision would let the second move overwrite the first entry's only held copy.
        let operation_folder = request.quarantine_root.join(format!("op-{operation_id}"));
        let relative = normalize_relative(&item.relative);
        let dest = operation_folder.join(&relative);
        let dest_text = dest.to_string_lossy().to_string();
        // Bind the exact file before journaling the operation. The handle denies
        // path replacement, proves every ancestor is a plain directory and is
        // retained through rename/copy and (for cross-volume) source disposition.
        // A download mark (Zone.Identifier) is accepted: the move is a
        // same-volume rename, so the mark goes with the file and nothing is
        // lost. Any other named stream is still refused.
        let mut bound = match BoundFile::open_for_move_allowing_download_mark(&item.source) {
            Ok(bound) => bound,
            Err(err) => {
                let item_id = record_item(
                    conn,
                    operation_id,
                    &original,
                    Some(&dest_text),
                    "move",
                    "failed",
                )?;
                note_failure(conn, item_id, &err.to_string(), &mut first_failure)?;
                failed += 1;
                // Can't prove the file is still what the backup copied (it may be
                // gone, locked or replaced), so it doesn't count as unchanged.
                sources_changed += 1;
                entries.push(QuarantineEntryResult {
                    original_path: original,
                    quarantine_path: None,
                    outcome: ItemOutcome::Failed,
                    bytes: 0,
                    space_recovered: 0,
                    detail: Some(err.to_string()),
                });
                continue;
            }
        };
        if let Err(err) = bound
            .verify_stamp(&item.expected_source_stamp)
            .and_then(|_| bound.verify_hash(&item.backup_hash).map(|_| ()))
        {
            let item_id = record_item(
                conn,
                operation_id,
                &original,
                Some(&dest_text),
                "move",
                "failed",
            )?;
            note_failure(conn, item_id, &err.to_string(), &mut first_failure)?;
            failed += 1;
            sources_changed += 1;
            entries.push(QuarantineEntryResult {
                original_path: original,
                quarantine_path: None,
                outcome: ItemOutcome::Failed,
                bytes: 0,
                space_recovered: 0,
                detail: Some(err.to_string()),
            });
            continue;
        }
        let expected_hash = item.backup_hash.clone();
        let expected_stamp = bound.stamp().clone();
        // Journal-first: expected identity+hash are durable before any rename or
        // destination creation. Recovery may only act on this exact object.
        let item_id = record_bound_item(
            conn,
            operation_id,
            &original,
            &dest_text,
            &expected_stamp,
            &expected_hash,
        )?;

        // A private folder (protected permission list) is just as private in
        // the recovery folder: its copy there is created with its own
        // descriptor, never first with what the recovery folder passes down.
        let (private_folders, recovery_folders) = private_folder_records(
            &bound,
            &item.source,
            &operation_folder,
            &relative,
            &made_folders,
        );
        match bound.prepare_move_recreating(&dest, &expected_hash, &private_folders) {
            Ok(mut prepared) => {
                made_folders.extend(recovery_folders);
                let (action, outcome, recovered) = match prepared.kind() {
                    MoveKind::Rename => ("move", ItemOutcome::Moved, 0),
                };
                let bytes = prepared.bytes();
                set_bound_item_done(
                    conn,
                    item_id,
                    action,
                    prepared.destination_stamp(),
                    prepared.hash(),
                )?;
                let dest_text = dest.to_string_lossy().to_string();
                // CRASH-CONSISTENCY: journal the held copy BEFORE removing the source,
                // so at every instant at least one quarantine_entry-referenced copy of the bytes
                // exists on disk. The entry is inserted optimistically claiming `recovered` bytes
                // (a cross-volume move frees the source-volume bytes; a same-volume rename frees 0),
                // and ONLY after it is durable do we unlink the source below. Reversing this order
                // (unlink first) would be unsafe: a crash — or a SQLITE_BUSY/Err on this
                // INSERT — would leave the held copy on disk with no quarantine_entry, invisible to
                // Recover (load_stored_entries reads quarantine_entry only) and untracked.
                insert_quarantine_entry(
                    conn,
                    operation_id,
                    &original,
                    &dest_text,
                    &item.relative,
                    bytes,
                    recovered,
                    request.backup_id,
                    Some(&item.backup_hash),
                )?;
                // The held copy is now durably journaled. Remove the source: a same-volume rename
                // already relocated the bytes (no-op here); a cross-volume copy_delete unlinks the
                // verified original. Errors are reported honestly: if the unlink
                // fails we keep BOTH copies and truthfully claim zero recovered bytes.
                let source_removal = match prepared.finalize_source_removal() {
                    Ok(()) => SourceRemovalResult {
                        recovered,
                        error: None,
                    },
                    Err(error) => SourceRemovalResult {
                        recovered: 0,
                        error: Some(format!(
                            "The held copy was verified, but the exact bound original could not be removed: {error}"
                        )),
                    },
                };
                if let Some(detail) = source_removal.error.as_deref() {
                    // Correct the already-durable entry to on-disk truth: both copies still exist,
                    // nothing was freed. This follow-up write only *edits* the entry — it never
                    // un-references the held copy, so the crash-consistency invariant above holds
                    // throughout (the source is never gone before a durable entry).
                    record_source_removal_failure(
                        conn,
                        operation_id,
                        &original,
                        &dest_text,
                        &item.relative,
                        bytes,
                        Some(&item.backup_hash),
                        detail,
                    )?;
                    // The item itself stays `done`: its held copy exists and is
                    // journaled. Only the reason is added, for Recovery.
                    note_failure(conn, item_id, detail, &mut first_failure)?;
                    failed += 1;
                } else {
                    moved += 1;
                    moved_originals.push(item.source.clone());
                }
                space_recovered += source_removal.recovered;
                moved_bytes += bytes;
                entries.push(QuarantineEntryResult {
                    original_path: original,
                    quarantine_path: Some(dest_text),
                    outcome,
                    bytes,
                    space_recovered: source_removal.recovered,
                    detail: source_removal.error,
                });
            }
            // The file was renamed into the recovery folder, but couldn't be read back there. It
            // isn't in the project any more, so it is journaled where it is, as the exact file
            // and bytes reviewed: Recovery lists it, and proves both again before it touches it.
            Err(err) if bound_fs::failed_after_rename(&err) => {
                let detail = format!(
                    "The file is in the recovery folder, but Code Hangar couldn't check it there: {err}"
                );
                set_bound_item_done(conn, item_id, "move", &expected_stamp, &expected_hash)?;
                let dest_text = dest.to_string_lossy().to_string();
                insert_quarantine_entry(
                    conn,
                    operation_id,
                    &original,
                    &dest_text,
                    &item.relative,
                    expected_stamp.bytes,
                    0,
                    request.backup_id,
                    Some(&item.backup_hash),
                )?;
                note_failure(conn, item_id, &detail, &mut first_failure)?;
                failed += 1;
                entries.push(QuarantineEntryResult {
                    original_path: original,
                    quarantine_path: Some(dest_text),
                    outcome: ItemOutcome::Moved,
                    bytes: expected_stamp.bytes,
                    space_recovered: 0,
                    detail: Some(detail),
                });
            }
            Err(err) => {
                set_item_status(conn, item_id, "failed")?;
                note_failure(conn, item_id, &err.to_string(), &mut first_failure)?;
                failed += 1;
                entries.push(QuarantineEntryResult {
                    original_path: original,
                    quarantine_path: None,
                    outcome: ItemOutcome::Failed,
                    bytes: 0,
                    space_recovered: 0,
                    detail: Some(err.to_string()),
                });
            }
        }
    }

    // Link deletion is fail-closed at the function boundary above. Keep the
    // result field for wire compatibility, but this executor can no longer
    // report that a symlink/junction was irreversibly unlinked.
    let removed_links = 0usize;

    // Recursive folder cleanup: with the files moved out, remove the now-empty
    // source directories so a whole project folder is actually gone from disk. Only
    // empty, non-reparse dirs are removed, so a dir still holding a skipped
    // protected/reparse file survives; rollback recreates dirs as it moves files back.
    //
    // A stopped move skips this step (see `quarantine_watched`): the folder still
    // holds the items the stop left untouched, so cleanup would only remove the
    // emptied subfolders, fail on the occupied root and turn an honoured stop into
    // a failed, split move.
    let (removed_dirs, cleanup_failed) = match &request.cleanup_root {
        Some(root) if !cancelled => cleanup_empty_dirs(
            conn,
            operation_id,
            &moved_originals,
            root,
            &mut first_failure,
        )?,
        _ => (0, 0),
    };
    failed += cleanup_failed;

    watcher.step(&MutationStep {
        phase: MutationPhase::Move,
        done_items: handled as u64,
        total_items: item_total,
        done_bytes: moved_bytes,
        total_bytes: plan_bytes,
        current: if cancelled {
            "Stopped".to_string()
        } else {
            "Finishing the move journal".to_string()
        },
    });

    let status = if failed > 0 { "failed" } else { "done" };
    // A failed move keeps its first reason on the operation too, so Past actions
    // can say why without opening every item.
    let error = if failed > 0 { first_failure } else { None };
    conn.execute(
        "UPDATE operation SET status = ?1, finished_at = ?2, recovered_bytes = ?3, error = ?5
         WHERE id = ?4",
        params![
            status,
            chrono::Utc::now().to_rfc3339(),
            space_recovered as i64,
            operation_id,
            error
        ],
    )?;

    Ok(QuarantineResult {
        operation_id,
        entries,
        space_recovered,
        moved,
        skipped,
        failed,
        removed_dirs,
        removed_links,
        cancelled,
        not_reached: request.items.len() - handled,
        sources_changed,
    })
}

/// Remove the now-empty directories of a moved subtree, deepest-first. Every
/// directory is opened as a plain local directory with its entire ancestor chain
/// retained, journaled `pending`, and then disposed through that exact handle.
/// A non-empty or replaced directory is recorded as `failed`; callers therefore
/// cannot mistake incomplete cleanup for a complete project removal.
pub(crate) fn cleanup_empty_dirs(
    conn: &Connection,
    operation_id: i64,
    moved_originals: &[PathBuf],
    root: &Path,
    first_failure: &mut Option<String>,
) -> Result<(usize, usize), QuarantineError> {
    use std::collections::BTreeSet;
    // Namespace validation deliberately precedes every filesystem probe. Lexical
    // containment is safe here because absolute parent traversal was rejected and
    // BoundDirectory later proves each ancestor is a plain, local directory.
    bound_fs::validate_local_mutation_path(root)?;
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for original in moved_originals {
        bound_fs::validate_local_mutation_path(original)?;
        let mut cursor = original.parent();
        while let Some(dir) = cursor {
            if !crate::backup::is_inside(dir, root) && dir != root {
                break; // left the target subtree — never delete above the root
            }
            dirs.insert(dir.to_path_buf());
            if dir == root {
                break;
            }
            cursor = dir.parent();
        }
    }
    // Deepest paths first so a parent becomes empty once its children are removed.
    let mut ordered: Vec<PathBuf> = dirs.into_iter().collect();
    ordered.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));

    let mut removed = 0usize;
    let mut failed = 0usize;
    for dir in ordered {
        bound_fs::validate_local_mutation_path(&dir)?;
        let dir_str = dir.to_string_lossy().to_string();
        // Journal before opening/disposition. A crash or failed handle proof
        // therefore leaves an explicit pending/failed record, never a silently
        // vanished opaque directory.
        let item_id = record_item(conn, operation_id, &dir_str, None, "remove_dir", "pending")?;
        let deletion = match BoundDirectory::open_for_delete(&dir) {
            Ok(bound) => {
                // What the folder is (permissions, attributes, case setting),
                // read through the handle that removes it and durable before
                // it is removed, so a restore can create it again as it was
                // instead of with what its parent passes down.
                //
                // The record is an extra: a write that fails leaves the row
                // without one (NULL), which a restore reads exactly as a row
                // written before recording existed, and the folder is removed
                // as before. Failing the cleanup here instead
                // would return with this item `pending` under an `executing`
                // operation, blocking every later move, restore and delete
                // until a restart, over a record nothing depends on.
                record_directory_metadata(conn, item_id, &bound.recreate_metadata());
                bound.delete_exact()
            }
            Err(error) => Err(error),
        };
        match deletion {
            Ok(()) => {
                set_item_status(conn, item_id, "done")?;
                removed += 1;
            }
            Err(error) => {
                set_item_status(conn, item_id, "failed")?;
                note_failure(conn, item_id, &error.to_string(), first_failure)?;
                failed += 1;
            }
        }
    }
    Ok((removed, failed))
}

/// Best effort: write what a folder was onto its `remove_dir` row. Returns
/// whether it was written; a failure leaves the row's record NULL (see
/// `cleanup_empty_dirs`). One statement, so it is all or nothing.
fn record_directory_metadata(
    conn: &Connection,
    item_id: i64,
    metadata: &bound_fs::DirectoryMetadata,
) -> bool {
    conn.execute(
        "UPDATE operation_item SET directory_metadata = ?2 WHERE id = ?1",
        params![item_id, metadata.to_json()],
    )
    .is_ok()
}

/// Keep why one item failed: on its `operation_item` row (shown per file in
/// Recovery's technical details) and, for the first failure of the run, for
/// the operation row. The text is the executor's own wording; the screen maps
/// it to plain words and keeps this raw text under "Technical details".
fn note_failure(
    conn: &Connection,
    item_id: i64,
    detail: &str,
    first_failure: &mut Option<String>,
) -> Result<(), QuarantineError> {
    conn.execute(
        "UPDATE operation_item SET detail = ?2 WHERE id = ?1",
        params![item_id, detail],
    )?;
    if first_failure.is_none() {
        *first_failure = Some(detail.to_string());
    }
    Ok(())
}

fn is_protected_or_sensitive(path: &Path) -> bool {
    let text = path.to_string_lossy();
    hangar_protect::protected_level_for_path(&text).is_some()
        || hangar_protect::is_sensitive_path(&text)
        || hangar_protect::is_strong_protected_path(&text)
}

#[cfg(test)]
fn execute_move(
    from: &Path,
    to: &Path,
    strategy: MoveStrategy,
) -> Result<(ItemOutcome, u64, u64), QuarantineError> {
    match strategy {
        MoveStrategy::CopyDelete => {
            let mut source = BoundFile::open_for_move(from)?;
            let source_hash = source.hash()?;
            let bytes = source.stamp().bytes;
            let _held = bound_fs::copy_to_new(&mut source, to, &source_hash)?;
            // CRASH-CONSISTENCY: the source is NOT removed here. The caller removes it only after
            // the held copy is durably journaled (operation_item 'done' + quarantine_entry), so a
            // crash can never leave the source gone with the copy unrecorded (an unrecoverable
            // orphan). The verified copy is at `to`; the source still sits at `from`.
            Ok((ItemOutcome::Copied, bytes, bytes))
        }
    }
}

#[derive(Debug)]
struct SourceRemovalResult {
    recovered: u64,
    error: Option<String>,
}

#[cfg(test)]
fn finalize_source_removal(action: &str, source: &Path, recovered: u64) -> SourceRemovalResult {
    if action != "copy_delete" {
        return SourceRemovalResult {
            recovered,
            error: None,
        };
    }
    match fs::remove_file(crate::longpath::to_extended(source).as_ref()) {
        Ok(()) => SourceRemovalResult {
            recovered,
            error: None,
        },
        Err(error) => SourceRemovalResult {
            recovered: 0,
            error: Some(format!(
                "The held copy was verified, but the original could not be removed: {error}"
            )),
        },
    }
}

fn record_item(
    conn: &Connection,
    operation_id: i64,
    from_path: &str,
    to_path: Option<&str>,
    action: &str,
    status: &str,
) -> Result<i64, QuarantineError> {
    conn.execute(
        "INSERT INTO operation_item(operation_id, action, from_path, to_path, status)
         VALUES(?1, ?2, ?3, ?4, ?5)",
        params![operation_id, action, from_path, to_path, status],
    )?;
    Ok(conn.last_insert_rowid())
}

fn record_bound_item(
    conn: &Connection,
    operation_id: i64,
    from_path: &str,
    to_path: &str,
    expected: &FileStamp,
    expected_hash: &str,
) -> Result<i64, QuarantineError> {
    conn.execute(
        "INSERT INTO operation_item(
            operation_id, action, from_path, to_path, bytes, checksum_before,
            expected_volume_id, expected_file_id, expected_blake3,
            expected_modified_unix_seconds, status
         ) VALUES(?1, 'move', ?2, ?3, ?4, ?5, ?6, ?7, ?5, ?8, 'pending')",
        params![
            operation_id,
            from_path,
            to_path,
            expected.bytes as i64,
            expected_hash,
            expected.volume_id,
            expected.file_id,
            expected.modified_unix_seconds,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn set_bound_item_done(
    conn: &Connection,
    item_id: i64,
    action: &str,
    result: &FileStamp,
    result_hash: &str,
) -> Result<(), QuarantineError> {
    conn.execute(
        "UPDATE operation_item
         SET action = ?2, checksum_after = ?3,
             result_volume_id = ?4, result_file_id = ?5, result_blake3 = ?3,
             result_modified_unix_seconds = ?6,
             status = 'done'
         WHERE id = ?1",
        params![
            item_id,
            action,
            result_hash,
            result.volume_id,
            result.file_id,
            result.modified_unix_seconds,
        ],
    )?;
    Ok(())
}

fn set_item_status(conn: &Connection, item_id: i64, status: &str) -> Result<(), QuarantineError> {
    conn.execute(
        "UPDATE operation_item SET status = ?1 WHERE id = ?2",
        params![status, item_id],
    )?;
    Ok(())
}

/// Build the `quarantine_entry.manifest_json` blob. Shared by the initial insert and the
/// source-removal-failure correction so both stay in lock-step (the manifest's
/// `space_recovered` never contradicts the row's column). `removal_error`, when set, is a
/// durable note that the held copy was verified but the original could not be removed —
/// both copies remain on disk — surfaced for Recover / audit.
#[allow(clippy::too_many_arguments)]
fn quarantine_manifest_json(
    original_path: &str,
    quarantine_path: &str,
    relative: &str,
    bytes: u64,
    recovered: u64,
    backup_hash: Option<&str>,
    removal_error: Option<&str>,
) -> String {
    let mut manifest = serde_json::json!({
        "original_path": original_path,
        "quarantine_path": quarantine_path,
        "relative": relative,
        "bytes": bytes,
        "space_recovered": recovered,
        // blake3 of the verified backup copy of this file; permanent delete
        // checks it against the backup manifest before unlinking.
        "backup_blake3": backup_hash,
    });
    if let Some(error) = removal_error {
        manifest["source_removal_error"] = serde_json::Value::String(error.to_string());
    }
    manifest.to_string()
}

#[allow(clippy::too_many_arguments)]
fn insert_quarantine_entry(
    conn: &Connection,
    operation_id: i64,
    original_path: &str,
    quarantine_path: &str,
    relative: &str,
    bytes: u64,
    recovered: u64,
    backup_id: i64,
    backup_hash: Option<&str>,
) -> Result<(), QuarantineError> {
    let manifest = quarantine_manifest_json(
        original_path,
        quarantine_path,
        relative,
        bytes,
        recovered,
        backup_hash,
        None,
    );
    // Store NULL (not 0) when there is no linked backup, both to satisfy the FK to
    // backup(id) and so permanent delete treats it as "no backup" and refuses.
    let backup_id = (backup_id > 0).then_some(backup_id);
    conn.execute(
        "INSERT INTO quarantine_entry(
            operation_id, original_path, quarantine_path, size, space_recovered,
            backup_id, status, manifest_json, removal_group_id,
            removal_group_fingerprint
         ) VALUES(
            ?1, ?2, ?3, ?4, ?5, ?6, 'quarantined', ?7, ?8,
            (SELECT target_fingerprint FROM operation WHERE id = ?1)
         )",
        params![
            operation_id,
            original_path,
            quarantine_path,
            bytes as i64,
            recovered as i64,
            backup_id,
            manifest,
            format!("operation:{operation_id}"),
        ],
    )?;
    Ok(())
}

/// Correct an already-durable quarantine_entry after the source unlink failed: zero the
/// recovered bytes (both copies still exist, nothing was freed) and record the removal error
/// in the manifest. Targets the entry by (operation_id, quarantine_path), which is unique
/// within an operation — holding paths are namespaced per operation and a colliding
/// destination is refused before an entry is ever inserted. This never removes the row, so
/// the held copy stays referenced and recoverable at all times.
#[allow(clippy::too_many_arguments)]
fn record_source_removal_failure(
    conn: &Connection,
    operation_id: i64,
    original_path: &str,
    quarantine_path: &str,
    relative: &str,
    bytes: u64,
    backup_hash: Option<&str>,
    detail: &str,
) -> Result<(), QuarantineError> {
    let manifest = quarantine_manifest_json(
        original_path,
        quarantine_path,
        relative,
        bytes,
        0,
        backup_hash,
        Some(detail),
    );
    conn.execute(
        "UPDATE quarantine_entry SET space_recovered = 0, manifest_json = ?3
         WHERE operation_id = ?1 AND quarantine_path = ?2",
        params![operation_id, quarantine_path, manifest],
    )?;
    Ok(())
}

fn skipped_entry(
    original_path: String,
    outcome: ItemOutcome,
    detail: &str,
) -> QuarantineEntryResult {
    QuarantineEntryResult {
        original_path,
        quarantine_path: None,
        outcome,
        bytes: 0,
        space_recovered: 0,
        detail: Some(detail.to_string()),
    }
}

/// The folders a move creates for one file under its `op-N` folder that stand
/// for a PRIVATE source folder, each with that source folder's record (owner,
/// group, permission list, attributes, case flag), read through the handles
/// the bound file already holds on its folders.
///
/// Without it, the copy of an owner-only, protected folder would be created
/// plainly, take the recovery folder's permissions and be listable by everyone
/// while in Recovery. Only a folder whose permission list is protected (it takes
/// nothing from its parent, so someone set it on purpose) gets a record; every
/// other folder is created as before, taking what the recovery folder gives
/// it, so a move of ordinary folders is unchanged. The `op-N` folder itself
/// never gets one.
///
/// A recovery folder stands for a source folder only when the relative path's
/// folder names are the source path's own folder names, compared exactly; the
/// first that isn't stops the pairing (no record for it or anything above).
/// Each record is checked again before it is applied, and a move that can't
/// apply one creates its folders plainly, as before
/// ([`BoundFile::prepare_move_recreating`]).
///
/// `made` holds the recovery folders an earlier file of this move already went
/// into: they exist, so no record could apply to them, and they (and every
/// folder above them) are not read again. A folder is read at most once per
/// move, not once per file. The second value is the recovery folders this
/// file's move will have made or used; the caller adds them to `made` once the
/// file is in.
fn private_folder_records(
    bound: &BoundFile,
    source: &Path,
    operation_folder: &Path,
    relative: &Path,
    made: &std::collections::HashSet<PathBuf>,
) -> (bound_fs::RecordedDirectories, Vec<PathBuf>) {
    let names: Vec<&std::ffi::OsStr> = relative
        .parent()
        .map(|parent| {
            parent
                .components()
                .filter_map(|component| match component {
                    std::path::Component::Normal(name) => Some(name),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut records = Vec::new();
    let mut folders = Vec::new();
    let mut source_folder = source.parent();
    // Innermost first: names.last() is the folder the file is in.
    for level in 0..names.len() {
        let index = names.len() - 1 - level;
        let mut destination = operation_folder.to_path_buf();
        destination.extend(&names[..=index]);
        if made.contains(&destination) {
            break;
        }
        folders.push(destination.clone());
        let Some(folder) = source_folder else {
            break;
        };
        if folder.file_name() != Some(names[index]) {
            break;
        }
        let Some(record) = bound.enclosing_directory_metadata(level) else {
            break;
        };
        if record.has_protected_dacl() {
            records.push((destination, record));
        }
        source_folder = folder.parent();
    }
    (
        bound_fs::RecordedDirectories::from_records(records),
        folders,
    )
}

/// Normalize a manifest-relative path into a holding-area suffix that can never
/// escape it. Only `Normal` components survive: `..`, absolute roots and drive
/// prefixes are dropped (a `PathBuf::join` with an absolute path would REPLACE
/// the holding root entirely). This is enforced here in the executor — not just
/// at the API caller — mirroring the backup engine's `safe_dest` defense in
/// depth. An input with no usable components falls back to a fixed name so the
/// destination stays inside the per-operation folder.
fn normalize_relative(relative: &str) -> PathBuf {
    let trimmed = relative.replace('\\', "/");
    let mut out = PathBuf::new();
    for component in Path::new(trimmed.trim_start_matches('/')).components() {
        if let std::path::Component::Normal(part) = component {
            out.push(part);
        }
    }
    if out.as_os_str().is_empty() {
        out.push("quarantined-item");
    }
    out
}

/// The deepest folder holding every one of `paths` (compared without case),
/// or `None` when they share nothing but a drive or there are none.
fn common_folder<'a>(paths: impl Iterator<Item = &'a Path>) -> Option<PathBuf> {
    let mut common: Option<Vec<std::ffi::OsString>> = None;
    for path in paths {
        let parts: Vec<std::ffi::OsString> = path
            .parent()?
            .components()
            .map(|part| part.as_os_str().to_os_string())
            .collect();
        common = Some(match common {
            None => parts,
            Some(known) => known
                .into_iter()
                .zip(parts)
                .take_while(|(left, right)| {
                    left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
                })
                .map(|(left, _)| left)
                .collect(),
        });
    }
    let common = common?;
    // A drive alone (`C:\`) says nothing about a project's spelling.
    (common.len() > 2).then(|| common.iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journaled_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        conn
    }

    fn reviewed_item(source: &Path, relative: &str) -> QuarantineItem {
        let (expected_source_stamp, backup_hash) =
            crate::inspect_local_mutation_file(source).unwrap();
        QuarantineItem {
            source: source.to_path_buf(),
            relative: relative.to_string(),
            expected_source_stamp,
            backup_hash,
        }
    }

    #[test]
    fn normalize_relative_never_escapes_the_holding_area() {
        // Traversal and absolute inputs must reduce to safe in-area suffixes.
        assert_eq!(
            normalize_relative("output/render.bin"),
            PathBuf::from("output/render.bin")
        );
        assert_eq!(
            normalize_relative("../../etc/passwd"),
            PathBuf::from("etc/passwd")
        );
        assert_eq!(
            normalize_relative(r"C:\Windows\System32\evil.dll"),
            PathBuf::from("Windows/System32/evil.dll")
        );
        assert_eq!(
            normalize_relative(r"\\server\share\x"),
            PathBuf::from("server/share/x")
        );
        // Nothing usable → fixed in-area name, never an empty join.
        assert_eq!(
            normalize_relative("../.."),
            PathBuf::from("quarantined-item")
        );
        assert_eq!(normalize_relative(""), PathBuf::from("quarantined-item"));
    }

    /// A failed move never lists files as "Failed" with
    /// no reason. Each failed item keeps its own reason, and the operation
    /// keeps the first one for Past actions. A successful run records none.
    #[test]
    fn failed_items_keep_their_reason_for_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let first = project.join("a.txt");
        let second = project.join("b.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        // A regular file where the recovery folder should be: every destination
        // parent fails to open as a plain directory, so no held copy is created.
        let not_a_folder = dir.path().join("recovery-is-a-file");
        fs::write(&not_a_folder, b"not a folder").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &not_a_folder,
                items: vec![
                    reviewed_item(&first, "a.txt"),
                    reviewed_item(&second, "b.txt"),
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
        assert_eq!(result.moved, 0);
        assert_eq!(result.failed, 2);
        // The files themselves were fine; only the destination was refused.
        assert_eq!(result.sources_changed, 0);

        let rows: Vec<(String, Option<String>)> = conn
            .prepare(
                "SELECT status, detail FROM operation_item WHERE operation_id = ?1 ORDER BY id",
            )
            .unwrap()
            .query_map([result.operation_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        for ((status, detail), entry) in rows.iter().zip(&result.entries) {
            assert_eq!(status, "failed");
            let detail = detail.as_deref().expect("a failed item keeps its reason");
            assert!(!detail.trim().is_empty());
            assert_eq!(entry.detail.as_deref(), Some(detail));
        }
        let (status, error): (String, Option<String>) = conn
            .query_row(
                "SELECT status, error FROM operation WHERE id = ?1",
                [result.operation_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "failed");
        assert_eq!(error, rows[0].1, "the operation keeps the first reason");
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"second");

        // A clean run keeps no reason anywhere.
        let holding = dir.path().join("recovery");
        let clean = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &holding,
                items: vec![reviewed_item(&first, "a.txt")],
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
        assert_eq!(clean.moved, 1);
        let (clean_error, clean_details): (Option<String>, i64) = conn
            .query_row(
                "SELECT error, (SELECT COUNT(*) FROM operation_item
                                WHERE operation_id = ?1 AND detail IS NOT NULL)
                 FROM operation WHERE id = ?1",
                [clean.operation_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(clean_error, None);
        assert_eq!(clean_details, 0);
    }

    /// A move never carries Code Hangar's own backup copies away (the
    /// backup would stay listed as verified with its folder emptied). A plan
    /// holding one is refused whole before anything is journaled; the same
    /// move without it runs; a journal that can't be read refuses too.
    #[test]
    fn a_move_never_takes_a_live_backup_copy() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let backup_folder = project.join("_backup");
        fs::create_dir_all(&backup_folder).unwrap();
        let ordinary = project.join("a.txt");
        let copy = backup_folder.join("a.txt");
        fs::write(&ordinary, b"ordinary").unwrap();
        fs::write(&copy, b"only copy").unwrap();
        let conn = journaled_conn();
        conn.execute(
            "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
             VALUES(3, 'standard', ?1, ?2, 9, 1, '2026-01-01T00:00:00Z')",
            params![
                backup_folder.to_string_lossy(),
                backup_folder
                    .join("codehangar-backup-manifest.json")
                    .to_string_lossy()
            ],
        )
        .unwrap();
        let holding = dir.path().join("recovery");
        let request = |items: Vec<QuarantineItem>| QuarantineRequest {
            quarantine_root: &holding,
            items,
            plan_json: "{}".to_string(),
            target_node_id: None,
            target_fingerprint: None,
            backup_id: 0,
            cleanup_root: None,
            include_protected: false,
            reparse_links: Vec::new(),
        };
        let refused = quarantine(
            &conn,
            request(vec![
                reviewed_item(&ordinary, "a.txt"),
                reviewed_item(&copy, "_backup/a.txt"),
            ]),
        )
        .unwrap_err();
        assert!(
            matches!(refused, QuarantineError::HeldCopy { .. }),
            "{refused}"
        );
        let operations: i64 = conn
            .query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))
            .unwrap();
        assert_eq!(operations, 0, "nothing is journaled");
        assert_eq!(fs::read(&ordinary).unwrap(), b"ordinary");
        assert_eq!(fs::read(&copy).unwrap(), b"only copy");

        let moved = quarantine(&conn, request(vec![reviewed_item(&ordinary, "a.txt")])).unwrap();
        assert_eq!(moved.moved, 1);
        assert_eq!(fs::read(&copy).unwrap(), b"only copy");

        let other = project.join("b.txt");
        fs::write(&other, b"bravo").unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             ALTER TABLE backup RENAME TO backup_old;
             CREATE TABLE backup(id INTEGER PRIMARY KEY, other TEXT);",
        )
        .unwrap();
        let unreadable =
            quarantine(&conn, request(vec![reviewed_item(&other, "b.txt")])).unwrap_err();
        assert!(
            matches!(unreadable, QuarantineError::HeldCopiesUnreadable(_)),
            "{unreadable}"
        );
        assert_eq!(fs::read(&other).unwrap(), b"bravo");
    }

    /// One downloaded file (a Zone.Identifier download mark) doesn't
    /// stop the whole move. The move is a rename, so the mark
    /// goes with the file into the recovery folder and back on restore. A
    /// file with any other hidden stream is still refused, never stripped.
    #[cfg(windows)]
    #[test]
    fn a_download_marked_file_moves_and_restores_with_its_mark() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let holding = dir.path().join("recovery");
        fs::create_dir_all(&project).unwrap();
        let marked = project.join("downloaded.zip");
        fs::write(&marked, b"zip bytes").unwrap();
        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        fs::write(format!("{}:Zone.Identifier", marked.display()), mark).unwrap();
        let extra = project.join("tagged.txt");
        fs::write(&extra, b"tagged").unwrap();
        fs::write(format!("{}:private", extra.display()), b"hidden data").unwrap();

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
        // Any other stream is refused before a move is even planned.
        assert!(crate::inspect_local_mutation_file_allowing_download_mark(&extra).is_err());

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &holding,
                items: vec![item(&marked, "downloaded.zip")],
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
            (1, 0),
            "{:?}",
            result.entries
        );
        assert!(!marked.exists());
        let held = holding
            .join(format!("op-{}", result.operation_id))
            .join("downloaded.zip");
        assert_eq!(fs::read(&held).unwrap(), b"zip bytes");
        assert_eq!(
            fs::read(format!("{}:Zone.Identifier", held.display())).unwrap(),
            mark,
            "the download mark travels with the moved file"
        );

        let entry_id: i64 = conn
            .query_row(
                "SELECT id FROM quarantine_entry WHERE operation_id = ?1",
                [result.operation_id],
                |row| row.get(0),
            )
            .unwrap();
        crate::restore_entry(&conn, entry_id).unwrap();
        assert_eq!(fs::read(&marked).unwrap(), b"zip bytes");
        assert_eq!(
            fs::read(format!("{}:Zone.Identifier", marked.display())).unwrap(),
            mark,
            "a restore brings the download mark back"
        );

        // A file with another hidden stream isn't moved, and keeps that stream.
        let (stamp, hash) = crate::inspect_review_delete_file(&extra)
            .map(|facts| (facts.stamp, facts.blake3))
            .unwrap();
        let refused = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &holding,
                items: vec![QuarantineItem {
                    source: extra.clone(),
                    relative: "tagged.txt".to_string(),
                    expected_source_stamp: stamp,
                    backup_hash: hash,
                }],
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
        assert_eq!((refused.moved, refused.failed), (0, 1));
        assert_eq!(fs::read(&extra).unwrap(), b"tagged");
        assert_eq!(
            fs::read(format!("{}:private", extra.display())).unwrap(),
            b"hidden data"
        );
    }

    #[test]
    fn quarantine_moves_same_volume_and_journals() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        fs::create_dir_all(project.join("output")).unwrap();
        let target = project.join("output/render.bin");
        fs::write(&target, b"render payload").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![reviewed_item(&target, "output/render.bin")],
                plan_json: "{\"schema\":\"operation_plan/1\"}".to_string(),
                target_node_id: Some(7),
                target_fingerprint: Some("fp".to_string()),
                backup_id: 0,
                cleanup_root: None,
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();

        assert_eq!(result.moved, 1);
        assert_eq!(result.failed, 0);
        // Same-volume rename frees no space yet.
        assert_eq!(result.space_recovered, 0);
        assert_eq!(result.entries[0].outcome, ItemOutcome::Moved);

        // Source moved out, copy present in quarantine (under the per-operation
        // namespace), content preserved.
        assert!(!target.exists());
        let moved = fs::read(
            quarantine_root
                .join(format!("op-{}", result.operation_id))
                .join("output/render.bin"),
        )
        .unwrap();
        assert_eq!(moved, b"render payload");

        // Journal: operation done, one done item, one quarantine_entry.
        let op_status: String = conn
            .query_row(
                "SELECT status FROM operation WHERE id = ?1",
                [result.operation_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(op_status, "done");
        let done_items: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM operation_item WHERE operation_id = ?1 AND status = 'done'",
                [result.operation_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(done_items, 1);
        let entries: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM quarantine_entry WHERE operation_id = ?1 AND status = 'quarantined'",
                [result.operation_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(entries, 1);
    }

    #[test]
    fn a_file_moved_but_not_checked_is_still_listed_and_can_go_back() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let target = project.join("notes.md");
        fs::write(&target, b"the only copy").unwrap();
        let conn = journaled_conn();
        let items = vec![reviewed_item(&target, "notes.md")];

        bound_fs::set_test_fault(Some(bound_fs::FaultPoint::AfterRenameBeforeProof));
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &dir.path().join("quarantine"),
                items,
                plan_json: "{}".to_string(),
                target_node_id: Some(7),
                target_fingerprint: Some("fp".to_string()),
                backup_id: 0,
                cleanup_root: None,
                include_protected: false,
                reparse_links: Vec::new(),
            },
        );
        bound_fs::set_test_fault(None);
        let result = result.unwrap();

        // It isn't a clean move, and it isn't "nothing moved" either: the file is there.
        assert_eq!((result.moved, result.failed), (0, 1));
        let held = PathBuf::from(result.entries[0].quarantine_path.as_ref().unwrap());
        assert!(!target.exists());
        assert_eq!(fs::read(&held).unwrap(), b"the only copy");
        assert!(result.entries[0]
            .detail
            .as_ref()
            .unwrap()
            .contains("is in the recovery folder"));

        // Recovery lists it, and restoring proves the same file and bytes.
        let entry_id: i64 = conn
            .query_row(
                "SELECT id FROM quarantine_entry WHERE status = 'quarantined' AND quarantine_path = ?1",
                [held.to_string_lossy()],
                |row| row.get(0),
            )
            .unwrap();
        crate::restore::restore_entry(&conn, entry_id).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"the only copy");
        assert!(!held.exists());
    }

    #[test]
    fn quarantine_rejects_a_same_bytes_leaf_replacement_before_journaling_a_move() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("project/output/render.bin");
        let displaced = dir.path().join("reviewed-original.bin");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"identical bytes").unwrap();
        let reviewed = reviewed_item(&target, "output/render.bin");

        // Keep the reviewed object alive under another name so the filesystem cannot
        // reuse its file id, then put byte-identical content at the authorised path.
        fs::rename(&target, &displaced).unwrap();
        fs::write(&target, b"identical bytes").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &dir.path().join("holding"),
                items: vec![reviewed],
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

        assert_eq!(result.moved, 0);
        assert_eq!(result.failed, 1);
        assert_eq!(fs::read(&target).unwrap(), b"identical bytes");
        assert_eq!(fs::read(&displaced).unwrap(), b"identical bytes");
        let held_entries: i64 = conn
            .query_row("SELECT COUNT(*) FROM quarantine_entry", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(held_entries, 0);
    }

    #[cfg(windows)]
    #[test]
    fn directory_cleanup_is_pending_before_handle_disposition_and_blocks_replacement() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("journal.sqlite3");
        let conn = Connection::open(&db_path).unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        let project = dir.path().join("project");
        let target = project.join("a/render.bin");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"render").unwrap();

        let observed = Arc::new(AtomicBool::new(false));
        let observed_hook = Arc::clone(&observed);
        let hook_db = db_path.clone();
        crate::bound_fs::set_test_hook(Some(Arc::new(move |point, path| {
            if point != crate::bound_fs::RacePoint::AfterDirectoryBoundBeforeDisposition
                || observed_hook.swap(true, Ordering::SeqCst)
            {
                return;
            }
            let audit = Connection::open(&hook_db).unwrap();
            let pending: i64 = audit
                .query_row(
                    "SELECT COUNT(*) FROM operation_item
                     WHERE action = 'remove_dir' AND from_path = ?1 AND status = 'pending'",
                    [path.to_string_lossy().to_string()],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                pending, 1,
                "directory disposition ran before durable intent"
            );

            let replacement = path.with_extension("raced-away");
            assert!(
                fs::rename(path, &replacement).is_err(),
                "the bound directory was replaceable before disposition"
            );
            assert!(!replacement.exists());
        })));

        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &dir.path().join("holding"),
                items: vec![reviewed_item(&target, "a/render.bin")],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: Some(project.clone()),
                include_protected: false,
                reparse_links: Vec::new(),
            },
        );
        crate::bound_fs::set_test_hook(None);
        let result = result.unwrap();

        assert!(observed.load(Ordering::SeqCst));
        assert_eq!(result.failed, 0);
        assert_eq!(result.removed_dirs, 2);
        assert!(!project.exists());
        let unfinished: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM operation_item
                 WHERE operation_id = ?1 AND action = 'remove_dir' AND status != 'done'",
                [result.operation_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(unfinished, 0);
    }

    #[test]
    fn journal_records_non_verbatim_paths() {
        // The `\\?\` extended-length form is used ONLY at the fs-call boundary; the journal
        // must keep the ordinary user-visible path so a later restore targets the real
        // original location. Assert every recorded path (operation_item + quarantine_entry)
        // is non-verbatim, regardless of platform (the prefix is a Windows concern, but the
        // check is a cheap, portable guard against a verbatim alias ever leaking into the DB).
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        fs::create_dir_all(project.join("output")).unwrap();
        let target = project.join("output/render.bin");
        fs::write(&target, b"render payload").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![reviewed_item(&target, "output/render.bin")],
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
        assert_eq!(result.moved, 1);

        let paths: Vec<String> = {
            let mut out = Vec::new();
            let mut stmt = conn
                .prepare("SELECT from_path, to_path FROM operation_item WHERE operation_id = ?1")
                .unwrap();
            let rows = stmt
                .query_map([result.operation_id], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                })
                .unwrap();
            for row in rows {
                let (from, to) = row.unwrap();
                out.extend(from);
                out.extend(to);
            }
            let (orig, held): (String, String) = conn
                .query_row(
                    "SELECT original_path, quarantine_path FROM quarantine_entry WHERE operation_id = ?1",
                    [result.operation_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            out.push(orig);
            out.push(held);
            out
        };
        assert!(!paths.is_empty());
        for path in &paths {
            assert!(
                !path.starts_with(r"\\?\"),
                "journal stored a verbatim path (restore would target the wrong location): {path}"
            );
        }
        // The recorded held path is the real, restorable location on disk.
        let held = &paths[paths.len() - 1];
        assert!(std::path::Path::new(held).exists());
    }

    #[test]
    fn quarantine_refuses_a_holding_root_inside_the_target() {
        // When the move will recursively empty the target (cleanup_root = the project), a
        // holding root inside that tree would relocate the held copies into the very folder
        // being emptied. Refuse before journaling anything.
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        // Holding folder sits INSIDE the project being emptied.
        let quarantine_root = project.join(".holding");
        fs::create_dir_all(project.join("output")).unwrap();
        let target = project.join("output/render.bin");
        fs::write(&target, b"render payload").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![reviewed_item(&target, "output/render.bin")],
                plan_json: "{\"schema\":\"operation_plan/1\"}".to_string(),
                target_node_id: Some(7),
                target_fingerprint: Some("fp".to_string()),
                backup_id: 0,
                cleanup_root: Some(project.clone()),
                include_protected: false,
                reparse_links: Vec::new(),
            },
        );

        assert!(matches!(
            result,
            Err(QuarantineError::HoldingInsideTarget { .. })
        ));
        // Refused before journaling: no operation row written, source untouched.
        let ops: i64 = conn
            .query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))
            .unwrap();
        assert_eq!(ops, 0);
        assert!(target.exists());
    }

    #[test]
    fn two_operations_sharing_a_relative_path_do_not_collide() {
        // Two projects each have a file at the same project-relative path; both are
        // quarantined into the SAME holding folder. The per-operation namespace must
        // keep the held copies distinct so the second move cannot destroy the first
        // entry's only held copy.
        let dir = tempfile::tempdir().unwrap();
        let holding = dir.path().join("holding");
        let conn = journaled_conn();

        let make = |name: &str, bytes: &[u8]| {
            let src = dir.path().join(name).join("output/render.bin");
            fs::create_dir_all(src.parent().unwrap()).unwrap();
            fs::write(&src, bytes).unwrap();
            src
        };
        let a = make("projectA", b"AAAA");
        let b = make("projectB", b"BBBB");

        let run = |src: &std::path::Path| {
            quarantine(
                &conn,
                QuarantineRequest {
                    quarantine_root: &holding,
                    items: vec![reviewed_item(src, "output/render.bin")],
                    plan_json: "{}".to_string(),
                    target_node_id: None,
                    target_fingerprint: None,
                    backup_id: 0,
                    cleanup_root: None,
                    include_protected: false,
                    reparse_links: Vec::new(),
                },
            )
            .unwrap()
        };
        let ra = run(&a);
        let rb = run(&b);

        let held = |op_id: i64| -> String {
            conn.query_row(
                "SELECT quarantine_path FROM quarantine_entry WHERE operation_id = ?1",
                [op_id],
                |row| row.get(0),
            )
            .unwrap()
        };
        let pa = held(ra.operation_id);
        let pb = held(rb.operation_id);

        // Distinct holding paths, each with its own correct bytes — no overwrite.
        assert_ne!(pa, pb);
        assert_eq!(fs::read(&pa).unwrap(), b"AAAA");
        assert_eq!(fs::read(&pb).unwrap(), b"BBBB");
    }

    #[test]
    fn quarantine_refuses_any_reparse_request_before_journaling_or_moving_files() {
        let dir = tempfile::tempdir().unwrap();
        let regular = dir.path().join("listed-reparse");
        fs::create_dir_all(&regular).unwrap();
        fs::write(regular.join("must-survive.txt"), b"data").unwrap();
        let source = dir.path().join("ordinary.bin");
        fs::write(&source, b"must not move").unwrap();
        let conn = journaled_conn();

        // Link removal is not faithfully reversible yet. Even with a valid ordinary
        // file in the same request, refuse at the function boundary: no path probe,
        // journal row, holding object, or ordinary-file move may happen first.
        let error = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &dir.path().join("holding"),
                items: vec![reviewed_item(&source, "ordinary.bin")],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: None,
                include_protected: true,
                reparse_links: vec![regular.clone()],
            },
        )
        .unwrap_err();

        assert!(matches!(error, QuarantineError::ReparseRemovalDisabled));
        assert_eq!(fs::read(&source).unwrap(), b"must not move");
        assert!(regular.join("must-survive.txt").exists());
        let operation_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))
            .unwrap();
        assert_eq!(operation_count, 0);
    }

    #[test]
    fn cross_volume_copy_delete_verifies_then_frees() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("asset.bin");
        let to = dir.path().join("q/asset.bin");
        fs::write(&from, b"cross volume payload").unwrap();

        // Force the copy_delete strategy (cross-volume behaviour) on one volume.
        let (outcome, bytes, recovered) =
            execute_move(&from, &to, MoveStrategy::CopyDelete).unwrap();

        assert_eq!(outcome, ItemOutcome::Copied);
        assert_eq!(recovered, bytes);
        // Crash-consistency: execute_move copies + verifies but does NOT delete the source — the
        // caller removes it only AFTER the held copy is journaled, so a crash never leaves the
        // source gone with the copy unrecorded. The verified copy is at `to`; the source remains.
        assert!(from.exists());
        assert_eq!(fs::read(&to).unwrap(), b"cross volume payload");
    }

    #[test]
    fn source_unlink_controls_cross_volume_recovered_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let removable = dir.path().join("removable.bin");
        fs::write(&removable, b"1234567").unwrap();

        let removed = finalize_source_removal("copy_delete", &removable, 7);
        assert_eq!(removed.recovered, 7);
        assert!(removed.error.is_none());
        assert!(!removable.exists());

        let missing = dir.path().join("could-not-remove.bin");
        let failed = finalize_source_removal("copy_delete", &missing, 99);
        assert_eq!(failed.recovered, 0);
        assert!(failed
            .error
            .as_deref()
            .is_some_and(|error| error.contains("original could not be removed")));
    }

    #[test]
    fn protected_and_sensitive_paths_are_never_moved() {
        let dir = tempfile::tempdir().unwrap();
        let quarantine_root = dir.path().join("quarantine");
        let secret = dir.path().join("credentials.json");
        fs::write(&secret, b"{\"token\":\"x\"}").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![reviewed_item(&secret, "credentials.json")],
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

        assert_eq!(result.moved, 0);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.entries[0].outcome, ItemOutcome::SkippedProtected);
        // The sensitive file is untouched.
        assert!(secret.exists());
        assert_eq!(fs::read(&secret).unwrap(), b"{\"token\":\"x\"}");
    }

    #[test]
    fn recursive_cleanup_removes_empty_dirs_but_keeps_dirs_with_skipped_content() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        // A normal file deep in the tree (will move out), and a sensitive file
        // (skipped) whose directory must survive.
        let deep = project.join("a/b/render.bin");
        fs::create_dir_all(deep.parent().unwrap()).unwrap();
        fs::write(&deep, b"render").unwrap();
        let secret = project.join("config/credentials.json");
        fs::create_dir_all(secret.parent().unwrap()).unwrap();
        fs::write(&secret, b"{}").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![
                    reviewed_item(&deep, "a/b/render.bin"),
                    reviewed_item(&secret, "config/credentials.json"),
                ],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: Some(project.clone()),
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();

        assert_eq!(result.moved, 1); // render moved
        assert_eq!(result.skipped, 1); // credentials skipped (sensitive)
        assert!(result.removed_dirs >= 2); // project/a/b and project/a emptied

        // The moved file's now-empty directories are gone.
        assert!(!project.join("a/b").exists());
        assert!(!project.join("a").exists());
        // The skipped sensitive file and its directory survive.
        assert!(secret.exists());
        assert!(project.join("config").exists());
        // The project root is NOT removed — it still holds config/.
        assert!(project.exists());
    }

    /// A Stop during a folder move must not run the empty-folder cleanup:
    /// it would remove the subfolders the moved files had emptied, fail on the
    /// project folder (still holding the files the stop left alone) and mark
    /// the stopped move failed, so the caller would report "Move is incomplete"
    /// instead of putting the moved files back. A stopped move removes no
    /// folder at all and ends `done`.
    #[test]
    fn a_stopped_folder_move_removes_no_folder_and_is_not_a_failure() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct StopBeforeSecondItem(AtomicUsize);
        impl MutationWatcher for StopBeforeSecondItem {
            fn step(&self, _step: &MutationStep) {}
            fn cancelled(&self) -> bool {
                self.0.fetch_add(1, Ordering::SeqCst) >= 1
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        let first = project.join("a/first.bin");
        let second = project.join("b/second.bin");
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::create_dir_all(second.parent().unwrap()).unwrap();
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();

        let conn = journaled_conn();
        let result = quarantine_watched(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![
                    reviewed_item(&first, "a/first.bin"),
                    reviewed_item(&second, "b/second.bin"),
                ],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: Some(project.clone()),
                include_protected: false,
                reparse_links: Vec::new(),
            },
            &StopBeforeSecondItem(AtomicUsize::new(0)),
        )
        .unwrap();

        assert!(result.cancelled);
        assert_eq!((result.moved, result.failed, result.not_reached), (1, 0, 1));
        assert_eq!(result.removed_dirs, 0, "a stop removes no folder");
        assert!(!first.exists(), "the first file moved before the stop");
        assert!(
            project.join("a").is_dir(),
            "the folder the first file left stays, ready for it to come back"
        );
        assert_eq!(fs::read(&second).unwrap(), b"second");
        let (status, error, cleanup_rows): (String, Option<String>, i64) = conn
            .query_row(
                "SELECT status, error,
                        (SELECT COUNT(*) FROM operation_item
                         WHERE operation_id = ?1 AND action = 'remove_dir')
                 FROM operation WHERE id = ?1",
                [result.operation_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "done");
        assert_eq!(error, None);
        assert_eq!(cleanup_rows, 0);
    }

    /// A failed write of the folder record must not return from
    /// the cleanup with the `remove_dir` item `pending` and the move
    /// `executing`, which would block every later move, restore and delete until a
    /// restart. The record is left out (the row reads as one written
    /// before recording existed) and the move finishes.
    #[test]
    fn a_folder_record_that_cannot_be_written_never_wedges_the_move() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let file = project.join("a/only.bin");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"only").unwrap();

        let conn = journaled_conn();
        conn.execute_batch(
            "CREATE TEMP TRIGGER refuse_folder_record
             BEFORE UPDATE OF directory_metadata ON operation_item
             BEGIN
                 SELECT RAISE(ABORT, 'injected journal failure');
             END;",
        )
        .unwrap();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &dir.path().join("quarantine"),
                items: vec![reviewed_item(&file, "a/only.bin")],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: Some(project.clone()),
                include_protected: false,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            (result.moved, result.failed, result.removed_dirs),
            (1, 0, 2)
        );
        assert!(!project.exists(), "the folders were removed as before");
        let (status, unsettled, recorded): (String, i64, i64) = conn
            .query_row(
                "SELECT status,
                        (SELECT COUNT(*) FROM operation_item
                         WHERE operation_id = ?1 AND status = 'pending'),
                        (SELECT COUNT(*) FROM operation_item
                         WHERE operation_id = ?1 AND directory_metadata IS NOT NULL)
                 FROM operation WHERE id = ?1",
                [result.operation_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "done");
        assert_eq!(unsettled, 0, "no item left pending");
        assert_eq!(recorded, 0, "no record: restored as before");
    }

    #[test]
    fn empty_completely_moves_sensitive_files_and_clears_the_folder() {
        // With include_protected = true (the explicit opt-in), the sensitive file is
        // moved out like any other file and the whole project folder is emptied.
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        let deep = project.join("a/b/render.bin");
        fs::create_dir_all(deep.parent().unwrap()).unwrap();
        fs::write(&deep, b"render").unwrap();
        let secret = project.join("config/credentials.json");
        fs::create_dir_all(secret.parent().unwrap()).unwrap();
        fs::write(&secret, b"{}").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![
                    reviewed_item(&deep, "a/b/render.bin"),
                    reviewed_item(&secret, "config/credentials.json"),
                ],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: Some(project.clone()),
                include_protected: true,
                reparse_links: Vec::new(),
            },
        )
        .unwrap();

        // Both files moved (nothing skipped); the sensitive file is now in the holding
        // area, not in the project.
        assert_eq!(result.moved, 2);
        assert_eq!(result.skipped, 0);
        assert!(!secret.exists());
        assert!(!deep.exists());
        // The whole project folder is gone from disk.
        assert!(!project.exists());
    }

    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
        if !dir.exists() {
            return;
        }
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    #[test]
    fn held_copies_are_always_journaled_no_orphans() {
        // CRASH-CONSISTENCY invariant: no held copy may sit in the holding area without a
        // quarantine_entry row referencing it — Recover reads quarantine_entry only, so an
        // un-journaled held file is an invisible orphan. Quarantine must journal an entry for
        // every file it relocates, and every entry must point at a file that exists on disk.
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        let a = project.join("a/one.bin");
        let b = project.join("b/two.bin");
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        fs::write(&a, b"AAAA").unwrap();
        fs::write(&b, b"BBBB").unwrap();

        let conn = journaled_conn();
        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![
                    reviewed_item(&a, "a/one.bin"),
                    reviewed_item(&b, "b/two.bin"),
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
        assert_eq!(result.moved, 2);
        assert_eq!(result.failed, 0);

        // Every quarantine_entry references a held copy that exists on disk.
        let mut entry_paths: Vec<PathBuf> = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT quarantine_path FROM quarantine_entry WHERE operation_id = ?1")
                .unwrap();
            let rows = stmt
                .query_map([result.operation_id], |row| row.get::<_, String>(0))
                .unwrap();
            for row in rows {
                let path = PathBuf::from(row.unwrap());
                assert!(
                    path.exists(),
                    "entry references a missing held copy: {path:?}"
                );
                entry_paths.push(path);
            }
        }
        assert_eq!(entry_paths.len(), 2);

        // Conversely, every file physically in the holding area is referenced by an entry —
        // no orphaned held copy without a DB row.
        let mut held_files = Vec::new();
        collect_files(&quarantine_root, &mut held_files);
        assert_eq!(held_files.len(), 2, "unexpected held-file count");
        for held in &held_files {
            assert!(
                entry_paths.iter().any(|p| p == held),
                "held file has no quarantine_entry (orphan): {held:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn source_removal_failure_keeps_both_copies_and_journals_zero_recovered() {
        // Reproduce the cross-volume Ok-arm failure branch deterministically: execute_move
        // writes + verifies the held copy WITHOUT unlinking the source; quarantine() journals
        // the entry FIRST, then the source unlink fails. Both copies must remain, and the entry
        // must be present with space_recovered corrected to 0 (nothing was actually freed).
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("project/asset.bin");
        let dest = dir.path().join("holding/op-1/asset.bin");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"verified payload").unwrap();

        // Force the copy_delete path directly (as cross_volume_copy_delete_verifies_then_frees
        // does): the held copy is written + verified and the source is left in place.
        let (outcome, bytes, recovered) =
            execute_move(&source, &dest, MoveStrategy::CopyDelete).unwrap();
        assert_eq!(outcome, ItemOutcome::Copied);
        assert!(
            source.exists() && dest.exists(),
            "execute_move must not unlink the source"
        );

        let conn = journaled_conn();
        conn.execute(
            "INSERT INTO operation(kind, status, plan_json, created_at)
             VALUES('quarantine', 'executing', '{}', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let op_id = conn.last_insert_rowid();
        // Journal the held copy FIRST with the optimistic recovered=bytes, mirroring the order
        // quarantine() now uses (insert before unlink).
        insert_quarantine_entry(
            &conn,
            op_id,
            &source.to_string_lossy(),
            &dest.to_string_lossy(),
            "asset.bin",
            bytes,
            recovered,
            0,
            None,
        )
        .unwrap();

        // Hold an exclusive handle (share_mode 0) so DeleteFileW hits a sharing violation and
        // the unlink fails while the source stays on disk (the same lock t04 uses to block a
        // rename). Modern std clears the read-only attribute before deleting, so an exclusive
        // handle — not a read-only bit — is the reliable way to force the failure.
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&source)
            .unwrap();

        let removal = finalize_source_removal("copy_delete", &source, recovered);
        assert!(removal.error.is_some(), "locked source unlink must fail");
        assert_eq!(removal.recovered, 0);
        record_source_removal_failure(
            &conn,
            op_id,
            &source.to_string_lossy(),
            &dest.to_string_lossy(),
            "asset.bin",
            bytes,
            None,
            removal.error.as_deref().unwrap(),
        )
        .unwrap();

        // Both copies remain; the entry is present with zeroed recovery and the failure note.
        assert!(source.exists(), "source must survive a failed unlink");
        assert!(dest.exists(), "held copy must survive");
        let (status, space, manifest): (String, i64, String) = conn
            .query_row(
                "SELECT status, space_recovered, manifest_json FROM quarantine_entry WHERE operation_id = ?1",
                [op_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "quarantined");
        assert_eq!(space, 0, "recovered bytes must be corrected to 0");
        assert!(manifest.contains("source_removal_error"));

        drop(lock);
    }

    #[test]
    fn a_failed_entry_insert_never_loses_the_bytes() {
        // Ordering guarantee: if the quarantine_entry INSERT fails mid-operation, quarantine()
        // returns Err BEFORE the source is unlinked (insert precedes finalize_source_removal),
        // so the bytes are never lost — they remain at the source (cross-volume: not yet
        // unlinked) or as the single held copy (same-volume rename already relocated them). The
        // operation stays 'executing' for recovery. A failed entry insert can never destroy the
        // only copy.
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let quarantine_root = dir.path().join("quarantine");
        let src = project.join("payload.bin");
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, b"irreplaceable").unwrap();

        let conn = journaled_conn();
        // Drop the entry table so insert_quarantine_entry fails AFTER the move + 'done' update.
        conn.execute("DROP TABLE quarantine_entry", []).unwrap();

        let result = quarantine(
            &conn,
            QuarantineRequest {
                quarantine_root: &quarantine_root,
                items: vec![reviewed_item(&src, "payload.bin")],
                plan_json: "{}".to_string(),
                target_node_id: None,
                target_fingerprint: None,
                backup_id: 0,
                cleanup_root: None,
                include_protected: false,
                reparse_links: Vec::new(),
            },
        );
        assert!(
            result.is_err(),
            "a failed entry insert must surface as an error"
        );

        // The bytes survive somewhere recoverable: at the source, or as the single held copy.
        let mut held_files = Vec::new();
        collect_files(&quarantine_root, &mut held_files);
        let held_survived = held_files
            .iter()
            .any(|p| fs::read(p).map(|b| b == b"irreplaceable").unwrap_or(false));
        let source_survived = src.exists() && fs::read(&src).unwrap() == b"irreplaceable";
        assert!(
            source_survived || held_survived,
            "the only copy of the bytes was lost on a failed entry insert"
        );

        // The operation was never finalized, so recovery can still reconcile it.
        let op_status: String = conn
            .query_row(
                "SELECT status FROM operation ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(op_status, "executing");
    }
}
