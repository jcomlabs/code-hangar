//! Permanent deletes AI apps ask for (owner decision of 15 Oct 2026): an AI app may ask to
//! delete an item in a recovery folder, or a backup, that came from its projects. Nothing
//! is asked one by one: the requests wait in one list, and the person deletes the whole
//! list at once in Code Hangar, with the app's own double confirmation (the review and its
//! Windows question). A dangerous setting, off by default and turned on only behind two
//! warnings and a Windows question, lets AI apps delete permanently: each delete is then the
//! person's Windows question at once, naming what goes, as when they delete in Code Hangar.

use hangar_core::{AgentActionRequest, AutomationAgentSummary};
use hangar_db::Db;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{to_message, AppState};

/// The app actions that ask for a permanent delete.
pub(crate) const PURGE_ACTIONS: &[&str] = &[
    "mutation_final_remove_start",
    "mutation_delete_backup_start",
];

/// One permanent delete waiting in the list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiPurgeItem {
    pub request_id: i64,
    pub app_name: String,
    /// `recovery` (an item in a recovery folder) or `backup`.
    pub kind: String,
    /// The recovery-folder item or the backup.
    pub target_id: i64,
    /// Where the item came from, or the backup's folder.
    pub label: String,
    /// It's already gone (deleted some other way): the next settle closes it.
    pub gone: bool,
    pub created_at: String,
}

/// A backup in the list, with what deleting it means (checked again just before).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiPurgeBackupFacts {
    pub request_id: i64,
    pub app_name: String,
    pub facts: crate::BackupDeleteFacts,
}

