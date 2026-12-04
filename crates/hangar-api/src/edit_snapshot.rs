#[cfg(feature = "agent_automation")]
use hangar_core::AiEditSessionSummary;
use hangar_core::{
    EditSnapshotRestoreResult, EditSnapshotSummary, SessionChangeCoverage, SessionChangeEdit,
    SessionChangeSet, SessionDiffHunk, SessionDiffLine, SessionFileChange, SessionFileReality,
};
use hangar_db::{Db, DbError, DbResult};
use hangar_mutation::START_OVER_UNLINKED_ID;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;
const LEDGER_DIFF_LINE_CAP: usize = 4_000;
const LEDGER_LINE_CHAR_CAP: usize = 16_384;

#[derive(Debug)]
pub(crate) struct WriteOutcome {
    pub previous: String,
    previous_had_incomplete_character: bool,
    pub snapshot_id: i64,
    pub after_hash: String,
    pub ledger_warning: Option<String>,
}

/// Why a saved previous version can't be used, in words that fit the edit
/// screens. The BackupError texts are written for backups made before a move
/// ("Back up again."), which is not a step the person can take here.
fn previous_version_problem(error: &hangar_mutation::BackupError) -> String {
    use hangar_mutation::BackupError;
    match error {
        BackupError::PayloadUnusable { reason, .. } => reason.clone(),
        BackupError::NotCovered(_) => "it doesn't include this file".to_string(),
        BackupError::BackupNotFound(_) => "Code Hangar has no record of it any more".to_string(),
        BackupError::BackupNotVerified(_) => "it was never fully checked".to_string(),
        BackupError::ManifestUnreadable(detail) => {
            format!("its list of saved files can't be read: {detail}")
        }
        other => other.to_string(),
    }
}

struct SnapshotWrite<'a> {
    node_id: i64,
    project_id: i64,
    target: &'a Path,
    content: &'a str,
    origin: &'a str,
    session_id: Option<&'a str>,
    expected_before_hash: Option<&'a str>,
    /// The project folders the file belongs to. A file with more than one
    /// name is saved only when every name is inside them and none is private
    /// or protected: the in-place write changes the text under all of them.
    project_roots: &'a [String],
    /// Restoring over a file an in-place write may have left incomplete: the
    /// current bytes are kept as a previous version as they are, even when
    /// they are no longer valid text (a torn write can split a character).
    /// Identity and hash are still checked. Set only by `restore_snapshot`
    /// when the file's newest version is still 'prepared'.
    allow_unreadable_current: bool,
}

/// Saving an edit and restoring a previous version write a backup record, a
/// previous-version record and a saved copy. They hold
/// Start over's own lock for reading for the whole write, and check for a
/// waiting start over under it. So Start over never saves its request (and its
/// copy of Recovery) in the middle of an edit, and an edit that waited for
/// Start over is refused. It is not the lock cleanup checks, backups, moves,
/// restores and deletes hold, so a save never waits for one of those. Taken
/// only here, by `write_file_with_snapshot` and `restore_snapshot`, never by
/// their callers: a thread must not take this lock for reading twice.
fn edit_gate(state: &super::AppState) -> Result<std::sync::RwLockReadGuard<'_, ()>, String> {
    let guard = state
        .start_over_gate
        .read()
        .map_err(|_| super::INTERNAL_LOCK_ERROR.to_string())?;
    super::start_over::ensure_recovery_is_back_before_editing(state)?;
    Ok(guard)
}

fn pin_project_root_chains(
    project_paths: &[String],
    action: &str,
) -> Result<Vec<fs::File>, String> {
    let mut pins = Vec::new();
    for project_path in project_paths {
        let mut chain = hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(Path::new(
            project_path,
        ))
        .map_err(|_| {
            format!(
                "{action}: a project folder changed or could not be pinned safely. Nothing changed."
            )
        })?;
        pins.append(&mut chain);
    }
    Ok(pins)
}

fn read_local_bytes(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let file = hangar_fs::open_local_file_no_recall(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > max_bytes as u64 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "local file is not a regular file within the allowed size",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "local file grew beyond the allowed size",
        ));
    }
    Ok(bytes)
}

pub(crate) fn write_file_with_snapshot(
    state: &super::AppState,
    node_id: i64,
    content: &str,
    origin: &str,
    session_id: Option<&str>,
    expected_before_hash: Option<&str>,
) -> Result<WriteOutcome, String> {
    let _gate = edit_gate(state)?;
    validate_edit_content(content)?;
    let origin = validate_origin(origin)?;
    let (path, project_paths) = super::resolve_ai_explain_inventory_target(state, node_id)?;
    let project_paths = super::validate_ai_explain_disk_target(&path, &project_paths)?;
    let _project_root_pins = pin_project_root_chains(&project_paths, "Not saved")?;
    let db = state.db()?;
    // The owner is chosen as the version list chooses it: a temporary look
    // (an ad-hoc root left by an older Viewer) is never the owning project.
    let project_id = db
        .with_recovery_writer(|conn| save_owner_project_id(conn, node_id))
        .map_err(super::to_message)?
        .ok_or_else(|| "Not saved: the file is no longer attached to a project.".to_string())?;
    let project = db
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| "Not saved: that project is no longer in Code Hangar.".to_string())?;
    let snapshot_root = snapshot_root(state)?;
    let mut outcome = db
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            // Versions kept by Start over join this file's own before the
            // new one is counted against the per-file limit.
            relink_for_node(conn, node_id)?;
            // Checked again just before anything is recorded: another Code
            // Hangar process (a connected AI app) doesn't share the lock.
            super::start_over::ensure_recovery_is_back_before_editing(state)
                .map_err(DbError::Message)?;
            snapshot_and_write_with_conn(
                conn,
                &snapshot_root,
                SnapshotWrite {
                    node_id,
                    project_id,
                    target: Path::new(&path),
                    content,
                    origin,
                    session_id,
                    expected_before_hash,
                    allow_unreadable_current: false,
                    project_roots: &project_paths,
                },
            )
            .map_err(DbError::Message)
        })
        .map_err(super::to_message)?;
    outcome.ledger_warning = retain_in_app_change(
        &db,
        project_id,
        node_id,
        Path::new(&project.path),
        Path::new(&path),
        &outcome.previous,
        content,
        origin,
        session_id,
        outcome.snapshot_id,
        &outcome.after_hash,
    )
    .err();
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn retain_in_app_change(
    db: &Db,
    project_id: i64,
    node_id: i64,
    project_root: &Path,
    target: &Path,
    before: &str,
    after: &str,
    origin: &str,
    session_id: Option<&str>,
    snapshot_id: i64,
    after_hash: &str,
) -> Result<(), String> {
    let Some(change_set) = build_in_app_change_set(project_root, target, before, after, origin)
    else {
        return Ok(());
    };
    let before_hash = blake3::hash(before.as_bytes()).to_hex().to_string();
    db.store_change_evidence(
        project_id,
        Some(node_id),
        &format!("codehangar:{node_id}:{snapshot_id}"),
        Some(chrono::Utc::now().timestamp_millis()),
        Some(origin),
        session_id,
        Some(&before_hash),
        Some(after_hash),
        &change_set,
    )
    .map(|_| ())
    .map_err(|error| {
        format!(
            "The file was saved and its previous version is kept, but Code Hangar couldn't add this change to Saved from earlier reviews ({error})."
        )
    })
}

pub(crate) fn list_snapshots(
    state: &super::AppState,
    node_id: i64,
    limit: usize,
) -> Result<Vec<EditSnapshotSummary>, String> {
    list_snapshots_page(state, node_id, limit, None)
}

/// One page of a file's previous versions, newest first. A file keeps every
/// previous version (no limit), so the list is read in pages: `before_id`
/// continues after the last version of the previous page.
pub(crate) fn list_snapshots_page(
    state: &super::AppState,
    node_id: i64,
    limit: usize,
    before_id: Option<i64>,
) -> Result<Vec<EditSnapshotSummary>, String> {
    // Versions kept by Start over, or of a project removed from the list, wait
    // under a placeholder id until they are linked again; no real file has it,
    // so it never lists them.
    if node_id <= 0 {
        return Ok(Vec::new());
    }
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            relink_for_node(conn, node_id)?;
            load_snapshot_summaries_before(conn, node_id, limit, before_id).map_err(DbError::from)
        })
        .map_err(super::to_message)
}

// Both the proposed edit and the original are UTF-8 text without NULs. A
// partial write can end inside their final character but cannot introduce a
// malformed byte elsewhere or a NUL.
fn is_torn_utf8_tail(bytes: &[u8], error: std::str::Utf8Error) -> bool {
    error.error_len().is_none() && !bytes.contains(&0)
}

pub(crate) fn compare_snapshot(
    state: &super::AppState,
    snapshot_id: i64,
) -> Result<hangar_core::EditSnapshotComparison, String> {
    let db = state.db()?;
    ensure_snapshot_linked(&db, snapshot_id, "Can't compare")?;
    let (node_id, project_id, recorded_path, backup_id, before_hash) = db
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            conn.query_row(
                "SELECT node_id, project_id, path, backup_id, blake3_before
                 FROM edit_snapshot WHERE id = ?1",
                [snapshot_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .map_err(|_| {
                DbError::Message("That previous version is no longer available.".to_string())
            })
        })
        .map_err(super::to_message)?;
    let (current_path, project_paths) = super::resolve_ai_explain_inventory_target(state, node_id)?;
    let project_paths = super::validate_ai_explain_disk_target(&current_path, &project_paths)?;
    let _project_root_pins = pin_project_root_chains(&project_paths, "Can't compare")?;
    if !same_canonical_file(Path::new(&current_path), Path::new(&recorded_path)) {
        return Err(
            "Can't compare: Code Hangar's list now points this item at a different file. Re-scan the project."
                .to_string(),
        );
    }
    let project = db
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| "Can't compare: that project is no longer in Code Hangar.".to_string())?;
    if !super::local_path_is_within(Path::new(&current_path), Path::new(&project.path)) {
        return Err("Can't compare: the file is now outside its project folder.".to_string());
    }
    let (previous_bytes, allow_incomplete_current) = db
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            let unusable = |error: hangar_mutation::BackupError| {
                DbError::Message(format!(
                    "The saved previous version can't be used ({}), so Code Hangar didn't compare it.",
                    previous_version_problem(&error)
                ))
            };
            let verified =
                hangar_mutation::load_verified_backup(conn, backup_id).map_err(unusable)?;
            verified
                .verify_payload(&recorded_path)
                .map_err(unusable)?;
            let copy = verified.copy_for(&recorded_path).ok_or_else(|| {
                DbError::Message("That previous version doesn't include this file.".to_string())
            })?;
            let bytes = read_local_bytes(Path::new(&copy.backup_path), MAX_EDIT_BYTES).map_err(|error| {
                DbError::Message(format!(
                    "Code Hangar couldn't read the previous version ({error})."
                ))
            })?;
            let actual_hash = blake3::hash(&bytes).to_hex().to_string();
            if actual_hash != before_hash || actual_hash != copy.blake3 {
                return Err(DbError::Message(
                    "The previous version failed its check, so Code Hangar didn't compare it."
                        .to_string(),
                ));
            }
            Ok((bytes, newest_version_is_incomplete(conn, node_id)?))
        })
        .map_err(super::to_message)?;
    let current_bytes =
        read_local_bytes(Path::new(&current_path), MAX_EDIT_BYTES).map_err(|error| {
            format!("Can't compare: Code Hangar couldn't read the current file ({error}).")
        })?;
    if previous_bytes.len() > MAX_EDIT_BYTES || current_bytes.len() > MAX_EDIT_BYTES {
        return Err("Can't compare: one of the versions is too large to compare here.".to_string());
    }
    let previous = String::from_utf8(previous_bytes)
        .map_err(|_| "Compare unavailable: the previous version is not UTF-8 text.".to_string())?;
    // A failed in-place write can stop halfway through a character. Render
    // those bytes explicitly in the diff, but bind review and confirmation
    // to the exact bytes that the restore will back up and replace.
    let current_hash = blake3::hash(&current_bytes).to_hex().to_string();
    let already_current = current_bytes == previous.as_bytes();
    let current = match std::str::from_utf8(&current_bytes) {
        Ok(text) => {
            validate_existing_edit_text(text)?;
            std::borrow::Cow::Borrowed(text)
        }
        Err(error) if allow_incomplete_current && is_torn_utf8_tail(&current_bytes, error) => {
            std::borrow::Cow::Owned(format!(
                "{} [incomplete UTF-8 character]",
                String::from_utf8_lossy(&current_bytes)
            ))
        }
        Err(_) => return Err("Compare unavailable: the current file is not UTF-8 text.".into()),
    };
    let diff = super::edit_review::build_diff(&current, &previous);
    Ok(hangar_core::EditSnapshotComparison {
        current_hash,
        snapshot_id,
        node_id,
        added_lines: diff.added_lines,
        removed_lines: diff.removed_lines,
        hunks: diff.hunks,
        diff_truncated: diff.truncated,
        already_current,
    })
}

pub(crate) fn restore_snapshot(
    state: &super::AppState,
    snapshot_id: i64,
) -> Result<EditSnapshotRestoreResult, String> {
    restore_snapshot_with_expected(state, snapshot_id, None)
}

fn restore_snapshot_with_expected(
    state: &super::AppState,
    snapshot_id: i64,
    expected_current_hash: Option<&str>,
) -> Result<EditSnapshotRestoreResult, String> {
    let _gate = edit_gate(state)?;
    let snapshot_root = snapshot_root(state)?;
    let db = state.db()?;
    ensure_snapshot_linked(&db, snapshot_id, "Didn't restore")?;
    let record = db
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            conn.query_row(
                "SELECT node_id, project_id, path, backup_id, blake3_before
                 FROM edit_snapshot WHERE id = ?1",
                [snapshot_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .map_err(|_| {
                DbError::Message("That previous version is no longer available.".to_string())
            })
        })
        .map_err(super::to_message)?;
    let (node_id, project_id, recorded_path, backup_id, before_hash) = record;
    // Do not recursively open the inventory while holding the journal writer. The in-memory
    // edition uses one mutex-backed connection and would otherwise deadlock here.
    let (current_path, project_paths) = super::resolve_ai_explain_inventory_target(state, node_id)?;
    let project_paths = super::validate_ai_explain_disk_target(&current_path, &project_paths)?;
    let _project_root_pins = pin_project_root_chains(&project_paths, "Didn't restore")?;
    if !same_canonical_file(Path::new(&current_path), Path::new(&recorded_path)) {
        return Err(
            "Didn't restore: Code Hangar's list now points this item at a different file. Nothing changed. Re-scan the project."
                .to_string(),
        );
    }
    let project = db
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| {
            "Didn't restore: that project is no longer in Code Hangar. Nothing changed.".to_string()
        })?;
    let (mut result, previous, restored_content, after_hash, safety_snapshot_id) = db
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            let unusable = |error: hangar_mutation::BackupError| {
                DbError::Message(format!(
                    "Didn't restore: the saved previous version can't be used ({}). Nothing changed.",
                    previous_version_problem(&error)
                ))
            };
            let verified =
                hangar_mutation::load_verified_backup(conn, backup_id).map_err(unusable)?;
            verified
                .verify_payload(&recorded_path)
                .map_err(unusable)?;
            let copy = verified.copy_for(&recorded_path).ok_or_else(|| {
                DbError::Message("That previous version doesn't include this file.".to_string())
            })?;
            let bytes = read_local_bytes(Path::new(&copy.backup_path), MAX_EDIT_BYTES)
                .map_err(|error| DbError::Message(format!("Didn't restore: Code Hangar couldn't read the previous version ({error}). Nothing changed.")))?;
            let actual_hash = blake3::hash(&bytes).to_hex().to_string();
            if actual_hash != before_hash || actual_hash != copy.blake3 {
                return Err(DbError::Message(
                    "Didn't restore: the previous version no longer matches its saved check. Nothing changed."
                        .to_string(),
                ));
            }
            let content = String::from_utf8(bytes).map_err(|_| {
                DbError::Message("Didn't restore: the previous version is not UTF-8 text. Nothing changed.".to_string())
            })?;
            // Checked again just before anything is recorded: another Code
            // Hangar process (a connected AI app) doesn't share the lock.
            super::start_over::ensure_recovery_is_back_before_editing(state)
                .map_err(DbError::Message)?;
            let allow_unreadable_current = newest_version_is_incomplete(conn, node_id)?;
            let outcome = snapshot_and_write_with_conn(
                conn,
                &snapshot_root,
                SnapshotWrite {
                    node_id,
                    project_id,
                    target: Path::new(&current_path),
                    content: &content,
                    origin: "restore",
                    session_id: None,
                    expected_before_hash: expected_current_hash,
                    allow_unreadable_current,
                    project_roots: &project_paths,
                },
            )
            .map_err(DbError::Message)?;
            // The file is already replaced here, so a failure to note the restore
            // must never read as "Couldn't restore": say it was saved (the
            // savedWithProblem wording the view recognises). The version it
            // replaced was recorded by the write above, so the undo still exists.
            let retained = if outcome.previous_had_incomplete_character {
                "The incomplete bytes were saved exactly. The text editor cannot restore those bytes as text."
            } else {
                "The version it replaced was saved first, so you can still undo this restore."
            };
            conn.execute(
                "UPDATE edit_snapshot SET restored_at = ?2 WHERE id = ?1",
                params![snapshot_id, chrono::Utc::now().to_rfc3339()],
            )
            .map_err(|error| {
                DbError::Message(format!(
                    "The file was saved, but Code Hangar couldn't finish recording the restore ({error}). {retained}"
                ))
            })?;
            Ok((
                EditSnapshotRestoreResult {
                    restored_snapshot_id: snapshot_id,
                    safety_snapshot_id: outcome.snapshot_id,
                    node_id,
                    message: format!("Previous version restored. {retained}"),
                },
                outcome.previous,
                content,
                outcome.after_hash,
                outcome.snapshot_id,
            ))
        })
        .map_err(super::to_message)?;
    if let Err(warning) = retain_in_app_change(
        &db,
        project_id,
        node_id,
        Path::new(&project.path),
        Path::new(&current_path),
        &previous,
        &restored_content,
        "restore",
        None,
        safety_snapshot_id,
        &after_hash,
    ) {
        result.message.push(' ');
        result.message.push_str(&warning);
    }
    Ok(result)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditSnapshotRestoreNativeFacts {
    pub snapshot: EditSnapshotSummary,
    pub comparison: hangar_core::EditSnapshotComparison,
    pub current_identity: hangar_core::FileIdentity,
    pub current_hash: String,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiSessionUndoNativeFacts {
    pub session: AiEditSessionSummary,
    pub restore: EditSnapshotRestoreNativeFacts,
}

fn snapshot_summary_by_id(
    conn: &Connection,
    snapshot_id: i64,
) -> Result<EditSnapshotSummary, rusqlite::Error> {
    conn.query_row(
        "SELECT id, node_id, project_id, path, origin, session_id, created_at, status,
                bytes, blake3_before, blake3_after, restored_at
         FROM edit_snapshot WHERE id = ?1",
        [snapshot_id],
        |row| {
            Ok(EditSnapshotSummary {
                id: row.get(0)?,
                node_id: row.get(1)?,
                project_id: row.get(2)?,
                path: row.get(3)?,
                origin: row.get(4)?,
                session_id: row.get(5)?,
                created_at: row.get(6)?,
                status: row.get(7)?,
                bytes: row.get::<_, i64>(8)?.max(0) as u64,
                blake3_before: row.get(9)?,
                blake3_after: row.get(10)?,
                restored_at: row.get(11)?,
            })
        },
    )
}

pub(crate) fn restore_native_facts(
    state: &super::AppState,
    snapshot_id: i64,
) -> Result<EditSnapshotRestoreNativeFacts, String> {
    let comparison = compare_snapshot(state, snapshot_id)?;
    let snapshot = state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            snapshot_summary_by_id(conn, snapshot_id).map_err(DbError::from)
        })
        .map_err(super::to_message)?;
    if !matches!(snapshot.status.as_str(), "saved" | "prepared")
        || snapshot.node_id != comparison.node_id
    {
        return Err(
            "That previous version changed while Code Hangar prepared the restore. Nothing was changed."
                .to_string(),
        );
    }
    let (current_path, project_paths) =
        super::resolve_ai_explain_inventory_target(state, snapshot.node_id)?;
    super::validate_ai_explain_disk_target(&current_path, &project_paths)?;
    if !same_canonical_file(Path::new(&current_path), Path::new(&snapshot.path)) {
        return Err(
            "The file no longer matches this previous version. Nothing was changed.".to_string(),
        );
    }
    let current_identity = hangar_fs::validate_local_content_path(Path::new(&current_path))
        .map_err(|_| {
            "The current file no longer has a verifiable local identity. Nothing was changed."
                .to_string()
        })?;
    if current_identity.inaccessible
        || current_identity.is_symlink
        || current_identity.is_reparse
        || current_identity.volume_id.is_none()
        || current_identity.inode_key.is_none()
    {
        return Err(
            "The current file no longer has a plain local identity. Nothing was changed."
                .to_string(),
        );
    }
    let current = read_local_bytes(Path::new(&current_path), MAX_EDIT_BYTES).map_err(|error| {
        format!("Code Hangar couldn't read the current file before restoring ({error}).")
    })?;
    let current_hash = blake3::hash(&current).to_hex().to_string();
    if current_hash != comparison.current_hash {
        return Err(
            "The file changed since this comparison. Compare it again before restoring."
                .to_string(),
        );
    }
    Ok(EditSnapshotRestoreNativeFacts {
        snapshot,
        comparison,
        current_identity,
        current_hash,
    })
}

pub(crate) fn restore_confirmed(
    state: &super::AppState,
    expected: &EditSnapshotRestoreNativeFacts,
) -> Result<EditSnapshotRestoreResult, String> {
    let current = restore_native_facts(state, expected.snapshot.id)?;
    if &current != expected {
        return Err(
            "The file or previous version changed during the Windows confirmation. Review it again; nothing was restored."
                .to_string(),
        );
    }
    restore_snapshot_with_expected(state, expected.snapshot.id, Some(&expected.current_hash))
}

#[cfg(feature = "agent_automation")]
fn ai_session_summary_by_id(
    conn: &Connection,
    node_id: i64,
    session_id: &str,
) -> Result<Option<AiEditSessionSummary>, rusqlite::Error> {
    conn.query_row(
        "SELECT session_id, node_id, project_id, path, MIN(id), COUNT(*),
                MIN(created_at), MAX(created_at)
         FROM edit_snapshot
         WHERE node_id = ?1
           AND session_id = ?2
           AND origin IN ('ai_suggestion', 'ai_session')
           AND status = 'saved'
         GROUP BY session_id, node_id, project_id, path",
        params![node_id, session_id],
        |row| {
            Ok(AiEditSessionSummary {
                session_id: row.get(0)?,
                node_id: row.get(1)?,
                project_id: row.get(2)?,
                path: row.get(3)?,
                first_snapshot_id: row.get(4)?,
                edit_count: row.get::<_, i64>(5)?.max(0) as u64,
                started_at: row.get(6)?,
                last_edit_at: row.get(7)?,
            })
        },
    )
    .optional()
}

