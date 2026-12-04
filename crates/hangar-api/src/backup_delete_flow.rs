//! Recovery › Backups › Delete backup…
//!
//! Two commands, so nothing is deleted on a single call:
//!
//! 1. `mutation_delete_backup_check` reads what deleting one backup would
//!    mean: its folder, size and file count, whether it is the only copy of
//!    files deleted with "Back up, then delete" (or moved and later deleted
//!    permanently), and anything that stops it. Nothing changes.
//! 2. `mutation_delete_backup_start` takes the file-action lock and a fresh
//!    one-use permission, refuses while an earlier action is unfinished, and
//!    deletes the backup only if the facts still match the ones shown (and,
//!    when it is the only copy of deleted files, the "I understand" box was
//!    ticked). The engine is `hangar_mutation::delete_backup`.
//!
//! Only the person in the app reaches these commands. No connected-app
//! request, approval, "total control" action or tool maps to them; their
//! names start with `mutation_delete_`, which the connected-app crates may
//! never mention (`scripts/check-no-forbidden-code.mjs`).

use hangar_db::DbError;

use crate::{
    consume_enter_token, ensure_no_pending_recovery, mutation_exclusive_guard, to_message, AppState,
};

pub use hangar_mutation::{
    BackupDeleteBlocker, BackupDeleteBlockerCode, BackupDeleteFacts, BackupDeleteKept,
    BackupDeleteSummary, BackupForgotten, BackupOnlyCopy,
};

/// Describe the recovery loss shown in Windows, including old records that
/// identify the original path but do not establish which version was deleted.
pub fn backup_loss_warning(facts: &BackupDeleteFacts) -> String {
    let uncertain = facts.unverified_deleted_versions;
    let recycled = facts.recycled_files;
    let confirmed = facts
        .only_copy_files
        .saturating_sub(uncertain)
        .saturating_sub(recycled);
    let mut sentences = Vec::new();
    if confirmed > 0 {
        let files = crate::count_noun(confirmed, "file", "files");
        sentences.push(if facts.folder_missing {
            format!("Code Hangar's records list this backup as the only copy of {files} you deleted. Removing the record means Code Hangar can't help recover them.")
        } else {
            format!("This backup holds the only copy of {files} you deleted. Those contents can't be recovered after deletion.")
        });
    }
    if uncertain > 0 {
        let files = crate::count_noun(uncertain, "file", "files");
        sentences.push(format!("For {files}, older records identify the path but not the version you deleted. This backup may hold the last copy of that content."));
    }
    if recycled > 0 {
        let files = crate::count_noun(recycled, "file", "files");
        sentences.push(format!("You sent {files} to the Recycle Bin. If you have emptied it since, this backup holds the last copy."));
    }
    sentences.join(" ")
}

/// Read what deleting backup `backup_id` would mean. Read-only.
pub fn mutation_delete_backup_check(
    state: &AppState,
    backup_id: i64,
) -> Result<BackupDeleteFacts, String> {
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            hangar_mutation::inspect_backup_delete(conn, backup_id)
                .map_err(|err| DbError::Message(err.to_string()))
        })
        .map_err(to_message)
}

/// Delete backup `backup_id` after the person confirmed the facts carrying
/// `digest`. `acknowledged_only_copy_files` is how many files the "I understand"
/// tick was for (0 without it); it must equal the only-copy count the delete
/// finds when the backup is the only copy of files that were deleted.
/// `token` is a fresh
/// one-use permission.
pub fn mutation_delete_backup_start(
    state: &AppState,
    backup_id: i64,
    digest: String,
    acknowledged_only_copy_files: u64,
    token: String,
) -> Result<BackupDeleteSummary, String> {
    let _inventory_guard = mutation_exclusive_guard(state)?;
    consume_enter_token(state, &token)?;
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            ensure_no_pending_recovery(conn)?;
            hangar_mutation::delete_backup(conn, backup_id, &digest, acknowledged_only_copy_files)
                .map_err(|err| DbError::Message(err.to_string()))
        })
        .map_err(to_message)
}