/// What a delete of the list did.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiPurgeOutcome {
    pub deleted: usize,
    pub closed_requests: usize,
    pub problems: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EntryArgs {
    entry_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BackupArgs {
    backup_id: i64,
}

#[derive(Deserialize)]
struct QueuedCall {
    action: String,
    #[serde(default)]
    args: Value,
}

fn queued(request: &AgentActionRequest) -> Option<QueuedCall> {
    if request.kind != "ai_action" {
        return None;
    }
    let call: QueuedCall = serde_json::from_str(request.payload_json.as_deref()?).ok()?;
    PURGE_ACTIONS
        .contains(&call.action.as_str())
        .then_some(call)
}

/// A permanent delete an AI app asked for.
pub(crate) fn is_purge(request: &AgentActionRequest) -> bool {
    queued(request).is_some()
}

/// The recovery-folder item or backup a queued permanent delete names.
fn target(call: &QueuedCall) -> Result<(&'static str, i64), String> {
    match call.action.as_str() {
        "mutation_final_remove_start" => {
            let args: EntryArgs = crate::parse_automation_params(call.args.clone())?;
            Ok(("recovery", args.entry_id))
        }
        _ => {
            let args: BackupArgs = crate::parse_automation_params(call.args.clone())?;
            Ok(("backup", args.backup_id))
        }
    }
}

/// What became of an item a permanent delete was asked for.
enum Fate {
    /// Still there to delete; how to name it.
    Waiting(String),
    /// Deleted permanently.
    Deleted,
    /// No longer there, but not deleted (for example put back by the person).
    Gone(&'static str),
}

fn fate(db: &Db, kind: &str, id: i64) -> Result<Fate, String> {
    if kind == "recovery" {
        Ok(match crate::ai_purge_entry_state(db, id)? {
            Some((path, status)) if status == "quarantined" => Fate::Waiting(path),
            Some((_, status)) if status == "permanently_deleted" => Fate::Deleted,
            None => Fate::Deleted,
            Some(_) => {
                Fate::Gone("It was put back from the recovery folder, so it was not deleted.")
            }
        })
    } else {
        Ok(match crate::ai_purge_backup_state(db, id)? {
            Some((_, deletion)) if deletion.as_deref() == Some("deleted") => Fate::Deleted,
            Some((folder, _)) => Fate::Waiting(folder),
            None => Fate::Deleted,
        })
    }
}

/// Whether an item is still there to delete, and how to name it.
fn still_there(db: &Db, kind: &str, id: i64) -> Result<Option<String>, String> {
    Ok(match fate(db, kind, id)? {
        Fate::Waiting(label) => Some(label),
        _ => None,
    })
}

/// "Let AI apps delete permanently" is on (checked again where the delete runs, under the
/// policy lock): otherwise the request waits for the person's list.
pub(crate) fn without_asking_on(db: &Db) -> Result<(), String> {
    if db.ai_purge_without_asking_value().map_err(to_message)? {
        Ok(())
    } else {
        Err("This waits in the person's list of permanent deletes.".to_string())
    }
}

/// One request per item: an item already in the list isn't asked for again.
pub(crate) fn not_asked_already(db: &Db, action: &str, args: &Value) -> Result<(), String> {
    for request in db.agent_requests_pending().map_err(to_message)? {
        if let Some(call) = queued(&request) {
            if call.action == action && call.args == *args {
                return Err(
                    "That item is already in the person's list of permanent deletes.".to_string(),
                );
            }
        }
    }
    Ok(())
}

/// A backup an AI app may ask to delete: every file in it came from the app's projects (the
/// deepest project holding each path decides, so a nested project it wasn't given counts
/// against it).
pub(crate) fn own_backup(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    backup_id: i64,
) -> Result<(), String> {
    if still_there(db, "backup", backup_id)?.is_none() {
        return Err("That backup is already deleted.".to_string());
    }
    let sources = crate::ai_purge_backup_sources(db, backup_id).map_err(|_| {
        "Code Hangar can't read which files that backup holds, so an AI app can't delete it. The person can, in Recovery."
            .to_string()
    })?;
    if sources.is_empty() {
        return Err(
            "That backup lists no files, so an AI app can't delete it. The person can, in Recovery."
                .to_string(),
        );
    }
    for source in &sources {
        crate::ai_client_surface::own_path(state, agent, source)?;
    }
    if still_there(db, "backup", backup_id)?.is_none() {
        return Err("That backup is already deleted.".to_string());
    }
    Ok(())
}

/// A recovery-folder item that is still there to delete.
pub(crate) fn entry_still_held(db: &Db, entry_id: i64) -> Result<(), String> {
    if still_there(db, "recovery", entry_id)?.is_none() {
        return Err("That item is no longer in a recovery folder.".to_string());
    }
    Ok(())
}

/// The permanent deletes waiting for the person, oldest first.
pub fn ai_purge_queue(state: &AppState) -> Result<Vec<AiPurgeItem>, String> {
    let db = state.db()?;
    let mut items = Vec::new();
    for request in db.agent_requests_pending().map_err(to_message)? {
        let Some(call) = queued(&request) else {
            continue;
        };
        let Ok((kind, target_id)) = target(&call) else {
            continue;
        };
        let label = still_there(&db, kind, target_id)?;
        items.push(AiPurgeItem {
            request_id: request.id,
            app_name: request.agent_name.clone(),
            kind: kind.to_string(),
            target_id,
            gone: label.is_none(),
            label: label.unwrap_or_default(),
            created_at: request.created_at.clone(),
        });
    }
    items.sort_by_key(|item| item.request_id);
    Ok(items)
}

/// Close every waiting permanent delete whose item is gone (deleted by the person's list
/// delete, or some other way). Returns how many were closed.
pub fn ai_purge_settle(state: &AppState) -> Result<usize, String> {
    let db = state.db()?;
    let mut closed = 0;
    for item in ai_purge_queue(state)? {
        if !item.gone {
            continue;
        }
        let Some(request) = db.agent_request_get(item.request_id).map_err(to_message)? else {
            continue;
        };
        if let Fate::Gone(reason) = fate(&db, &item.kind, item.target_id)? {
            if db
                .agent_request_reject_with_audit(
                    request.id,
                    request.agent_id,
                    &request.agent_name,
                    &request.kind,
                    "request_stale",
                    reason,
                )
                .map_err(to_message)?
                .is_some()
            {
                closed += 1;
            }
            continue;
        }
        if !db
            .agent_request_transition(request.id, "pending", "processing")
            .map_err(to_message)?
        {
            continue;
        }
        db.agent_request_finalize_approved_with_audit(
            request.id,
            request.agent_id,
            &request.agent_name,
            &request.kind,
            Some(&json!({ "deleted": true, "kind": item.kind }).to_string()),
        )
        .map_err(to_message)?;
        closed += 1;
    }
    Ok(closed)
}

/// The backups in the list, with what deleting each one means, for Windows confirmation.
pub fn ai_purge_backup_facts(
    state: &AppState,
    request_ids: Vec<i64>,
) -> Result<Vec<AiPurgeBackupFacts>, String> {
    let queue = ai_purge_queue(state)?;
    let mut found = Vec::new();
    for request_id in request_ids {
        let item = queue
            .iter()
            .find(|item| item.request_id == request_id && item.kind == "backup" && !item.gone)
            .ok_or_else(|| {
                "A backup in the list changed or is already deleted. Look at the list again. Nothing was deleted."
                    .to_string()
            })?;
        let facts = crate::mutation_delete_backup_check(state, item.target_id)?;
        if let Some(blocker) = &facts.blocker {
            return Err(format!("{} Nothing was deleted.", blocker.message));
        }
        found.push(AiPurgeBackupFacts {
            request_id,
            app_name: item.app_name.clone(),
            facts,
        });
    }
    Ok(found)
}

/// Delete the backups the person just confirmed, each only if what it means is unchanged.
pub fn ai_purge_backups_confirmed(
    state: &AppState,
    expected: &[AiPurgeBackupFacts],
) -> Result<AiPurgeOutcome, String> {
    let current =
        ai_purge_backup_facts(state, expected.iter().map(|item| item.request_id).collect())?;
    if current != expected {
        return Err(
            "The backups changed while the question was open. Nothing was deleted. Look at the list again."
                .to_string(),
        );
    }
    let mut outcome = AiPurgeOutcome {
        deleted: 0,
        closed_requests: 0,
        problems: Vec::new(),
    };
    for item in expected {
        match delete_backup(state, &item.facts) {
            Ok(summary) if summary.complete => outcome.deleted += 1,
            Ok(summary) => outcome.problems.push(format!(
                "Deletion did not finish for the backup in {}. It remains in Recovery. {}",
                summary.folder,
                summary
                    .kept
                    .first()
                    .map_or("Review it before retrying.", |item| item.reason.as_str()),
            )),
            Err(error) => outcome.problems.push(error),
        }
    }
    outcome.closed_requests = ai_purge_settle(state)?;
    Ok(outcome)
}

fn delete_backup(
    state: &AppState,
    facts: &crate::BackupDeleteFacts,
) -> Result<crate::BackupDeleteSummary, String> {
    let token = crate::mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
    crate::mutation_delete_backup_start(
        state,
        facts.backup_id,
        facts.digest.clone(),
        facts.only_copy_files,
        token,
    )
}

/// With the setting on, after the person's Windows question: delete one backup an AI app
/// asked for.
pub(crate) fn delete_backup_now(state: &AppState, backup_id: i64) -> Result<Value, String> {
    let facts = crate::mutation_delete_backup_check(state, backup_id)?;
    if let Some(blocker) = &facts.blocker {
        return Err(format!("{} Nothing was deleted.", blocker.message));
    }
    let summary = delete_backup(state, &facts)?;
    serde_json::to_value(summary).map_err(|error| error.to_string())
}

/// What the person's Windows question names for a recovery-folder item: where it came from,
/// and how many more items must go with it.
pub(crate) fn entry_delete_summary(
    state: &AppState,
    entry_id: i64,
) -> Result<(String, usize), String> {
    let db = state.db()?;
    let path = still_there(&db, "recovery", entry_id)?
        .ok_or_else(|| "That item is no longer in a recovery folder.".to_string())?;
    let preview =
        crate::mutation_final_remove_preview(state, crate::FinalRemoveScope::AllEligible)?;
    let groups: Vec<&str> = preview
        .objects
        .iter()
        .filter(|object| object.entry_id == entry_id)
        .map(|object| object.topology_group_id.as_str())
        .collect();
    let together = preview
        .objects
        .iter()
        .filter(|object| {
            object.entry_id != entry_id && groups.contains(&object.topology_group_id.as_str())
        })
        .count();
    Ok((path, together))
}

/// With the setting on, after the person's Windows question: delete one recovery-folder item
/// an AI app asked for, with everything Code Hangar must delete together with it. Refused when
/// any of those came from a project the app wasn't given.
pub(crate) fn delete_entry_now(
    state: &AppState,
    entry_id: i64,
    owned: &dyn Fn(i64) -> Result<(), String>,
) -> Result<Value, String> {
    let preview =
        crate::mutation_final_remove_preview(state, crate::FinalRemoveScope::AllEligible)?;
    let mut groups: Vec<String> = preview
        .objects
        .iter()
        .filter(|object| object.entry_id == entry_id)
        .map(|object| object.topology_group_id.clone())
        .collect();
    groups.sort();
    groups.dedup();
    if groups.is_empty()
        || groups
            .iter()
            .any(|group| !preview.eligible_topology_group_ids.contains(group))
    {
        return Err(
            "Code Hangar can't delete that item permanently right now (Recovery says why). Nothing was deleted."
                .to_string(),
        );
    }
    for object in preview
        .objects
        .iter()
        .filter(|object| groups.contains(&object.topology_group_id))
    {
        owned(object.entry_id)?;
    }
    let token = crate::mutation_final_remove_confirm(
        state,
        preview.preview_id.clone(),
        preview.preview_digest.clone(),
        groups.clone(),
    )?
    .token;
    let started = crate::mutation_final_remove_batch_start(
        state,
        crate::FinalRemoveBatchStartRequest {
            preview_id: preview.preview_id,
            preview_digest: preview.preview_digest,
            selected_topology_group_ids: groups,
            confirmation_token: token,
        },
    )?;
    // Started, not waited for: this runs under the policy lock, and Pause must stay instant.
    // Recovery shows how it ends.
    Ok(json!({ "started": true, "jobId": started.job_id, "batchId": started.batch_id }))
}

/// "Let AI apps delete permanently" (dangerous, off by default): each permanent delete an AI
/// app asks for is the person's Windows question at once, as when they delete in Code Hangar.
pub fn ai_purge_without_asking(state: &AppState) -> Result<bool, String> {
    state
        .db()?
        .ai_purge_without_asking_value()
        .map_err(to_message)
}

/// Set it. Turning it on happens only in the window, behind two warnings and a Windows
/// question; an AI app can never reach this.
pub fn set_ai_purge_without_asking(state: &AppState, enabled: bool) -> Result<bool, String> {
    let _policy = state
        .automation_policy_gate
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
    let db = state.db()?;
    db.set_ai_purge_without_asking(enabled)
        .map_err(to_message)?;
    db.ai_purge_without_asking_value().map_err(to_message)
}