#[cfg(feature = "agent_automation")]
pub(crate) fn ai_session_undo_native_facts(
    state: &super::AppState,
    node_id: i64,
    session_id: &str,
) -> Result<AiSessionUndoNativeFacts, String> {
    if node_id <= 0 {
        return Err("That file is not valid.".to_string());
    }
    if session_id.trim().is_empty() || session_id.len() > 128 {
        return Err("That AI edit session is not valid.".to_string());
    }
    let session = state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            relink_for_node(conn, node_id)?;
            ai_session_summary_by_id(conn, node_id, session_id)?.ok_or_else(|| {
                DbError::Message(
                    "The version from before that AI edit is no longer available.".to_string(),
                )
            })
        })
        .map_err(super::to_message)?;
    let restore = restore_native_facts(state, session.first_snapshot_id)?;
    if restore.snapshot.node_id != session.node_id
        || restore.snapshot.project_id != session.project_id
        || restore.snapshot.session_id.as_deref() != Some(session.session_id.as_str())
        || restore.snapshot.path != session.path
    {
        return Err(
            "That AI edit session no longer matches its saved previous version. Nothing was changed."
                .to_string(),
        );
    }
    Ok(AiSessionUndoNativeFacts { session, restore })
}

#[cfg(feature = "agent_automation")]
pub(crate) fn ai_session_undo_confirmed(
    state: &super::AppState,
    expected: &AiSessionUndoNativeFacts,
) -> Result<EditSnapshotRestoreResult, String> {
    let current = ai_session_undo_native_facts(
        state,
        expected.session.node_id,
        &expected.session.session_id,
    )?;
    if &current != expected {
        return Err(
            "The AI edit session, file or previous version changed during the Windows confirmation. Review it again; nothing was restored."
                .to_string(),
        );
    }
    restore_confirmed(state, &current.restore)
}

#[cfg(feature = "agent_automation")]
pub(crate) fn list_ai_sessions(
    state: &super::AppState,
    node_id: i64,
    limit: usize,
) -> Result<Vec<AiEditSessionSummary>, String> {
    if node_id <= 0 {
        return Ok(Vec::new());
    }
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            relink_for_node(conn, node_id)?;
            let mut stmt = conn.prepare(
                "SELECT session_id, node_id, project_id, path, MIN(id), COUNT(*),
                        MIN(created_at), MAX(created_at)
                 FROM edit_snapshot
                 WHERE node_id = ?1
                   AND session_id IS NOT NULL
                   AND origin IN ('ai_suggestion', 'ai_session')
                   AND status = 'saved'
                 GROUP BY session_id, node_id, project_id, path
                 ORDER BY MIN(id) DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![node_id, limit.clamp(1, 50) as i64], |row| {
                Ok(AiEditSessionSummary {
                    session_id: row.get(0)?,
                    node_id: row.get(1)?,
                    project_id: row.get(2)?,
                    path: row.get(3)?,
                    first_snapshot_id: row.get(4)?,
                    edit_count: row.get::<_, i64>(5)?.max(0) as u64,
                    started_at: row.get(6)?,
                    last_edit_at: row.get(7)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .map_err(super::to_message)
}

#[cfg(feature = "agent_automation")]
pub(crate) fn restore_ai_session(
    state: &super::AppState,
    node_id: i64,
    session_id: &str,
) -> Result<EditSnapshotRestoreResult, String> {
    if node_id <= 0 {
        return Err("That file is not valid.".to_string());
    }
    if session_id.trim().is_empty() || session_id.len() > 128 {
        return Err("That AI edit session is not valid.".to_string());
    }
    let snapshot_id = state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            relink_for_node(conn, node_id)?;
            conn.query_row(
                "SELECT MIN(id) FROM edit_snapshot
                 WHERE session_id = ?1
                   AND node_id = ?2
                   AND origin IN ('ai_suggestion', 'ai_session')
                   AND status = 'saved'",
                params![session_id, node_id],
                |row| row.get::<_, Option<i64>>(0),
            )?
            .ok_or_else(|| {
                DbError::Message(
                    "The version from before that AI edit is no longer available.".to_string(),
                )
            })
        })
        .map_err(super::to_message)?;
    restore_snapshot(state, snapshot_id)
}

fn snapshot_and_write_with_conn(
    conn: &Connection,
    snapshot_root: &Path,
    request: SnapshotWrite<'_>,
) -> Result<WriteOutcome, String> {
    let SnapshotWrite {
        node_id,
        project_id,
        target,
        content,
        origin,
        session_id,
        expected_before_hash,
        allow_unreadable_current,
        project_roots,
    } = request;
    validate_edit_content(content)?;
    let origin = validate_origin(origin)?;
    hangar_mutation::validate_local_mutation_path(target).map_err(|error| {
        format!("Not saved: Code Hangar can't confirm this is a plain file on this PC ({error}).")
    })?;
    // A copy in one of Code Hangar's backups or recovery folders must stay
    // exactly as recorded, or it can no longer be restored (VF-10).
    let held = hangar_mutation::HeldCopyRoots::read(conn)
        .map_err(|error| {
            format!("Not saved: Code Hangar couldn't read its list of backups and recovery folders ({error}).")
        })?
        // The file under another spelling too (a short name, a subst drive): BV-13.
        .for_target(target);
    if held.holds(target) {
        return Err(HELD_COPY_NOT_SAVED.to_string());
    }
    hangar_mutation::validate_local_mutation_path(snapshot_root).map_err(|error| {
        format!("Not saved: the folder that keeps previous versions isn't on this PC ({error}).")
    })?;
    let (expected_source_stamp, bound_before_hash) =
        hangar_mutation::inspect_local_edit_file(target).map_err(|error| {
            format!("Not saved: Code Hangar couldn't confirm it's still the same file ({error}).")
        })?;
    let existing = read_local_bytes(target, MAX_EDIT_BYTES)
        .map_err(|error| format!("Not saved: the file could not be read ({error})."))?;
    let before_hash = blake3::hash(&existing).to_hex().to_string();
    // A restore over a file an in-place write left incomplete keeps whatever
    // bytes are there (a torn write can split a character); every other write
    // edits text only.
    let (previous, previous_had_incomplete_character) = match std::str::from_utf8(&existing) {
        Ok(text) => {
            validate_existing_edit_text(text).map_err(|error| format!("Not saved: {error}"))?;
            (text.to_owned(), false)
        }
        Err(error) if allow_unreadable_current && is_torn_utf8_tail(&existing, error) => {
            (String::from_utf8_lossy(&existing).into_owned(), true)
        }
        Err(_) => {
            return Err("Not saved: this file is not UTF-8 text and cannot be edited here.".into())
        }
    };
    if before_hash != bound_before_hash {
        return Err(
            "Not saved: the file changed while its pre-edit identity was being proven. Reload it before applying this edit."
                .to_string(),
        );
    }
    if expected_before_hash.is_some_and(|expected| expected != before_hash) {
        return Err(
            "Not saved: the file changed on disk. Reload it before applying this edit.".to_string(),
        );
    }
    let after_hash = blake3::hash(content.as_bytes()).to_hex().to_string();
    if before_hash == after_hash {
        return Err("Not saved: the new content is identical to the file on disk.".to_string());
    }
    super::edit_review::enforce_write_validation(target, &previous, content, origin)?;
    // A file marked read-only can't be replaced. Say so before anything is
    // recorded, so a refused save never leaves a previous version behind.
    if target_is_marked_read_only(target) {
        return Err(READ_ONLY_NOT_SAVED.to_string());
    }
    let file_name = target
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Not saved: the file name cannot be backed up safely.".to_string())?;
    let source_root = target
        .parent()
        .ok_or_else(|| "Not saved: the file has no parent directory.".to_string())?;
    let snapshot_guard =
        crate::prepare_private_storage_directory(snapshot_root).map_err(|error| {
            format!("Not saved: Code Hangar couldn't prepare the previous version ({error}).")
        })?;
    snapshot_guard.verify().map_err(|error| {
        format!("Not saved: Code Hangar couldn't keep the previous version private ({error}).")
    })?;
    let stamp = chrono::Utc::now().timestamp_micros();
    let destination = snapshot_root.join(format!(
        "{node_id}-{stamp}-{}",
        before_hash.chars().take(12).collect::<String>()
    ));
    let backup = hangar_mutation::create_backup(
        conn,
        hangar_mutation::BackupRequest {
            level: hangar_mutation::BackupLevel::Minimal,
            source_root,
            destination_root: &destination,
            items: vec![hangar_mutation::BackupItem {
                source: target.to_path_buf(),
                relative: file_name.to_string(),
                expected_source_stamp: expected_source_stamp.clone(),
                expected_source_hash: bound_before_hash.clone(),
            }],
            plan_json: serde_json::json!({
                "kind": "edit_snapshot",
                "nodeId": node_id,
                "projectId": project_id,
                "origin": origin,
            })
            .to_string(),
            allow_same_volume: true,
            allow_download_mark: true,
        },
    )
    .map_err(|error| {
        format!("Not saved: Code Hangar couldn't keep the previous version ({error}).")
    })?;
    if !backup.verified {
        return Err("Not saved: the previous version didn't pass its check.".to_string());
    }
    snapshot_guard.verify().map_err(|error| {
        format!(
            "Not saved: Code Hangar couldn't verify its private previous-version folder ({error})."
        )
    })?;
    let verified =
        hangar_mutation::load_verified_backup(conn, backup.backup_id).map_err(|error| {
            format!(
                "Not saved: checking the previous version failed ({}).",
                previous_version_problem(&error)
            )
        })?;
    verified
        .verify_payload(&target.to_string_lossy())
        .map_err(|error| {
            format!(
                "Not saved: checking the previous version's contents failed ({}).",
                previous_version_problem(&error)
            )
        })?;

    let created_at = chrono::Utc::now().to_rfc3339();
    // A 'prepared' row records the intended new content's hash too, so Start
    // over can tell a save that wrote everything (the file is the new text)
    // from one that tore (start_over.rs `unfinished_project_file_save`).
    conn.execute(
        "INSERT INTO edit_snapshot(
            node_id, project_id, path, backup_id, bytes, blake3_before, blake3_after,
            origin, session_id, status, created_at
         ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'prepared', ?10)",
        params![
            node_id,
            project_id,
            target.to_string_lossy(),
            backup.backup_id,
            existing.len() as i64,
            before_hash,
            after_hash,
            origin,
            session_id,
            created_at,
        ],
    )
    .map_err(|error| {
        format!("Not saved: Code Hangar couldn't record the previous version ({error}).")
    })?;
    let snapshot_id = conn.last_insert_rowid();

    // Every file is written through one verified handle that denies writers,
    // renames and deletes on Windows. That binds the write to the file object
    // inspected before the backup: a different occupant can never be removed
    // through this path. A hard-linked file additionally proves every name is
    // safe because the write reaches them all. When the count of names can't
    // be read, nothing is written: guessing "one" could skip that proof.
    let replaced = match path_link_count(target) {
        Some(1) => write_single_file_in_place(
            target,
            &expected_source_stamp,
            &bound_before_hash,
            &existing,
            content.as_bytes(),
            &after_hash,
        ),
        Some(_) => write_linked_file_in_place(
            target,
            &expected_source_stamp,
            &bound_before_hash,
            &existing,
            content.as_bytes(),
            &after_hash,
            project_roots,
        ),
        None => Err(InPlaceFailure::Unchanged(
            LINK_COUNT_UNKNOWN_NOT_SAVED.to_string(),
        )),
    };
    match replaced {
        Ok(()) => {}
        Err(InPlaceFailure::Unchanged(error)) => {
            // The file on disk is exactly as it was: the previous version
            // just recorded would only repeat it, and would count against
            // the real ones in Settings' count of previous versions.
            discard_unused_previous_version(
                conn,
                snapshot_root,
                snapshot_id,
                backup.backup_id,
                &destination,
            );
            return Err(error);
        }
        // The file may be incomplete: keep the verified previous version so
        // the person can put it back from the file's previous versions.
        Err(InPlaceFailure::MayBeIncomplete(error)) => return Err(error),
    }
    let written_hash = hangar_mutation::inspect_local_edit_file(target)
        .map(|(_, hash)| hash)
        .map_err(|error| {
            format!("The file was saved, but Code Hangar couldn't check it afterwards ({error}).")
        })?;
    if written_hash != after_hash {
        return Err(
            "The saved file doesn't match what you asked for. The previous version is still kept, so you can restore it from the file's previous versions."
                .to_string(),
        );
    }
    conn.execute(
        "UPDATE edit_snapshot SET blake3_after = ?2, status = 'saved' WHERE id = ?1",
        params![snapshot_id, after_hash],
    )
    .map_err(|error| {
        format!(
            "The file was saved, but Code Hangar couldn't finish recording its previous version ({error}). The previous version is still kept."
        )
    })?;
    // The file tree and Details show the size from Code Hangar's list. Bring
    // this file's row up to date now, so a save doesn't keep showing the size
    // from before it. Best effort: the file is already saved and checked, and
    // the next scan measures it again if this can't be recorded.
    let _ = hangar_db::refresh_file_after_in_app_write(
        conn,
        node_id,
        &hangar_fs::inspect_path_identity(target),
    );
    Ok(WriteOutcome {
        previous,
        previous_had_incomplete_character,
        snapshot_id,
        after_hash: written_hash,
        ledger_warning: None,
    })
}

fn build_in_app_change_set(
    project_root: &Path,
    target: &Path,
    before: &str,
    after: &str,
    origin: &str,
) -> Option<SessionChangeSet> {
    let relative = target.strip_prefix(project_root).ok()?;
    let relative_path = hangar_core::normalize_path(&relative.to_string_lossy());
    if relative_path.is_empty()
        || hangar_protect::is_sensitive_path(&relative_path)
        || hangar_protect::protected_level_for_path(&relative_path).is_some()
        || hangar_protect::is_heavy_or_protected_container_path(&relative_path)
    {
        return None;
    }

    let (before, before_redactions) = super::redact_secrets(before);
    let (after, after_redactions) = super::redact_secrets(after);
    let before_lines = before.lines().collect::<Vec<_>>();
    let after_lines = after.lines().collect::<Vec<_>>();
    let mut prefix = 0usize;
    while prefix < before_lines.len()
        && prefix < after_lines.len()
        && before_lines[prefix] == after_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < before_lines.len().saturating_sub(prefix)
        && suffix < after_lines.len().saturating_sub(prefix)
        && before_lines[before_lines.len() - 1 - suffix]
            == after_lines[after_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let removed = &before_lines[prefix..before_lines.len().saturating_sub(suffix)];
    let added = &after_lines[prefix..after_lines.len().saturating_sub(suffix)];
    let retained_removed = removed.len().min(LEDGER_DIFF_LINE_CAP / 2);
    let retained_added = added
        .len()
        .min(LEDGER_DIFF_LINE_CAP.saturating_sub(retained_removed));
    let mut lines = Vec::with_capacity(retained_removed + retained_added + 1);
    for (offset, line) in removed.iter().take(retained_removed).enumerate() {
        lines.push(SessionDiffLine {
            kind: "removed".to_string(),
            content: bounded_ledger_line(line),
            old_line: Some((prefix + offset + 1) as u64),
            new_line: None,
        });
    }
    for (offset, line) in added.iter().take(retained_added).enumerate() {
        lines.push(SessionDiffLine {
            kind: "added".to_string(),
            content: bounded_ledger_line(line),
            old_line: None,
            new_line: Some((prefix + offset + 1) as u64),
        });
    }
    let omitted_lines = removed
        .len()
        .saturating_sub(retained_removed)
        .saturating_add(added.len().saturating_sub(retained_added));
    if omitted_lines > 0 {
        lines.push(SessionDiffLine {
            kind: "note".to_string(),
            content: format!(
                "{omitted_lines} changed lines were omitted by the bounded local ledger."
            ),
            old_line: None,
            new_line: None,
        });
    }
    if lines.is_empty() {
        lines.push(SessionDiffLine {
            kind: "note".to_string(),
            content: "The file bytes changed outside line content, such as a final newline."
                .to_string(),
            old_line: None,
            new_line: None,
        });
    }

    let observed_ms = chrono::Utc::now().timestamp_millis();
    let reality = SessionFileReality {
        status: "applied".to_string(),
        label: "Applied by Code Hangar".to_string(),
        note: "Code Hangar made this change itself when you saved.".to_string(),
        observed_ms: Some(observed_ms),
    };
    let summary = match origin {
        "value" => "Changed one recognized value",
        "ai_suggestion" | "ai_session" => "Applied one confirmed AI suggestion",
        "restore" => "Restored a verified previous version",
        "ai_app" => "Saved a change an AI app made",
        _ => "Saved one in-app file edit",
    };
    let edit = SessionChangeEdit {
        source: "Code Hangar verified write".to_string(),
        summary: summary.to_string(),
        provenance: Some("Observed in-app edit ledger".to_string()),
        confidence: Some("observed".to_string()),
        reality: Some(reality.clone()),
        request: None,
        hunks: vec![SessionDiffHunk {
            header: format!(
                "@@ -{},{} +{},{} @@",
                prefix + 1,
                removed.len(),
                prefix + 1,
                added.len()
            ),
            old_start: Some((prefix + 1) as u64),
            new_start: Some((prefix + 1) as u64),
            lines,
        }],
        added_lines: added.len() as u64,
        removed_lines: removed.len() as u64,
    };
    Some(SessionChangeSet {
        path: format!("codehangar:{relative_path}"),
        source_kind: "Code Hangar edit history".to_string(),
        coverage: SessionChangeCoverage {
            level: "full".to_string(),
            label: "Observed in-app edit".to_string(),
            note: "When Code Hangar saved this change, it recorded a short summary with secrets hidden. The full previous version is kept outside the project folder."
                .to_string(),
        },
        files: vec![SessionFileChange {
            path: relative_path,
            edits: vec![edit],
            added_lines: added.len() as u64,
            removed_lines: removed.len() as u64,
            reality: Some(reality),
        }],
        edit_count: 1,
        added_lines: added.len() as u64,
        removed_lines: removed.len() as u64,
        redacted_count: before_redactions.saturating_add(after_redactions),
        parsed_records: 1,
        omitted_records: omitted_lines as u64,
    })
}

fn bounded_ledger_line(line: &str) -> String {
    if line.chars().count() <= LEDGER_LINE_CHAR_CAP {
        return line.to_string();
    }
    let mut retained = line.chars().take(LEDGER_LINE_CHAR_CAP).collect::<String>();
    retained.push_str(" [line truncated by local ledger]");
    retained
}

/// The most versions one page of a file's list holds.
const SNAPSHOT_PAGE_MAX: usize = 200;

#[cfg(test)]
fn load_snapshot_summaries(
    conn: &Connection,
    node_id: i64,
    limit: usize,
) -> Result<Vec<EditSnapshotSummary>, rusqlite::Error> {
    load_snapshot_summaries_before(conn, node_id, limit, None)
}

fn load_snapshot_summaries_before(
    conn: &Connection,
    node_id: i64,
    limit: usize,
    before_id: Option<i64>,
) -> Result<Vec<EditSnapshotSummary>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, node_id, project_id, path, origin, session_id, created_at, status,
                bytes, blake3_before, blake3_after, restored_at
         FROM edit_snapshot
         WHERE node_id = ?1 AND (?3 IS NULL OR id < ?3)
         ORDER BY id DESC
         LIMIT ?2",
    )?;
    let page = limit.clamp(1, SNAPSHOT_PAGE_MAX) as i64;
    let rows = stmt.query_map(params![node_id, page, before_id], |row| {
        Ok(EditSnapshotSummary {
            id: row.get(0)?,
            node_id: row.get(1)?,
            project_id: row.get(2)?,
            path: row.get(3)?,
            origin: row.get(4)?,
            session_id: row.get(5)?,
            created_at: row.get(6)?,
            status: row.get(7)?,
            bytes: row.get::<_, i64>(8)?.max(0) as u64,
            blake3_before: row.get(9)?,
            blake3_after: row.get(10)?,
            restored_at: row.get(11)?,
        })
    })?;
    rows.collect()
}

fn snapshot_destination_is_owned(root: &Path, destination: &Path) -> bool {
    destination.parent() == Some(root) && destination.file_name().is_some()
}

const READ_ONLY_NOT_SAVED: &str = "Not saved: this file is marked read-only. To change it, clear Read-only in the file's Properties, then save again. Nothing was changed.";
/// Refusal for an edit of a file inside one of Code Hangar's backups or
/// recovery folders.
pub(crate) const HELD_COPY_NOT_SAVED: &str = "Not saved: this file is a copy Code Hangar keeps in a backup or recovery folder, and changing it would stop it from being restored. Put it back from Recovery first, then edit it where it was.";

const INCOMPLETE_NOT_SAVED: &str = "Not saved: writing failed and the file may be incomplete. The text from before is kept: use Previous versions to put it back.";

const LINK_COUNT_UNKNOWN_NOT_SAVED: &str =
    "Not saved: Code Hangar couldn't check how many names this file has. Nothing was changed.";

/// How many names (hard links) the file has, or None when that can't be read.
fn path_link_count(target: &Path) -> Option<u64> {
    #[cfg(test)]
    if tests::take_unknown_link_count() {
        return None;
    }
    #[cfg(windows)]
    {
        hangar_fs::inspect_path_identity(target).link_count
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(target)
            .ok()
            .map(|metadata| metadata.nlink())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = target;
        None
    }
}