/// Recovery › "Forget this backup" (CV-5), after the person said yes in Windows: the
/// only exit for a backup whose list of files is gone for good. Deletes nothing; Code
/// Hangar stops protecting the files in that folder. Only for the facts the person saw
/// (`digest`) and only while the missing list is all that stops a delete. When the journal
/// says this backup is the only copy of deleted files, `acknowledged_only_copy_files` must
/// equal that count (DV-2, the same tick as Delete backup). The person's alone: its name
/// starts with `mutation_delete_`, so no connected-app crate may name it.
pub fn mutation_delete_backup_forget(
    state: &AppState,
    backup_id: i64,
    digest: String,
    acknowledged_only_copy_files: u64,
) -> Result<BackupForgotten, String> {
    let _inventory_guard = mutation_exclusive_guard(state)?;
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            ensure_no_pending_recovery(conn)?;
            hangar_mutation::forget_backup(conn, backup_id, &digest, acknowledged_only_copy_files)
                .map_err(|err| DbError::Message(err.to_string()))
        })
        .map_err(to_message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutation_token_issue;

    fn journal(state: &AppState, sql: &str) {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                conn.execute_batch(sql)?;
                Ok(())
            })
            .unwrap();
    }

    fn token(state: &AppState) -> String {
        mutation_token_issue(state, "enter_mutation_mode".to_string())
            .unwrap()
            .token
    }

    /// A backup whose folder and list are already gone: the whole flow runs
    /// without any file, and the backup leaves the Recovery list.
    #[test]
    fn check_then_start_removes_a_gone_backup_from_recovery() {
        let state = AppState::memory().unwrap();
        let gone =
            std::env::temp_dir().join(format!("codehangar-gone-backup-{}", std::process::id()));
        let manifest = gone.join("codehangar-backup-manifest.json");
        journal(
            &state,
            &format!(
                "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                 VALUES (7, 'standard', '{}', '{}', 12, 1, '2026-09-25T00:00:00Z');",
                gone.display(),
                manifest.display()
            ),
        );
        let before = crate::mutation_activity_log(&state, Some(10)).unwrap();
        assert_eq!(before.backups.len(), 1);

        let facts = mutation_delete_backup_check(&state, 7).unwrap();
        assert!(facts.already_gone, "{facts:?}");
        assert!(facts.blocker.is_none());
        assert_eq!(facts.only_copy_files, 0);

        // A digest from another check is refused and changes nothing.
        let error = mutation_delete_backup_start(&state, 7, "bd1:other".into(), 0, token(&state))
            .unwrap_err();
        assert!(error.contains("Recovery changed"), "{error}");
        // A used permission is refused.
        let used = token(&state);
        crate::consume_enter_token(&state, &used).unwrap();
        assert!(mutation_delete_backup_start(&state, 7, facts.digest.clone(), 0, used).is_err());

        let summary =
            mutation_delete_backup_start(&state, 7, facts.digest, 0, token(&state)).unwrap();
        assert!(summary.complete);
        let after = crate::mutation_activity_log(&state, Some(10)).unwrap();
        assert!(after.backups.is_empty(), "a deleted backup isn't listed");
        assert!(after
            .operations
            .iter()
            .any(|operation| operation.kind == "backup_delete" && operation.status == "done"));
        assert!(mutation_delete_backup_check(&state, 7)
            .unwrap_err()
            .contains("can't find this backup"));
    }

    #[test]
    fn refused_while_an_earlier_action_is_unfinished() {
        let state = AppState::memory().unwrap();
        journal(
            &state,
            "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
             VALUES (8, 'standard', 'Z:\\gone', 'Z:\\gone\\codehangar-backup-manifest.json', 1, 1,
                     '2026-09-25T00:00:00Z');
             INSERT INTO operation(kind, status, plan_json, created_at)
             VALUES ('quarantine', 'executing', '{}', '2026-09-25T00:00:00Z');",
        );
        let facts = mutation_delete_backup_check(&state, 8).unwrap();
        let error =
            mutation_delete_backup_start(&state, 8, facts.digest, 0, token(&state)).unwrap_err();
        assert!(error.contains("didn't finish"), "{error}");
    }

    #[cfg(feature = "agent_automation")]
    #[test]
    fn connected_apps_cannot_request_a_backup_delete() {
        let state = AppState::memory().unwrap();
        let db = state.db().unwrap();
        for kind in [
            "mutation_delete_backup_start",
            "mutation_delete_backup_check",
            "backup_delete",
            "delete_backup",
        ] {
            let request = db
                .agent_request_create(&hangar_db::NewAgentRequest {
                    agent_id: None,
                    agent_name: "some app".to_string(),
                    kind: kind.to_string(),
                    ..Default::default()
                })
                .unwrap();
            let error = crate::agent_request_resolve(
                &state,
                request.id,
                true,
                crate::ResolveInputs {
                    cross_scope_authorized: true,
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert_eq!(error, crate::AGENT_REVIEW_DELETE_REFUSAL, "{kind}");
        }
    }
}