/// Whether the newest version recorded for this file is still 'prepared': a
/// save stopped part-way, and the file may hold part of the new text. A
/// restore then keeps the current bytes as they are, instead of refusing them
/// as text it can't read.
fn newest_version_is_incomplete(conn: &Connection, node_id: i64) -> DbResult<bool> {
    let status: Option<String> = conn
        .query_row(
            "SELECT status FROM edit_snapshot WHERE node_id = ?1 ORDER BY id DESC LIMIT 1",
            [node_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(status.as_deref() == Some("prepared"))
}

/// The project a save of this file is recorded under: the lowest listed
/// project that is not a temporary look, as `listed_file` chooses it.
fn save_owner_project_id(conn: &Connection, node_id: i64) -> DbResult<Option<i64>> {
    Ok(listed_file(conn, node_id)?.map(|(_, project_id)| project_id))
}

fn target_is_marked_read_only(target: &Path) -> bool {
    fs::metadata(target)
        .map(|metadata| metadata.permissions().readonly())
        .unwrap_or(false)
}

/// A recorded previous version that turned out not to be needed: the save
/// stopped before the file changed. Removed in the order old versions are
/// deleted (saved copy, record, backup record), so a refused save never shows
/// as a version identical to the file, or pushes out a real one. When the
/// saved copy can't be removed, its records stay: the version is still listed
/// and can be deleted later, instead of a copy nothing leads to.
/// Best effort: the error the person sees is the save's own.
fn discard_unused_previous_version(
    conn: &Connection,
    snapshot_root: &Path,
    snapshot_id: i64,
    backup_id: i64,
    destination: &Path,
) {
    if !snapshot_destination_is_owned(snapshot_root, destination) {
        return;
    }
    match fs::symlink_metadata(destination) {
        Ok(_) if hangar_mutation::delete_plain_local_tree_exact(destination).is_err() => return,
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return,
    }
    let _ = conn.execute("DELETE FROM edit_snapshot WHERE id = ?1", [snapshot_id]);
    let _ = conn.execute("DELETE FROM backup WHERE id = ?1", [backup_id]);
}

/// How a replace that did not complete left the file.
#[derive(Debug)]
enum InPlaceFailure {
    /// The file on disk is exactly as it was before the save.
    Unchanged(String),
    /// The file may hold part of the new text; its verified previous version
    /// is kept for the person to put back.
    MayBeIncomplete(String),
}

/// The two operations the in-place write needs from its bound handle; a test
/// double stands in for the real handle.
trait InPlaceHandle {
    fn read_all(&mut self, max_bytes: usize) -> std::io::Result<Vec<u8>>;
    fn replace_contents(&mut self, bytes: &[u8]) -> std::io::Result<()>;
}

impl InPlaceHandle for super::inplace_write::InPlaceFile {
    fn read_all(&mut self, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        super::inplace_write::InPlaceFile::read_all(self, max_bytes)
    }
    fn replace_contents(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        super::inplace_write::InPlaceFile::replace_contents(self, bytes)
    }
}

/// Write a one-name file through the exact file object inspected before its
/// verified previous version was made. On Windows the handle admits readers
/// only, so another process cannot rename, delete or replace the path during
/// the final check and write. The write itself never resolves the path again.
#[cfg(windows)]
fn write_single_file_in_place(
    target: &Path,
    expected: &hangar_mutation::FileStamp,
    before_hash: &str,
    before: &[u8],
    after: &[u8],
    after_hash: &str,
) -> Result<(), InPlaceFailure> {
    #[cfg(test)]
    tests::run_replace_hook(tests::ReplaceStage::BeforeFinalCheck, target);
    let mut handle = super::inplace_write::open_in_place(target)
        .map_err(|error| InPlaceFailure::Unchanged(error.not_saved_message()))?;
    if handle.volume_id != expected.volume_id
        || handle.file_id != expected.file_id
        || handle.link_count != 1
    {
        return Err(InPlaceFailure::Unchanged(
            "Not saved: the file changed while its pre-edit identity was being proven. Reload it before applying this edit."
                .to_string(),
        ));
    }
    #[cfg(test)]
    tests::run_replace_hook(tests::ReplaceStage::WhileHeld, target);
    replace_through_handle(&mut handle, before_hash, before, after, after_hash)
}

/// Native Linux and macOS file handles do not provide the mandatory writer and
/// unlink exclusion this save protocol requires. Code Hangar has no native
/// build there; if one is compiled, refuse before writing rather than claim the
/// Windows identity guarantee.
#[cfg(not(windows))]
fn write_single_file_in_place(
    _target: &Path,
    _expected: &hangar_mutation::FileStamp,
    _before_hash: &str,
    _before: &[u8],
    _after: &[u8],
    _after_hash: &str,
) -> Result<(), InPlaceFailure> {
    Err(InPlaceFailure::Unchanged(
        "Not saved: this local file identity can only be held safely on Windows. Nothing was changed."
            .to_string(),
    ))
}

/// Write a file that has more than one name in place, through one handle
/// that denies other writers and deleters, is bound to the identity inspected
/// before the save, and refuses links, online-only files and folders. The
/// verified previous version is already kept when this runs.
fn write_linked_file_in_place(
    target: &Path,
    expected: &hangar_mutation::FileStamp,
    before_hash: &str,
    before: &[u8],
    after: &[u8],
    after_hash: &str,
    project_roots: &[String],
) -> Result<(), InPlaceFailure> {
    let mut handle = super::inplace_write::open_in_place(target)
        .map_err(|error| InPlaceFailure::Unchanged(error.not_saved_message()))?;
    // The bound handle decides, not the earlier look by path: if the file no
    // longer has several names, the next save takes the single-file route.
    if handle.volume_id != expected.volume_id
        || handle.file_id != expected.file_id
        || handle.link_count < 2
    {
        return Err(InPlaceFailure::Unchanged(
            "Not saved: the file changed while its pre-edit identity was being proven. Reload it before applying this edit."
                .to_string(),
        ));
    }
    // The write reaches the file under every name it has: check them all,
    // as Windows spells them, while the handle keeps them from changing.
    let names = handle
        .names()
        .map_err(|_| InPlaceFailure::Unchanged(LINKED_NAMES_UNKNOWN_NOT_SAVED.to_string()))?;
    if let Some(refusal) = linked_names_refusal(&names, project_roots) {
        return Err(InPlaceFailure::Unchanged(refusal.to_string()));
    }
    replace_through_handle(&mut handle, before_hash, before, after, after_hash)
}

const LINKED_NAMES_UNKNOWN_NOT_SAVED: &str =
    "Not saved: this file has more than one name, and Code Hangar couldn't list them all. Nothing was changed.";
const LINKED_NAME_OUTSIDE_NOT_SAVED: &str =
    "Not saved: this file has another name outside this project, and saving here would change it there too. Nothing was changed.";
const LINKED_NAME_PRIVATE_NOT_SAVED: &str =
    "Not saved: another name of this file is a private or protected file, so Code Hangar won't change it. Nothing was changed.";

/// Why a file with several names can't be saved, if it can't: one name is
/// outside the project folders, or is a private or protected file there.
fn linked_names_refusal(names: &[PathBuf], project_roots: &[String]) -> Option<&'static str> {
    // Project roots were direct-local validated and their complete ancestor
    // chains are pinned by the caller. Never canonicalize a catalog path here:
    // an unsafe legacy root must not become a metadata or network probe.
    let roots = project_roots.iter().map(PathBuf::from).collect::<Vec<_>>();
    for name in names {
        let Some(root) = roots
            .iter()
            .filter(|root| super::local_path_is_within(name, root))
            .max_by_key(|root| root.components().count())
        else {
            return Some(LINKED_NAME_OUTSIDE_NOT_SAVED);
        };
        let relative = name
            .components()
            .skip(root.components().count())
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let relative = hangar_core::normalize_path(&relative);
        if hangar_protect::is_sensitive_path(&relative)
            || hangar_protect::protected_level_for_path(&relative).is_some()
        {
            return Some(LINKED_NAME_PRIVATE_NOT_SAVED);
        }
    }
    None
}

fn hash_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Check the bytes under the handle are the ones the save started from, write
/// the new text and read it back. If the write or its check fails, put the
/// previous bytes back through the same handle.
fn replace_through_handle<H: InPlaceHandle>(
    handle: &mut H,
    before_hash: &str,
    before: &[u8],
    after: &[u8],
    after_hash: &str,
) -> Result<(), InPlaceFailure> {
    let current = handle.read_all(MAX_EDIT_BYTES).map_err(|error| {
        InPlaceFailure::Unchanged(format!("Not saved: the file could not be read ({error})."))
    })?;
    if hash_hex(&current) != before_hash {
        return Err(InPlaceFailure::Unchanged(
            "Not saved: the file changed on disk. Reload it before applying this edit.".to_string(),
        ));
    }
    let Err(error) = write_and_check(handle, after, after_hash) else {
        return Ok(());
    };
    match write_and_check(handle, before, before_hash) {
        Ok(()) => Err(InPlaceFailure::Unchanged(format!(
            "Not saved: writing failed ({error}). The file was put back as it was."
        ))),
        Err(_) => Err(InPlaceFailure::MayBeIncomplete(
            INCOMPLETE_NOT_SAVED.to_string(),
        )),
    }
}

fn write_and_check<H: InPlaceHandle>(
    handle: &mut H,
    bytes: &[u8],
    expected_hash: &str,
) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::take_in_place_write_fault() {
        // A torn write: part of the bytes reached the file, then it failed.
        handle.replace_contents(&bytes[..bytes.len() / 2])?;
        return Err(std::io::Error::other("simulated write failure"));
    }
    handle.replace_contents(bytes)?;
    let written = handle.read_all(MAX_EDIT_BYTES)?;
    if hash_hex(&written) != expected_hash {
        return Err(std::io::Error::other(
            "the written text didn't read back the same",
        ));
    }
    Ok(())
}

/// Test spelling and size boundary for the download mark Windows adds to files.
#[cfg(all(test, windows))]
const DOWNLOAD_MARK_STREAM: &str = ":Zone.Identifier";
#[cfg(all(test, windows))]
const DOWNLOAD_MARK_LIMIT: u64 = 64 * 1024;

#[cfg(all(test, windows))]
fn download_mark_path(path: &Path) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(DOWNLOAD_MARK_STREAM);
    PathBuf::from(value)
}

pub(crate) fn validate_existing_edit_text(content: &str) -> Result<(), String> {
    // Valid UTF-8 bytes can still represent unsupported text: ASCII-only UTF-16
    // without a BOM contains NULs. Do not offer a review or replace those bytes
    // with a UTF-8 draft whose previous version the text editor cannot restore.
    if content.contains('\0') {
        return Err(
            "This file contains null bytes and is not supported by the UTF-8 editor. Nothing was changed."
                .to_string(),
        );
    }
    Ok(())
}

pub(crate) fn validate_edit_content(content: &str) -> Result<(), String> {
    if content.len() > MAX_EDIT_BYTES {
        return Err(
            "Not saved: the edited file is larger than Code Hangar can edit here.".to_string(),
        );
    }
    if content.contains('\0') {
        return Err("Not saved: the content is not text.".to_string());
    }
    Ok(())
}

fn validate_origin(origin: &str) -> Result<&str, String> {
    match origin {
        "manual" | "value" | "ai_suggestion" | "ai_session" | "restore" | "ai_app" => Ok(origin),
        _ => Err("Not saved: unknown edit origin.".to_string()),
    }
}

fn snapshot_root(state: &super::AppState) -> Result<PathBuf, String> {
    if state.db_path().as_os_str().is_empty() {
        return Err(
            "Previous versions need Code Hangar's saved data file, which isn't available here."
                .to_string(),
        );
    }
    state
        .db_path()
        .parent()
        .map(|parent| parent.join(super::start_over::EDIT_SNAPSHOTS_FOLDER))
        .ok_or_else(|| {
            "Code Hangar can't find its data folder to keep previous versions.".to_string()
        })
}

// Previous versions kept by "Start over › Keep Recovery", and previous versions
// of a project removed from Code Hangar's list.
//
// The restart hands every catalog id out again, and a removal deletes the
// project's catalog rows (SQLite may later give one of those ids to another
// file). So such a version carries START_OVER_UNLINKED_ID (an id no catalog row
// has) and the path it was saved for; hangar-db's removal sets it in the same
// transaction that deletes the rows. Once that file is back in Code Hangar's
// list, the version is linked to it again only after the recorded and current
// paths prove the same native file identity. This preserves ordinary Windows
// case aliases without conflating case-distinct NTFS siblings. It happens when
// the file is opened (its previous versions are listed) and after its project
// folder is scanned. Compare and restore check the identity again.
//
// Versions saved before removals unlinked them can still point at a deleted
// row, or at an id now used by another file. `unlink_stale_links` sends those
// back to waiting by path before any listing or scan relink, so an old version
// never shows under a different file.

/// Send previous versions whose link no longer leads to their file back to
/// waiting by path: the catalog row they point at is gone, or it is now
/// another path (a reused id). `node_id` limits the check to one id.
fn unlink_stale_links(conn: &Connection, node_id: Option<i64>) -> DbResult<usize> {
    // A version linked to a temporary look (an ad-hoc root left by an older
    // Viewer) goes back to waiting too: a temporary look is not one of the
    // person's projects, and Recovery must keep showing the version.
    let mut stmt = conn.prepare(
        "SELECT es.id, es.path, n.path,
                EXISTS(SELECT 1 FROM node p
                       JOIN scan_root sr ON sr.path = p.path
                       WHERE p.id = es.project_id AND sr.adhoc = 1)
         FROM edit_snapshot es
         LEFT JOIN node n ON n.id = es.node_id
         WHERE es.node_id <> ?1 AND (?2 IS NULL OR es.node_id = ?2)",
    )?;
    let rows = stmt
        .query_map(params![START_OVER_UNLINKED_ID, node_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut unlinked = 0;
    for (id, recorded, current, in_temporary_look) in rows {
        if !in_temporary_look
            && current.is_some_and(|current| recorded_path_matches_current(&recorded, &current))
        {
            continue;
        }
        unlinked += conn.execute(
            "UPDATE edit_snapshot SET node_id = ?2, project_id = ?2
             WHERE id = ?1 AND node_id <> ?2",
            params![id, START_OVER_UNLINKED_ID],
        )?;
    }
    Ok(unlinked)
}

/// A path as Windows compares it: one separator, no long-path prefix, no
/// trailing separator, letter case ignored.
fn path_key(path: &str) -> String {
    let mut value = path.trim().replace('/', "\\");
    if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
        value = format!(r"\\{rest}");
    } else if let Some(rest) = value.strip_prefix(r"\\?\") {
        value = rest.to_string();
    }
    while value.len() > 1 && value.ends_with('\\') && !value.ends_with(":\\") {
        value.pop();
    }
    value.to_lowercase()
}

/// Exact normalized spelling used only to keep case-distinct Recovery entries
/// separate. Existing paths are first restated with the spelling Windows
/// reports for the file (or its parent), so drive-letter and separator aliases
/// do not create accidental duplicates while case below a sensitive directory
/// remains significant.
fn exact_path_key(path: &str) -> String {
    let spelled = super::inplace_write::exact_case_spelling(Path::new(path));
    let mut value = spelled.trim().replace('/', "\\");
    if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
        value = format!(r"\\{rest}");
    } else if let Some(rest) = value.strip_prefix(r"\\?\") {
        value = rest.to_string();
    }
    while value.len() > 1 && value.ends_with('\\') && !value.ends_with(":\\") {
        value.pop();
    }
    value
}

/// A saved path may be linked to a catalog row only when the two live paths
/// identify the same native object. If both paths are absent, retain only an
/// exact-spelling link; a case-folded guess could bind a Recovery copy to the
/// wrong sibling on case-sensitive NTFS.
fn recorded_path_matches_current(recorded: &str, current: &str) -> bool {
    match (
        super::direct_local_object_identity(Path::new(recorded)),
        super::direct_local_object_identity(Path::new(current)),
    ) {
        (Some(recorded), Some(current)) => recorded == current,
        (None, None) => exact_path_key(recorded) == exact_path_key(current),
        _ => false,
    }
}

/// Containment is proven through native directory identity whenever the root
/// exists. The exact textual fallback is reserved for an unavailable root and
/// never folds case.
fn recorded_path_is_inside(recorded: &str, root: &str) -> bool {
    let recorded = Path::new(recorded);
    let root_path = Path::new(root);
    if super::direct_local_object_identity(root_path).is_some() {
        return super::local_path_is_within(recorded, root_path);
    }
    let key = exact_path_key(&recorded.to_string_lossy());
    let root_key = exact_path_key(root);
    path_key_is_inside(&key, &root_key)
}

fn unlinked_snapshots(conn: &Connection) -> DbResult<Vec<(i64, String)>> {
    let mut stmt = conn.prepare("SELECT id, path FROM edit_snapshot WHERE node_id = ?1")?;
    let rows = stmt
        .query_map([START_OVER_UNLINKED_ID], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The file's recorded path and owning project, if it is a file that is in
/// Code Hangar's list now. A temporary look (an ad-hoc root left by an older
/// Viewer) is not a project: a file listed only there has no owner here.
fn listed_file(conn: &Connection, node_id: i64) -> DbResult<Option<(String, i64)>> {
    let found: Option<(String, Option<i64>)> = conn
        .query_row(
            "SELECT n.path,
                    (SELECT ni.project_id FROM nav_item ni
                     JOIN node p ON p.id = ni.project_id
                     LEFT JOIN scan_root sr ON sr.path = p.path
                     WHERE ni.node_id = n.id AND COALESCE(sr.adhoc, 0) = 0
                     ORDER BY ni.project_id LIMIT 1)
             FROM node n
             WHERE n.id = ?1 AND n.present = 1 AND n.kind <> 'project' AND n.path IS NOT NULL",
            [node_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.and_then(|(path, project_id)| project_id.map(|project_id| (path, project_id))))
}

/// Link the kept previous versions of this file to it again. Returns how many
/// were linked. First, versions linked to this id that were saved for another
/// path (the id was reused) go back to waiting for their own file, so every
/// caller that lists, adds or relinks versions of a file sees only its own.
pub(crate) fn relink_for_node(conn: &Connection, node_id: i64) -> DbResult<usize> {
    if node_id <= 0 {
        return Ok(0);
    }
    unlink_stale_links(conn, Some(node_id))?;
    let unlinked = unlinked_snapshots(conn)?;
    if unlinked.is_empty() {
        return Ok(0);
    }
    let Some((path, project_id)) = listed_file(conn, node_id)? else {
        return Ok(0);
    };
    let mut linked = 0;
    for (id, recorded) in unlinked {
        if !recorded_path_matches_current(&recorded, &path) {
            continue;
        }
        linked += conn.execute(
            "UPDATE edit_snapshot SET node_id = ?2, project_id = ?3
             WHERE id = ?1 AND node_id = ?4",
            params![id, node_id, project_id, START_OVER_UNLINKED_ID],
        )?;
    }
    Ok(linked)
}

/// The listed file a kept version was saved for. Exact matches use the path
/// index; `case_insensitive_scan` also compares every listed path ignoring
/// letter case, which reads the whole list, so it is only used for one version
/// the person asked for.
fn file_for_recorded_path(
    conn: &Connection,
    recorded: &str,
    root: Option<&str>,
    case_insensitive_scan: bool,
) -> DbResult<Option<i64>> {
    let mut candidates = vec![
        recorded.to_string(),
        recorded.replace('/', "\\"),
        recorded.replace('\\', "/"),
    ];
    // The scanned folder as it is spelled now, followed by the rest of the
    // recorded path: covers a folder added again with different letter case.
    if let Some(root) = root.map(|root| root.trim_end_matches(['\\', '/'])) {
        if let Some(rest) = recorded
            .get(..root.len())
            .filter(|head| head.eq_ignore_ascii_case(root))
            .and_then(|_| recorded.get(root.len()..))
        {
            candidates.push(format!("{root}{rest}"));
        }
    }
    candidates.dedup();
    let exact = "SELECT id, path FROM node
                 WHERE path = ?1 AND present = 1 AND kind <> 'project'
                 ORDER BY id";
    let folded = "SELECT id, path FROM node
                  WHERE path = ?1 COLLATE NOCASE AND present = 1 AND kind <> 'project'
                  ORDER BY id";
    let mut queries = vec![exact];
    if case_insensitive_scan {
        queries.push(folded);
    }
    for query in queries {
        let mut stmt = conn.prepare(query)?;
        for candidate in &candidates {
            let rows = stmt
                .query_map([candidate], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some((id, _)) = rows
                .into_iter()
                .find(|(_, path)| recorded_path_matches_current(recorded, path))
            {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}

/// After the scan of the folder with this scan-root id. A temporary look
/// (ad-hoc root) is not one of the person's projects, so its scan links
/// nothing: a kept version must stay in Recovery until its own project is back.
/// If Code Hangar can't tell, it links nothing; opening the file links later.
pub(crate) fn relink_after_root_scan(db: &Db, root_id: i64, root: &str) {
    if db.root_is_adhoc(root_id).unwrap_or(true) {
        return;
    }
    relink_after_scan(db, root);
}

/// After a project folder is scanned: link the kept previous versions of its
/// files again. Best effort; opening a file links its versions too.
pub(crate) fn relink_after_scan(db: &Db, root: &str) {
    let _ = db.with_recovery_writer(|conn| {
        let has_table: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'edit_snapshot')",
            [],
            |row| row.get(0),
        )?;
        if has_table {
            unlink_stale_links(conn, None)?;
            relink_under_root(conn, root)?;
        }
        Ok(())
    });
}

fn relink_under_root(conn: &Connection, root: &str) -> DbResult<usize> {
    let mut seen = HashSet::new();
    let mut linked = 0;
    for (_, recorded) in unlinked_snapshots(conn)? {
        if !recorded_path_is_inside(&recorded, root) || !seen.insert(exact_path_key(&recorded)) {
            continue;
        }
        if let Some(node_id) = file_for_recorded_path(conn, &recorded, Some(root), false)? {
            linked += relink_for_node(conn, node_id)?;
        }
    }
    Ok(linked)
}

const NOT_LISTED_SINCE_START_OVER: &str = "Code Hangar can't find this file in its list since you started over or removed its project. Add its project again, then try again. Nothing changed.";

/// The item a previous version is kept for, linked first exactly as compare and restore
/// link it (a stale link is fixed by its recorded path), so a check on this item is a
/// check on the file they then use.
#[cfg(feature = "agent_automation")]
pub(crate) fn snapshot_node_id(state: &super::AppState, snapshot_id: i64) -> Result<i64, String> {
    let db = state.db()?;
    ensure_snapshot_linked(&db, snapshot_id, "Can't use it")?;
    db.with_recovery_writer(|conn| {
        hangar_mutation::ensure_journal_schema(conn)
            .map_err(|error| DbError::FileRead(error.to_string()))?;
        conn.query_row(
            "SELECT node_id FROM edit_snapshot WHERE id = ?1",
            [snapshot_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(DbError::from)
    })
    .map_err(super::to_message)?
    .ok_or_else(|| "That previous version is no longer available.".to_string())
}

/// Compare and restore of a version that waits for its file (kept by Start
/// over, or of a removed project): link it to its file first, or say what to
/// do.
fn ensure_snapshot_linked(db: &Db, snapshot_id: i64, refusal: &str) -> Result<(), String> {
    db.with_recovery_writer(|conn| {
        hangar_mutation::ensure_journal_schema(conn)
            .map_err(|error| DbError::FileRead(error.to_string()))?;
        let record: Option<(i64, String)> = conn
            .query_row(
                "SELECT node_id, path FROM edit_snapshot WHERE id = ?1",
                [snapshot_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((node_id, recorded)) = record else {
            // The caller reports a missing version in its own words.
            return Ok(());
        };
        if node_id != START_OVER_UNLINKED_ID && unlink_stale_links(conn, Some(node_id))? == 0 {
            return Ok(());
        }
        if let Some(file) = file_for_recorded_path(conn, &recorded, None, true)? {
            relink_for_node(conn, file)?;
        }
        let still_unlinked: bool = conn.query_row(
            "SELECT node_id = ?2 FROM edit_snapshot WHERE id = ?1",
            params![snapshot_id, START_OVER_UNLINKED_ID],
            |row| row.get(0),
        )?;
        if still_unlinked {
            return Err(DbError::Message(format!(
                "{refusal}: {NOT_LISTED_SINCE_START_OVER}"
            )));
        }
        Ok(())
    })
    .map_err(super::to_message)
}

// Previous versions waiting for their file (kept by Start over, or of a
// project removed from the list) that no file in the list leads to.

// A kept version links to its file again by itself once that file is back at
// the same place. One whose file was moved, renamed or deleted, or whose
// project isn't back, would wait forever: nothing would show it, yet its saved
// copy would keep using space. Recovery lists these ("Previous versions not
// linked to a file") and lets the person delete each one, so nothing stays on
// disk that no screen shows.

// Deleting one removes its record and Code Hangar's own saved copy in the
// edit-snapshots folder, and nothing else: never a project file, never a
// folder outside edit-snapshots, never a version that is linked again.

/// Its project folder is in the list, but no listed file is at its place: the
/// file was moved, renamed or deleted.
pub const UNLINKED_FILE_NOT_FOUND: &str = "fileNotFound";
/// No project folder in the list contains its place.
pub const UNLINKED_PROJECT_NOT_LISTED: &str = "projectNotListed";

/// A previous version waiting for its file (kept by Start over, or of a
/// removed project) that no file in the list leads to.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnlinkedPreviousVersion {
    pub id: i64,
    /// Where the file was when the version was saved.
    pub path: String,
    pub created_at: String,
    pub bytes: u64,
    pub origin: String,
    /// [`UNLINKED_FILE_NOT_FOUND`] or [`UNLINKED_PROJECT_NOT_LISTED`].
    pub reason: String,
}

/// What deleting an unlinked previous version did.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnlinkedPreviousVersionDeleted {
    pub id: i64,
    pub path: String,
    /// The saved copy was already gone, so only the record was removed.
    pub saved_copy_was_missing: bool,
    pub message: String,
}

const UNLINKED_VERSION_GONE: &str =
    "Didn't delete: that previous version is no longer there. Nothing changed.";
const UNLINKED_VERSION_LINKED_AGAIN: &str = "Didn't delete: this previous version is linked to its file again. Open the file to see it under Previous versions. Nothing changed.";
const UNLINKED_VERSION_FILE_IS_BACK: &str = "Didn't delete: its file is back in Code Hangar's list, so this version links to it when you open the file. Nothing changed.";
const UNLINKED_VERSION_SHARED_COPY: &str =
    "Didn't delete: another record in Recovery uses the same saved copy. Nothing changed.";
const UNLINKED_VERSION_NOT_OWNED: &str = "Didn't delete: its saved copy isn't in Code Hangar's own folder for previous versions, so Code Hangar won't touch it. Nothing changed.";
const UNLINKED_VERSION_NOT_PLAIN: &str = "Didn't delete: its saved copy isn't a plain folder (it may be a link to somewhere else), so Code Hangar won't touch it. Nothing changed.";
const UNLINKED_VERSION_WAITS_FOR_SCAN: &str = "Didn't delete: a scan is running, and it may link this version to its file again. Wait for the scan to finish, then try again. Nothing changed.";
const UNLINKED_VERSION_BUSY: &str = "Didn't delete: Code Hangar is busy with a cleanup check, a backup, a move or a restore. Wait for it to finish, then try again. Nothing changed.";
const UNLINKED_VERSION_LOCK_PROBLEM: &str = "Didn't delete: Code Hangar couldn't check whether another action is running. Restart Code Hangar, then try again. Nothing changed.";

/// Recovery's list of previous versions no file leads to. Read-only: it
/// changes no record and no file. A version whose file is listed again is left
/// out, because it links when that file is opened or its folder is scanned.
pub(crate) fn list_unlinked(
    state: &super::AppState,
) -> Result<Vec<UnlinkedPreviousVersion>, String> {
    state
        .db()?
        .with_recovery_writer(|conn| unlinked_versions(conn))
        .map_err(super::to_message)
}

/// Delete one previous version from Recovery's unlinked list: its record, its
/// backup record and its saved copy in Code Hangar's edit-snapshots folder.
pub(crate) fn delete_unlinked(
    state: &super::AppState,
    snapshot_id: i64,
) -> Result<UnlinkedPreviousVersionDeleted, String> {
    delete_unlinked_impl(state, snapshot_id, None)
}

pub(crate) fn delete_unlinked_confirmed(
    state: &super::AppState,
    expected: &UnlinkedPreviousVersion,
) -> Result<UnlinkedPreviousVersionDeleted, String> {
    delete_unlinked_impl(state, expected.id, Some(expected))
}

fn delete_unlinked_impl(
    state: &super::AppState,
    snapshot_id: i64,
    expected: Option<&UnlinkedPreviousVersion>,
) -> Result<UnlinkedPreviousVersionDeleted, String> {
    // A scan may link the version to its file again, so it must finish first.
    if state.jobs.has_any_running_job() {
        return Err(UNLINKED_VERSION_WAITS_FOR_SCAN.to_string());
    }
    // Scans hold this lock for reading; cleanup checks, backups, moves and
    // restores hold it for writing.
    let _gate = match state.inventory_mutation_gate.try_write() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) => return Err(UNLINKED_VERSION_BUSY.to_string()),
        Err(std::sync::TryLockError::Poisoned(_)) => {
            return Err(UNLINKED_VERSION_LOCK_PROBLEM.to_string())
        }
    };
    // Keep Recovery copies previous versions: while a start over waits, or
    // before Recovery is back, a delete would clash with that copy.
    super::start_over::ensure_not_waiting_to_start_over(state)?;
    let snapshot_root = snapshot_root(state)?;
    hangar_mutation::validate_local_mutation_path(&snapshot_root).map_err(|error| {
        format!(
            "Didn't delete: the folder that keeps previous versions isn't on this PC ({error}). Nothing changed."
        )
    })?;
    state
        .db()?
        .with_recovery_writer(|conn| {
            delete_unlinked_with_conn(conn, &snapshot_root, snapshot_id, expected)
        })
        .map_err(super::to_message)
}

fn edit_snapshot_table_exists(conn: &Connection) -> DbResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'edit_snapshot')",
        [],
        |row| row.get(0),
    )?)
}

/// The project folders in Code Hangar's list: (path as listed, path key).
/// Temporary looks (ad-hoc roots) are not in the list.
fn listed_project_roots(conn: &Connection) -> DbResult<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT p.path FROM node p
         LEFT JOIN scan_root sr ON sr.path = p.path
         WHERE p.kind = 'project' AND p.present = 1 AND p.path IS NOT NULL
           AND COALESCE(sr.adhoc, 0) = 0",
    )?;
    let roots = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(roots
        .into_iter()
        .map(|root| {
            let key = path_key(&root);
            (root, key)
        })
        .collect())
}

/// Whether `key` names a place inside the folder `root_key` (both path keys).
fn path_key_is_inside(key: &str, root_key: &str) -> bool {
    if root_key.is_empty() {
        return false;
    }
    key.strip_prefix(root_key).is_some_and(|rest| {
        if root_key.ends_with('\\') {
            !rest.is_empty()
        } else {
            rest.len() > 1 && rest.starts_with('\\')
        }
    })
}

/// Why a kept version isn't linked, or `None` when a listed file is at its
/// place (it links by itself). `case_insensitive_scan` as in
/// [`file_for_recorded_path`].
fn unlinked_reason(
    conn: &Connection,
    roots: &[(String, String)],
    recorded: &str,
    case_insensitive_scan: bool,
) -> DbResult<Option<&'static str>> {
    let Some((root, _)) = roots
        .iter()
        .find(|(root, _)| recorded_path_is_inside(recorded, root))
    else {
        return Ok(Some(UNLINKED_PROJECT_NOT_LISTED));
    };
    if file_for_recorded_path(conn, recorded, Some(root), case_insensitive_scan)?.is_some() {
        return Ok(None);
    }
    Ok(Some(UNLINKED_FILE_NOT_FOUND))
}

fn unlinked_versions(conn: &Connection) -> DbResult<Vec<UnlinkedPreviousVersion>> {
    if !edit_snapshot_table_exists(conn)? {
        return Ok(Vec::new());
    }
    let roots = listed_project_roots(conn)?;
    let mut stmt = conn.prepare(
        "SELECT id, path, created_at, bytes, origin
         FROM edit_snapshot
         WHERE node_id = ?1
         ORDER BY id DESC",
    )?;
    let rows = stmt
        .query_map([START_OVER_UNLINKED_ID], |row| {
            Ok(UnlinkedPreviousVersion {
                id: row.get(0)?,
                path: row.get(1)?,
                created_at: row.get(2)?,
                bytes: row.get::<_, i64>(3)?.max(0) as u64,
                origin: row.get(4)?,
                reason: String::new(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut versions = Vec::with_capacity(rows.len());
    for mut version in rows {
        if let Some(reason) = unlinked_reason(conn, &roots, &version.path, false)? {
            version.reason = reason.to_string();
            versions.push(version);
        }
    }
    Ok(versions)
}

/// A folder Code Hangar can delete as a saved copy: a real folder, not a link
/// or junction to somewhere else.
fn is_plain_folder(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}

type UnlinkedVersionDbRecord = (i64, String, String, u64, String, i64, Option<String>);

fn delete_unlinked_with_conn(
    conn: &mut Connection,
    snapshot_root: &Path,
    snapshot_id: i64,
    expected: Option<&UnlinkedPreviousVersion>,
) -> DbResult<UnlinkedPreviousVersionDeleted> {
    if !edit_snapshot_table_exists(conn)? {
        return Err(DbError::Message(UNLINKED_VERSION_GONE.to_string()));
    }
    // One write transaction from the checks to the delete: a relink by path
    // (opening the file, a scan) can't slip in between.
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let record: Option<UnlinkedVersionDbRecord> = tx
        .query_row(
            "SELECT es.node_id, es.path, es.created_at, es.bytes, es.origin,
                    es.backup_id, b.destination
             FROM edit_snapshot es
             LEFT JOIN backup b ON b.id = es.backup_id
             WHERE es.id = ?1",
            [snapshot_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get::<_, i64>(3)?.max(0) as u64,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    let Some((node_id, recorded, created_at, bytes, origin, backup_id, destination)) = record
    else {
        return Err(DbError::Message(UNLINKED_VERSION_GONE.to_string()));
    };
    if node_id != START_OVER_UNLINKED_ID {
        return Err(DbError::Message(UNLINKED_VERSION_LINKED_AGAIN.to_string()));
    }
    let roots = listed_project_roots(&tx)?;
    let reason = unlinked_reason(&tx, &roots, &recorded, true)?
        .ok_or_else(|| DbError::Message(UNLINKED_VERSION_FILE_IS_BACK.to_string()))?;
    let current = UnlinkedPreviousVersion {
        id: snapshot_id,
        path: recorded.clone(),
        created_at,
        bytes,
        origin,
        reason: reason.to_string(),
    };
    if expected.is_some_and(|expected| expected != &current) {
        return Err(DbError::Message(
            "That previous version changed after the Windows confirmation. Nothing was deleted."
                .to_string(),
        ));
    }
    if hangar_mutation::backup_other_references(&tx, backup_id, snapshot_id)? > 0 {
        return Err(DbError::Message(UNLINKED_VERSION_SHARED_COPY.to_string()));
    }
    let mut saved_copy_was_missing = true;
    if let Some(destination) = destination {
        let destination = PathBuf::from(destination);
        // Only a folder directly inside edit-snapshots, and never one the
        // version's own file would be inside.
        if !snapshot_destination_is_owned(snapshot_root, &destination)
            || recorded_path_is_inside(&recorded, &destination.to_string_lossy())
        {
            return Err(DbError::Message(UNLINKED_VERSION_NOT_OWNED.to_string()));
        }
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if is_plain_folder(&metadata) => {
                hangar_mutation::delete_plain_local_tree_exact(&destination).map_err(|error| {
                    DbError::Message(format!(
                        "Didn't finish deleting: Code Hangar couldn't remove its saved copy ({error}). Part of that copy may already be gone. The version stays listed, so you can try again. Your project files weren't touched."
                    ))
                })?;
                saved_copy_was_missing = false;
            }
            Ok(_) => {
                return Err(DbError::Message(UNLINKED_VERSION_NOT_PLAIN.to_string()));
            }
            // Only proven absence counts as already gone.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(DbError::Message(format!(
                    "Didn't delete: Code Hangar couldn't check its saved copy ({error}). Nothing changed."
                )));
            }
        }
    }
    let removed = tx.execute(
        "DELETE FROM edit_snapshot WHERE id = ?1 AND node_id = ?2",
        params![snapshot_id, START_OVER_UNLINKED_ID],
    )?;
    if removed != 1 {
        return Err(DbError::Message(UNLINKED_VERSION_GONE.to_string()));
    }
    tx.execute("DELETE FROM backup WHERE id = ?1", [backup_id])?;
    tx.commit()?;
    let name = Path::new(&recorded)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| recorded.clone());
    let message = if saved_copy_was_missing {
        format!(
            "Removed the previous version of {name} from Recovery. Its saved copy was already gone. Your project files weren't touched."
        )
    } else {
        format!(
            "Deleted the previous version of {name}. Code Hangar deleted only its own saved copy. Your project files weren't touched."
        )
    };
    Ok(UnlinkedPreviousVersionDeleted {
        id: snapshot_id,
        path: recorded,
        saved_copy_was_missing,
        message,
    })
}

// Previous versions of project files, as Settings shows them. Settings shows how many there are and the space their
// saved copies use, and deletes the ones the person chooses: older than a
// number of days, or every one of a project.

// A clean-up deletes Code Hangar's own saved copies (folders directly inside
// edit-snapshots) and their records, and nothing else: never a project file,
// never a version still being saved ('prepared', which is also the version a
// torn write left to put back), never a saved copy another record uses, and
// never one that isn't a plain folder. It is refused while a save or restore
// runs in this Code Hangar, and while a start over waits. Each clean-up is
// recorded in `edit_snapshot_cleanup`.

/// Past this many previous versions of one file, the file's list and Settings
/// suggest cleaning up. Nothing is deleted by itself.
pub const PROJECT_VERSIONS_HINT_AT: u64 = 20;

/// One project's previous versions.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersionsEntry {
    pub project_id: i64,
    pub name: String,
    pub path: Option<String>,
    pub files: u64,
    pub versions: u64,
    pub bytes: u64,
    pub oldest_at: Option<String>,
    /// Files of this project with more than [`PROJECT_VERSIONS_HINT_AT`] versions.
    pub files_over_hint: u64,
}

/// Every project's previous versions, for Settings.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersionsSummary {
    pub files: u64,
    pub versions: u64,
    pub bytes: u64,
    pub files_over_hint: u64,
    pub hint_at: u64,
    pub projects: Vec<ProjectVersionsEntry>,
}

/// What a clean-up did.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersionsCleanup {
    pub removed: u64,
    pub removed_bytes: u64,
    /// Chosen versions that stayed: being saved, shared, or their saved copy
    /// couldn't be removed.
    pub kept: u64,
    pub message: String,
}

/// One exact saved-version row selected for a native cleanup confirmation.
/// These fields are also the compare-and-delete contract used after approval.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersionDeleteTarget {
    pub snapshot_id: i64,
    pub project_id: i64,
    pub node_id: i64,
    pub recorded_path: String,
    pub bytes: u64,
    pub created_at: String,
    pub backup_id: i64,
    pub destination: Option<String>,
    pub project_name: Option<String>,
    pub project_path: Option<String>,
}

/// Server-derived selection shown by the native previous-version cleanup
/// question. `cutoff_at` is fixed before the question so time passing while it
/// is open cannot silently add another version to the approved set.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersionsDeleteFacts {
    pub project_id: Option<i64>,
    pub older_than_days: Option<u32>,
    pub cutoff_at: Option<String>,
    pub files: u64,
    pub bytes: u64,
    pub targets_digest: String,
    pub targets: Vec<ProjectVersionDeleteTarget>,
}

const PROJECT_VERSIONS_NOTHING_CHOSEN: &str =
    "Didn't delete: choose a project or an age first. Nothing changed.";
const PROJECT_VERSIONS_SAVE_RUNNING: &str = "Didn't delete: a file is being saved or restored right now. Wait for it to finish, then try again. Nothing changed.";
const PROJECT_VERSIONS_LOCK_PROBLEM: &str = "Didn't delete: Code Hangar couldn't check whether a save is running. Restart Code Hangar, then try again. Nothing changed.";

fn validate_project_versions_selector(
    project_id: Option<i64>,
    older_than_days: Option<u32>,
) -> Result<(), String> {
    if project_id.is_none() && older_than_days.is_none() {
        return Err(PROJECT_VERSIONS_NOTHING_CHOSEN.to_string());
    }
    if project_id.is_some_and(|id| id <= 0) {
        return Err("Didn't delete: that project isn't valid. Nothing changed.".to_string());
    }
    Ok(())
}

fn project_versions_cleanup_gate(
    state: &super::AppState,
) -> Result<std::sync::RwLockWriteGuard<'_, ()>, String> {
    match state.start_over_gate.try_write() {
        Ok(guard) => Ok(guard),
        Err(std::sync::TryLockError::WouldBlock) => Err(PROJECT_VERSIONS_SAVE_RUNNING.to_string()),
        Err(std::sync::TryLockError::Poisoned(_)) => Err(PROJECT_VERSIONS_LOCK_PROBLEM.to_string()),
    }
}

fn project_versions_delete_facts_with_conn(
    conn: &mut Connection,
    project_id: Option<i64>,
    older_than_days: Option<u32>,
    cutoff: Option<chrono::DateTime<chrono::Utc>>,
) -> DbResult<ProjectVersionsDeleteFacts> {
    unlink_stale_links(conn, None)?;
    project_versions_delete_facts_query(conn, project_id, older_than_days, cutoff)
}

fn project_versions_delete_facts_query(
    conn: &Connection,
    project_id: Option<i64>,
    older_than_days: Option<u32>,
    cutoff: Option<chrono::DateTime<chrono::Utc>>,
) -> DbResult<ProjectVersionsDeleteFacts> {
    let mut stmt = conn.prepare(
        "SELECT es.id, es.project_id, es.node_id, es.path, es.bytes, es.created_at,
                es.backup_id, b.destination, p.name, p.path
         FROM edit_snapshot es
         LEFT JOIN backup b ON b.id = es.backup_id
         LEFT JOIN node p ON p.id = es.project_id
         WHERE es.node_id <> ?1 AND es.status = 'saved'
           AND (?2 IS NULL OR es.project_id = ?2)
         ORDER BY es.id",
    )?;
    let targets = stmt
        .query_map(params![START_OVER_UNLINKED_ID, project_id], |row| {
            Ok(ProjectVersionDeleteTarget {
                snapshot_id: row.get(0)?,
                project_id: row.get(1)?,
                node_id: row.get(2)?,
                recorded_path: row.get(3)?,
                bytes: row.get::<_, i64>(4)?.max(0) as u64,
                created_at: row.get(5)?,
                backup_id: row.get(6)?,
                destination: row.get(7)?,
                project_name: row.get(8)?,
                project_path: row.get(9)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|target| saved_before(&target.created_at, cutoff))
        .collect::<Vec<_>>();
    drop(stmt);
    let files = targets
        .iter()
        .map(|target| target.node_id)
        .collect::<HashSet<_>>()
        .len() as u64;
    let bytes = targets.iter().map(|target| target.bytes).sum();
    let encoded = serde_json::to_vec(&targets)
        .map_err(|error| DbError::Message(format!("Could not bind cleanup facts: {error}")))?;
    let targets_digest = format!("blake3:{}", blake3::hash(&encoded).to_hex());
    Ok(ProjectVersionsDeleteFacts {
        project_id,
        older_than_days,
        cutoff_at: cutoff.map(|value| value.to_rfc3339()),
        files,
        bytes,
        targets_digest,
        targets,
    })
}

pub(crate) fn project_versions_delete_facts(
    state: &super::AppState,
    project_id: Option<i64>,
    older_than_days: Option<u32>,
) -> Result<ProjectVersionsDeleteFacts, String> {
    validate_project_versions_selector(project_id, older_than_days)?;
    let _saves = project_versions_cleanup_gate(state)?;
    super::start_over::ensure_not_waiting_to_start_over(state)?;
    let cutoff =
        older_than_days.map(|days| chrono::Utc::now() - chrono::Duration::days(i64::from(days)));
    state
        .db()?
        .with_recovery_writer(|conn| {
            project_versions_delete_facts_with_conn(conn, project_id, older_than_days, cutoff)
        })
        .map_err(super::to_message)
}

fn project_versions_cutoff_from_facts(
    facts: &ProjectVersionsDeleteFacts,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, String> {
    match (facts.older_than_days, facts.cutoff_at.as_deref()) {
        (None, None) => Ok(None),
        (Some(_), Some(value)) => chrono::DateTime::parse_from_rfc3339(value)
            .map(|value| Some(value.with_timezone(&chrono::Utc)))
            .map_err(|_| {
                "The confirmed previous-version cutoff is invalid. Nothing was deleted.".to_string()
            }),
        _ => Err(
            "The confirmed previous-version selection is inconsistent. Nothing was deleted."
                .to_string(),
        ),
    }
}

pub(crate) fn project_versions_delete_revalidate(
    state: &super::AppState,
    expected: &ProjectVersionsDeleteFacts,
) -> Result<ProjectVersionsDeleteFacts, String> {
    validate_project_versions_selector(expected.project_id, expected.older_than_days)?;
    let cutoff = project_versions_cutoff_from_facts(expected)?;
    let _saves = project_versions_cleanup_gate(state)?;
    super::start_over::ensure_not_waiting_to_start_over(state)?;
    state
        .db()?
        .with_recovery_writer(|conn| {
            project_versions_delete_facts_with_conn(
                conn,
                expected.project_id,
                expected.older_than_days,
                cutoff,
            )
        })
        .map_err(super::to_message)
}

pub(crate) fn delete_project_versions_confirmed(
    state: &super::AppState,
    expected: &ProjectVersionsDeleteFacts,
) -> Result<ProjectVersionsCleanup, String> {
    validate_project_versions_selector(expected.project_id, expected.older_than_days)?;
    let cutoff = project_versions_cutoff_from_facts(expected)?;
    let _saves = project_versions_cleanup_gate(state)?;
    super::start_over::ensure_not_waiting_to_start_over(state)?;
    let snapshot_root = snapshot_root(state)?;
    hangar_mutation::validate_local_mutation_path(&snapshot_root).map_err(|error| {
        format!(
            "Didn't delete: the folder that keeps previous versions isn't on this PC ({error}). Nothing changed."
        )
    })?;
    state
        .db()?
        .with_recovery_writer(|conn| {
            unlink_stale_links(conn, None)?;
            delete_project_versions_confirmed_with_conn(conn, &snapshot_root, expected, cutoff)
        })
        .map_err(super::to_message)
}

fn delete_project_versions_confirmed_with_conn(
    conn: &mut Connection,
    snapshot_root: &Path,
    expected: &ProjectVersionsDeleteFacts,
    cutoff: Option<chrono::DateTime<chrono::Utc>>,
) -> DbResult<ProjectVersionsCleanup> {
    hangar_mutation::ensure_journal_schema(conn)
        .map_err(|error| DbError::FileRead(error.to_string()))?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = project_versions_delete_facts_query(
        &tx,
        expected.project_id,
        expected.older_than_days,
        cutoff,
    )?;
    if current != *expected {
        return Err(DbError::Message(
            "The previous-version selection changed after the Windows confirmation. Nothing was deleted."
                .to_string(),
        ));
    }
    if expected.targets.is_empty() {
        return Ok(ProjectVersionsCleanup {
            removed: 0,
            removed_bytes: 0,
            kept: 0,
            message: "There were no previous versions to delete. Nothing changed.".to_string(),
        });
    }
    tx.execute(
        "INSERT INTO edit_snapshot_cleanup(project_id, older_than, status, started_at)
         VALUES(?1, ?2, 'running', ?3)",
        params![
            expected.project_id,
            expected.cutoff_at,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let cleanup_id = tx.last_insert_rowid();
    let mut removed = 0u64;
    let mut removed_bytes = 0u64;
    let mut kept = 0u64;
    for target in &expected.targets {
        if delete_one_project_version_exact(&tx, snapshot_root, target)? {
            removed += 1;
            removed_bytes += target.bytes;
        } else {
            kept += 1;
        }
    }
    tx.execute(
        "UPDATE edit_snapshot_cleanup
         SET status = ?2, finished_at = ?3, removed_versions = ?4, removed_bytes = ?5,
             kept_versions = ?6
         WHERE id = ?1",
        params![
            cleanup_id,
            if kept == 0 { "done" } else { "partial" },
            chrono::Utc::now().to_rfc3339(),
            removed as i64,
            removed_bytes as i64,
            kept as i64
        ],
    )?;
    tx.commit()?;
    Ok(ProjectVersionsCleanup {
        removed,
        removed_bytes,
        kept,
        message: project_versions_cleanup_message(removed, kept),
    })
}

fn project_version_delete_target(
    conn: &Connection,
    snapshot_id: i64,
) -> rusqlite::Result<Option<ProjectVersionDeleteTarget>> {
    conn.query_row(
        "SELECT es.id, es.project_id, es.node_id, es.path, es.bytes, es.created_at,
                es.backup_id, b.destination, p.name, p.path
         FROM edit_snapshot es
         LEFT JOIN backup b ON b.id = es.backup_id
         LEFT JOIN node p ON p.id = es.project_id
         WHERE es.id = ?1 AND es.status = 'saved'",
        [snapshot_id],
        |row| {
            Ok(ProjectVersionDeleteTarget {
                snapshot_id: row.get(0)?,
                project_id: row.get(1)?,
                node_id: row.get(2)?,
                recorded_path: row.get(3)?,
                bytes: row.get::<_, i64>(4)?.max(0) as u64,
                created_at: row.get(5)?,
                backup_id: row.get(6)?,
                destination: row.get(7)?,
                project_name: row.get(8)?,
                project_path: row.get(9)?,
            })
        },
    )
    .optional()
}

fn delete_one_project_version_exact(
    tx: &rusqlite::Transaction<'_>,
    snapshot_root: &Path,
    expected: &ProjectVersionDeleteTarget,
) -> DbResult<bool> {
    if project_version_delete_target(tx, expected.snapshot_id)?.as_ref() != Some(expected) {
        return Ok(false);
    }
    let in_backup_delete: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM backup_deletion WHERE backup_id = ?1)",
        [expected.backup_id],
        |row| row.get(0),
    )?;
    if in_backup_delete
        || hangar_mutation::backup_other_references(tx, expected.backup_id, expected.snapshot_id)?
            > 0
    {
        return Ok(false);
    }
    if let Some(destination) = &expected.destination {
        let destination = PathBuf::from(destination);
        if !snapshot_destination_is_owned(snapshot_root, &destination)
            || recorded_path_is_inside(&expected.recorded_path, &destination.to_string_lossy())
        {
            return Ok(false);
        }
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if is_plain_folder(&metadata) => {
                if hangar_mutation::delete_plain_local_tree_exact(&destination).is_err() {
                    return Ok(false);
                }
            }
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Ok(false),
        }
    }
    if tx.execute(
        "DELETE FROM edit_snapshot WHERE id = ?1 AND status = 'saved'",
        [expected.snapshot_id],
    )? != 1
    {
        return Ok(false);
    }
    tx.execute("DELETE FROM backup WHERE id = ?1", [expected.backup_id])?;
    Ok(true)
}

/// Settings' summary of previous versions of project files. Versions waiting
/// for their file (kept by Start over, or of a removed project) are Recovery's
/// and are not counted here.
pub(crate) fn project_versions_summary(
    state: &super::AppState,
) -> Result<ProjectVersionsSummary, String> {
    state
        .db()?
        .with_recovery_writer(|conn| {
            if !edit_snapshot_table_exists(conn)? {
                return Ok(ProjectVersionsSummary {
                    hint_at: PROJECT_VERSIONS_HINT_AT,
                    ..ProjectVersionsSummary::default()
                });
            }
            // A version whose link no longer leads to its file is Recovery's.
            unlink_stale_links(conn, None)?;
            project_versions_summary_with_conn(conn).map_err(DbError::from)
        })
        .map_err(super::to_message)
}

fn project_versions_summary_with_conn(
    conn: &Connection,
) -> Result<ProjectVersionsSummary, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT es.project_id, p.name, p.path, es.node_id, COUNT(*), COALESCE(SUM(es.bytes), 0),
                MIN(es.created_at)
         FROM edit_snapshot es
         LEFT JOIN node p ON p.id = es.project_id
         WHERE es.node_id <> ?1
         GROUP BY es.project_id, es.node_id
         ORDER BY es.project_id",
    )?;
    let rows = stmt
        .query_map([START_OVER_UNLINKED_ID], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(4)?.max(0) as u64,
                row.get::<_, i64>(5)?.max(0) as u64,
                row.get::<_, Option<String>>(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut summary = ProjectVersionsSummary {
        hint_at: PROJECT_VERSIONS_HINT_AT,
        ..ProjectVersionsSummary::default()
    };
    for (project_id, name, path, versions, bytes, oldest) in rows {
        let over = u64::from(versions > PROJECT_VERSIONS_HINT_AT);
        summary.files += 1;
        summary.versions += versions;
        summary.bytes += bytes;
        summary.files_over_hint += over;
        if summary
            .projects
            .last()
            .is_none_or(|entry| entry.project_id != project_id)
        {
            summary.projects.push(ProjectVersionsEntry {
                project_id,
                name: name
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "Project".to_string()),
                path,
                files: 0,
                versions: 0,
                bytes: 0,
                oldest_at: None,
                files_over_hint: 0,
            });
        }
        let Some(entry) = summary.projects.last_mut() else {
            continue;
        };
        entry.files += 1;
        entry.versions += versions;
        entry.bytes += bytes;
        entry.files_over_hint += over;
        if let Some(oldest) = oldest {
            if entry
                .oldest_at
                .as_deref()
                .is_none_or(|current| oldest.as_str() < current)
            {
                entry.oldest_at = Some(oldest);
            }
        }
    }
    summary.projects.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(summary)
}

/// Delete previous versions of project files: every one of `project_id`, or
/// those saved more than `older_than_days` days ago (in one project, or in
/// all of them). At least one of the two must be given.
pub(crate) fn delete_project_versions(
    state: &super::AppState,
    project_id: Option<i64>,
    older_than_days: Option<u32>,
) -> Result<ProjectVersionsCleanup, String> {
    if project_id.is_none() && older_than_days.is_none() {
        return Err(PROJECT_VERSIONS_NOTHING_CHOSEN.to_string());
    }
    if project_id.is_some_and(|id| id <= 0) {
        return Err("Didn't delete: that project isn't valid. Nothing changed.".to_string());
    }
    // Saves and restores hold this lock for reading while they write a
    // version; taking it for writing refuses while one runs and makes any
    // new one wait until the clean-up ends.
    let _saves = match state.start_over_gate.try_write() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::WouldBlock) => {
            return Err(PROJECT_VERSIONS_SAVE_RUNNING.to_string())
        }
        Err(std::sync::TryLockError::Poisoned(_)) => {
            return Err(PROJECT_VERSIONS_LOCK_PROBLEM.to_string())
        }
    };
    // Keep Recovery copies previous versions: a delete would clash with it.
    super::start_over::ensure_not_waiting_to_start_over(state)?;
    let snapshot_root = snapshot_root(state)?;
    hangar_mutation::validate_local_mutation_path(&snapshot_root).map_err(|error| {
        format!(
            "Didn't delete: the folder that keeps previous versions isn't on this PC ({error}). Nothing changed."
        )
    })?;
    let cutoff =
        older_than_days.map(|days| chrono::Utc::now() - chrono::Duration::days(i64::from(days)));
    state
        .db()?
        .with_recovery_writer(|conn| {
            delete_project_versions_with_conn(conn, &snapshot_root, project_id, cutoff)
        })
        .map_err(super::to_message)
}

/// Whether a version recorded at `created_at` is older than `cutoff`. A date
/// that can't be read is never "older": nothing is deleted on a guess.
fn saved_before(created_at: &str, cutoff: Option<chrono::DateTime<chrono::Utc>>) -> bool {
    let Some(cutoff) = cutoff else {
        return true;
    };
    chrono::DateTime::parse_from_rfc3339(created_at)
        .map(|saved| saved.with_timezone(&chrono::Utc) < cutoff)
        .unwrap_or(false)
}

fn delete_project_versions_with_conn(
    conn: &mut Connection,
    snapshot_root: &Path,
    project_id: Option<i64>,
    cutoff: Option<chrono::DateTime<chrono::Utc>>,
) -> DbResult<ProjectVersionsCleanup> {
    hangar_mutation::ensure_journal_schema(conn)
        .map_err(|error| DbError::FileRead(error.to_string()))?;
    unlink_stale_links(conn, None)?;
    let mut stmt = conn.prepare(
        "SELECT es.id, es.path, es.bytes, es.created_at
         FROM edit_snapshot es
         WHERE es.node_id <> ?1 AND es.status = 'saved'
           AND (?2 IS NULL OR es.project_id = ?2)
         ORDER BY es.id",
    )?;
    let chosen = stmt
        .query_map(params![START_OVER_UNLINKED_ID, project_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?.max(0) as u64,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|(_, _, _, created_at)| saved_before(created_at, cutoff))
        .collect::<Vec<_>>();
    drop(stmt);
    if chosen.is_empty() {
        return Ok(ProjectVersionsCleanup {
            removed: 0,
            removed_bytes: 0,
            kept: 0,
            message: "There were no previous versions to delete. Nothing changed.".to_string(),
        });
    }
    // The record of this clean-up is written before anything is deleted, so
    // an interrupted one still shows as 'running'.
    conn.execute(
        "INSERT INTO edit_snapshot_cleanup(project_id, older_than, status, started_at)
         VALUES(?1, ?2, 'running', ?3)",
        params![
            project_id,
            cutoff.map(|cutoff| cutoff.to_rfc3339()),
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let cleanup_id = conn.last_insert_rowid();
    let mut removed = 0u64;
    let mut removed_bytes = 0u64;
    let mut kept = 0u64;
    for (snapshot_id, recorded, bytes, _) in chosen {
        if delete_one_project_version(conn, snapshot_root, snapshot_id, &recorded)? {
            removed += 1;
            removed_bytes += bytes;
        } else {
            kept += 1;
        }
    }
    conn.execute(
        "UPDATE edit_snapshot_cleanup
         SET status = ?2, finished_at = ?3, removed_versions = ?4, removed_bytes = ?5,
             kept_versions = ?6
         WHERE id = ?1",
        params![
            cleanup_id,
            if kept == 0 { "done" } else { "partial" },
            chrono::Utc::now().to_rfc3339(),
            removed as i64,
            removed_bytes as i64,
            kept as i64
        ],
    )?;
    Ok(ProjectVersionsCleanup {
        removed,
        removed_bytes,
        kept,
        message: project_versions_cleanup_message(removed, kept),
    })
}

fn project_versions_cleanup_message(removed: u64, kept: u64) -> String {
    let mut message = match removed {
        0 => "Nothing was deleted.".to_string(),
        1 => "Deleted 1 previous version.".to_string(),
        count => format!("Deleted {count} previous versions."),
    };
    match kept {
        0 => {}
        1 => message.push_str(
            " 1 version stayed: it's in use, or Code Hangar couldn't remove its saved copy. Try again later.",
        ),
        count => message.push_str(&format!(
            " {count} versions stayed: they're in use, or Code Hangar couldn't remove their saved copies. Try again later."
        )),
    }
    message.push_str(" Your project files weren't touched.");
    message
}

/// Delete one version in its own write transaction: checked again under it,
/// then its saved copy, its record and its backup record. Returns false when
/// the version stays (changed since it was chosen, shared, or its saved copy
/// can't be removed safely).
fn delete_one_project_version(
    conn: &mut Connection,
    snapshot_root: &Path,
    snapshot_id: i64,
    recorded: &str,
) -> DbResult<bool> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let record: Option<(i64, String, i64, Option<String>)> = tx
        .query_row(
            "SELECT es.node_id, es.status, es.backup_id, b.destination
             FROM edit_snapshot es
             LEFT JOIN backup b ON b.id = es.backup_id
             WHERE es.id = ?1",
            [snapshot_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    // Gone, sent back to Recovery, or being saved again by another process.
    let Some((node_id, status, backup_id, destination)) = record else {
        return Ok(false);
    };
    if node_id == START_OVER_UNLINKED_ID || status != "saved" {
        return Ok(false);
    }
    let in_backup_delete: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM backup_deletion WHERE backup_id = ?1)",
        [backup_id],
        |row| row.get(0),
    )?;
    if in_backup_delete
        || hangar_mutation::backup_other_references(&tx, backup_id, snapshot_id)? > 0
    {
        return Ok(false);
    }
    if let Some(destination) = destination {
        let destination = PathBuf::from(destination);
        if !snapshot_destination_is_owned(snapshot_root, &destination)
            || recorded_path_is_inside(recorded, &destination.to_string_lossy())
        {
            return Ok(false);
        }
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if is_plain_folder(&metadata) => {
                if hangar_mutation::delete_plain_local_tree_exact(&destination).is_err() {
                    return Ok(false);
                }
            }
            Ok(_) => return Ok(false),
            // Only proven absence counts as already gone.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Ok(false),
        }
    }
    let removed = tx.execute(
        "DELETE FROM edit_snapshot WHERE id = ?1 AND status = 'saved'",
        [snapshot_id],
    )?;
    if removed != 1 {
        return Ok(false);
    }
    tx.execute("DELETE FROM backup WHERE id = ?1", [backup_id])?;
    tx.commit()?;
    Ok(true)
}

fn same_canonical_file(left: &Path, right: &Path) -> bool {
    if !hangar_fs::local_metadata_probe_allowed(left)
        || !hangar_fs::local_metadata_probe_allowed(right)
    {
        return false;
    }
    let Some(left_parent) = left.parent() else {
        return false;
    };
    let Some(right_parent) = right.parent() else {
        return false;
    };
    let Ok(_left_chain) =
        hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(left_parent)
    else {
        return false;
    };
    let Ok(_right_chain) =
        hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(right_parent)
    else {
        return false;
    };
    let Ok(left_file) = hangar_fs::open_local_file_pinned_no_recall(left) else {
        return false;
    };
    let Ok(right_file) = hangar_fs::open_local_file_pinned_no_recall(right) else {
        return false;
    };
    if !left_file
        .metadata()
        .is_ok_and(|metadata| metadata.is_file())
        || !right_file
            .metadata()
            .is_ok_and(|metadata| metadata.is_file())
    {
        return false;
    }
    let left_identity = hangar_fs::inspect_path_identity(left);
    let right_identity = hangar_fs::inspect_path_identity(right);
    left_identity.volume_id.is_some()
        && left_identity.volume_id == right_identity.volume_id
        && left_identity.inode_key.is_some()
        && left_identity.inode_key == right_identity.inode_key
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The folder a test file sits in, as the project it belongs to.
    pub(super) fn roots_of(file: &Path) -> Vec<String> {
        vec![file.parent().unwrap().to_string_lossy().into_owned()]
    }

    #[test]
    fn in_app_ledger_diff_is_redacted_bounded_and_excludes_generated_trees() {
        let root = tempfile::tempdir().unwrap();
        let safe = root.path().join("src").join("settings.ts");
        fs::create_dir_all(safe.parent().unwrap()).unwrap();
        let change = build_in_app_change_set(
            root.path(),
            &safe,
            "const token = \"sk-ABCDEF1234567890ABCDEFGH\";\nconst count = 2;\n",
            "const token = \"sk-ABCDEF1234567890ABCDEFGH\";\nconst count = 3;\n",
            "value",
        )
        .unwrap();
        let encoded = serde_json::to_string(&change).unwrap();
        assert!(!encoded.contains("sk-ABCDEF1234567890ABCDEFGH"));
        assert!(change.redacted_count > 0);
        assert_eq!(change.files[0].path, "src/settings.ts");
        assert_eq!(
            change.files[0].edits[0].summary,
            "Changed one recognized value"
        );

        let cache = root
            .path()
            .join("node_modules")
            .join("package")
            .join("index.js");
        assert!(build_in_app_change_set(root.path(), &cache, "a", "b", "manual").is_none());
        let sensitive = root.path().join(".env");
        assert!(build_in_app_change_set(root.path(), &sensitive, "A=1", "A=2", "manual").is_none());
    }

    #[test]
    fn verified_snapshot_exists_before_bound_write_and_can_restore_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("project");
        let snapshots = temp.path().join("snapshots");
        fs::create_dir_all(&source).unwrap();
        let file = source.join("settings.json");
        fs::write(&file, "{\"enabled\":false}\n").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        let result = snapshot_and_write_with_conn(
            &conn,
            &snapshots,
            SnapshotWrite {
                node_id: 7,
                project_id: 3,
                target: &file,
                content: "{\"enabled\":true}\n",
                origin: "manual",
                session_id: None,
                expected_before_hash: None,
                allow_unreadable_current: false,
                project_roots: &roots_of(&file),
            },
        )
        .unwrap();
        assert_eq!(result.previous, "{\"enabled\":false}\n");
        assert_eq!(fs::read_to_string(&file).unwrap(), "{\"enabled\":true}\n");

        let (backup_id, before_hash, status): (i64, String, String) = conn
            .query_row(
                "SELECT backup_id, blake3_before, status FROM edit_snapshot WHERE id = ?1",
                [result.snapshot_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "saved");
        let backup = hangar_mutation::load_verified_backup(&conn, backup_id).unwrap();
        backup.verify_payload(&file.to_string_lossy()).unwrap();
        let copy = backup.copy_for(&file.to_string_lossy()).unwrap();
        assert_eq!(
            fs::read_to_string(&copy.backup_path).unwrap(),
            result.previous
        );
        assert_eq!(
            before_hash,
            blake3::hash(result.previous.as_bytes())
                .to_hex()
                .to_string()
        );
    }

    #[test]
    fn refuses_identical_content_without_creating_a_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("same.toml");
        fs::write(&file, "enabled = true\n").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        let error = snapshot_and_write_with_conn(
            &conn,
            &temp.path().join("snapshots"),
            SnapshotWrite {
                node_id: 1,
                project_id: 1,
                target: &file,
                content: "enabled = true\n",
                origin: "manual",
                session_id: None,
                expected_before_hash: None,
                allow_unreadable_current: false,
                project_roots: &roots_of(&file),
            },
        )
        .unwrap_err();
        assert!(error.contains("identical"));
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM edit_snapshot", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn refuses_a_stale_expected_hash_before_snapshot_or_write() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("stale.json");
        fs::write(&file, "{\"count\":2}\n").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        let error = snapshot_and_write_with_conn(
            &conn,
            &temp.path().join("snapshots"),
            SnapshotWrite {
                node_id: 1,
                project_id: 1,
                target: &file,
                content: "{\"count\":3}\n",
                origin: "manual",
                session_id: None,
                expected_before_hash: Some("stale-hash"),
                allow_unreadable_current: false,
                project_roots: &roots_of(&file),
            },
        )
        .unwrap_err();
        assert!(error.contains("changed on disk"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{\"count\":2}\n");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM edit_snapshot", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    /// A catalog with one project and the given files, the shape a scan leaves.
    fn catalog_with_files(conn: &Connection, project: &str, files: &[(i64, &str)]) {
        conn.execute(
            "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
             VALUES(500, 'project', ?1, 'proj', 't', 't', 1)",
            [project],
        )
        .unwrap();
        for (id, path) in files {
            conn.execute(
                "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                 VALUES(?1, 'file', ?2, 'f', 't', 't', 1)",
                params![id, path],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO nav_item(id, project_id, node_id, path, display_path, display_name,
                                      item_kind, priority, sort_key, fully_scanned)
                 VALUES(?1, 500, ?1, ?2, ?2, ?2, 'file', 0, ?2, 1)",
                params![id, format!("f{id}")],
            )
            .unwrap();
        }
    }

    /// A previous version as Start over › Keep Recovery brings it back.
    fn kept_version(conn: &Connection, id: i64, path: &str) {
        conn.execute(
            "INSERT OR IGNORE INTO backup(id, level, destination, manifest_path, created_at)
             VALUES(?1, 'minimal', ?2, ?3, 't')",
            params![
                id,
                format!("C:\\data\\edit-snapshots\\{id}"),
                format!("C:\\data\\edit-snapshots\\{id}\\m.json")
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edit_snapshot(id, node_id, project_id, path, backup_id, bytes,
                                       blake3_before, origin, status, created_at)
             VALUES(?1, ?2, ?2, ?3, ?1, 1, 'h', 'manual', 'saved', 't')",
            params![id, START_OVER_UNLINKED_ID, path],
        )
        .unwrap();
    }

    fn linked_to(conn: &Connection, id: i64) -> (i64, i64) {
        conn.query_row(
            "SELECT node_id, project_id FROM edit_snapshot WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn paths_compare_the_way_windows_compares_them() {
        assert_eq!(
            path_key(r"C:\Work\App\README.md"),
            path_key("c:/work/app/readme.md")
        );
        assert_eq!(
            path_key(r"\\?\C:\Work\App\a.md"),
            path_key(r"C:\Work\App\a.md")
        );
        assert_eq!(
            path_key(r"\\?\UNC\server\share\a.md"),
            path_key(r"\\server\share\a.md")
        );
        assert_eq!(path_key(r"C:\Work\App\"), path_key(r"C:\Work\App"));
        assert_eq!(path_key(r"C:\"), r"c:\");
        assert_ne!(path_key(r"C:\Work\App\a.md"), path_key(r"C:\Work\App\b.md"));
        assert_ne!(
            path_key(r"C:\Work\App\a.md"),
            path_key(r"C:\Work\Apps\a.md")
        );
    }

    #[test]
    fn missing_case_variants_are_never_guessed_to_be_the_same_file() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(
                conn,
                r"C:\Work\App",
                &[
                    (501, r"C:\Work\App\README.md"),
                    (502, r"C:\Work\App\notes.md"),
                ],
            );
            kept_version(conn, 1, r"C:\Work\App\README.md");
            kept_version(conn, 2, "C:/Work/App/readme.md");
            kept_version(conn, 3, r"C:\Work\App\notes.md");
            kept_version(conn, 4, r"C:\Elsewhere\README.md");

            assert_eq!(relink_for_node(conn, 501).unwrap(), 1);
            assert_eq!(linked_to(conn, 1), (501, 500));
            assert_eq!(linked_to(conn, 2).0, START_OVER_UNLINKED_ID);
            // Another file's versions and an unknown file's stay unlinked.
            assert_eq!(linked_to(conn, 3).0, START_OVER_UNLINKED_ID);
            assert_eq!(linked_to(conn, 4).0, START_OVER_UNLINKED_ID);
            // Listing the file shows the kept versions.
            assert_eq!(load_snapshot_summaries(conn, 501, 20).unwrap().len(), 1);
            // Nothing to do the second time; bad ids never link anything.
            assert_eq!(relink_for_node(conn, 501).unwrap(), 0);
            assert_eq!(relink_for_node(conn, 0).unwrap(), 0);
            assert_eq!(
                relink_for_node(conn, 500).unwrap(),
                0,
                "a project is not a file"
            );
            Ok(())
        })
        .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn live_case_insensitive_aliases_still_relink_by_native_identity() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("ordinary-project");
        fs::create_dir(&project).unwrap();
        let file = project.join("README.md");
        fs::write(&file, "text").unwrap();
        let alias = file.to_string_lossy().to_lowercase();
        if !fs::read_to_string(&alias).is_ok_and(|text| text == "text") {
            eprintln!("skipped: the temporary folder is not case-insensitive");
            return;
        }
        let project_text = project.to_string_lossy().into_owned();
        let file_text = file.to_string_lossy().into_owned();

        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(conn, &project_text, &[(501, &file_text)]);
            kept_version(conn, 1, &alias);
            assert_eq!(relink_for_node(conn, 501).unwrap(), 1);
            assert_eq!(linked_to(conn, 1), (501, 500));
            Ok(())
        })
        .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn case_distinct_ntfs_siblings_never_share_recovery_versions() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("case-sensitive-project");
        fs::create_dir(&project).unwrap();
        let enabled = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&project)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper = project.join("README.md");
        let lower = project.join("readme.md");
        fs::write(&upper, "upper").unwrap();
        fs::write(&lower, "lower").unwrap();
        if !fs::read_to_string(&upper).is_ok_and(|text| text == "upper")
            || !fs::read_to_string(&lower).is_ok_and(|text| text == "lower")
        {
            eprintln!("skipped: case-distinct files were not preserved");
            return;
        }
        let project_text = project.to_string_lossy().into_owned();
        let upper_text = upper.to_string_lossy().into_owned();
        let lower_text = lower.to_string_lossy().into_owned();

        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(
                conn,
                &project_text,
                &[(501, &upper_text), (502, &lower_text)],
            );
            kept_version(conn, 1, &upper_text);
            kept_version(conn, 2, &lower_text);

            assert_eq!(relink_for_node(conn, 501).unwrap(), 1);
            assert_eq!(linked_to(conn, 1), (501, 500));
            assert_eq!(linked_to(conn, 2).0, START_OVER_UNLINKED_ID);
            assert_ne!(exact_path_key(&upper_text), exact_path_key(&lower_text));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_scan_links_the_kept_versions_of_files_inside_its_folder_only() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(
                conn,
                r"C:\Work\App",
                &[
                    (501, r"C:\Work\App\src\main.rs"),
                    (502, r"C:\Work\AppTwo\x.md"),
                ],
            );
            kept_version(conn, 1, r"C:\Work\App\src\main.rs");
            kept_version(conn, 2, r"C:\Work\AppTwo\x.md");
            kept_version(conn, 3, r"C:\Work\App\gone.md");
            assert_eq!(relink_under_root(conn, r"C:\Work\App\").unwrap(), 1);
            assert_eq!(linked_to(conn, 1), (501, 500));
            // A sibling folder that only shares the start of its name is not inside.
            assert_eq!(linked_to(conn, 2).0, START_OVER_UNLINKED_ID);
            // A file that isn't back stays unlinked.
            assert_eq!(linked_to(conn, 3).0, START_OVER_UNLINKED_ID);
            Ok(())
        })
        .unwrap();
        relink_after_scan(&db, r"C:\Work\AppTwo");
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 2), (502, 500));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_scan_without_previous_versions_changes_nothing() {
        let db = Db::open_memory().unwrap();
        // No journal table at all: nothing to link, and no error.
        relink_after_scan(&db, r"C:\Work\App");
        let exists: bool = db
            .with_recovery_writer(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'edit_snapshot')",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert!(!exists, "a scan must not create the journal");
    }

    #[test]
    fn compare_and_restore_link_a_kept_version_or_say_what_to_do() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(conn, r"C:\Work\App", &[(501, r"C:\Work\App\a.md")]);
            kept_version(conn, 1, r"C:\Work\App\a.md");
            kept_version(conn, 2, r"C:\Work\App\not-back.md");
            Ok(())
        })
        .unwrap();
        ensure_snapshot_linked(&db, 1, "Can't compare").unwrap();
        let refused = ensure_snapshot_linked(&db, 2, "Didn't restore").unwrap_err();
        assert!(refused.starts_with("Didn't restore: "), "{refused}");
        assert!(refused.contains("Add its project again"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
        // A version that doesn't exist is reported by the caller, in its words.
        ensure_snapshot_linked(&db, 99, "Can't compare").unwrap();
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 1), (501, 500));
            assert_eq!(linked_to(conn, 2).0, START_OVER_UNLINKED_ID);
            Ok(())
        })
        .unwrap();
    }

    /// A version recorded for `node_id` of project 500 with a real saved copy
    /// (a folder directly inside `root`).
    fn project_version(
        conn: &Connection,
        root: &Path,
        id: i64,
        node_id: i64,
        path: &str,
        status: &str,
        created_at: &str,
    ) -> PathBuf {
        let destination = root.join(format!("{id}"));
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("copy"), "old text").unwrap();
        conn.execute(
            "INSERT INTO backup(id, level, destination, manifest_path, created_at)
             VALUES(?1, 'minimal', ?2, ?3, 't')",
            params![
                id,
                destination.to_string_lossy().as_ref(),
                destination.join("m.json").to_string_lossy().as_ref()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edit_snapshot(id, node_id, project_id, path, backup_id, bytes,
                                       blake3_before, origin, status, created_at)
             VALUES(?1, ?2, 500, ?3, ?1, 10, 'h', 'manual', ?4, ?5)",
            params![id, node_id, path, status, created_at],
        )
        .unwrap();
        destination
    }

    fn version_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM edit_snapshot", [], |row| row.get(0))
            .unwrap()
    }

    /// Product contract: no limit per file and no total cap. A
    /// save never deletes an older version, however many there are.
    #[test]
    fn a_save_keeps_every_previous_version_with_no_cap() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let project = temp.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let file = project.join("a.md");
        fs::write(&file, "first\n").unwrap();
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        let earlier = 1_010;
        for id in 1..=earlier {
            conn.execute(
                "INSERT INTO backup(id, level, destination, manifest_path, created_at)
                 VALUES(?1, 'minimal', ?2, ?3, 't')",
                params![
                    id,
                    root.join(format!("{id}")).to_string_lossy().as_ref(),
                    root.join(format!("{id}"))
                        .join("m.json")
                        .to_string_lossy()
                        .as_ref()
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO edit_snapshot(id, node_id, project_id, path, backup_id, bytes,
                                           blake3_before, origin, status, created_at)
                 VALUES(?1, 7, 3, ?2, ?1, 1, 'h', 'manual', 'saved', 't')",
                params![id, file.to_string_lossy().as_ref()],
            )
            .unwrap();
        }
        snapshot_and_write_with_conn(
            &conn,
            &root,
            SnapshotWrite {
                node_id: 7,
                project_id: 3,
                target: &file,
                content: "second\n",
                origin: "manual",
                session_id: None,
                expected_before_hash: None,
                allow_unreadable_current: false,
                project_roots: &roots_of(&file),
            },
        )
        .unwrap();
        assert_eq!(version_count(&conn), earlier + 1);
    }

    /// The file's list reads every version, a page at a time, newest first.
    #[test]
    fn a_files_versions_are_listed_in_pages_with_nothing_left_out() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        for id in 1..=45 {
            project_version(&conn, &root, id, 7, r"C:\Work\App\a.md", "saved", "t");
        }
        let mut seen = Vec::new();
        let mut before = None;
        loop {
            let page = load_snapshot_summaries_before(&conn, 7, 20, before).unwrap();
            if page.is_empty() {
                break;
            }
            before = page.last().map(|version| version.id);
            seen.extend(page.into_iter().map(|version| version.id));
        }
        assert_eq!(seen, (1..=45).rev().collect::<Vec<i64>>());
    }

    #[test]
    fn settings_counts_previous_versions_per_project_and_flags_busy_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(
                conn,
                r"C:\Work\App",
                &[(501, r"C:\Work\App\a.md"), (502, r"C:\Work\App\b.md")],
            );
            for id in 1..=21 {
                project_version(conn, &root, id, 501, r"C:\Work\App\a.md", "saved", "t");
            }
            project_version(conn, &root, 22, 502, r"C:\Work\App\b.md", "saved", "t");
            // Recovery's, not a project's: not counted here.
            kept_version(conn, 23, r"C:\Elsewhere\x.md");
            let summary = project_versions_summary_with_conn(conn).unwrap();
            assert_eq!(summary.versions, 22);
            assert_eq!(summary.files, 2);
            assert_eq!(summary.bytes, 220);
            assert_eq!(summary.files_over_hint, 1);
            assert_eq!(summary.hint_at, PROJECT_VERSIONS_HINT_AT);
            assert_eq!(summary.projects.len(), 1);
            assert_eq!(summary.projects[0].project_id, 500);
            assert_eq!(summary.projects[0].name, "proj");
            assert_eq!(summary.projects[0].versions, 22);
            Ok(())
        })
        .unwrap();
    }

    /// A clean-up deletes only chosen, finished versions and Code Hangar's own
    /// saved copies; it records what it did, and never touches a project file.
    #[test]
    fn a_clean_up_deletes_old_saved_versions_only_and_is_recorded() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let project = temp.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let file = project.join("a.md");
        fs::write(&file, "current text\n").unwrap();
        let recorded = file.to_string_lossy().into_owned();
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(
                conn,
                &project.to_string_lossy(),
                &[(501, recorded.as_str())],
            );
            let old = project_version(
                conn,
                &root,
                1,
                501,
                &recorded,
                "saved",
                "2026-01-01T00:00:00+00:00",
            );
            let recent = project_version(
                conn,
                &root,
                2,
                501,
                &recorded,
                "saved",
                &chrono::Utc::now().to_rfc3339(),
            );
            // A save still being written (or a torn write's version): never deleted.
            let prepared = project_version(
                conn,
                &root,
                3,
                501,
                &recorded,
                "prepared",
                "2026-01-01T00:00:00+00:00",
            );
            // A date that can't be read is never "older".
            let unreadable = project_version(conn, &root, 4, 501, &recorded, "saved", "t");
            // A saved copy outside Code Hangar's folder is never touched.
            let outside = temp.path().join("elsewhere");
            fs::create_dir_all(&outside).unwrap();
            project_version(
                conn,
                &root,
                5,
                501,
                &recorded,
                "saved",
                "2026-01-01T00:00:00+00:00",
            );
            conn.execute(
                "UPDATE backup SET destination = ?1 WHERE id = 5",
                [outside.to_string_lossy().as_ref()],
            )
            .unwrap();

            let cutoff = Some(chrono::Utc::now() - chrono::Duration::days(30));
            let result = delete_project_versions_with_conn(conn, &root, None, cutoff).unwrap();
            assert_eq!(result.removed, 1);
            assert_eq!(result.removed_bytes, 10);
            assert_eq!(
                result.kept, 1,
                "the copy outside Code Hangar's folder stays"
            );
            assert!(result.message.contains("project files weren't touched"));
            assert!(!old.exists());
            assert!(recent.is_dir());
            assert!(prepared.is_dir());
            assert!(unreadable.is_dir());
            assert!(outside.is_dir());
            assert_eq!(fs::read_to_string(&file).unwrap(), "current text\n");
            let ids: Vec<i64> = {
                let mut stmt = conn
                    .prepare("SELECT id FROM edit_snapshot ORDER BY id")
                    .unwrap();
                stmt.query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap()
            };
            assert_eq!(ids, vec![2, 3, 4, 5]);
            let backup_gone: bool = conn
                .query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM backup WHERE id = 1)",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(backup_gone);
            let (status, removed, kept): (String, i64, i64) = conn
                .query_row(
                    "SELECT status, removed_versions, kept_versions FROM edit_snapshot_cleanup",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!((status.as_str(), removed, kept), ("partial", 1, 1));

            // A whole project: every finished version goes, the prepared one stays.
            conn.execute("DELETE FROM edit_snapshot WHERE id = 5", [])
                .unwrap();
            let result = delete_project_versions_with_conn(conn, &root, Some(500), None).unwrap();
            assert_eq!(result.removed, 2);
            assert_eq!(result.kept, 0);
            assert!(prepared.is_dir());
            assert_eq!(version_count(conn), 1);
            assert_eq!(fs::read_to_string(&file).unwrap(), "current text\n");
            // Another project's id deletes nothing.
            let result = delete_project_versions_with_conn(conn, &root, Some(999), None).unwrap();
            assert_eq!(result.removed, 0);
            assert!(result.message.contains("Nothing changed"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn confirmed_project_version_cleanup_refuses_a_new_target_without_deleting_anything() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(conn, r"C:\Work\App", &[(501, r"C:\Work\App\a.md")]);
            let first = project_version(
                conn,
                &root,
                1,
                501,
                r"C:\Work\App\a.md",
                "saved",
                "2026-01-01T00:00:00+00:00",
            );
            let expected =
                project_versions_delete_facts_query(conn, Some(500), None, None).unwrap();
            assert_eq!(expected.targets.len(), 1);

            let second = project_version(
                conn,
                &root,
                2,
                501,
                r"C:\Work\App\a.md",
                "saved",
                "2026-01-02T00:00:00+00:00",
            );
            let error = delete_project_versions_confirmed_with_conn(conn, &root, &expected, None)
                .unwrap_err()
                .to_string();
            assert!(error.contains("selection changed"), "{error}");
            assert!(first.is_dir());
            assert!(second.is_dir());
            assert_eq!(version_count(conn), 2);
            let cleanup_rows: i64 = conn
                .query_row("SELECT COUNT(*) FROM edit_snapshot_cleanup", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(cleanup_rows, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn places_inside_a_folder_are_told_apart_from_its_neighbours() {
        let root = path_key(r"C:\Work\App");
        assert!(path_key_is_inside(&path_key(r"C:\Work\App\a.md"), &root));
        assert!(path_key_is_inside(
            &path_key(r"c:/work/app/src/b.rs"),
            &root
        ));
        assert!(!path_key_is_inside(&path_key(r"C:\Work\App"), &root));
        assert!(!path_key_is_inside(
            &path_key(r"C:\Work\AppTwo\a.md"),
            &root
        ));
        assert!(path_key_is_inside(&path_key(r"D:\a.md"), &path_key(r"D:\")));
        assert!(!path_key_is_inside(&path_key(r"D:\"), &path_key(r"D:\")));
        assert!(!path_key_is_inside(&path_key(r"C:\a.md"), ""));
    }

    /// Recovery lists the kept versions no listed file leads to, says why, and
    /// changes nothing while listing.
    #[test]
    fn recovery_lists_kept_versions_that_no_listed_file_leads_to() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            catalog_with_files(conn, r"C:\Work\App", &[(501, r"C:\Work\App\a.md")]);
            // Its file is listed again: it links when opened, so it isn't listed.
            kept_version(conn, 1, r"C:\Work\App\a.md");
            // Its project is back, but nothing is at its place any more.
            kept_version(conn, 2, r"C:\Work\App\renamed-since.md");
            // No listed project contains it, a same-prefix neighbour included.
            kept_version(conn, 3, r"C:\Elsewhere\x.md");
            kept_version(conn, 4, r"C:\Work\AppTwo\y.md");
            // A version linked to a listed file is never in this list.
            conn.execute(
                "INSERT INTO edit_snapshot(id, node_id, project_id, path, backup_id, bytes,
                                           blake3_before, origin, status, created_at)
                 VALUES(5, 501, 500, ?1, 1, 1, 'h', 'manual', 'saved', 't')",
                [r"C:\Work\App\a.md"],
            )
            .unwrap();
            let listed = unlinked_versions(conn).unwrap();
            let found: Vec<(i64, &str)> = listed
                .iter()
                .map(|version| (version.id, version.reason.as_str()))
                .collect();
            assert_eq!(
                found,
                vec![
                    (4, UNLINKED_PROJECT_NOT_LISTED),
                    (3, UNLINKED_PROJECT_NOT_LISTED),
                    (2, UNLINKED_FILE_NOT_FOUND),
                ]
            );
            assert_eq!(listed[2].path, r"C:\Work\App\renamed-since.md");
            assert_eq!(listed[2].origin, "manual");
            // Listing links nothing and removes nothing.
            assert_eq!(linked_to(conn, 1).0, START_OVER_UNLINKED_ID);
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM edit_snapshot", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 5);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn listing_without_any_previous_versions_creates_nothing() {
        let db = Db::open_memory().unwrap();
        let listed = db
            .with_recovery_writer(|conn| unlinked_versions(conn))
            .unwrap();
        assert!(listed.is_empty());
        assert!(!db
            .with_recovery_writer(|conn| edit_snapshot_table_exists(conn))
            .unwrap());
    }

    /// A kept version whose saved copy is a real folder inside `root`.
    fn kept_version_with_copy(conn: &Connection, root: &Path, id: i64, path: &str) -> PathBuf {
        let destination = root.join(format!("{id}-kept"));
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("notes.md"), "old text").unwrap();
        fs::write(destination.join("codehangar-backup-manifest.json"), "{}").unwrap();
        conn.execute(
            "INSERT INTO backup(id, level, destination, manifest_path, verified, created_at)
             VALUES(?1, 'minimal', ?2, ?3, 1, 't')",
            params![
                id,
                destination.to_string_lossy().as_ref(),
                destination
                    .join("codehangar-backup-manifest.json")
                    .to_string_lossy()
                    .as_ref()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edit_snapshot(id, node_id, project_id, path, backup_id, bytes,
                                       blake3_before, origin, status, created_at)
             VALUES(?1, ?2, ?2, ?3, ?1, 8, 'h', 'manual', 'saved', 't')",
            params![id, START_OVER_UNLINKED_ID, path],
        )
        .unwrap();
        destination
    }

    fn rows_for(conn: &Connection, id: i64) -> (i64, i64) {
        conn.query_row(
            "SELECT (SELECT COUNT(*) FROM edit_snapshot WHERE id = ?1),
                    (SELECT COUNT(*) FROM backup WHERE id = ?1)",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn deleting_an_unlinked_version_removes_only_its_record_and_its_saved_copy() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let project = temp.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let project_file = project.join("renamed.md");
        fs::write(&project_file, "project text").unwrap();
        let recorded = project.join("notes.md");
        with_journal(|conn| {
            let deleted_copy = kept_version_with_copy(conn, &root, 10, &recorded.to_string_lossy());
            let other_copy = kept_version_with_copy(conn, &root, 11, r"C:\Elsewhere\x.md");

            let result = delete_unlinked_with_conn(conn, &root, 10, None).unwrap();
            assert_eq!(result.id, 10);
            assert_eq!(result.path, recorded.to_string_lossy());
            assert!(!result.saved_copy_was_missing);
            assert!(result.message.contains("notes.md"), "{}", result.message);
            assert!(
                result
                    .message
                    .contains("Your project files weren't touched"),
                "{}",
                result.message
            );
            assert!(!deleted_copy.exists());
            assert_eq!(rows_for(conn, 10), (0, 0));
            // Everything else stays: the other version, the folder, the project.
            assert!(other_copy.join("notes.md").exists());
            assert_eq!(rows_for(conn, 11), (1, 1));
            assert!(root.is_dir());
            assert_eq!(fs::read_to_string(&project_file).unwrap(), "project text");

            // A second delete finds nothing and changes nothing.
            let again = delete_unlinked_with_conn(conn, &root, 10, None).unwrap_err();
            assert_eq!(again.to_string(), UNLINKED_VERSION_GONE);
            assert_eq!(rows_for(conn, 11), (1, 1));
        });
    }

    #[test]
    fn a_saved_copy_that_is_already_gone_only_loses_its_record() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        with_journal(|conn| {
            let copy = kept_version_with_copy(conn, &root, 12, r"C:\Gone\a.md");
            fs::remove_dir_all(&copy).unwrap();
            let result = delete_unlinked_with_conn(conn, &root, 12, None).unwrap();
            assert!(result.saved_copy_was_missing);
            assert!(
                result.message.contains("already gone"),
                "{}",
                result.message
            );
            assert_eq!(rows_for(conn, 12), (0, 0));
        });
    }

    #[test]
    fn refuses_to_delete_a_linked_version_or_a_copy_it_does_not_own() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("edit-snapshots");
        let outside = temp.path().join("somewhere-else");
        with_journal(|conn| {
            catalog_with_files(conn, r"C:\Work\App", &[(501, r"C:\Work\App\a.md")]);
            let refused = |conn: &mut Connection, id: i64| {
                delete_unlinked_with_conn(conn, &root, id, None)
                    .unwrap_err()
                    .to_string()
            };

            // Linked to its file again.
            let linked = kept_version_with_copy(conn, &root, 20, r"C:\Work\App\a.md");
            conn.execute(
                "UPDATE edit_snapshot SET node_id = 501, project_id = 500 WHERE id = 20",
                [],
            )
            .unwrap();
            assert_eq!(refused(conn, 20), UNLINKED_VERSION_LINKED_AGAIN);
            assert!(linked.join("notes.md").exists());
            assert_eq!(rows_for(conn, 20), (1, 1));

            // Not linked yet, but its exact file is listed.
            let back = kept_version_with_copy(conn, &root, 21, r"C:\Work\App\a.md");
            assert_eq!(refused(conn, 21), UNLINKED_VERSION_FILE_IS_BACK);
            assert!(back.join("notes.md").exists());
            assert_eq!(rows_for(conn, 21), (1, 1));

            // A saved copy outside Code Hangar's folder for previous versions.
            let foreign = kept_version_with_copy(conn, &outside, 22, r"C:\Gone\b.md");
            assert_eq!(refused(conn, 22), UNLINKED_VERSION_NOT_OWNED);
            assert!(foreign.join("notes.md").exists());
            assert_eq!(rows_for(conn, 22), (1, 1));

            // A saved copy another Recovery record (here a past action) still uses.
            let shared = kept_version_with_copy(conn, &root, 23, r"C:\Gone\c.md");
            conn.execute(
                "INSERT INTO operation(id, kind, status, plan_json, backup_id, created_at)
                 VALUES(77, 'backup', 'done', '{}', 23, 't')",
                [],
            )
            .unwrap();
            assert_eq!(refused(conn, 23), UNLINKED_VERSION_SHARED_COPY);
            assert!(shared.join("notes.md").exists());
            assert_eq!(rows_for(conn, 23), (1, 1));

            // A "saved copy" that is a file, not a folder.
            let not_folder = kept_version_with_copy(conn, &root, 24, r"C:\Gone\d.md");
            fs::remove_dir_all(&not_folder).unwrap();
            fs::write(&not_folder, "not a folder").unwrap();
            assert_eq!(refused(conn, 24), UNLINKED_VERSION_NOT_PLAIN);
            assert_eq!(fs::read_to_string(&not_folder).unwrap(), "not a folder");
            assert_eq!(rows_for(conn, 24), (1, 1));

            // An id that was never there.
            assert_eq!(refused(conn, 99), UNLINKED_VERSION_GONE);
        });
    }

    // Previous versions of a project removed from Code Hangar's list (owner
    // decision of 2026-09-24): they wait for their file by path, like after
    // Start over › Keep Recovery.

    /// A listed project and its files, with the ids chosen by the test, and
    /// optionally its project folder (scan root).
    fn listed_project(
        conn: &Connection,
        project_id: i64,
        folder: &str,
        with_folder: bool,
        files: &[(i64, &str)],
    ) -> Option<i64> {
        conn.execute(
            "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
             VALUES(?1, 'project', ?2, 'proj', 't', 't', 1)",
            params![project_id, folder],
        )
        .unwrap();
        for (id, path) in files {
            conn.execute(
                "INSERT OR IGNORE INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                 VALUES(?1, 'file', ?2, 'f', 't', 't', 1)",
                params![id, path],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO nav_item(project_id, node_id, path, display_path, display_name,
                                      item_kind, priority, sort_key, fully_scanned)
                 VALUES(?1, ?2, ?3, ?3, ?3, 'file', 0, ?3, 1)",
                params![project_id, id, format!("f{id}")],
            )
            .unwrap();
        }
        with_folder.then(|| {
            conn.execute(
                "INSERT INTO scan_root(path, enabled) VALUES(?1, 1)",
                [folder],
            )
            .unwrap();
            conn.last_insert_rowid()
        })
    }

    /// A previous version linked to its file, as saving an edit records it.
    fn linked_version(conn: &Connection, id: i64, node_id: i64, project_id: i64, path: &str) {
        kept_version(conn, id, path);
        conn.execute(
            "UPDATE edit_snapshot SET node_id = ?2, project_id = ?3 WHERE id = ?1",
            params![id, node_id, project_id],
        )
        .unwrap();
    }

    fn recorded_path(conn: &Connection, id: i64) -> String {
        conn.query_row(
            "SELECT path FROM edit_snapshot WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn recovery_list_ids(conn: &Connection) -> Vec<i64> {
        let mut ids: Vec<i64> = unlinked_versions(conn)
            .unwrap()
            .into_iter()
            .map(|version| version.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn hangar_db_unlinks_removed_projects_with_the_start_over_placeholder_id() {
        assert_eq!(
            hangar_db::PREVIOUS_VERSION_UNLINKED_ID,
            START_OVER_UNLINKED_ID
        );
    }

    #[test]
    fn removing_a_project_unlinks_its_versions_and_adding_it_again_links_them() {
        let db = Db::open_memory().unwrap();
        let root_id = db
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn).unwrap();
                let root_id = listed_project(
                    conn,
                    500,
                    r"C:\Work\App",
                    true,
                    &[
                        (501, r"C:\Work\App\README.md"),
                        (502, r"C:\Work\App\src\main.rs"),
                    ],
                )
                .unwrap();
                linked_version(conn, 1, 501, 500, r"C:\Work\App\README.md");
                linked_version(conn, 2, 501, 500, r"C:\Work\App\README.md");
                linked_version(conn, 3, 502, 500, r"C:\Work\App\src\main.rs");
                // Another project's version, which the removal must not touch.
                listed_project(
                    conn,
                    700,
                    r"C:\Work\Other",
                    true,
                    &[(701, r"C:\Work\Other\a.md")],
                );
                linked_version(conn, 4, 701, 700, r"C:\Work\Other\a.md");
                Ok(root_id)
            })
            .unwrap();

        db.roots_remove_from_list(root_id, hangar_db::RemovedProjectNotes::Keep)
            .unwrap();

        db.with_recovery_writer(|conn| {
            for id in [1, 2, 3] {
                assert_eq!(
                    linked_to(conn, id),
                    (START_OVER_UNLINKED_ID, START_OVER_UNLINKED_ID),
                    "version {id} must wait for its file"
                );
            }
            // The path it was saved for is kept: that is how it links again.
            assert_eq!(recorded_path(conn, 1), r"C:\Work\App\README.md");
            assert_eq!(recorded_path(conn, 3), r"C:\Work\App\src\main.rs");
            assert_eq!(linked_to(conn, 4), (701, 700));
            // Recovery › Previous versions not linked to a file lists them.
            assert_eq!(recovery_list_ids(conn), vec![1, 2, 3]);
            assert!(unlinked_versions(conn)
                .unwrap()
                .iter()
                .all(|version| version.reason == UNLINKED_PROJECT_NOT_LISTED));
            // The old ids show nothing any more.
            assert!(load_snapshot_summaries(conn, 501, 20).unwrap().is_empty());
            assert!(load_snapshot_summaries(conn, 502, 20).unwrap().is_empty());

            // The same folder is added again (other ids this time) and scanned.
            listed_project(
                conn,
                800,
                r"C:\Work\App",
                true,
                &[
                    (801, r"C:\Work\App\README.md"),
                    (802, r"C:\Work\App\src\main.rs"),
                ],
            );
            Ok(())
        })
        .unwrap();
        relink_after_scan(&db, r"C:\Work\App");
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 1), (801, 800));
            assert_eq!(linked_to(conn, 2), (801, 800));
            assert_eq!(linked_to(conn, 3), (802, 800));
            assert_eq!(load_snapshot_summaries(conn, 801, 20).unwrap().len(), 2);
            assert!(recovery_list_ids(conn).is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_removed_projects_versions_never_go_to_another_project_or_a_reused_id() {
        let db = Db::open_memory().unwrap();
        let root_id = db
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn).unwrap();
                let root_id = listed_project(
                    conn,
                    500,
                    r"C:\Work\App",
                    true,
                    &[(501, r"C:\Work\App\README.md")],
                )
                .unwrap();
                linked_version(conn, 1, 501, 500, r"C:\Work\App\README.md");
                Ok(root_id)
            })
            .unwrap();
        db.roots_remove_from_list(root_id, hangar_db::RemovedProjectNotes::Delete)
            .unwrap();

        db.with_recovery_writer(|conn| {
            // A different project gets the removed ids back, with a file of
            // the same name in another folder.
            listed_project(
                conn,
                500,
                r"C:\Work\Other",
                true,
                &[(501, r"C:\Work\Other\README.md")],
            );
            Ok(())
        })
        .unwrap();
        relink_after_scan(&db, r"C:\Work\Other");
        db.with_recovery_writer(|conn| {
            assert_eq!(relink_for_node(conn, 501).unwrap(), 0);
            assert!(
                load_snapshot_summaries(conn, 501, 20).unwrap().is_empty(),
                "a reused id must never show an old version"
            );
            assert_eq!(linked_to(conn, 1).0, START_OVER_UNLINKED_ID);
            // It still waits in Recovery for its own folder.
            assert_eq!(recovery_list_ids(conn), vec![1]);
            Ok(())
        })
        .unwrap();
        let refused = ensure_snapshot_linked(&db, 1, "Can't compare").unwrap_err();
        assert!(refused.contains("removed its project"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
    }

    #[test]
    fn removing_a_project_without_its_folder_unlinks_its_versions_too() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            // A project whose folder is already gone from the list.
            listed_project(
                conn,
                500,
                r"C:\Work\App",
                false,
                &[(501, r"C:\Work\App\README.md")],
            );
            linked_version(conn, 1, 501, 500, r"C:\Work\App\README.md");
            Ok(())
        })
        .unwrap();
        db.project_remove_from_list(500, hangar_db::RemovedProjectNotes::Keep)
            .unwrap();
        db.with_recovery_writer(|conn| {
            assert_eq!(
                linked_to(conn, 1),
                (START_OVER_UNLINKED_ID, START_OVER_UNLINKED_ID)
            );
            assert_eq!(recovery_list_ids(conn), vec![1]);
            Ok(())
        })
        .unwrap();
    }

    /// A file two listed projects share stays listed when one of them is
    /// removed: the version saved under the removed project waits, then links
    /// to the file under the project that still lists it.
    #[test]
    fn a_shared_files_version_moves_to_the_project_that_still_lists_it() {
        let db = Db::open_memory().unwrap();
        let root_id = db
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn).unwrap();
                let root_id = listed_project(
                    conn,
                    500,
                    r"C:\Work\App\inner",
                    true,
                    &[(501, r"C:\Work\App\inner\a.md")],
                )
                .unwrap();
                listed_project(
                    conn,
                    700,
                    r"C:\Work\App",
                    true,
                    &[(501, r"C:\Work\App\inner\a.md")],
                );
                linked_version(conn, 1, 501, 500, r"C:\Work\App\inner\a.md");
                Ok(root_id)
            })
            .unwrap();
        db.roots_remove_from_list(root_id, hangar_db::RemovedProjectNotes::Keep)
            .unwrap();
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 1).0, START_OVER_UNLINKED_ID);
            // Its file is still listed, so Recovery doesn't offer to delete it.
            assert!(recovery_list_ids(conn).is_empty());
            assert_eq!(relink_for_node(conn, 501).unwrap(), 1);
            assert_eq!(linked_to(conn, 1), (501, 700));
            Ok(())
        })
        .unwrap();
    }

    /// Versions left behind by removals made before this rule: one points at
    /// a deleted id, one at an id another file now has. Neither shows under
    /// the wrong file, and both link again once their own file is back.
    #[test]
    fn versions_left_by_older_removals_wait_for_their_own_file() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            listed_project(
                conn,
                500,
                r"C:\Work\Other",
                true,
                &[(501, r"C:\Work\Other\README.md")],
            );
            // Saved under ids that were deleted (990) or reused (501).
            linked_version(conn, 1, 990, 980, r"C:\Work\App\notes.md");
            linked_version(conn, 2, 501, 980, r"C:\Work\App\README.md");
            linked_version(conn, 3, 501, 500, r"C:\Work\Other\README.md");
            assert_eq!(relink_for_node(conn, 501).unwrap(), 0);
            let shown: Vec<i64> = load_snapshot_summaries(conn, 501, 20)
                .unwrap()
                .into_iter()
                .map(|version| version.id)
                .collect();
            assert_eq!(shown, vec![3], "only the file's own version shows");
            assert_eq!(linked_to(conn, 2).0, START_OVER_UNLINKED_ID);
            Ok(())
        })
        .unwrap();
        // A scan of any folder sends the version at the deleted id back to
        // waiting, so Recovery can show it.
        relink_after_scan(&db, r"C:\Work\Other");
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 1).0, START_OVER_UNLINKED_ID);
            assert_eq!(recovery_list_ids(conn), vec![1, 2]);
            listed_project(
                conn,
                600,
                r"C:\Work\App",
                true,
                &[
                    (601, r"C:\Work\App\notes.md"),
                    (602, r"C:\Work\App\README.md"),
                ],
            );
            Ok(())
        })
        .unwrap();
        relink_after_scan(&db, r"C:\Work\App");
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 1), (601, 600));
            assert_eq!(linked_to(conn, 2), (602, 600));
            assert_eq!(linked_to(conn, 3), (501, 500));
            assert!(recovery_list_ids(conn).is_empty());
            Ok(())
        })
        .unwrap();
    }

    /// Code Hangar's catalog and journal in memory, as the app has them.
    fn with_journal(test: impl FnOnce(&mut Connection)) {
        let db = Db::open_memory().unwrap();
        let mut test = Some(test);
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            if let Some(test) = test.take() {
                test(conn);
            }
            Ok(())
        })
        .unwrap();
    }

    // Save-path fixes of the Viewer round (#21 phantom previous version, #22
    // download mark, #23 hard links, #24 temporary looks and Recovery).

    thread_local! {
        static IN_PLACE_WRITE_FAULTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// Whether the next in-place write should fail part-way (test only).
    pub(super) fn take_in_place_write_fault() -> bool {
        IN_PLACE_WRITE_FAULTS.with(|faults| {
            let left = faults.get();
            if left > 0 {
                faults.set(left - 1);
                true
            } else {
                false
            }
        })
    }

    pub(crate) fn fail_next_in_place_writes(count: u32) {
        IN_PLACE_WRITE_FAULTS.with(|faults| faults.set(count));
    }

    thread_local! {
        static UNKNOWN_LINK_COUNT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static REPLACE_HOOK: std::cell::RefCell<Option<ReplaceHook>> =
            const { std::cell::RefCell::new(None) };
    }

    /// A test's stand-in for another program, run once at one stage.
    type ReplaceHook = (ReplaceStage, Box<dyn FnOnce(&Path)>);

    /// Points around the identity-bound open where a test acts as another program.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(super) enum ReplaceStage {
        /// After the backup is ready, before the exact write handle is opened.
        BeforeFinalCheck,
        /// After the identity check, while the exact file is held, before writing.
        WhileHeld,
    }

    pub(super) fn run_replace_hook(stage: ReplaceStage, target: &Path) {
        let hook = REPLACE_HOOK.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|(wanted, _)| *wanted == stage) {
                slot.take().map(|(_, hook)| hook)
            } else {
                None
            }
        });
        if let Some(hook) = hook {
            hook(target);
        }
    }

    fn on_replace(stage: ReplaceStage, hook: impl FnOnce(&Path) + 'static) {
        REPLACE_HOOK.with(|slot| *slot.borrow_mut() = Some((stage, Box::new(hook))));
    }

    fn hash_of(bytes: &[u8]) -> String {
        blake3::hash(bytes).to_hex().to_string()
    }

    fn replace_single_for_test(path: &Path, after: &[u8]) -> Result<(), InPlaceFailure> {
        let before =
            fs::read(path).map_err(|error| InPlaceFailure::Unchanged(error.to_string()))?;
        let (expected, before_hash) = hangar_mutation::inspect_local_edit_file(path)
            .map_err(|error| InPlaceFailure::Unchanged(error.to_string()))?;
        write_single_file_in_place(
            path,
            &expected,
            &before_hash,
            &before,
            after,
            &hash_of(after),
        )
    }

    /// CH-P1-04: an edit another program makes after the save was checked is
    /// never overwritten: the exact write handle checks the current bytes.
    #[test]
    fn an_edit_made_while_saving_is_never_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("notes.md");
        fs::write(&file, "before\n").unwrap();
        on_replace(ReplaceStage::BeforeFinalCheck, |target| {
            fs::write(target, "their edit\n").unwrap();
        });
        let error = replace_single_for_test(&file, b"after\n").unwrap_err();
        assert!(
            matches!(error, InPlaceFailure::Unchanged(ref text) if text.contains("changed on disk")),
            "{error:?}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "their edit\n");
        assert_eq!(folder_entries(temp.path()), 1, "no temp file is left");
    }

    /// CH-P1-04 end to end: the save is refused with the plain message, and
    /// the previous version it recorded is dropped (the file is unchanged).
    #[test]
    fn a_project_save_refuses_when_the_file_changes_while_saving() {
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("notes.md");
        fs::write(&file, "# Before\n").unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        on_replace(ReplaceStage::BeforeFinalCheck, |target| {
            fs::write(target, "# Theirs\n").unwrap();
        });
        let error = save(&conn, &snapshots, &file, "# After\n")
            .map(|_| ())
            .unwrap_err();
        assert!(error.contains("changed on disk"), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Theirs\n");
        let saved: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM edit_snapshot WHERE status = 'saved'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, 0);
    }

    /// CH-P1-04 on Windows: while the exact file is held no other program can
    /// open it for writing, while readers can keep reading it.
    #[cfg(windows)]
    #[test]
    fn the_exact_handle_keeps_writers_out_and_allows_readers() {
        use std::sync::{Arc, Mutex};
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("notes.md");
        fs::write(&file, "before\n").unwrap();
        let seen = Arc::new(Mutex::new(None));
        let record = Arc::clone(&seen);
        on_replace(ReplaceStage::WhileHeld, move |target| {
            let writer = fs::OpenOptions::new().write(true).open(target);
            let reader = fs::read_to_string(target);
            *record.lock().unwrap() = Some((
                writer.map(|_| ()).map_err(|error| error.raw_os_error()),
                reader.ok(),
            ));
        });
        replace_single_for_test(&file, b"after\n").unwrap();
        let (writer, reader) = seen.lock().unwrap().take().expect("the hook ran");
        assert_eq!(writer, Err(Some(32)), "a writer gets a sharing violation");
        assert_eq!(reader.as_deref(), Some("before\n"), "a reader is let in");
        assert_eq!(fs::read_to_string(&file).unwrap(), "after\n");
        assert_eq!(folder_entries(temp.path()), 1, "no temp file is left");
    }

    /// Regression: the final write is bound to the reviewed file identity.
    /// A same-byte replacement installed before the exact handle opens is a
    /// different file and must survive untouched.
    #[test]
    fn a_same_content_replacement_before_the_exact_open_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("notes.md");
        let moved = temp.path().join("reviewed.md");
        fs::write(&file, "before\n").unwrap();
        let moved_for_hook = moved.clone();
        on_replace(ReplaceStage::BeforeFinalCheck, move |target| {
            fs::rename(target, &moved_for_hook).unwrap();
            fs::write(target, "before\n").unwrap();
        });

        let error = replace_single_for_test(&file, b"after\n").unwrap_err();
        assert!(
            matches!(error, InPlaceFailure::Unchanged(ref text) if text.contains("pre-edit identity")),
            "{error:?}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "before\n");
        assert_eq!(fs::read_to_string(&moved).unwrap(), "before\n");
    }

    /// Regression for the destructive race: while the exact Windows handle
    /// is held, an attacker cannot rename the reviewed file away and install
    /// a new occupant for the save to overwrite.
    #[cfg(windows)]
    #[test]
    fn a_same_path_replacement_while_held_is_never_destroyed() {
        use std::sync::{Arc, Mutex};

        let temp = tempfile::tempdir().unwrap();
        let project = project_folder(&temp);
        let file = project.join("notes.md");
        let moved = project.join("reviewed.md");
        let occupant = project.join("occupant.md");
        fs::write(&file, "# Before\n").unwrap();
        fs::write(&occupant, "# Their occupant\n").unwrap();
        let outcomes = Arc::new(Mutex::new(None));
        let outcomes_for_hook = Arc::clone(&outcomes);
        let moved_for_hook = moved.clone();
        let occupant_for_hook = occupant.clone();
        on_replace(ReplaceStage::WhileHeld, move |target| {
            let renamed = fs::rename(target, &moved_for_hook);
            let installed = renamed
                .as_ref()
                .ok()
                .map(|_| fs::rename(&occupant_for_hook, target));
            *outcomes_for_hook.lock().unwrap() = Some((
                renamed.map_err(|error| error.raw_os_error()),
                installed.map(|result| result.map_err(|error| error.raw_os_error())),
            ));
        });

        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        save(&conn, &snapshots, &file, "# After\n").unwrap();

        let (renamed, installed) = outcomes.lock().unwrap().take().expect("the hook ran");
        assert!(renamed.is_err(), "the held file must not be renamed");
        assert!(installed.is_none(), "no new path occupant was installed");
        assert_eq!(fs::read_to_string(&file).unwrap(), "# After\n");
        assert_eq!(
            fs::read_to_string(&occupant).unwrap(),
            "# Their occupant\n",
            "the unselected occupant is untouched"
        );
        assert!(!moved.exists(), "the reviewed file never moved");
    }

    /// CH-P1-04: a program already writing to the file makes the save stop
    /// during the first bound inspection, and nothing changes.
    #[cfg(windows)]
    #[test]
    fn a_program_writing_to_the_file_stops_the_save() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("notes.md");
        fs::write(&file, "before\n").unwrap();
        let writer = fs::OpenOptions::new().write(true).open(&file).unwrap();
        let error = replace_single_for_test(&file, b"after\n").unwrap_err();
        drop(writer);
        assert!(
            matches!(error, InPlaceFailure::Unchanged(ref text) if text.contains("os error 32")),
            "{error:?}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "before\n");
        assert_eq!(folder_entries(temp.path()), 1, "no temp file is left");
    }

    /// CH-P1-05: a file with its own permission list (an explicit DACL) keeps
    /// it when it is saved through the same file object.
    #[cfg(windows)]
    #[test]
    fn a_saved_file_keeps_its_own_permission_list() {
        use std::process::{Command, Stdio};
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("restricted.md");
        fs::write(&file, "before\n").unwrap();
        // An explicit entry: Guests may not write this file.
        let denied = Command::new("icacls")
            .arg(&file)
            .arg("/deny")
            .arg("*S-1-5-32-546:(W)")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        assert!(denied, "icacls could set the test's explicit entry");
        // The first cell holds the descriptor's header (revision and control
        // bits, which Windows sets itself); the rest is the list.
        let list = |path: &Path| {
            let handle = fs::OpenOptions::new().read(true).open(path).unwrap();
            crate::inplace_write::permission_list(&handle)
                .unwrap()
                .map(|cells| cells[1..].to_vec())
        };
        let before = list(&file);
        assert!(before.is_some());
        replace_single_for_test(&file, b"after\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "after\n");
        assert_eq!(list(&file), before, "the permission list came along");
        let _ = Command::new("icacls")
            .arg(&file)
            .arg("/reset")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// Whether the next look at a file's count of names should fail (test only).
    pub(super) fn take_unknown_link_count() -> bool {
        UNKNOWN_LINK_COUNT.with(|unknown| unknown.replace(false))
    }

    fn journal_counts(conn: &Connection) -> (i64, i64) {
        let snapshots = conn
            .query_row("SELECT COUNT(*) FROM edit_snapshot", [], |row| row.get(0))
            .unwrap();
        let backups = conn
            .query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))
            .unwrap();
        (snapshots, backups)
    }

    fn folder_entries(folder: &Path) -> usize {
        fs::read_dir(folder)
            .map(|entries| entries.count())
            .unwrap_or(0)
    }

    /// A project folder inside the test folder, so the previous versions kept
    /// next to it are outside the folder being backed up.
    fn project_folder(temp: &tempfile::TempDir) -> PathBuf {
        let folder = temp.path().join("project");
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn save(
        conn: &Connection,
        snapshots: &Path,
        file: &Path,
        content: &str,
    ) -> Result<WriteOutcome, String> {
        snapshot_and_write_with_conn(
            conn,
            snapshots,
            SnapshotWrite {
                node_id: 7,
                project_id: 3,
                target: file,
                content,
                origin: "manual",
                session_id: None,
                expected_before_hash: None,
                allow_unreadable_current: false,
                project_roots: &roots_of(file),
            },
        )
    }

    fn set_read_only(file: &Path, read_only: bool) {
        let mut permissions = fs::metadata(file).unwrap().permissions();
        permissions.set_readonly(read_only);
        fs::set_permissions(file, permissions).unwrap();
    }

    /// #21: a file marked read-only is refused before a previous version, a
    /// backup record or a saved copy exists.
    #[test]
    fn a_read_only_file_is_refused_before_anything_is_recorded() {
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("notes.md");
        fs::write(&file, "# Before\n").unwrap();
        set_read_only(&file, true);
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        let error = save(&conn, &snapshots, &file, "# After\n")
            .map(|_| ())
            .unwrap_err();
        set_read_only(&file, false);
        assert_eq!(error, READ_ONLY_NOT_SAVED);
        assert_eq!(journal_counts(&conn), (0, 0));
        assert_eq!(folder_entries(&snapshots), 0);
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Before\n");
    }

    /// #21: when opening the bound write handle fails, the version recorded for
    /// it, its backup record and its saved copy are removed again, so a
    /// refused save never shows as a version or pushes out a real one.
    #[cfg(windows)]
    #[test]
    fn a_replace_that_fails_leaves_no_previous_version_behind() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("notes.md");
        fs::write(&file, "# Before\n").unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        // Another app holds the file and lets others only read it, so the exact
        // write handle is refused after the previous version is recorded.
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&file)
            .unwrap();

        let error = save(&conn, &snapshots, &file, "# After\n")
            .map(|_| ())
            .unwrap_err();
        drop(holder);
        assert!(error.contains("another app"), "{error}");
        assert_eq!(journal_counts(&conn), (0, 0), "{error}");
        assert_eq!(folder_entries(&snapshots), 0);
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Before\n");
        // No unrelated file was created next to the target.
        assert_eq!(folder_entries(file.parent().unwrap()), 1);

        // The next save works and is the only version.
        let saved = save(&conn, &snapshots, &file, "# After\n").unwrap();
        assert_eq!(journal_counts(&conn), (1, 1));
        assert_eq!(saved.previous, "# Before\n");
    }

    #[cfg(windows)]
    fn link_count(path: &Path) -> u64 {
        hangar_fs::inspect_path_identity(path)
            .link_count
            .unwrap_or(0)
    }

    /// #23: a file with two names (a hard link) is written in place, so both
    /// names show the new text, the link survives and the previous version is
    /// kept and restorable.
    #[cfg(windows)]
    #[test]
    fn a_hard_linked_file_is_saved_in_place_under_every_name() {
        let temp = tempfile::tempdir().unwrap();
        let agents = project_folder(&temp).join("AGENTS.md");
        let claude = project_folder(&temp).join("CLAUDE.md");
        fs::write(&agents, "old rules\n").unwrap();
        fs::hard_link(&agents, &claude).unwrap();
        assert_eq!(link_count(&agents), 2);
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        let saved = save(&conn, &snapshots, &agents, "new rules\n").unwrap();
        assert_eq!(fs::read_to_string(&agents).unwrap(), "new rules\n");
        assert_eq!(fs::read_to_string(&claude).unwrap(), "new rules\n");
        assert_eq!(link_count(&agents), 2);
        assert_eq!(saved.previous, "old rules\n");
        let (status, backup_id): (String, i64) = conn
            .query_row(
                "SELECT status, backup_id FROM edit_snapshot WHERE id = ?1",
                [saved.snapshot_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "saved");
        let backup = hangar_mutation::load_verified_backup(&conn, backup_id).unwrap();
        let copy = backup.copy_for(&agents.to_string_lossy()).unwrap();
        assert_eq!(
            fs::read_to_string(&copy.backup_path).unwrap(),
            "old rules\n"
        );
        // Saving the old text back keeps the link too.
        save(&conn, &snapshots, &agents, "old rules\n").unwrap();
        assert_eq!(fs::read_to_string(&claude).unwrap(), "old rules\n");
        assert_eq!(link_count(&claude), 2);
    }

    /// B3: a hard-linked file whose other name is outside the project, or is
    /// a private file in it, is refused: the in-place write would change it
    /// there too. Nothing is written and no previous version is left.
    #[cfg(windows)]
    #[test]
    fn a_hard_link_to_a_name_outside_the_project_or_private_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let project = project_folder(&temp);
        let outside = temp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        let cases = [
            (
                project.join("AGENTS.md"),
                outside.join("AGENTS.md"),
                LINKED_NAME_OUTSIDE_NOT_SAVED,
            ),
            (
                project.join("notes.md"),
                project.join(".env"),
                LINKED_NAME_PRIVATE_NOT_SAVED,
            ),
        ];
        for (file, other, expected) in cases {
            fs::write(&file, "old rules\n").unwrap();
            fs::hard_link(&file, &other).unwrap();
            let error = save(&conn, &snapshots, &file, "new rules\n")
                .map(|_| ())
                .unwrap_err();
            assert_eq!(error, expected);
            assert_eq!(fs::read_to_string(&file).unwrap(), "old rules\n");
            assert_eq!(fs::read_to_string(&other).unwrap(), "old rules\n");
            assert_eq!(journal_counts(&conn), (0, 0));
            assert_eq!(folder_entries(&snapshots), 0);
        }
        // Both names inside the project and not private: saved as before.
        let inside = project.join("CLAUDE.md");
        fs::hard_link(project.join("AGENTS.md"), &inside).unwrap();
        fs::remove_file(outside.join("AGENTS.md")).unwrap();
        save(&conn, &snapshots, &project.join("AGENTS.md"), "new rules\n").unwrap();
        assert_eq!(fs::read_to_string(&inside).unwrap(), "new rules\n");
    }

    /// #23: an in-place write that fails part-way is put back through the
    /// same handle; the save leaves no previous version behind.
    #[cfg(windows)]
    #[test]
    fn a_failed_in_place_write_is_put_back_and_records_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let agents = project_folder(&temp).join("AGENTS.md");
        let claude = project_folder(&temp).join("CLAUDE.md");
        fs::write(&agents, "old rules, long enough to tear\n").unwrap();
        fs::hard_link(&agents, &claude).unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        fail_next_in_place_writes(1);
        let error = save(&conn, &snapshots, &agents, "new rules\n")
            .map(|_| ())
            .unwrap_err();
        fail_next_in_place_writes(0);
        assert!(
            error.contains("The file was put back as it was."),
            "{error}"
        );
        assert_eq!(
            fs::read_to_string(&agents).unwrap(),
            "old rules, long enough to tear\n"
        );
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            "old rules, long enough to tear\n"
        );
        assert_eq!(link_count(&agents), 2);
        assert_eq!(journal_counts(&conn), (0, 0));
        assert_eq!(folder_entries(&snapshots), 0);
    }

    /// #23: when putting the previous bytes back fails too, the recorded
    /// previous version stays so the person can restore it.
    #[cfg(windows)]
    #[test]
    fn an_in_place_write_that_cannot_be_put_back_keeps_its_previous_version() {
        let temp = tempfile::tempdir().unwrap();
        let agents = project_folder(&temp).join("AGENTS.md");
        let claude = project_folder(&temp).join("CLAUDE.md");
        fs::write(&agents, "old rules, long enough to tear\n").unwrap();
        fs::hard_link(&agents, &claude).unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        fail_next_in_place_writes(2);
        let error = save(&conn, &snapshots, &agents, "new rules\n")
            .map(|_| ())
            .unwrap_err();
        fail_next_in_place_writes(0);
        assert_eq!(error, INCOMPLETE_NOT_SAVED);
        assert_eq!(journal_counts(&conn), (1, 1));
        let (status, backup_id): (String, i64) = conn
            .query_row("SELECT status, backup_id FROM edit_snapshot", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(status, "prepared");
        let backup = hangar_mutation::load_verified_backup(&conn, backup_id).unwrap();
        let copy = backup.copy_for(&agents.to_string_lossy()).unwrap();
        assert_eq!(
            fs::read_to_string(&copy.backup_path).unwrap(),
            "old rules, long enough to tear\n"
        );
    }

    /// A stand-in handle for the in-place write that fails on request.
    struct FakeHandle {
        bytes: Vec<u8>,
        writes_to_fail: u32,
    }

    impl InPlaceHandle for FakeHandle {
        fn read_all(&mut self, _max_bytes: usize) -> std::io::Result<Vec<u8>> {
            Ok(self.bytes.clone())
        }
        fn replace_contents(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            if self.writes_to_fail > 0 {
                self.writes_to_fail -= 1;
                self.bytes = bytes[..bytes.len() / 2].to_vec();
                return Err(std::io::Error::other("disk full"));
            }
            self.bytes = bytes.to_vec();
            Ok(())
        }
    }

    #[test]
    fn the_in_place_write_checks_before_and_after_and_puts_back_on_failure() {
        let before = b"before text\n".as_slice();
        let after = b"after text\n".as_slice();
        let (before_hash, after_hash) = (hash_hex(before), hash_hex(after));

        let mut handle = FakeHandle {
            bytes: before.to_vec(),
            writes_to_fail: 0,
        };
        replace_through_handle(&mut handle, &before_hash, before, after, &after_hash).unwrap();
        assert_eq!(handle.bytes, after);

        // The file changed since the save started: nothing is written.
        let mut handle = FakeHandle {
            bytes: b"someone else\n".to_vec(),
            writes_to_fail: 0,
        };
        let error = replace_through_handle(&mut handle, &before_hash, before, after, &after_hash)
            .unwrap_err();
        assert!(
            matches!(error, InPlaceFailure::Unchanged(ref text) if text.contains("changed on disk"))
        );
        assert_eq!(handle.bytes, b"someone else\n");

        let mut handle = FakeHandle {
            bytes: before.to_vec(),
            writes_to_fail: 1,
        };
        let error = replace_through_handle(&mut handle, &before_hash, before, after, &after_hash)
            .unwrap_err();
        assert!(
            matches!(error, InPlaceFailure::Unchanged(ref text) if text.contains("disk full") && text.contains("put back"))
        );
        assert_eq!(handle.bytes, before);

        let mut handle = FakeHandle {
            bytes: before.to_vec(),
            writes_to_fail: 2,
        };
        let error = replace_through_handle(&mut handle, &before_hash, before, after, &after_hash)
            .unwrap_err();
        assert!(
            matches!(error, InPlaceFailure::MayBeIncomplete(ref text) if text == INCOMPLETE_NOT_SAVED)
        );
    }

    /// #22: writing a downloaded file in place keeps its download mark.
    #[cfg(windows)]
    #[test]
    fn replacing_a_file_keeps_its_download_mark() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("downloaded.md");
        fs::write(&file, "before\n").unwrap();
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n";
        fs::write(download_mark_path(&file), mark).unwrap();

        replace_single_for_test(&file, b"after\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "after\n");
        assert_eq!(fs::read_to_string(download_mark_path(&file)).unwrap(), mark);
        assert_eq!(folder_entries(temp.path()), 1, "no temp file is left");

        // A file without a mark gets none.
        let plain = temp.path().join("plain.md");
        fs::write(&plain, "before\n").unwrap();
        replace_single_for_test(&plain, b"after\n").unwrap();
        assert!(fs::metadata(download_mark_path(&plain)).is_err());
    }

    /// #22 end to end: a project file carrying a download mark saves, keeps
    /// its mark, and its previous version holds the old text. A file with any
    /// other named stream is still refused before anything is recorded.
    #[cfg(windows)]
    #[test]
    fn a_download_marked_project_file_saves_and_keeps_its_mark() {
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("downloaded.md");
        fs::write(&file, "# Before\n").unwrap();
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n";
        fs::write(download_mark_path(&file), mark).unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        save(&conn, &snapshots, &file, "# After\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "# After\n");
        assert_eq!(fs::read_to_string(download_mark_path(&file)).unwrap(), mark);
        let (status, blake3_before): (String, String) = conn
            .query_row(
                "SELECT status, blake3_before FROM edit_snapshot WHERE path = ?1",
                [file.to_string_lossy()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "saved");
        assert_eq!(
            blake3_before,
            blake3::hash(b"# Before\n").to_hex().to_string()
        );

        let other = project_folder(&temp).join("hidden.md");
        fs::write(&other, "# Before\n").unwrap();
        fs::write(format!("{}:secret", other.display()), "hidden").unwrap();
        let error = save(&conn, &snapshots, &other, "# After\n")
            .map(|_| ())
            .unwrap_err();
        assert!(error.contains("file stream inventory"), "{error}");
        assert_eq!(fs::read_to_string(&other).unwrap(), "# Before\n");
        let other_versions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM edit_snapshot WHERE path = ?1",
                [other.to_string_lossy()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(other_versions, 0);
    }

    /// #22: a mark too large to be a real download mark is refused before a
    /// previous version or a write, and the file is left as it was.
    #[cfg(windows)]
    #[test]
    fn a_download_mark_too_large_to_keep_refuses_the_save() {
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("odd.md");
        fs::write(&file, "before\n").unwrap();
        fs::write(
            download_mark_path(&file),
            vec![b'x'; DOWNLOAD_MARK_LIMIT as usize + 1],
        )
        .unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        let error = save(&conn, &snapshots, &file, "after\n")
            .map(|_| ())
            .unwrap_err();
        assert!(error.contains("stream inventory"), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "before\n");
        assert_eq!(journal_counts(&conn), (0, 0));
    }

    fn make_temporary_look(conn: &Connection, folder: &str) {
        conn.execute("UPDATE scan_root SET adhoc = 1 WHERE path = ?1", [folder])
            .unwrap();
    }

    /// #24: a temporary look (an ad-hoc root left by an older Viewer) is not
    /// a project. Opening or scanning a file there never takes a kept version
    /// away from Recovery, and a version already bound to one goes back.
    #[test]
    fn temporary_looks_never_take_kept_versions_from_recovery() {
        let db = Db::open_memory().unwrap();
        let look_root = db
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn).unwrap();
                let root = listed_project(
                    conn,
                    500,
                    r"C:\Work\Removed",
                    true,
                    &[
                        (501, r"C:\Work\Removed\README.md"),
                        (502, r"C:\Work\Removed\notes.md"),
                    ],
                )
                .unwrap();
                make_temporary_look(conn, r"C:\Work\Removed");
                kept_version(conn, 1, r"C:\Work\Removed\README.md");
                // Bound to the temporary look by an older version.
                linked_version(conn, 2, 502, 500, r"C:\Work\Removed\notes.md");

                assert_eq!(listed_file(conn, 501).unwrap(), None);
                assert!(!listed_project_roots(conn)
                    .unwrap()
                    .iter()
                    .any(|(_, key)| key == &path_key(r"C:\Work\Removed")));
                // Opening the file links nothing and sends the stale one back.
                assert_eq!(relink_for_node(conn, 501).unwrap(), 0);
                assert_eq!(relink_for_node(conn, 502).unwrap(), 0);
                assert_eq!(linked_to(conn, 1).0, START_OVER_UNLINKED_ID);
                assert_eq!(linked_to(conn, 2).0, START_OVER_UNLINKED_ID);
                assert_eq!(recovery_list_ids(conn), vec![1, 2]);
                linked_version(conn, 3, 501, 500, r"C:\Work\Removed\README.md");
                assert_eq!(unlink_stale_links(conn, None).unwrap(), 1);
                assert_eq!(linked_to(conn, 3).0, START_OVER_UNLINKED_ID);
                Ok(root)
            })
            .unwrap();
        // A scan of the temporary look links nothing.
        relink_after_root_scan(&db, look_root, r"C:\Work\Removed");
        db.with_recovery_writer(|conn| {
            assert_eq!(recovery_list_ids(conn), vec![1, 2, 3]);
            // Once the folder is one of the person's projects again, its scan
            // links the versions to their files.
            conn.execute("UPDATE scan_root SET adhoc = 0 WHERE id = ?1", [look_root])
                .unwrap();
            Ok(())
        })
        .unwrap();
        relink_after_root_scan(&db, look_root, r"C:\Work\Removed");
        db.with_recovery_writer(|conn| {
            assert_eq!(linked_to(conn, 1), (501, 500));
            assert_eq!(linked_to(conn, 2), (502, 500));
            assert_eq!(linked_to(conn, 3), (501, 500));
            assert!(recovery_list_ids(conn).is_empty());
            Ok(())
        })
        .unwrap();
    }

    /// #24: a file listed both in a project and in a temporary look is owned
    /// by the project, whatever the ids.
    #[test]
    fn a_file_in_a_project_and_a_temporary_look_belongs_to_the_project() {
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            listed_project(
                conn,
                400,
                r"C:\Work\App\docs",
                true,
                &[(501, r"C:\Work\App\docs\a.md")],
            );
            make_temporary_look(conn, r"C:\Work\App\docs");
            listed_project(
                conn,
                600,
                r"C:\Work\App",
                true,
                &[(501, r"C:\Work\App\docs\a.md")],
            );
            kept_version(conn, 1, r"C:\Work\App\docs\a.md");
            assert_eq!(
                listed_file(conn, 501).unwrap(),
                Some((r"C:\Work\App\docs\a.md".to_string(), 600))
            );
            assert_eq!(relink_for_node(conn, 501).unwrap(), 1);
            assert_eq!(linked_to(conn, 1), (501, 600));
            let roots = listed_project_roots(conn).unwrap();
            // Only the registered project; Db::open_memory's own sample
            // projects live elsewhere.
            let roots: Vec<String> = roots
                .into_iter()
                .map(|(root, _)| root)
                .filter(|root| root.starts_with(r"C:\Work"))
                .collect();
            assert_eq!(roots, vec![r"C:\Work\App".to_string()]);
            Ok(())
        })
        .unwrap();
    }

    /// #23 follow-up: when the count of names can't be read, the save is
    /// refused instead of selecting a write route from incomplete path facts,
    /// and the previous version prepared for it is removed again.
    #[test]
    fn an_unknown_count_of_names_refuses_the_save_and_records_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("notes.md");
        fs::write(&file, "# Before\n").unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        UNKNOWN_LINK_COUNT.with(|unknown| unknown.set(true));
        let error = save(&conn, &snapshots, &file, "# After\n")
            .map(|_| ())
            .unwrap_err();
        UNKNOWN_LINK_COUNT.with(|unknown| unknown.set(false));
        assert_eq!(error, LINK_COUNT_UNKNOWN_NOT_SAVED);
        assert_eq!(journal_counts(&conn), (0, 0));
        assert_eq!(folder_entries(&snapshots), 0);
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Before\n");
    }

    /// Adversarial #5: the editor's encoding gate lets a preview without an
    /// encoding through, so the save itself must refuse any file that isn't
    /// UTF-8 text, before a previous version is kept or a byte is written.
    #[test]
    fn a_project_save_refuses_a_file_that_is_not_utf8_text() {
        let temp = tempfile::tempdir().unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        let utf16_with_bom: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(
                "# Plan\n"
                    .encode_utf16()
                    .flat_map(|unit| unit.to_le_bytes()),
            )
            .collect();
        let utf16_without_bom: Vec<u8> = "# Plan\n"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let windows_1252 = b"# Caf\xe9\n".to_vec();
        for (name, bytes) in [
            ("utf16-bom.md", utf16_with_bom),
            ("utf16.md", utf16_without_bom),
            ("cp1252.md", windows_1252),
        ] {
            let file = project_folder(&temp).join(name);
            fs::write(&file, &bytes).unwrap();
            let error = save(&conn, &snapshots, &file, "# Plan\nEdited\n")
                .map(|_| ())
                .unwrap_err();
            assert!(
                error.contains("not UTF-8") || error.contains("null bytes"),
                "{name}: {error}"
            );
            assert_eq!(fs::read(&file).unwrap(), bytes, "{name}");
            assert_eq!(journal_counts(&conn), (0, 0), "{name}");
        }
    }

    fn restore_over(
        conn: &Connection,
        snapshots: &Path,
        file: &Path,
        content: &str,
        allow_unreadable_current: bool,
    ) -> Result<WriteOutcome, String> {
        snapshot_and_write_with_conn(
            conn,
            snapshots,
            SnapshotWrite {
                node_id: 7,
                project_id: 3,
                target: file,
                content,
                origin: "restore",
                session_id: None,
                expected_before_hash: None,
                allow_unreadable_current,
                project_roots: &roots_of(file),
            },
        )
    }

    /// #23 follow-up: an in-place write torn in the middle of a character,
    /// whose put-back failed too, leaves bytes that are no longer text. The
    /// previous version it kept can still be restored over them, under every
    /// name, and the torn bytes are kept as a version of their own.
    #[cfg(windows)]
    #[test]
    fn a_torn_write_that_split_a_character_can_still_be_restored() {
        let temp = tempfile::tempdir().unwrap();
        let agents = project_folder(&temp).join("AGENTS.md");
        let claude = project_folder(&temp).join("CLAUDE.md");
        let before = "\u{e9}\u{e9}\u{e9}\n";
        fs::write(&agents, before).unwrap();
        fs::hard_link(&agents, &claude).unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();

        fail_next_in_place_writes(2);
        let error = save(&conn, &snapshots, &agents, "new \u{e9}\u{e9}\u{e9}\n")
            .map(|_| ())
            .unwrap_err();
        fail_next_in_place_writes(0);
        assert_eq!(error, INCOMPLETE_NOT_SAVED);
        let torn = fs::read(&agents).unwrap();
        assert!(String::from_utf8(torn.clone()).is_err(), "{torn:?}");
        assert!(newest_version_is_incomplete(&conn, 7).unwrap());

        // Without the allowance the restore is refused as unreadable text,
        // and records nothing.
        let blocked = restore_over(&conn, &snapshots, &agents, before, false)
            .map(|_| ())
            .unwrap_err();
        assert!(blocked.contains("not UTF-8"), "{blocked}");
        assert_eq!(journal_counts(&conn), (1, 1));

        let restored = restore_over(&conn, &snapshots, &agents, before, true).unwrap();
        assert_eq!(fs::read_to_string(&agents).unwrap(), before);
        assert_eq!(fs::read_to_string(&claude).unwrap(), before);
        assert_eq!(link_count(&agents), 2);
        assert_eq!(journal_counts(&conn), (2, 2));
        assert!(!newest_version_is_incomplete(&conn, 7).unwrap());
        // The torn bytes were kept as they were, so the restore can be undone.
        let backup_id: i64 = conn
            .query_row(
                "SELECT backup_id FROM edit_snapshot WHERE id = ?1",
                [restored.snapshot_id],
                |row| row.get(0),
            )
            .unwrap();
        let backup = hangar_mutation::load_verified_backup(&conn, backup_id).unwrap();
        let copy = backup.copy_for(&agents.to_string_lossy()).unwrap();
        assert_eq!(fs::read(&copy.backup_path).unwrap(), torn);
    }

    /// #21 follow-up: when the saved copy of an unneeded previous version
    /// can't be removed, its records stay, so it is still listed and can be
    /// removed later; nothing is left on disk that no record leads to.
    #[cfg(windows)]
    #[test]
    fn a_previous_version_whose_copy_cannot_be_removed_stays_listed() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        let temp = tempfile::tempdir().unwrap();
        let file = project_folder(&temp).join("notes.md");
        fs::write(&file, "# Before\n").unwrap();
        let snapshots = temp.path().join("snapshots");
        let conn = Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        let saved = save(&conn, &snapshots, &file, "# After\n").unwrap();
        let backup_id: i64 = conn
            .query_row(
                "SELECT backup_id FROM edit_snapshot WHERE id = ?1",
                [saved.snapshot_id],
                |row| row.get(0),
            )
            .unwrap();
        let destination = fs::read_dir(&snapshots)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let backup = hangar_mutation::load_verified_backup(&conn, backup_id).unwrap();
        let copy = backup.copy_for(&file.to_string_lossy()).unwrap();
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&copy.backup_path)
            .unwrap();

        discard_unused_previous_version(
            &conn,
            &snapshots,
            saved.snapshot_id,
            backup_id,
            &destination,
        );
        assert_eq!(journal_counts(&conn), (1, 1));
        assert!(Path::new(&copy.backup_path).exists());
        drop(holder);

        discard_unused_previous_version(
            &conn,
            &snapshots,
            saved.snapshot_id,
            backup_id,
            &destination,
        );
        assert_eq!(journal_counts(&conn), (0, 0));
        assert_eq!(folder_entries(&snapshots), 0);
    }

    /// #24 follow-up: a save of a file listed both in a temporary look (lower
    /// id) and in a real project is recorded under the real project.
    #[test]
    fn a_save_is_recorded_under_the_project_not_a_temporary_look() {
        let temp = tempfile::tempdir().unwrap();
        let project = project_folder(&temp);
        let docs = project.join("docs");
        fs::create_dir_all(&docs).unwrap();
        let file = docs.join("a.md");
        fs::write(&file, "# Before\n").unwrap();
        let snapshots = temp.path().join("snapshots");
        let (project, docs, file_text) = (
            project.to_string_lossy().into_owned(),
            docs.to_string_lossy().into_owned(),
            file.to_string_lossy().into_owned(),
        );
        let db = Db::open_memory().unwrap();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn).unwrap();
            listed_project(conn, 400, &docs, true, &[(501, file_text.as_str())]);
            make_temporary_look(conn, &docs);
            listed_project(conn, 600, &project, true, &[(501, file_text.as_str())]);

            let project_id = save_owner_project_id(conn, 501).unwrap().unwrap();
            assert_eq!(project_id, 600);
            let saved = snapshot_and_write_with_conn(
                conn,
                &snapshots,
                SnapshotWrite {
                    node_id: 501,
                    project_id,
                    target: &file,
                    content: "# After\n",
                    origin: "manual",
                    session_id: None,
                    expected_before_hash: None,
                    allow_unreadable_current: false,
                    project_roots: &roots_of(&file),
                },
            )
            .unwrap();
            let recorded: i64 = conn
                .query_row(
                    "SELECT project_id FROM edit_snapshot WHERE id = ?1",
                    [saved.snapshot_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(recorded, 600);
            // Listing the file's versions doesn't move it anywhere.
            assert_eq!(unlink_stale_links(conn, Some(501)).unwrap(), 0);
            assert_eq!(linked_to(conn, saved.snapshot_id), (501, 600));
            // A file listed only in the temporary look has no owner to save under.
            let only = format!("{docs}\\only");
            let only_file = format!("{only}\\b.md");
            listed_project(conn, 700, &only, true, &[(701, only_file.as_str())]);
            make_temporary_look(conn, &only);
            assert_eq!(save_owner_project_id(conn, 701).unwrap(), None);
            Ok(())
        })
        .unwrap();

        // The desktop save path takes its owner from the same choice.
        let source = include_str!("edit_snapshot.rs");
        let (_, rest) = source
            .split_once("pub(crate) fn write_file_with_snapshot(")
            .unwrap();
        let (body, _) = rest.split_once("\n}\n").unwrap();
        assert!(body.contains("save_owner_project_id(conn, node_id)"));
        assert!(!body.contains("node_project_id"));
    }
}
