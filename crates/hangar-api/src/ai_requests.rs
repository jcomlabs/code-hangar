//! Requests from AI apps (docs/ai-apps-reference.md).
//!
//! An AI tool (MCP or CLI) can ask Code Hangar to add a folder to the projects, back up,
//! move to the recovery folder, delete, or change its AI backup/recovery folder. Filing
//! only records the request. Adding a folder and a backup need no confirmation; a move,
//! delete or folder change waits for the person: a
//! Windows question, or the request list for a move or delete when they chose that. The running
//! desktop then does it as the person, through `agent_request_resolve` and the same
//! executors, checks and journal as the app's own buttons. Destinations always come
//! from the person's Settings, never from the request.

use std::path::Path;

use hangar_core::AgentActionRequest;
use hangar_core::AutomationAgentSummary;
use hangar_db::{AiRequestSettings, Db, NewAgentRequest};
use serde_json::{json, Value};

use crate::{
    agent_request_resolve, ensure_automation_scope, mutation_backup_start_including,
    mutation_delete_check_including, mutation_delete_confirm, mutation_delete_start,
    mutation_move_start, mutation_recovery_folder_check, mutation_token_issue, normalize_root_path,
    operation_plan_build, parse_automation_params, pin_local_user_path, require_total_control,
    resolve_agent_target_project, roots_add, scan_start, to_message, AppState, ResolveInputs,
    UnlistedInclude,
};

/// How many AI requests one app may have open at once, so it can't flood the person.
const MAX_OPEN_AI_REQUESTS: i64 = 10;

/// How long a request stayed with the AI app's own form before the desktop took it over.
/// No form is sent any more; kept for requests marked by an older build.
const ASKING_IN_AI_APP_LIMIT_MS: i64 = 5 * 60 * 1000;

/// The request kinds this module files and carries out.
pub(crate) const KINDS: [&str; 6] = [
    "ai_action",
    "ai_add_folder",
    "ai_backup",
    "ai_move",
    "ai_delete",
    "ai_setting",
];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AddFolderParams {
    path: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NodeParams {
    node_id: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeleteParams {
    node_id: i64,
    way: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingParams {
    setting: String,
    folder: String,
}

const NO_BACKUP_FOLDER: &str = "The person hasn't chosen a backup folder for AI requests yet. Ask them to choose one in Code Hangar › Settings › AI assistance, or propose one with a setting change request. Nothing was queued.";
const NO_RECOVERY_FOLDER: &str = "The person hasn't chosen a recovery folder for AI requests yet. Ask them to choose one in Code Hangar › Settings › AI assistance, or propose one with a setting change request. Nothing was queued.";

fn way_label(way: &str) -> Option<&'static str> {
    match way {
        "backup_then_delete" => Some("Back up, then delete"),
        "recycle_bin" => Some("Send to the Recycle Bin"),
        "delete_permanently" => Some("Delete permanently, no backup"),
        _ => None,
    }
}

fn setting_label(setting: &str) -> Option<&'static str> {
    match setting {
        "backup_folder" => Some("backup folder for AI requests"),
        "recovery_folder" => Some("recovery folder for AI requests"),
        _ => None,
    }
}

/// How the person will confirm a request of this kind, as the AI tool is told.
fn confirmation_for(kind: &str, settings: &AiRequestSettings) -> &'static str {
    match kind {
        "ai_add_folder" | "ai_backup" => "none",
        "ai_move" | "ai_delete" if settings.move_delete_in_list => "request_list",
        _ => "windows_question",
    }
}

/// File one request. Only records it; the person confirms and the desktop carries it out.
pub(crate) fn file_request(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    method: &hangar_agent::AgentMethod,
    params: Value,
) -> Result<Value, String> {
    require_total_control(db)?;
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    let (kind, target_id, project_id, payload, detail) = match method {
        hangar_agent::AgentMethod::RequestAddFolder => {
            ensure_automation_scope(agent, "read_structure")?;
            let params: AddFolderParams = parse_automation_params(params)?;
            let path = normalize_root_path(params.path)?;
            hangar_fs::validate_local_scan_root(Path::new(&path)).map_err(|_| {
                "That folder isn't a plain local folder on this PC (it may be missing, a link or online-only). Nothing was queued.".to_string()
            })?;
            let path = check_new_folder(state, db, &path, "Nothing was queued.")?;
            let detail = format!("Add {path} to your projects and scan it");
            ("ai_add_folder", None, None, json!({ "path": path }), detail)
        }
        hangar_agent::AgentMethod::RequestBackupFiles
        | hangar_agent::AgentMethod::RequestMoveToRecovery => {
            ensure_automation_scope(agent, "build_plan")?;
            ensure_automation_scope(agent, "execute_plan")?;
            let params: NodeParams = parse_automation_params(params)?;
            let project_id = resolve_agent_target_project(state, agent, db, params.node_id)?;
            let path = crate::node_full_path(state, params.node_id)?;
            if settings.backup_folder.is_none() {
                return Err(NO_BACKUP_FOLDER.to_string());
            }
            if matches!(method, hangar_agent::AgentMethod::RequestBackupFiles) {
                let detail = format!("Back up {path}");
                (
                    "ai_backup",
                    Some(params.node_id),
                    Some(project_id),
                    json!({}),
                    detail,
                )
            } else {
                if settings.recovery_folder.is_none() {
                    return Err(NO_RECOVERY_FOLDER.to_string());
                }
                let detail = format!("Back up, then move {path} to the recovery folder");
                (
                    "ai_move",
                    Some(params.node_id),
                    Some(project_id),
                    json!({}),
                    detail,
                )
            }
        }
        hangar_agent::AgentMethod::RequestDeleteFiles => {
            ensure_automation_scope(agent, "build_plan")?;
            ensure_automation_scope(agent, "execute_plan")?;
            let params: DeleteParams = parse_automation_params(params)?;
            let label = way_label(&params.way).ok_or_else(|| {
                "Choose a way to delete: backup_then_delete, recycle_bin or delete_permanently. Nothing was queued.".to_string()
            })?;
            let project_id = resolve_agent_target_project(state, agent, db, params.node_id)?;
            let path = crate::node_full_path(state, params.node_id)?;
            if params.way == "backup_then_delete" && settings.backup_folder.is_none() {
                return Err(NO_BACKUP_FOLDER.to_string());
            }
            let detail = format!("{label}: {path}");
            (
                "ai_delete",
                Some(params.node_id),
                Some(project_id),
                json!({ "way": params.way }),
                detail,
            )
        }
        hangar_agent::AgentMethod::RequestSettingChange => {
            ensure_automation_scope(agent, "read_structure")?;
            let params: SettingParams = parse_automation_params(params)?;
            let label = setting_label(&params.setting).ok_or_else(|| {
                "A request can only propose a new backup_folder or recovery_folder. Your own permissions and the pause switch stay with the person. Nothing was queued.".to_string()
            })?;
            let folder = checked_folder(db, &params.setting, &params.folder)
                .map_err(|error| error.replace("Nothing was changed.", "Nothing was queued."))?;
            let detail = format!("Change the {label} to {folder}");
            (
                "ai_setting",
                None,
                None,
                json!({ "setting": params.setting, "folder": folder }),
                detail,
            )
        }
        _ => return Err("That isn't a request this module files.".to_string()),
    };
    let request = db
        .automation_agent_request_create(
            &NewAgentRequest {
                agent_id: Some(agent.id),
                agent_name: agent.name.clone(),
                kind: kind.to_string(),
                target_kind: target_id.map(|_| "node".to_string()),
                target_id,
                project_id,
                payload_json: Some(payload.to_string()),
                detail: Some(detail.clone()),
                open_ai_request_limit: Some(MAX_OPEN_AI_REQUESTS),
                ..Default::default()
            },
            expected_authority_epoch,
        )
        .map_err(to_message)?;
    Ok(json!({
        "status": "queued",
        "requestId": request.id,
        "kind": kind,
        "summary": detail,
        "confirmation": confirmation_for(kind, &settings),
        "message": if confirmation_for(kind, &settings) == "none" {
            "Sent to Code Hangar, which does it now; it must be open on this PC. Follow it with list_my_requests."
        } else {
            "Sent to Code Hangar. Nothing has changed yet: the person confirms it first, and Code Hangar does it. Follow it with list_my_requests."
        },
    }))
}

/// Record that the person accepted this request in the AI app's own form (MCP
/// elicitation). Only the MCP process calls this, with the answer to its own request; an
/// AI tool can't reach it. Only adding a folder and a backup may be confirmed this way.
pub fn confirm_request_in_ai_app(
    state: &AppState,
    agent_id: i64,
    request_id: i64,
) -> Result<bool, String> {
    state
        .db()?
        .agent_request_confirm_in_ai_app(request_id, agent_id)
        .map_err(to_message)
}

/// The app whose token this is, for the MCP process (which holds its own token).
fn agent_for_token(state: &AppState, token: &str) -> Result<AutomationAgentSummary, String> {
    state
        .db()?
        .automation_authenticate(&crate::automation_token_hash(token))
        .map_err(to_message)?
        .ok_or_else(|| "This AI app no longer has access.".to_string())
}

/// What the AI app's form answered about one of its own requests (MCP elicitation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiAppAnswer {
    /// The form is about to open: the desktop leaves this request to it for a while.
    Asking,
    /// The person accepted: add the folder or make the backup without a Windows question.
    Accepted,
    /// The person said no: nothing happens.
    Declined,
    /// The form couldn't ask (error, no answer): the desktop asks with a Windows question.
    NotAsked,
}

/// Called only by the MCP process, which holds its own token and asked its own client
/// (an AI tool can't reach this: it is no agent method). Returns whether the request was
/// one this form may answer.
pub fn ai_app_answer(
    state: &AppState,
    token: &str,
    request_id: i64,
    answer: AiAppAnswer,
) -> Result<bool, String> {
    let agent = agent_for_token(state, token)?;
    let db = state.db()?;
    match answer {
        AiAppAnswer::Asking => db
            .agent_request_asking_in_ai_app(
                request_id,
                agent.id,
                Some(chrono::Utc::now().timestamp_millis()),
            )
            .map_err(to_message),
        AiAppAnswer::NotAsked => db
            .agent_request_asking_in_ai_app(request_id, agent.id, None)
            .map_err(to_message),
        AiAppAnswer::Accepted => db
            .agent_request_confirm_in_ai_app(request_id, agent.id)
            .map_err(to_message),
        AiAppAnswer::Declined => {
            let Some(request) = db.agent_request_get(request_id).map_err(to_message)? else {
                return Ok(false);
            };
            if request.agent_id != Some(agent.id)
                || request.status != "pending"
                || !matches!(request.kind.as_str(), "ai_add_folder" | "ai_backup")
            {
                return Ok(false);
            }
            Ok(db
                .agent_request_reject_with_audit(
                    request_id,
                    request.agent_id,
                    &request.agent_name,
                    &request.kind,
                    "request_rejected",
                    "The person said no in the AI app.",
                )
                .map_err(to_message)?
                .is_some())
        }
    }
}

/// Where a request is now, for the MCP process waiting on its own request: the status
/// and the outcome Code Hangar recorded.
pub fn ai_request_outcome(state: &AppState, token: &str, request_id: i64) -> Result<Value, String> {
    let agent = agent_for_token(state, token)?;
    let request = state
        .db()?
        .agent_request_get(request_id)
        .map_err(to_message)?
        .filter(|request| request.agent_id == Some(agent.id))
        .ok_or_else(|| "That request isn't one of this app's.".to_string())?;
    let result = request
        .result_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    Ok(json!({
        "requestId": request.id,
        "status": request.status,
        "result": result,
    }))
}

/// The person's AI request settings, for Code Hangar's Settings.
pub fn ai_request_settings(state: &AppState) -> Result<AiRequestSettings, String> {
    state.db()?.ai_request_settings_value().map_err(to_message)
}

/// Comparable form of a Windows path: backslashes, no trailing one, lower case.
pub(crate) fn path_key(path: &str) -> String {
    real_path(path)
        .unwrap_or_else(|| path.to_string())
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// `path` is `root` or inside it.
pub(crate) fn same_or_inside(path: &str, root: &str) -> bool {
    let (path, root) = (path_key(path), path_key(root));
    path == root
        || (path.len() > root.len()
            && path.starts_with(&root)
            && path.as_bytes()[root.len()] == b'\\')
}

/// One of the two is the other or holds it.
fn overlaps(a: &str, b: &str) -> bool {
    same_or_inside(a, b) || same_or_inside(b, a)
}

/// One spelling for one folder, by Windows' own path rules, worked out from the text
/// alone: it never opens the disk, so a folder swapped for a link to a network share is
/// never contacted here. `/` becomes `\`; doubled separators, `.` and `..` are resolved;
/// trailing dots and spaces are dropped from each name, as Windows does. `None` for a
/// network or device path, a relative path, or a short 8.3 name (`SECRET~1`), which only
/// the disk could expand: the full name must be used. Comparing these, never raw
/// spellings, is what keeps two names for one folder from passing as two folders.
pub(crate) fn real_path(path: &str) -> Option<String> {
    let text = path.replace('/', "\\");
    let bytes = text.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return None;
    }
    let mut names: Vec<String> = Vec::new();
    for name in text[3..].split('\\') {
        match name {
            "" | "." => continue,
            ".." => {
                names.pop();
                continue;
            }
            _ => {}
        }
        let name = name.trim_end_matches(['.', ' ']);
        if name.is_empty() {
            return None;
        }
        let short = name.char_indices().any(|(at, ch)| {
            ch == '~' && name[at + 1..].starts_with(|next: char| next.is_ascii_digit())
        });
        if short || name.contains([':', '*', '?', '"', '<', '>', '|']) {
            return None;
        }
        names.push(name.to_string());
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    Some(format!("{drive}:\\{}", names.join("\\")))
}

/// A stored folder in the same one spelling, or as stored when that can't be worked out.
fn root_real_path(stored: &str) -> String {
    real_path(stored).unwrap_or_else(|| stored.to_string())
}

/// Folders too broad to be one project: the drive root, the user folder and its
/// Desktop, Documents, Downloads and OneDrive, Windows' own top folders and AppData.
fn too_broad(real: &str) -> bool {
    let path = Path::new(real);
    if hangar_discovery::is_known_broad_container_path(path) {
        return true;
    }
    let key = path_key(real);
    let parts: Vec<&str> = key.split('\\').collect();
    if parts.len() <= 2
        && parts
            .get(1)
            .is_some_and(|name| matches!(*name, "" | "users"))
    {
        return true;
    }
    is_system_folder(&key)
}

/// Windows' own folders and everything in them: Windows, Program Files, ProgramData and a
/// user's AppData (programs' settings, caches and sign-ins). Never a project an AI app adds,
/// searches or looks at. `key` is a [`path_key`].
pub(crate) fn is_system_folder(key: &str) -> bool {
    is_system_folder_with_temp(key, temp_key())
}

/// This user's temporary folder as a [`path_key`], in its long form: Windows often hands it
/// out with a short 8.3 name (`C:\Users\SAMPLE~1\AppData\Local\Temp`), which no full path an
/// app sends would ever start with, so the exception below would never apply.
fn temp_key() -> &'static str {
    static TEMP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEMP.get_or_init(|| {
        let temp = std::env::temp_dir();
        long_form(&temp)
            .map(|long| path_key(&long))
            .unwrap_or_else(|| path_key(&temp.to_string_lossy()))
    })
}

/// An existing path as Windows resolves it, in [`real_path`] form: links, junctions and short
/// names followed. `None` when it can't be read or leads off this PC's drives.
#[cfg(windows)]
fn long_form(path: &Path) -> Option<String> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let text = canonical.to_string_lossy();
    real_path(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

#[cfg(not(windows))]
fn long_form(_path: &Path) -> Option<String> {
    None
}

/// `real` (in [`real_path`] form) as Windows resolves it on disk: its deepest part that
/// exists, with every junction, link and short name on the way followed, then the rest as
/// written. Checks by place run on this too, so a plain-looking folder that is a link into a
/// refused one (a Startup folder, AppData, a key folder) is refused like that folder. A
/// path whose existing part leads off this PC's drives (a network share) is refused; one with
/// nothing of it on disk is returned as written.
pub(crate) fn resolved_path(real: &str) -> Result<String, String> {
    let mut existing = std::path::PathBuf::from(real);
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if existing.exists() {
            let Some(long) = long_form(&existing) else {
                if cfg!(windows) {
                    return Err(
                        "Code Hangar can't tell where that path leads on this PC (it may lead to another computer)."
                            .to_string(),
                    );
                }
                return Ok(real.to_string());
            };
            let mut full = std::path::PathBuf::from(long);
            for part in rest.iter().rev() {
                full.push(part);
            }
            return real_path(&full.to_string_lossy()).ok_or_else(|| {
                "Code Hangar can't tell where that path leads on this PC.".to_string()
            });
        }
        let Some(name) = existing.file_name().map(std::ffi::OsStr::to_os_string) else {
            return Ok(real.to_string());
        };
        rest.push(name);
        if !existing.pop() {
            return Ok(real.to_string());
        }
    }
}

fn is_system_folder_with_temp(key: &str, temp: &str) -> bool {
    let parts: Vec<&str> = key.split('\\').collect();
    if parts.get(1).is_some_and(|name| {
        matches!(
            *name,
            "windows" | "program files" | "program files (x86)" | "programdata"
        )
    }) {
        return true;
    }
    let under = |folder: String| {
        let folder = path_key(&folder);
        !folder.is_empty() && (key == folder || key.starts_with(&format!("{folder}\\")))
    };
    // The one exception inside AppData: a folder inside this user's temporary folder (not the
    // temporary folder itself), where programs and tests unpack throwaway work. It holds no
    // program settings or sign-ins.
    if !temp.is_empty() && key.starts_with(&format!("{temp}\\")) {
        return false;
    }
    // C:\Users\user\AppData and below, for any user.
    if parts.get(1) == Some(&"users") && parts.get(3) == Some(&"appdata") {
        return true;
    }
    [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
    ]
    .iter()
    .filter_map(|name| std::env::var(name).ok())
    .any(under)
        || std::env::var("USERPROFILE").is_ok_and(|home| under(format!("{home}\\AppData")))
}

/// A folder an AI app asks to add, in its real form. It must not be too broad to be one
/// project, and it must not be, sit inside or hold a folder already in Code Hangar or a
/// folder for AI requests: adding it would hand the app a project the person kept from it,
/// turn a paused one back on or show it its own backups. Only the person gives access to a
/// project that is already there.
fn check_new_folder(
    state: &AppState,
    db: &Db,
    path: &str,
    unchanged: &str,
) -> Result<String, String> {
    let path = real_path(path).ok_or_else(|| {
        format!("Use the folder's full path on a drive of this PC, with its full names (not a short name like SECRET~1). {unchanged}")
    })?;
    let path = path.as_str();
    if too_broad(path) {
        return Err(format!(
            "That folder is too broad to be one project, or one of Windows' own (a drive, the user folder, Desktop, Documents, Downloads, OneDrive, Windows, Program Files, ProgramData or AppData). Ask for the project's own folder. {unchanged}"
        ));
    }
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    for folder in [settings.backup_folder, settings.recovery_folder]
        .into_iter()
        .flatten()
    {
        if overlaps(&root_real_path(&folder), path) {
            return Err(format!(
                "That folder is, or holds, the person's backup or recovery folder for AI requests. {unchanged}"
            ));
        }
    }
    // Code Hangar's own data folder (its database, app-removal copies of other apps'
    // settings, old copies): never a project of an app's.
    let own = state
        .db_path()
        .parent()
        .filter(|data| !data.as_os_str().is_empty())
        .map(|data| data.to_string_lossy().into_owned())
        .into_iter()
        .chain(state.own_data_folders());
    for data in own {
        if overlaps(&root_real_path(&data), path) {
            return Err(format!(
                "That folder holds, or is inside, Code Hangar's own data. Only the person can add it. {unchanged}"
            ));
        }
    }
    // The person's backups, files moved to a recovery folder and kept notes of removed
    // projects: an app would see data it was never given.
    for held in crate::folders_holding_person_data(db)? {
        if overlaps(&root_real_path(&held), path) {
            return Err(format!(
                "That folder holds, or is inside, Code Hangar's backups, files moved to a recovery folder or a removed project's notes. Only the person can add it. {unchanged}"
            ));
        }
    }
    for root in db.roots_list().map_err(to_message)? {
        if crate::same_local_path(&root.path, path) || overlaps(&root_real_path(&root.path), path) {
            return Err(format!(
                "That folder is already in Code Hangar, or inside or around a folder that is. Only the person can give you access to it, in Code Hangar. {unchanged}"
            ));
        }
    }
    // Everything discovery never adds without the person's Windows answer (sign-in keys and
    // tokens: .ssh, .aws, .gnupg, .azure, .kube, .docker; and, again, Code Hangar's own data,
    // backups and recovery folders): an AI app never adds, searches or looks at it.
    if crate::discovered_folder_needs_question(state, path) {
        return Err(format!(
            "That folder is, holds or sits inside a folder of sign-in keys or tokens (.ssh, .aws, .gnupg, .azure, .kube, .docker) or Code Hangar's own data. Only the person can add it. {unchanged}"
        ));
    }
    Ok(path.to_string())
}

/// A file or folder outside the projects (the Viewer's "loose" files) an AI app names, in its
/// real form, checked by its written path and again as Windows resolves it (junctions, links
/// and short names followed). Refused: a path in or around a folder in Code Hangar (a project's
/// files go through the project actions, which keep an app to its projects), Code Hangar's own
/// data, the person's backups, recovery folders and kept notes, the AI request folders,
/// credential folders (`.ssh`, `.aws`, `.gnupg`, `.azure`, `.kube`, `.docker`) and the
/// strongest zones, and Windows' own folders (Windows, Program Files, ProgramData, AppData;
/// a folder inside the temporary folder is the one exception).
pub(crate) fn check_loose_path(state: &AppState, db: &Db, path: &str) -> Result<String, String> {
    const UNCHANGED: &str = "Nothing was read or changed.";
    let written = real_path(path).ok_or_else(|| {
        format!("Use the full path on a drive of this PC, with its full names (not a short name like SECRET~1). {UNCHANGED}")
    })?;
    let resolved = resolved_path(&written).map_err(|why| format!("{why} {UNCHANGED}"))?;
    for place in [&written, &resolved] {
        let key = path_key(place);
        if key.split('\\').count() < 2 || key.ends_with(':') {
            return Err(format!(
                "Name a file or folder, not a whole drive. {UNCHANGED}"
            ));
        }
        if is_system_folder(&key) {
            return Err(format!(
                "That is in Windows' own folders (Windows, Program Files, ProgramData or AppData), which AI apps don't use. {UNCHANGED}"
            ));
        }
        if hangar_protect::is_strong_protected_path(&hangar_core::normalize_path(place))
            || crate::discovered_folder_needs_question(state, place)
        {
            return Err(format!(
                "That is in, or holds, a folder of sign-in keys or tokens, Code Hangar's own data, or its backups, recovery folders or kept notes. Only the person opens it, in Code Hangar. {UNCHANGED}"
            ));
        }
        let settings = db.ai_request_settings_value().map_err(to_message)?;
        let held = [settings.backup_folder, settings.recovery_folder]
            .into_iter()
            .flatten()
            .chain(crate::folders_holding_person_data(db)?);
        for folder in held {
            if overlaps(&root_real_path(&folder), place) {
                return Err(format!(
                    "That is in, or holds, Code Hangar's backups, recovery folders or kept notes. Only the person opens it, in Code Hangar. {UNCHANGED}"
                ));
            }
        }
        for root in db.roots_list().map_err(to_message)? {
            if crate::same_local_path(&root.path, place)
                || overlaps(&root_real_path(&root.path), place)
            {
                return Err(format!(
                    "That is in, or holds, a folder in Code Hangar. Use the project actions for a project's files (an app sees only the projects it was given). {UNCHANGED}"
                ));
            }
        }
    }
    Ok(written)
}

/// A folder for AI-requested backups or moves, chosen by the person or proposed by an AI
/// app: an existing plain folder on this PC, outside every project in Code Hangar (so an
/// app can't read or delete what it moved there) and apart from the other AI folder.
fn checked_folder(db: &Db, setting: &str, folder: &str) -> Result<String, String> {
    let folder = normalize_root_path(folder.to_string())?;
    let pinned = pin_local_user_path(&folder)?;
    if !pinned.is_directory() {
        return Err("That folder isn't there. Nothing was changed.".to_string());
    }
    let folder = real_path(&folder).ok_or_else(|| {
        "Use the folder's full path on a drive of this PC, with its full names (not a short name like SECRET~1). Nothing was changed.".to_string()
    })?;
    if db
        .roots_list()
        .map_err(to_message)?
        .iter()
        .any(|root| overlaps(&root_real_path(&root.path), &folder))
    {
        return Err("That folder is inside or around one of the projects in Code Hangar. Choose a folder outside your projects. Nothing was changed.".to_string());
    }
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    let other = match setting {
        "backup_folder" => settings.recovery_folder,
        _ => settings.backup_folder,
    };
    if other.is_some_and(|other| overlaps(&root_real_path(&other), &folder)) {
        return Err("The backup folder and the recovery folder for AI requests must be separate folders, neither inside the other. Nothing was changed.".to_string());
    }
    Ok(folder)
}

/// The Windows question for a folder the person picked in Settings: the current and the
/// new folder. Checks the folder first, so a bad pick never reaches the question.
pub fn ai_request_folder_question(
    state: &AppState,
    setting: &str,
    folder: &str,
) -> Result<(String, String), String> {
    let label = setting_label(setting).ok_or_else(|| {
        "Code Hangar doesn't know that folder setting. Use backup_folder or recovery_folder."
            .to_string()
    })?;
    let new = checked_folder(&state.db()?, setting, folder)?;
    let settings = ai_request_settings(state)?;
    let now = match setting {
        "backup_folder" => settings.backup_folder,
        _ => settings.recovery_folder,
    }
    .unwrap_or_else(|| "not set".to_string());
    Ok((
        format!("Code Hangar: change the {label}?"),
        format!(
            "Change the {label}?\n\nNow: {}\nNew: {}\n\nAI apps are told this folder. Yes changes it. No keeps it as it is.",
            question_safe(&now),
            question_safe(&new)
        ),
    ))
}

/// Set a folder the person picked and confirmed in Windows. Checks it again.
pub fn set_ai_request_folder(
    state: &AppState,
    setting: &str,
    folder: &str,
) -> Result<AiRequestSettings, String> {
    let _policy_guard = state
        .automation_policy_gate
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
    set_ai_request_folder_holding_policy_lock(state, setting, folder)
}

/// The same, for a caller that already holds `automation_policy_gate` (an AI tool's
/// action runs under it): taking it again here would wait for itself forever.
pub(crate) fn set_ai_request_folder_holding_policy_lock(
    state: &AppState,
    setting: &str,
    folder: &str,
) -> Result<AiRequestSettings, String> {
    if setting_label(setting).is_none() {
        return Err(
            "Code Hangar doesn't know that folder setting. Use backup_folder or recovery_folder."
                .to_string(),
        );
    }
    let db = state.db()?;
    let folder = checked_folder(&db, setting, folder)?;
    match setting {
        "backup_folder" => db.set_ai_backup_folder(Some(&folder)),
        "recovery_folder" => db.set_ai_recovery_folder(Some(&folder)),
        _ => return Err("Code Hangar doesn't know that folder setting.".to_string()),
    }
    .map_err(to_message)?;
    ai_request_settings(state)
}

/// How the person confirms an AI move or delete: true keeps it in the request list,
/// false asks with a Windows question.
pub fn set_ai_move_delete_in_list(
    state: &AppState,
    in_list: bool,
) -> Result<AiRequestSettings, String> {
    let _policy_guard = state
        .automation_policy_gate
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
    set_ai_move_delete_in_list_holding_policy_lock(state, in_list)
}

/// The same, for a caller that already holds `automation_policy_gate`.
pub(crate) fn set_ai_move_delete_in_list_holding_policy_lock(
    state: &AppState,
    in_list: bool,
) -> Result<AiRequestSettings, String> {
    state
        .db()?
        .set_ai_move_delete_in_list(in_list)
        .map_err(to_message)?;
    ai_request_settings(state)
}

/// The person's AI request settings, as an AI tool may read them. It can't change them;
/// it can only propose a new backup or recovery folder.
pub(crate) fn settings_value(db: &Db) -> Result<Value, String> {
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    let move_delete = if settings.move_delete_in_list {
        "request_list"
    } else {
        "windows_question"
    };
    Ok(json!({
        "backupFolder": settings.backup_folder,
        "recoveryFolder": settings.recovery_folder,
        "moveAndDeleteConfirmation": move_delete,
        "addFolderAndBackupConfirmation": "none: they move and delete nothing",
        "note": "You can change these with call_app_action (set_ai_request_folder, set_ai_move_delete_in_list), or propose a folder for the person to confirm with request_setting_change. The person sees and can change them in Code Hangar > Settings > AI assistance.",
    }))
}

fn payload(request: &AgentActionRequest) -> Value {
    request
        .payload_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null)
}

fn payload_text(request: &AgentActionRequest, key: &str) -> Result<String, String> {
    payload(request)
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("This request is missing its {key}."))
}

fn target_node(request: &AgentActionRequest) -> Result<i64, String> {
    request
        .target_id
        .ok_or_else(|| "This request has no target.".to_string())
}

fn settings_folder(folder: Option<String>, missing: &str) -> Result<String, String> {
    folder.ok_or_else(|| missing.replace("Nothing was queued.", "Nothing was changed."))
}

/// A new folder inside the person's backup folder for AI requests, one per backup:
/// "<name> backup <date> <time>". A backup never overwrites, so writing every backup
/// straight into the chosen folder would refuse the second one.
fn fresh_backup_folder(backup_folder: &str, target_name: &str) -> Result<String, String> {
    let name: String = target_name
        .chars()
        .map(|character| {
            if character.is_control() || r#"<>:"/\|?*"#.contains(character) {
                '_'
            } else {
                character
            }
        })
        .take(60)
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    let name = if name.is_empty() { "files" } else { name };
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S");
    let base = Path::new(backup_folder).join(format!("{name} backup {stamp}"));
    for attempt in 1..=50 {
        let candidate = if attempt == 1 {
            base.clone()
        } else {
            std::path::PathBuf::from(format!("{} ({attempt})", base.to_string_lossy()))
        };
        match std::fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(candidate.to_string_lossy().to_string())
            }
            Err(error) => {
                return Err(format!(
                    "Code Hangar can't check the backup folder for AI requests ({error}). Nothing was changed."
                ))
            }
            Ok(_) => continue,
        }
    }
    Err("The backup folder for AI requests already has too many backups from this second. Nothing was changed.".to_string())
}

/// Carry out an approved request as the person. Called by `agent_request_resolve` after
/// its re-authorisation and claim; returns the outcome recorded on the request.
pub(crate) fn execute(
    state: &AppState,
    db: &Db,
    request: &AgentActionRequest,
) -> Result<Option<String>, String> {
    // Nothing more is carried out once Code Hangar is quitting or restarting.
    crate::ai_client_surface::desktop_must_be_running(state)?;
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    // A folder, backup, move, delete or folder setting an AI app asked for, carried out while
    // the window is hidden or minimized: a Windows notice says so (names only), unless the
    // person turned that off. An "ai_action" is announced by the action table's own words as
    // it runs.
    if let Some(agent_id) = request.agent_id.filter(|_| request.kind != "ai_action") {
        let path = payload_text(request, "path").ok();
        crate::ai_app_activity::notice_request_started(
            state,
            db,
            agent_id,
            &request.agent_name,
            &request.kind,
            request.target_id,
            path.as_deref(),
        );
    }
    match request.kind.as_str() {
        "ai_add_folder" => {
            let path = payload_text(request, "path")?;
            Ok(Some(
                add_folder_now(state, db, request.agent_id, &path)?.to_string(),
            ))
        }
        "ai_backup" => Ok(Some(
            backup_now(state, db, target_node(request)?)?.to_string(),
        )),
        "ai_action" => crate::ai_client_surface::execute_queued(state, db, request),
        "ai_move" => {
            let backup_folder = settings_folder(settings.backup_folder, NO_BACKUP_FOLDER)?;
            let recovery = settings_folder(settings.recovery_folder, NO_RECOVERY_FOLDER)?;
            let plan = operation_plan_build(
                state,
                target_node(request)?,
                "Move to the recovery folder (an AI app asked)".to_string(),
                None,
            )?;
            mutation_recovery_folder_check(state, plan.clone(), recovery.clone())?;
            let backup_folder = fresh_backup_folder(&backup_folder, &plan.target.display_name)?;
            let token = mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
            let backup = mutation_backup_start_including(
                state,
                plan.clone(),
                backup_folder,
                "standard".to_string(),
                None,
                false,
                token,
                None,
                UnlistedInclude::default(),
            )?;
            let token = mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
            let moved = mutation_move_start(state, plan, recovery, backup.backup_id, false, token)?;
            Ok(Some(
                json!({ "backupId": backup.backup_id, "operationId": moved.operation_id })
                    .to_string(),
            ))
        }
        "ai_delete" => {
            let way = payload_text(request, "way")?;
            let plan = operation_plan_build(
                state,
                target_node(request)?,
                "Delete (an AI app asked)".to_string(),
                None,
            )?;
            let (mode, backup_id, acknowledged) = match way.as_str() {
                "recycle_bin" => ("recycleBin", None, false),
                // The Windows question the delete shows names what can't be undone; the
                // person's Yes there is the acknowledgement.
                "delete_permanently" => ("noBackup", None, true),
                "backup_then_delete" => {
                    let destination = settings_folder(settings.backup_folder, NO_BACKUP_FOLDER)?;
                    let destination = fresh_backup_folder(&destination, &plan.target.display_name)?;
                    let token =
                        mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
                    let backup = mutation_backup_start_including(
                        state,
                        plan.clone(),
                        destination,
                        "standard".to_string(),
                        None,
                        false,
                        token,
                        Some("delete".to_string()),
                        UnlistedInclude::default(),
                    )?;
                    ("backupThenDelete", Some(backup.backup_id), false)
                }
                _ => return Err("This request names an unknown way to delete.".to_string()),
            };
            let check = mutation_delete_check_including(
                state,
                plan,
                mode.to_string(),
                backup_id,
                false,
                UnlistedInclude::default(),
            )?;
            if let Some(blocker) = check.blocker {
                return Err(format!(
                    "{} Open Review & clean in Code Hangar to decide.",
                    blocker.message
                ));
            }
            let preview_id = check
                .preview_id
                .ok_or_else(|| "The cleanup check gave no list to delete.".to_string())?;
            let digest = check
                .digest
                .ok_or_else(|| "The cleanup check gave no list to delete.".to_string())?;
            // Shows the delete's own Windows question with the exact list.
            let grant = mutation_delete_confirm(
                state,
                preview_id.clone(),
                digest.clone(),
                mode.to_string(),
                check.ready.files,
                acknowledged,
            )?;
            let summary =
                mutation_delete_start(state, grant.grant, preview_id, digest, mode.to_string())?;
            Ok(Some(
                json!({ "operationId": summary.operation_id, "doneFiles": summary.done_files })
                    .to_string(),
            ))
        }
        "ai_setting" => {
            let setting = payload_text(request, "setting")?;
            let folder = checked_folder(db, &setting, &payload_text(request, "folder")?)?;
            match setting.as_str() {
                "backup_folder" => db.set_ai_backup_folder(Some(&folder)),
                "recovery_folder" => db.set_ai_recovery_folder(Some(&folder)),
                _ => return Err("That setting can't be changed by a request.".to_string()),
            }
            .map_err(to_message)?;
            Ok(Some(
                json!({ "setting": setting, "folder": folder }).to_string(),
            ))
        }
        other => Err(format!(
            "Code Hangar doesn't know this kind of request ({other})."
        )),
    }
}

/// The checks a folder to add gets before anything happens: a plain local folder, not too
/// broad, and not overlapping anything already in Code Hangar.
pub(crate) fn check_folder_to_add(state: &AppState, db: &Db, path: &str) -> Result<(), String> {
    let path = normalize_root_path(path.to_string())?;
    hangar_fs::validate_local_scan_root(Path::new(&path)).map_err(|_| {
        "That folder isn't a plain local folder on this PC (it may be missing, a link or online-only). Nothing was queued.".to_string()
    })?;
    check_new_folder(state, db, &path, "Nothing was queued.").map(|_| ())
}

/// Add a folder to the projects, scan it and give the asking app access to it. The
/// folder is checked again here: the projects may have changed since it was asked for.
pub(crate) fn add_folder_now(
    state: &AppState,
    db: &Db,
    agent_id: Option<i64>,
    path: &str,
) -> Result<Value, String> {
    let path = normalize_root_path(path.to_string())?;
    hangar_fs::validate_local_scan_root(Path::new(&path)).map_err(|_| {
        "That folder isn't a plain local folder on this PC (it may be missing, a link or online-only). Nothing was changed.".to_string()
    })?;
    let path = check_new_folder(state, db, &path, "Nothing was changed.")?;
    let root = roots_add(state, path)?;
    let job = scan_start(state, Some(vec![root.id]), None)?;
    let project_id = db
        .project_id_for_root_path(&root.path)
        .map_err(to_message)?
        .ok_or_else(|| "The folder was added, but its project wasn't found.".to_string())?;
    if let Some(agent_id) = agent_id {
        db.automation_agent_grant_project(agent_id, project_id)
            .map_err(to_message)?;
    }
    Ok(json!({ "projectId": project_id, "scanJob": job }))
}

/// Copy a project's or folder's files into the person's backup folder for AI requests.
/// Private files are never copied.
pub(crate) fn backup_now(state: &AppState, db: &Db, node_id: i64) -> Result<Value, String> {
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    let destination = settings_folder(settings.backup_folder, NO_BACKUP_FOLDER)?;
    let plan = operation_plan_build(
        state,
        node_id,
        "Back up (an AI app asked)".to_string(),
        None,
    )?;
    let destination = fresh_backup_folder(&destination, &plan.target.display_name)?;
    let token = mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
    let backup = mutation_backup_start_including(
        state,
        plan,
        destination,
        "standard".to_string(),
        None,
        false,
        token,
        None,
        UnlistedInclude::default(),
    )?;
    Ok(json!({ "backupId": backup.backup_id }))
}

/// One Windows question the desktop shows for a request before carrying it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiRequestQuestion {
    pub request_id: i64,
    pub title: String,
    pub message: String,
}

/// Keep line breaks and direction controls in names and paths from changing the
/// meaning or layout of the Windows question.
/// Text safe to put in a Windows question.
pub(crate) fn question_text(value: &str) -> String {
    question_safe(value)
}

fn question_safe(value: &str) -> String {
    hangar_core::question_text::question_safe_text(value)
}

fn size_words(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// The question for a request that needs one, or `None` when it doesn't: a folder or a
/// backup the person already accepted in the AI app, and a delete (whose own Windows
/// question, with the exact list, is the confirmation).
pub(crate) fn question_for(
    state: &AppState,
    request: &AgentActionRequest,
    _confirmed_in_ai_app: bool,
    settings: &AiRequestSettings,
) -> Result<Option<AiRequestQuestion>, String> {
    let app = question_safe(&request.agent_name);
    let not_set = "not chosen yet".to_string();
    let files_line = |node_id: i64, label: &str| -> Result<String, String> {
        let plan = operation_plan_build(state, node_id, label.to_string(), None)?;
        Ok(format!(
            "Files: {} ({})",
            plan.mutation_scope.file_count,
            size_words(plan.mutation_scope.file_bytes)
        ))
    };
    let (title, message) = match request.kind.as_str() {
        // Adding a folder and a backup need no question:
        // they move and delete nothing. They fall through to `None` below.
        "ai_move" if !settings.move_delete_in_list => {
            let node = target_node(request)?;
            let path = question_safe(&crate::node_full_path(state, node)?);
            let backup = question_safe(settings.backup_folder.as_ref().unwrap_or(&not_set));
            let into = question_safe(settings.recovery_folder.as_ref().unwrap_or(&not_set));
            let files = files_line(node, "Move to the recovery folder (an AI app asked)")?;
            (
                "Code Hangar: move files an AI app asked for?",
                format!("{app} asks to move these files to your recovery folder:\n\nFrom: {path}\nInto: {into}\n{files}\n\nThey are backed up first into {backup}. Nothing is deleted, and Recovery can put them back. Private files stay where they are.\n\nYes backs them up and moves them. No changes nothing."),
            )
        }
        // A delete is asked twice: this question first, then the delete's own question
        // with the exact list. A way without a backup says how to keep a copy.
        "ai_delete" if !settings.move_delete_in_list => {
            let node = target_node(request)?;
            let path = question_safe(&crate::node_full_path(state, node)?);
            let way = payload_text(request, "way")?;
            let way_words = way_label(&way).unwrap_or("Delete");
            let files = files_line(node, "Delete (an AI app asked)")?;
            let after = match way.as_str() {
                "backup_then_delete" => format!(
                    "They are backed up first into {}.",
                    question_safe(settings.backup_folder.as_ref().unwrap_or(&not_set))
                ),
                "recycle_bin" => "They go to the Windows Recycle Bin. No backup is made: to keep a copy, say No and ask for Back up, then delete.".to_string(),
                _ => "This can't be undone, and no backup is made. To keep a copy, say No and ask for Back up, then delete.".to_string(),
            };
            (
                "Code Hangar: delete files an AI app asked for?",
                format!(
                    "{app} asks to delete these files ({way_words}):

From: {path}
{files}

{after} Files with secrets, files other projects use and open files stay.

Yes shows you the exact list to confirm next. No deletes nothing."
                ),
            )
        }
        "ai_setting" => {
            let setting = payload_text(request, "setting")?;
            let label = setting_label(&setting).unwrap_or("setting");
            let now = match setting.as_str() {
                "backup_folder" => settings.backup_folder.clone(),
                _ => settings.recovery_folder.clone(),
            }
            .unwrap_or(not_set);
            let new = payload_text(request, "folder")?;
            (
                "Code Hangar: change a folder an AI app proposed?",
                format!("{app} proposes changing your {label}:\n\nNow: {}\nNew: {}\n\nYes changes it. No keeps it as it is.", question_safe(&now), question_safe(&new)),
            )
        }
        // A private read an AI app asked for: the person decides in Windows.
        "ai_action" => {
            match crate::ai_client_surface::private_question(state, &state.db()?, request)? {
                Some((title, message)) => {
                    return Ok(Some(AiRequestQuestion {
                        request_id: request.id,
                        title,
                        message,
                    }))
                }
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(AiRequestQuestion {
        request_id: request.id,
        title: title.to_string(),
        message,
    }))
}

/// Whether a waiting request is answered by the person inside Code Hangar's window (the
/// request list, the permanent-delete list, a key to type, a comment change), rather than by a
/// Windows question or at once by the worker.
pub(crate) fn waits_in_window(
    request: &AgentActionRequest,
    move_delete_in_list: bool,
    purge_without_asking: bool,
) -> bool {
    if request.agent_id.is_none() || request.status != "pending" {
        return false;
    }
    match request.kind.as_str() {
        "ai_move" | "ai_delete" => move_delete_in_list,
        "ai_add_folder" | "ai_backup" | "ai_setting" => false,
        "ai_action" => {
            crate::ai_client_surface::is_key_entry(request)
                || (crate::ai_purge::is_purge(request) && !purge_without_asking)
        }
        // Requests to change a comment: approved or not in Settings › AI assistance.
        _ => true,
    }
}

/// The requests AI apps filed in this desktop session that wait for the person inside Code
/// Hangar's window: (request id, app id), oldest first. The desktop brings its window up for
/// them, so nothing waits unseen while Code Hangar is near the clock.
/// Requests from before this session (the person's own lists) never pull the window up.
pub fn requests_waiting_in_window(state: &AppState) -> Result<Vec<(i64, i64)>, String> {
    let db = state.db()?;
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    let purge_without_asking = db.ai_purge_without_asking_value().map_err(to_message)?;
    let mut waiting: Vec<(i64, i64)> = db
        .agent_requests_pending()
        .map_err(to_message)?
        .into_iter()
        .filter(|request| {
            crate::ai_client_surface::filed_in_this_session(request)
                && waits_in_window(request, settings.move_delete_in_list, purge_without_asking)
        })
        .filter_map(|request| request.agent_id.map(|agent_id| (request.id, agent_id)))
        .collect();
    waiting.sort_unstable();
    Ok(waiting)
}

pub(crate) const PURGE_CHANGED_DURING_QUESTION: &str = "What this would delete changed while the Windows question was open, so nothing was deleted. Ask again to see what it means now.";

/// Whether the Windows question for `request`, built again now, still says exactly what the
/// person answered Yes to.
fn question_still_matches(
    state: &AppState,
    request: &AgentActionRequest,
    confirmed: bool,
    settings: &AiRequestSettings,
    shown: &AiRequestQuestion,
) -> bool {
    matches!(
        question_for(state, request, confirmed, settings),
        Ok(Some(now)) if now.title == shown.title && now.message == shown.message
    )
}

/// One pass of the desktop's AI request worker. For each waiting request: leave it for
/// the request list when the person chose that; otherwise ask the Windows question when
/// one is needed, then approve or reject it through `agent_request_resolve`, which
/// re-authorises the app and carries it out as the person. `ask` returns `None` when the
/// question can't be shown right now (another Windows question is open): the request
/// waits for the next pass. A request that fails is closed with the reason, so it is
/// never retried by itself. Returns how many requests were decided.
pub fn ai_requests_tick(
    state: &AppState,
    ask: &mut dyn FnMut(&AiRequestQuestion) -> Result<Option<bool>, String>,
) -> Result<usize, String> {
    // Code Hangar is quitting or restarting: nothing more is asked, carried out or written.
    if state.desktop_stopping() {
        return Ok(0);
    }
    let db = state.db()?;
    // Acts nobody picked up in time are closed as expired, so the app hears (they are never
    // carried out: the waiting list leaves them out). Every 10 s, not every tick: it writes.
    {
        static LAST_SWEEP: std::sync::Mutex<Option<std::time::Instant>> =
            std::sync::Mutex::new(None);
        let due = LAST_SWEEP.lock().map(|mut last| {
            let due = last.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(10));
            if due {
                *last = Some(std::time::Instant::now());
            }
            due
        });
        if due.unwrap_or(true) {
            db.agent_requests_expire(chrono::Utc::now().timestamp_millis())
                .map_err(to_message)?;
        }
    }
    // Paused: requests wait, and nobody is asked. Status reads still run: they send nothing.
    if db.mcp_read_only_mode_value().map_err(to_message)? {
        return start_queued_reads(state, &db, QueuedReads::StatusOnly);
    }
    // Comment writes keep their own switches; everything else waits while bigger changes
    // are off.
    if !db.mcp_full_control_enabled_value().map_err(to_message)? {
        return start_queued_reads(state, &db, QueuedReads::CommentsAndStatus);
    }
    let mut decided = start_queued_reads(state, &db, QueuedReads::All)?;
    let settings = db.ai_request_settings_value().map_err(to_message)?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    for (request_id, kind, confirmed) in db
        .ai_requests_waiting(now_ms, ASKING_IN_AI_APP_LIMIT_MS)
        .map_err(to_message)?
    {
        if matches!(kind.as_str(), "ai_move" | "ai_delete") && settings.move_delete_in_list {
            continue;
        }
        let Some(request) = db.agent_request_get(request_id).map_err(to_message)? else {
            continue;
        };
        if crate::ai_client_surface::is_queued_read(&request) {
            continue;
        }
        if crate::ai_purge::is_purge(&request)
            && !db.ai_purge_without_asking_value().map_err(to_message)?
        {
            continue;
        }
        // Keys to type: the person types them in Code Hangar; nothing to carry out here.
        if crate::ai_client_surface::is_key_entry(&request) {
            continue;
        }
        if kind == "ai_action" {
            // A permanent delete in the person's list waits while Code Hangar is stopping; any
            // other act is answered at once: acts are carried out only
            // while Code Hangar runs, near the clock included, and never from an earlier
            // session.
            let running = crate::ai_client_surface::desktop_must_be_running(state).is_ok();
            if crate::ai_purge::is_purge(&request) {
                if !running {
                    continue;
                }
            } else {
                let refusal = if !running {
                    Some(crate::ai_client_surface::OPEN_CODE_HANGAR_FIRST)
                } else if crate::ai_client_surface::filed_before_this_session(&request) {
                    Some(crate::ai_client_surface::FILED_BEFORE_THIS_SESSION)
                } else {
                    None
                };
                if let Some(refusal) = refusal {
                    fail(&db, &request, refusal)?;
                    decided += 1;
                    continue;
                }
            }
        }
        let question = match question_for(state, &request, confirmed, &settings) {
            Ok(question) => question,
            Err(error) => {
                fail(&db, &request, &error)?;
                decided += 1;
                continue;
            }
        };
        // Paused or switched off since this pass began: ask nothing more.
        if question.is_some()
            && (db.mcp_read_only_mode_value().map_err(to_message)?
                || !db.mcp_full_control_enabled_value().map_err(to_message)?)
        {
            return Ok(decided);
        }
        // Picked up: it doesn't expire while the person decides or while it is carried out.
        // In one step with "still waiting and not expired, now": the waiting list was read
        // before any question of this pass, and one may have stayed open past this request's
        // time. Acts without a question are checked the same way.
        let put_back = db
            .agent_request_expires_at_ms(request_id)
            .map_err(to_message)?;
        if !db
            .agent_request_picked_up(request_id, chrono::Utc::now().timestamp_millis())
            .map_err(to_message)?
        {
            continue;
        }
        let approve = match &question {
            Some(shown) => match ask(shown) {
                // A permanent delete is carried out with facts read again after the Yes.
                // They must still be what the question showed (for a backup: its files and
                // whether it is the last copy of anything); otherwise nothing is done.
                Ok(Some(true))
                    if crate::ai_purge::is_purge(&request)
                        && !question_still_matches(
                            state, &request, confirmed, &settings, shown,
                        ) =>
                {
                    fail(&db, &request, PURGE_CHANGED_DURING_QUESTION)?;
                    decided += 1;
                    continue;
                }
                Ok(Some(answer)) => answer,
                // Another question holds the slot: nobody saw this one, so it keeps its
                // expiry and waits for the next pass.
                Ok(None) => {
                    if let Some(expires_at_ms) = put_back {
                        db.agent_request_put_back(request_id, expires_at_ms)
                            .map_err(to_message)?;
                    }
                    continue;
                }
                // Windows couldn't show the question: close this request with the reason
                // instead of stopping every request behind it.
                Err(error) => {
                    fail(&db, &request, &error)?;
                    decided += 1;
                    continue;
                }
            },
            None => true,
        };
        if let Err(error) =
            agent_request_resolve(state, request_id, approve, ResolveInputs::default())
        {
            // Paused, or bigger changes turned off, while the question was open: the
            // request keeps waiting, as it would have without the question.
            if db.mcp_read_only_mode_value().map_err(to_message)?
                || !db.mcp_full_control_enabled_value().map_err(to_message)?
            {
                return Ok(decided);
            }
            // Still waiting (for example the delete's own question was answered No, or the
            // work failed and released the request): close it with the reason.
            if db
                .agent_request_get(request_id)
                .map_err(to_message)?
                .is_some_and(|row| row.status == "pending")
            {
                fail(&db, &request, &error)?;
            }
        }
        decided += 1;
    }
    Ok(decided)
}

/// Which queued reads may start now.
#[derive(Clone, Copy)]
enum QueuedReads {
    /// Bigger changes on: every read.
    All,
    /// Bigger changes off: comment writes (their own switches) and status reads.
    CommentsAndStatus,
    /// Paused: only status reads, which send nothing.
    StatusOnly,
}

/// Reads an AI app's server handed to the window (its online AI): each runs at once in
/// its own thread, so a slow answer never holds up this worker (or its heartbeat). Like
/// every request, they are filed and started only while Pause is off and bigger changes on.
fn start_queued_reads(state: &AppState, db: &Db, which: QueuedReads) -> Result<usize, String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut started = 0;
    for (request_id, kind, _) in db
        .ai_requests_waiting(now_ms, ASKING_IN_AI_APP_LIMIT_MS)
        .map_err(to_message)?
    {
        if kind != "ai_action" {
            continue;
        }
        let Some(request) = db.agent_request_get(request_id).map_err(to_message)? else {
            continue;
        };
        let status = crate::ai_client_surface::is_status_read(&request);
        let allowed = match which {
            QueuedReads::All => true,
            QueuedReads::CommentsAndStatus => {
                status || crate::ai_client_surface::is_comment_write(&request)
            }
            QueuedReads::StatusOnly => status,
        };
        if !crate::ai_client_surface::is_queued_read(&request) || !allowed {
            continue;
        }
        let state = state.clone();
        std::thread::Builder::new()
            .name("ai-app-read".to_string())
            .spawn(move || {
                let _ = crate::ai_client_surface::run_queued_read(&state, request_id);
            })
            .map_err(|error| error.to_string())?;
        started += 1;
    }
    Ok(started)
}

fn fail(db: &Db, request: &AgentActionRequest, reason: &str) -> Result<(), String> {
    db.agent_request_reject_with_audit(
        request.id,
        request.agent_id,
        &request.agent_name,
        &request.kind,
        "request_failed",
        reason,
    )
    .map_err(to_message)?;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::ai_client_surface::made_up_conversations;

    /// True when a path is inside this process's temporary folder.
    pub(super) fn inside_temp(path: &str) -> bool {
        let temp = std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_lowercase();
        let path = path.trim_end_matches('\\').to_lowercase();
        !temp.is_empty() && path.starts_with(&format!("{temp}\\"))
    }
    use std::time::{Duration, Instant};

    struct Setup {
        _dir: hangar_test_fixtures::scratch::ScratchDir,
        root: std::path::PathBuf,
        state: AppState,
        project_id: i64,
        token: String,
    }

    fn wait_for_scan(state: &AppState, job: String) {
        let started = Instant::now();
        loop {
            let status = crate::scan_status(state, job.clone()).unwrap();
            if matches!(
                status.state.as_str(),
                "completed" | "cancelled" | "partial" | "failed"
            ) {
                assert_eq!(status.state, "completed", "{status:?}");
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "scan timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let started = Instant::now();
        while state.inventory_mutation_gate.try_write().is_err() {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "scan never finished"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // And the scan thread itself has ended, so none outlives the test.
        assert_eq!(state.wait_for_background_work(Duration::from_secs(60)), 0);
    }

    /// A scan an AI request started (adding a folder starts one) is stopped and waited
    /// for before the test's database and folder go away.
    impl Drop for Setup {
        fn drop(&mut self) {
            self.state.shutdown_background_work(Duration::from_secs(60));
        }
    }

    fn add_and_scan(state: &AppState, folder: &Path) -> i64 {
        let root = roots_add(state, folder.to_string_lossy().into_owned()).unwrap();
        let job = scan_start(state, Some(vec![root.id]), Some("balanced".to_string())).unwrap();
        wait_for_scan(state, job);
        state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap()
    }

    fn setup() -> Setup {
        let dir = hangar_test_fixtures::scratch::ScratchDir::in_root(
            &std::env::temp_dir(),
            "ch-ai-requests",
        )
        .unwrap();
        let root = dir.path().to_path_buf();
        let project = root.join("old-project");
        std::fs::create_dir_all(project.join("docs")).unwrap();
        std::fs::write(project.join("notes.txt"), "old notes\n").unwrap();
        std::fs::write(project.join("docs").join("a.md"), "# A\n").unwrap();
        std::fs::create_dir_all(root.join("ai-backups")).unwrap();
        let state = AppState::open(root.join("data").join("code-hangar.db")).unwrap();
        let started = Instant::now();
        loop {
            let status = state.startup_status();
            assert_ne!(status.state, "failed", "{}", status.message);
            if status.state == "ready" {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "startup timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let project_id = add_and_scan(&state, &project);
        let token = "ai-total-control-test-token".to_string();
        state
            .db()
            .unwrap()
            .automation_register(
                "Test AI app",
                &crate::automation_token_hash(&token),
                &["read_structure", "build_plan", "execute_plan"]
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                &[project_id],
            )
            .unwrap();
        let db = state.db().unwrap();
        db.set_mcp_full_control_enabled(true).unwrap();
        db.set_ai_backup_folder(Some(&root.join("ai-backups").to_string_lossy()))
            .unwrap();
        // Code Hangar's window is open (private-file permissions need it; acts need only
        // Code Hangar running).
        state.set_main_window_open(true);
        Setup {
            _dir: dir,
            root,
            state,
            project_id,
            token,
        }
    }

    fn file(
        setup: &Setup,
        method: hangar_agent::AgentMethod,
        params: Value,
    ) -> Result<Value, String> {
        // These tests stand for an AI app talking to Code Hangar while it is open (acting needs
        // it open; the closed case is tested in ai_client_surface).
        crate::ai_client_surface::desktop_heartbeat(&setup.state).unwrap();
        let response = crate::dispatch_agent_request(
            &setup.state,
            hangar_agent::AgentRequest {
                protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                request_id: "ai-v2-test".to_string(),
                token: Some(setup.token.clone()),
                method,
                params,
            },
        );
        if response.ok {
            Ok(response.result.unwrap())
        } else {
            Err(response.error.unwrap_or_default())
        }
    }

    fn status(setup: &Setup, request_id: i64) -> String {
        setup
            .state
            .db()
            .unwrap()
            .agent_request_get(request_id)
            .unwrap()
            .unwrap()
            .status
    }

    fn walk(folder: &Path) -> usize {
        std::fs::read_dir(folder)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| {
                        let path = entry.path();
                        if path.is_dir() {
                            walk(&path)
                        } else {
                            1
                        }
                    })
                    .sum()
            })
            .unwrap_or(0)
    }

    fn backups(setup: &Setup) -> usize {
        walk(&setup.root.join("ai-backups"))
    }

    /// Every AI backup gets its own new folder inside the chosen one, so the second backup
    /// isn't refused because the first left files there; names can't escape the folder.
    #[test]
    fn each_ai_backup_gets_its_own_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().to_string();
        let first = fresh_backup_folder(&root, "proj:a/..\\x").unwrap();
        let first_path = std::path::Path::new(&first);
        assert_eq!(first_path.parent().unwrap(), dir.path());
        let name = first_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert!(name.starts_with("proj_a_.._x backup "), "{name}");
        std::fs::create_dir(&first).unwrap();
        let second = fresh_backup_folder(&root, "proj:a/..\\x").unwrap();
        assert_ne!(first, second);
        assert!(!std::path::Path::new(&second).exists());
        assert!(fresh_backup_folder(&root, "  ")
            .unwrap()
            .contains("files backup "));
    }

    #[test]
    fn a_backup_an_ai_app_asks_for_runs_without_a_question() {
        let setup = setup();
        let queued = file(
            &setup,
            hangar_agent::AgentMethod::RequestBackupFiles,
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued");
        assert_eq!(queued["confirmation"], "none");
        let id = queued["requestId"].as_i64().unwrap();
        assert_eq!(backups(&setup), 0, "filing changes nothing");

        let decided =
            ai_requests_tick(&setup.state, &mut |_| panic!("a backup asks nothing")).unwrap();
        assert_eq!(decided, 1);
        assert_eq!(status(&setup, id), "approved");
        assert!(backups(&setup) >= 2, "the files were copied");
        let again = ai_requests_tick(&setup.state, &mut |_| panic!("nothing to ask")).unwrap();
        assert_eq!(again, 0);
    }

    #[test]
    fn a_pause_keeps_a_backup_waiting_and_asks_nothing() {
        let setup = setup();
        let id = file(
            &setup,
            hangar_agent::AgentMethod::RequestBackupFiles,
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        let db = setup.state.db().unwrap();
        db.set_mcp_read_only_mode(true).unwrap();
        let paused =
            ai_requests_tick(&setup.state, &mut |_| panic!("paused: ask nothing")).unwrap();
        assert_eq!(paused, 0);
        assert_eq!(status(&setup, id), "pending");
        assert_eq!(backups(&setup), 0);
        db.set_mcp_read_only_mode(false).unwrap();
        ai_requests_tick(&setup.state, &mut |_| panic!("a backup asks nothing")).unwrap();
        assert_eq!(status(&setup, id), "approved");
    }

    #[test]
    fn filing_needs_bigger_changes_and_stays_inside_the_apps_projects() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        db.set_mcp_full_control_enabled(false).unwrap();
        assert!(file(
            &setup,
            hangar_agent::AgentMethod::RequestBackupFiles,
            json!({ "nodeId": setup.project_id }),
        )
        .is_err());
        db.set_mcp_full_control_enabled(true).unwrap();

        let other = setup.root.join("someone-elses");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x.txt"), "x").unwrap();
        let other_id = add_and_scan(&setup.state, &other);
        assert!(file(
            &setup,
            hangar_agent::AgentMethod::RequestDeleteFiles,
            json!({ "nodeId": other_id, "way": "recycle_bin" }),
        )
        .is_err());

        // The AI can't touch its own permissions or the switches, even as a proposal.
        let refused = file(
            &setup,
            hangar_agent::AgentMethod::RequestSettingChange,
            json!({ "setting": "mcp_read_only_mode", "folder": setup.root.to_string_lossy() }),
        )
        .unwrap_err();
        assert!(refused.contains("stay with the person"), "{refused}");
    }

    #[test]
    fn a_folder_confirmed_in_the_ai_app_is_added_without_a_windows_question_and_shared() {
        let setup = setup();
        let lost = setup.root.join("lost-folder");
        std::fs::create_dir_all(&lost).unwrap();
        std::fs::write(lost.join("old.log"), "old").unwrap();
        let id = file(
            &setup,
            hangar_agent::AgentMethod::RequestAddFolder,
            json!({ "path": lost.to_string_lossy() }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        let db = setup.state.db().unwrap();
        let agent_id = db.agent_request_get(id).unwrap().unwrap().agent_id.unwrap();
        // Only the app that filed it, and only for adding a folder or a backup.
        assert!(!confirm_request_in_ai_app(&setup.state, agent_id + 1, id).unwrap());
        assert!(confirm_request_in_ai_app(&setup.state, agent_id, id).unwrap());

        ai_requests_tick(&setup.state, &mut |_| panic!("confirmed in the AI app")).unwrap();
        assert_eq!(status(&setup, id), "approved");
        let agent = db.automation_agent_by_id(agent_id).unwrap().unwrap();
        assert_eq!(
            agent.project_ids.len(),
            2,
            "the new project is shared with that app"
        );
    }

    #[test]
    fn a_delete_waits_in_the_list_when_chosen_and_otherwise_asks_with_its_own_question() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        db.set_ai_move_delete_in_list(true).unwrap();
        let queued = file(
            &setup,
            hangar_agent::AgentMethod::RequestDeleteFiles,
            json!({ "nodeId": setup.project_id, "way": "recycle_bin" }),
        )
        .unwrap();
        assert_eq!(queued["confirmation"], "request_list");
        let id = queued["requestId"].as_i64().unwrap();
        ai_requests_tick(&setup.state, &mut |_| panic!("the list decides")).unwrap();
        assert_eq!(status(&setup, id), "pending");
        // The list's Approve button can prepare its Windows question for it.
        let facts = crate::agent_request_native_facts(&setup.state, id).unwrap();
        assert!(
            facts.target_paths[0].ends_with("old-project"),
            "{:?}",
            facts.target_paths
        );

        // In Windows-question mode a delete is asked twice: this question first, then the
        // delete's own question with the exact list. Without a backup it says how to keep one.
        let request = db.agent_request_get(id).unwrap().unwrap();
        let settings = AiRequestSettings::default();
        let question = question_for(&setup.state, &request, false, &settings)
            .unwrap()
            .expect("a first question");
        assert!(
            question.message.contains("Send to the Recycle Bin"),
            "{}",
            question.message
        );
        assert!(
            question.message.contains("ask for Back up, then delete"),
            "{}",
            question.message
        );
        assert!(
            question.message.contains("exact list"),
            "{}",
            question.message
        );
        // Even when the AI app says the person confirmed in its form, a delete is asked.
        assert!(question_for(&setup.state, &request, true, &settings)
            .unwrap()
            .is_some());
        // No to the first question deletes nothing.
        db.set_ai_move_delete_in_list(false).unwrap();
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();
        assert_eq!(status(&setup, id), "rejected");
        assert!(setup.root.join("old-project").join("notes.txt").exists());
    }

    #[test]
    fn a_proposed_folder_change_shows_old_and_new_and_changes_only_on_yes() {
        let setup = setup();
        let new_folder = setup.root.join("new-ai-backups");
        std::fs::create_dir_all(&new_folder).unwrap();
        let id = file(
            &setup,
            hangar_agent::AgentMethod::RequestSettingChange,
            json!({ "setting": "backup_folder", "folder": new_folder.to_string_lossy() }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        let mut message = String::new();
        ai_requests_tick(&setup.state, &mut |question| {
            message = question.message.clone();
            Ok(Some(true))
        })
        .unwrap();
        assert!(message.contains("Now: "), "{message}");
        assert!(message.contains("New: "), "{message}");
        assert_eq!(status(&setup, id), "approved");
        let settings = setup
            .state
            .db()
            .unwrap()
            .ai_request_settings_value()
            .unwrap();
        assert!(settings
            .backup_folder
            .unwrap()
            .to_lowercase()
            .ends_with("new-ai-backups"));
    }

    #[test]
    fn the_person_changes_folders_and_the_confirmation_mode_in_settings() {
        let setup = setup();
        let missing = setup.root.join("not-there");
        assert!(ai_request_folder_question(
            &setup.state,
            "backup_folder",
            &missing.to_string_lossy()
        )
        .is_err());
        assert!(
            set_ai_request_folder(&setup.state, "backup_folder", &missing.to_string_lossy())
                .is_err()
        );
        let recovery = setup.root.join("ai-recovery");
        std::fs::create_dir_all(&recovery).unwrap();
        let recovery = recovery.to_string_lossy().into_owned();
        assert!(ai_request_folder_question(&setup.state, "permissions", &recovery).is_err());
        assert!(set_ai_request_folder(&setup.state, "permissions", &recovery).is_err());

        let (title, message) =
            ai_request_folder_question(&setup.state, "recovery_folder", &recovery).unwrap();
        assert!(title.contains("recovery folder for AI requests"), "{title}");
        assert!(message.contains("Now: not set"), "{message}");
        assert!(message.contains("New: "), "{message}");
        let settings = set_ai_request_folder(&setup.state, "recovery_folder", &recovery).unwrap();
        assert!(settings
            .recovery_folder
            .unwrap()
            .to_lowercase()
            .ends_with("ai-recovery"));

        assert!(
            !ai_request_settings(&setup.state)
                .unwrap()
                .move_delete_in_list
        );
        assert!(
            set_ai_move_delete_in_list(&setup.state, true)
                .unwrap()
                .move_delete_in_list
        );
        assert!(
            !set_ai_move_delete_in_list(&setup.state, false)
                .unwrap()
                .move_delete_in_list
        );
    }

    #[test]
    fn one_spelling_per_folder_without_touching_the_disk() {
        for (given, expected) in [
            ("c:/Work//secret.\\.\\src\\", Some("C:\\Work\\secret\\src")),
            ("C:\\work\\a\\..\\secret . \\", Some("C:\\work\\secret")),
            ("C:\\", Some("C:\\")),
            ("C:\\work\\SECRET~1\\src", None),
            ("\\\\host\\share", None),
            ("\\\\?\\C:\\work", None),
            ("work\\secret", None),
            ("C:work", None),
        ] {
            assert_eq!(real_path(given).as_deref(), expected, "{given}");
        }
        assert!(overlaps("C:\\work\\secret.", "c:\\WORK\\secret\\src"));
        assert!(!overlaps("C:\\work\\secret", "C:\\work\\secret-2"));
    }

    #[test]
    fn adding_a_folder_never_hands_the_app_a_project_already_in_code_hangar() {
        let setup = setup();
        let add = |path: &Path| {
            file(
                &setup,
                hangar_agent::AgentMethod::RequestAddFolder,
                json!({ "path": path.to_string_lossy() }),
            )
        };
        let project = setup.root.join("old-project");
        // The project itself, a folder inside it and a folder around it.
        assert!(add(&project)
            .unwrap_err()
            .contains("already in Code Hangar"));
        assert!(add(&project.join("docs"))
            .unwrap_err()
            .contains("already in Code Hangar"));
        assert!(add(&setup.root).is_err());
        // Other spellings of the same folders: a trailing dot, `.\`, a doubled separator.
        let spelled = |text: String| add(Path::new(&text)).unwrap_err();
        let root_text = setup.root.to_string_lossy().into_owned();
        for other in [
            format!("{root_text}\\old-project.\\docs"),
            format!("{root_text}\\.\\old-project\\docs"),
            format!("{root_text}\\\\old-project\\docs"),
            format!("{root_text}\\old-project.\\"),
        ] {
            let error = spelled(other.clone());
            assert!(error.contains("already in Code Hangar"), "{other}: {error}");
        }
        // Folders too broad to be one project.
        let home = std::env::var("USERPROFILE").unwrap();
        // A test home inside %TEMP% (the QA run makes one) is inside the one place AppData
        // allows throwaway work, so the AppData checks use a profile outside it.
        let app_home = if crate::ai_requests::tests::inside_temp(&home) {
            "C:\\Users\\someone-else".to_string()
        } else {
            home.clone()
        };
        assert!(add(Path::new(&home)).unwrap_err().contains("too broad"));
        // Adding needs a folder that exists: only this user's own AppData can be tried.
        if app_home == home {
            let app_data = Path::new(&home).join("AppData");
            assert!(add(&app_data).unwrap_err().contains("too broad"));
        }
        assert!(add(Path::new("C:\\Users"))
            .unwrap_err()
            .contains("too broad"));
        // Windows' own folders and everything in them, and AppData below its top folders.
        for system in [
            "C:\\Windows\\System32".to_string(),
            "C:\\Program Files\\Common Files".to_string(),
            "C:\\ProgramData\\Microsoft".to_string(),
            format!("{app_home}\\AppData\\Roaming\\Microsoft"),
            "D:\\Program Files (x86)\\Tool".to_string(),
            format!("{app_home}\\AppData"),
            "C:\\Users\\someone-else\\AppData\\Local\\Programs".to_string(),
        ] {
            assert!(too_broad(&system), "{system}");
        }
        // A folder inside the temporary folder stays possible; the temporary folder doesn't.
        // Proved on a temporary folder that is inside AppData (where Windows puts it), so the
        // exception is what lets it through.
        let synthetic_temp = "c:\\users\\someone\\appdata\\local\\temp";
        assert!(!is_system_folder_with_temp(
            "c:\\users\\someone\\appdata\\local\\temp\\work\\project",
            synthetic_temp
        ));
        assert!(is_system_folder_with_temp(synthetic_temp, synthetic_temp));
        assert!(is_system_folder_with_temp(
            "c:\\users\\someone\\appdata\\local\\temporary\\project",
            synthetic_temp
        ));
        assert!(is_system_folder_with_temp(
            "c:\\users\\someone\\appdata\\local\\temp\\work\\project",
            ""
        ));
        // And on this PC's own: Windows may name it with a short 8.3 name (SAMPLE~1); the long
        // form is what a full path an app sends starts with.
        let temp = temp_key().to_string();
        assert!(!temp.contains('~'), "{temp}");
        if temp.contains("\\appdata\\") {
            assert!(too_broad(&temp), "{temp}");
            assert!(is_system_folder(&format!("{temp}x\\project")), "{temp}");
        }
        assert!(!too_broad(&format!("{temp}\\work\\project")), "{temp}");
        assert!(!too_broad("C:\\Work\\Windows\\project"));
        if app_home == home {
            let roaming = Path::new(&home).join("AppData").join("Roaming");
            let error = add(&roaming).unwrap_err();
            assert!(error.contains("Windows' own"), "{error}");
        }
        // Credential folders and anything inside them, even a project-looking one.
        for credentials in hangar_protect::CREDENTIAL_FOLDER_NAMES.iter().copied() {
            let inside = setup.root.join(credentials).join("project");
            std::fs::create_dir_all(&inside).unwrap();
            for folder in [setup.root.join(credentials), inside] {
                let error = add(&folder).unwrap_err();
                assert!(error.contains("sign-in keys"), "{folder:?}: {error}");
            }
        }
        // The AI backup folder can't become a project the app sees.
        assert!(add(&setup.root.join("ai-backups"))
            .unwrap_err()
            .contains("backup or recovery folder"));
        // A separate folder is fine.
        let lost = setup.root.join("lost-folder");
        std::fs::create_dir_all(&lost).unwrap();
        assert!(add(&lost).is_ok());
    }

    /// Make `link` a junction to `target` (no administrator rights needed).
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    /// Files outside the projects an AI app may use: never in or around a project, Code
    /// Hangar's own data, the person's backups, key folders or Windows' own folders, by the
    /// written path or as Windows resolves it; never a private one; and every change is
    /// handed to the desktop only after those checks.
    #[cfg(windows)]
    #[test]
    fn loose_files_stay_outside_projects_and_refused_places() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let loose = setup.root.join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        std::fs::write(loose.join("notes.md"), "# Notes\n").unwrap();
        std::fs::write(loose.join(".env"), "TOKEN=abc\n").unwrap();
        let check = |path: &Path| check_loose_path(&setup.state, &db, &path.to_string_lossy());
        assert!(check(&loose.join("notes.md")).is_ok());
        assert!(check(&loose).is_ok());
        let home = std::env::var("USERPROFILE").unwrap();
        // A test home inside %TEMP% (the QA run makes one) is inside the one place AppData
        // allows throwaway work, so the AppData checks use a profile outside it.
        let app_home = if crate::ai_requests::tests::inside_temp(&home) {
            "C:\\Users\\someone-else".to_string()
        } else {
            home.clone()
        };
        for (path, why) in [
            (
                setup.root.join("old-project").join("notes.txt"),
                "folder in Code Hangar",
            ),
            (setup.root.join("old-project"), "folder in Code Hangar"),
            // It holds the project and Code Hangar's own data.
            (setup.root.clone(), "own data"),
            (setup.root.join("data").join("code-hangar.db"), "own data"),
            (setup.root.join("ai-backups").join("a.md"), "backups"),
            (setup.root.join(".ssh").join("notes.md"), "sign-in keys"),
            (setup.root.join(".aws").join("config.md"), "sign-in keys"),
            (
                std::path::PathBuf::from("C:\\Windows\\win.ini"),
                "Windows' own",
            ),
            (
                std::path::PathBuf::from("C:\\Program Files\\notes.md"),
                "Windows' own",
            ),
            (
                Path::new(&app_home)
                    .join("AppData")
                    .join("Roaming")
                    .join("a.md"),
                "Windows' own",
            ),
            (std::path::PathBuf::from("C:\\"), "whole drive"),
            (
                std::path::PathBuf::from("C:\\Work\\SECRET~1\\notes.md"),
                "full names",
            ),
        ] {
            let error = check(&path).unwrap_err();
            assert!(error.contains(why), "{path:?}: {error}");
        }
        // A plain-looking folder that is a junction into a project is that project.
        let link = loose.join("plain-looking");
        junction(&link, &setup.root.join("old-project"));
        let error = check(&link.join("notes.txt")).unwrap_err();
        assert!(error.contains("folder in Code Hangar"), "{error}");

        // Through the app: changes and desktop reads are checked, then handed to the desktop.
        let act = |action: &str, args: Value| {
            file(
                &setup,
                hangar_agent::AgentMethod::AppAction,
                json!({ "action": action, "args": args }),
            )
        };
        let notes = loose.join("notes.md").to_string_lossy().into_owned();
        for (action, args) in [
            ("standalone_show", json!({ "path": notes })),
            (
                "standalone_list_folder",
                json!({ "root": loose.to_string_lossy() }),
            ),
            ("standalone_versions", json!({ "path": notes })),
            (
                "standalone_save",
                json!({
                    "path": notes,
                    "content": "# Notes\nMore\n",
                    "expectedHash": "a",
                    "reviewedAfterHash": "b",
                }),
            ),
        ] {
            assert_eq!(act(action, args).unwrap()["status"], "queued", "{action}");
        }
        let project_file = setup.root.join("old-project").join("notes.txt");
        for (action, args, why) in [
            (
                "standalone_show",
                json!({ "path": project_file.to_string_lossy() }),
                "folder in Code Hangar",
            ),
            (
                "standalone_save",
                json!({
                    "path": loose.join(".env").to_string_lossy(),
                    "content": "TOKEN=new\n",
                    "expectedHash": "a",
                    "reviewedAfterHash": "b",
                }),
                "private or protected",
            ),
            (
                "standalone_list_folder",
                json!({ "root": loose.to_string_lossy(), "relativePath": "plain-looking" }),
                "folder in Code Hangar",
            ),
            (
                "standalone_list_folder",
                json!({ "root": loose.to_string_lossy(), "relativePath": "..\\old-project" }),
                "inside the folder",
            ),
            (
                "standalone_versions",
                json!({ "path": notes, "extra": 1 }),
                "unknown field",
            ),
        ] {
            let error = act(action, args).unwrap_err();
            assert!(error.contains(why), "{action}: {error}");
        }
        // Reading a file's text needs read_body, as for project files.
        let error = act("standalone_read", json!({ "path": notes })).unwrap_err();
        assert!(error.contains("read_body"), "{error}");
        // Paused: nothing more is handed over.
        db.set_mcp_read_only_mode(true).unwrap();
        assert!(act("standalone_show", json!({ "path": notes }))
            .unwrap_err()
            .contains("Pause"));
    }

    #[test]
    fn ai_folders_stay_outside_projects_and_apart_from_each_other() {
        let setup = setup();
        let propose = |setting: &str, folder: &Path| {
            file(
                &setup,
                hangar_agent::AgentMethod::RequestSettingChange,
                json!({ "setting": setting, "folder": folder.to_string_lossy() }),
            )
        };
        let project = setup.root.join("old-project");
        assert!(propose("recovery_folder", &project.join("docs"))
            .unwrap_err()
            .contains("outside your projects"));
        // The backup folder is ai-backups: the recovery folder can't be it or inside it.
        let inside_backups = setup.root.join("ai-backups").join("moved");
        std::fs::create_dir_all(&inside_backups).unwrap();
        assert!(propose("recovery_folder", &inside_backups)
            .unwrap_err()
            .contains("separate folders"));
        // The person's own choice in Settings follows the same rule.
        assert!(
            set_ai_request_folder(&setup.state, "recovery_folder", &project.to_string_lossy())
                .is_err()
        );
        let recovery = setup.root.join("ai-recovery");
        std::fs::create_dir_all(&recovery).unwrap();
        assert!(propose("recovery_folder", &recovery).is_ok());
    }

    #[test]
    fn an_app_can_have_only_a_few_requests_open() {
        let setup = setup();
        for _ in 0..MAX_OPEN_AI_REQUESTS {
            file(
                &setup,
                hangar_agent::AgentMethod::RequestBackupFiles,
                json!({ "nodeId": setup.project_id }),
            )
            .unwrap();
        }
        let refused = file(
            &setup,
            hangar_agent::AgentMethod::RequestBackupFiles,
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap_err();
        assert!(refused.contains("requests waiting"), "{refused}");
    }

    /// Requests that wait in the person's own lists don't use up the ordinary limit. Which
    /// they are is read from the request's own action, never from words inside it.
    #[test]
    fn an_app_cannot_pass_the_limit_by_naming_another_action_inside_a_request() {
        let setup = setup();
        for _ in 0..MAX_OPEN_AI_REQUESTS {
            file(
                &setup,
                hangar_agent::AgentMethod::RequestBackupFiles,
                json!({ "nodeId": setup.project_id }),
            )
            .unwrap();
        }
        let db = setup.state.db().unwrap();
        let ask = |payload: Value| {
            db.with_recovery_writer(|conn| {
                conn.execute(
                    "UPDATE agent_request SET kind = 'ai_action', payload_json = ?1",
                    [payload.to_string()],
                )?;
                Ok(())
            })
            .unwrap();
            file(
                &setup,
                hangar_agent::AgentMethod::RequestBackupFiles,
                json!({ "nodeId": setup.project_id }),
            )
        };
        let refused = ask(json!({
            "action": "decision_provider_send",
            "args": { "approved": { "action": "request_key_entry" } }
        }))
        .unwrap_err();
        assert!(refused.contains("requests waiting"), "{refused}");
        assert!(ask(json!({ "action": "request_key_entry", "args": {} })).is_ok());
    }

    /// Only an address or an AI on this PC: the Codex choice names a program or a folder, and
    /// a network name would be looked at before anyone is asked.
    #[cfg(feature = "online_ai")]
    #[test]
    fn an_app_cannot_have_a_program_or_a_network_place_looked_at() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        for (mode, address) in [
            ("codex", "C:\\tools\\codex.exe"),
            ("Codex", ""),
            ("api", "\\\\server\\share"),
            ("api", "//server/share"),
        ] {
            let refused = app_action(
                &setup,
                "ai_provider_models",
                json!({ "mode": mode, "baseUrl": address, "model": "m", "format": "chat_completions" }),
            )
            .unwrap_err();
            assert!(
                refused.contains("Only the person can check that one"),
                "{mode} {address}: {refused}"
            );
        }
    }

    /// A file with a second name may be a file of a project this app wasn't given.
    #[cfg(windows)]
    #[test]
    fn a_file_with_other_names_is_not_handed_over_or_edited() {
        let mut setup = setup();
        setup.state.run_ai_actions_here();
        // An app that may read files and make changes.
        setup.token = "reads-and-edits-token".to_string();
        setup
            .state
            .db()
            .unwrap()
            .automation_register(
                "Reads and edits",
                &crate::automation_token_hash(&setup.token),
                &["read_structure", "read_body", "execute_plan"]
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                &[setup.project_id],
            )
            .unwrap();
        let project = setup.root.join("old-project");
        let node = crate::search_documents_by_name(
            &setup.state,
            crate::DocumentSearchRequest {
                query: "a.md".to_string(),
                project_id: Some(setup.project_id),
                indexed_kind: None,
                path_filter: None,
                name_filter: None,
                limit: Some(5),
                include_fixture_projects: false,
                performance_mode: None,
            },
        )
        .unwrap()
        .hits[0]
            .node_id;
        let read = || app_action(&setup, "file_preview", json!({ "nodeId": node }));
        assert!(read().is_ok(), "{:?}", read());
        std::fs::hard_link(
            project.join("docs").join("a.md"),
            setup.root.join("other.md"),
        )
        .unwrap();
        for (action, args) in [
            ("file_preview", json!({ "nodeId": node })),
            ("file_reveal", json!({ "nodeId": node, "mode": "source" })),
            (
                "write_file_content",
                json!({ "nodeId": node, "content": "x", "expectedContent": "# A\n" }),
            ),
        ] {
            let refused = app_action(&setup, action, args).unwrap_err();
            assert!(refused.contains("other names"), "{action}: {refused}");
        }
        let body = file(
            &setup,
            hangar_agent::AgentMethod::AgentReadBody,
            json!({ "nodeId": node }),
        )
        .unwrap_err();
        assert!(body.contains("other names"), "{body}");
    }

    #[test]
    fn a_question_windows_cant_show_closes_only_its_request_and_a_pause_keeps_requests_waiting() {
        let setup = setup();
        let propose = |name: &str| {
            let folder = setup.root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            file(
                &setup,
                hangar_agent::AgentMethod::RequestSettingChange,
                json!({ "setting": "recovery_folder", "folder": folder.to_string_lossy() }),
            )
            .unwrap()["requestId"]
                .as_i64()
                .unwrap()
        };
        let first = propose("recovery-one");
        let second = propose("recovery-two");
        let mut asked = 0;
        ai_requests_tick(&setup.state, &mut |_| {
            asked += 1;
            if asked == 1 {
                Err("Windows couldn't show the question.".to_string())
            } else {
                Ok(None)
            }
        })
        .unwrap();
        assert_eq!(asked, 2, "the second request is still asked");
        assert_eq!(status(&setup, first), "rejected");
        assert_eq!(status(&setup, second), "pending");

        // The person pauses AI changes while the question is open, then says Yes: the
        // request keeps waiting and nothing is copied.
        let db = setup.state.db().unwrap();
        ai_requests_tick(&setup.state, &mut |_| {
            db.set_mcp_read_only_mode(true).unwrap();
            Ok(Some(true))
        })
        .unwrap();
        assert_eq!(status(&setup, second), "pending");
        assert!(db
            .ai_request_settings_value()
            .unwrap()
            .recovery_folder
            .is_none());
    }

    fn app_action(setup: &Setup, action: &str, args: Value) -> Result<Value, String> {
        file(
            setup,
            hangar_agent::AgentMethod::AppAction,
            json!({ "action": action, "args": args }),
        )
    }

    /// What an app needs to go from a folder's name to an action: its ids by path, which
    /// arguments an action takes, and one project's conversations.
    #[test]
    fn an_app_finds_ids_by_path_arguments_and_one_projects_conversations() {
        let setup = setup();
        let project = setup.project_id;
        let by_path = |path: &str| {
            app_action(
                &setup,
                "project_nav_path",
                json!({ "projectId": project, "path": path }),
            )
        };
        let found = by_path("docs/a.md").unwrap();
        let node = found.as_array().unwrap().last().unwrap()["nodeId"].clone();
        assert_eq!(
            found,
            app_action(
                &setup,
                "project_nav_path",
                json!({ "projectId": project, "nodeId": node })
            )
            .unwrap()
        );
        assert_eq!(by_path(".\\DOCS\\A.md").unwrap(), found);
        assert!(app_action(
            &setup,
            "project_nav_path",
            json!({ "projectId": project, "nodeId": node, "path": "docs/a.md" })
        )
        .is_err());
        for outside in ["../other", "C:/Windows", "", "docs/none.md"] {
            assert!(by_path(outside)
                .unwrap_err()
                .contains("Nothing at that path"));
        }

        let error = app_action(&setup, "project_get", json!({ "path": "docs" })).unwrap_err();
        assert!(error.contains("project_get takes: projectId."), "{error}");

        let conversation = |path: &str, linked: Vec<i64>, modified_ms: i64| {
            hangar_core::SessionDiscoveryCandidate {
                path: path.to_string(),
                display_name: "Made up".to_string(),
                source_kind: "test".to_string(),
                source_label: "Test".to_string(),
                session_kind: "chat".to_string(),
                confidence: "high".to_string(),
                linked_project_paths: Vec::new(),
                linked_registered_project_ids: linked,
                association: "cwd".to_string(),
                modified_ms: Some(modified_ms),
            }
        };
        made_up_conversations::set(vec![
            conversation("C:/chats/old.jsonl", vec![project], 1),
            conversation("C:/chats/other.jsonl", vec![project + 1], 2),
            conversation("C:/chats/new.jsonl", vec![project, project + 1], 3),
        ]);
        let listed = |args: Value| {
            let seen = app_action(&setup, "sessions_visible", args).unwrap();
            let paths: Vec<String> = seen["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|session| session["path"].as_str().unwrap().replace("C:/chats/", ""))
                .collect();
            (seen["total"].as_i64().unwrap(), paths.join(" "))
        };
        assert_eq!(
            listed(json!({})),
            (3, "new.jsonl other.jsonl old.jsonl".to_string())
        );
        assert_eq!(
            listed(json!({ "projectId": project })),
            (2, "new.jsonl old.jsonl".to_string())
        );
        assert_eq!(
            listed(json!({ "projectId": project, "limit": 1 })),
            (2, "new.jsonl".to_string())
        );
        assert!(app_action(
            &setup,
            "sessions_visible",
            json!({ "projectId": project + 1 })
        )
        .is_err());
        // A conversation that spans projects names only the app's own, not even by number.
        let seen = app_action(&setup, "sessions_visible", json!({})).unwrap();
        let named: Vec<&Value> = seen["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|session| &session["linkedRegisteredProjectIds"])
            .collect();
        assert_eq!(named, [&json!([project]), &json!([]), &json!([project])]);
    }

    /// A list cut short for an app says how many there are in all, not how many it was given.
    #[test]
    fn a_cut_list_says_how_many_there_are_in_all() {
        let setup = setup();
        let folder = setup.root.join("many");
        for name in ["docs", "old-1", "old-2", "old-3"] {
            std::fs::create_dir_all(folder.join(name)).unwrap();
        }
        for number in 0..90 {
            std::fs::write(folder.join(format!("docs/{number:02}.md")), "# A\n").unwrap();
        }
        // Five files nothing links to, the largest last by name, and two pairs of copies.
        for (name, bytes) in [
            ("old-1/a.dat", 10_000),
            ("old-1/b.dat", 10_000),
            ("old-2/c.dat", 30_000),
            ("old-2/d.dat", 30_000),
            ("old-3/z.mp4", 90_000),
        ] {
            std::fs::write(folder.join(name), vec![b'x'; bytes]).unwrap();
        }
        let project = add_and_scan(&setup.state, &folder);
        let setup = seen_with(setup, &[project]);

        for docs in [
            file(
                &setup,
                hangar_agent::AgentMethod::ListContextFiles,
                json!({ "projectId": project }),
            )
            .unwrap(),
            app_action(
                &setup,
                "project_context_files",
                json!({ "projectId": project }),
            )
            .unwrap(),
        ] {
            assert_eq!(docs["contextFiles"].as_array().unwrap().len(), 80);
            assert_eq!(docs["contextCount"], 90);
        }

        let unused = file(
            &setup,
            hangar_agent::AgentMethod::ListOrphanAssets,
            json!({ "projectId": project, "limit": 2 }),
        )
        .unwrap();
        assert_eq!(unused["total"], 5, "{unused}");
        let paths: Vec<&str> = unused["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|candidate| candidate["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths, ["old-3/z.mp4", "old-2/c.dat"]);
        let unused = app_action(&setup, "graph_orphans", json!({ "limit": 2 })).unwrap();
        assert_eq!(unused["total"], 5, "{unused}");
        assert_eq!(unused["candidates"].as_array().unwrap().len(), 2);

        let copies = file(
            &setup,
            hangar_agent::AgentMethod::ListDuplicateCandidates,
            json!({ "projectId": project, "limit": 1 }),
        )
        .unwrap();
        assert_eq!(copies["total"], 2, "{copies}");
        assert_eq!(copies["groups"].as_array().unwrap().len(), 1);

        let forgotten = app_action(
            &setup,
            "lost_project_candidates",
            json!({ "projectId": project, "keyword": "old-", "limit": 1 }),
        )
        .unwrap();
        assert_eq!(forgotten["total"], 3, "{forgotten}");
        assert_eq!(forgotten["candidates"].as_array().unwrap().len(), 1);
    }

    /// Many changes at once are cut to what an app can read; one file it names comes whole.
    #[test]
    fn a_long_answer_with_changes_is_shortened_and_one_file_comes_whole() {
        let setup = setup();
        let project = setup.project_id;
        let folder = setup.root.join("old-project");
        let names: Vec<String> = (0..60)
            .map(|number| format!("docs/{number:02}.md"))
            .collect();
        let write = |text: &str| {
            for name in &names {
                let body: String = (0..100)
                    .map(|line| format!("{text} {line} of {name}\n"))
                    .collect();
                std::fs::write(folder.join(name), body).unwrap();
            }
        };
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(args)
                .current_dir(&folder)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(done.status.success(), "{args:?}: {done:?}");
        };
        write("before");
        git(&["init", "--quiet"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["add", "--all"]);
        git(&["commit", "--quiet", "-m", "first"]);
        write("after");
        // The person's look saves it as a review.
        crate::project_git_change_set(&setup.state, project).unwrap();
        let setup = seen_with(setup, &[project]);
        let entry = crate::project_review_ledger(&setup.state, project, None).unwrap()[0].id;

        for (action, more) in [
            ("project_git_change_set", json!({})),
            ("project_recap", json!({ "sessionPaths": [] })),
            ("project_review_ledger", json!({})),
            ("project_review_ledger", json!({ "entryId": entry })),
        ] {
            let ask = |file: Option<&str>| {
                let mut args = more.clone();
                args["projectId"] = json!(project);
                if let Some(file) = file {
                    args["filePath"] = json!(file);
                }
                let answer = app_action(&setup, action, args).unwrap();
                let size = answer.to_string().len();
                let changes = answer
                    .get(0)
                    .map_or(answer.clone(), |entry| entry["changeSet"].clone());
                (changes, size)
            };
            let (seen, size) = ask(None);
            assert!(size < 45 * 1024, "{action}: {size}");
            let files = seen["files"].as_array().unwrap();
            assert_eq!(files.len(), 60, "{action}");
            let whole = |file: &Value| file.to_string().contains("after 99 of");
            let cut = files.iter().filter(|file| !whole(file)).count();
            assert!((1..60).contains(&cut), "{action}: {cut}");
            let note = seen["coverage"]["note"].as_str().unwrap();
            assert!(
                note.contains(&format!(
                    "listed without their lines: {cut}. Ask for the rest"
                )) && note.contains("filePath"),
                "{action}: {note}"
            );
            let (seen, _) = ask(Some("docs/59.md"));
            assert_eq!(seen["files"].as_array().unwrap().len(), 1, "{action}");
            assert!(whole(&seen["files"][0]), "{action}");
        }
    }

    /// AI tools as clients: in the running desktop a change runs straight away, with no
    /// question, as the person's own would; Pause and the bigger-changes switch stop it.
    #[test]
    fn app_changes_run_in_the_desktop_without_a_question_and_stop_when_paused() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let db = setup.state.db().unwrap();

        // Add a new folder: it's scanned and the app can see it at once.
        let lost = setup.root.join("lost-folder");
        std::fs::create_dir_all(&lost).unwrap();
        std::fs::write(lost.join("old.log"), "old").unwrap();
        let added = app_action(
            &setup,
            "roots_add",
            json!({ "path": lost.to_string_lossy() }),
        )
        .unwrap();
        let new_project = added["projectId"].as_i64().unwrap();
        let agent_id = db
            .automation_agents()
            .unwrap()
            .into_iter()
            .find(|agent| agent.name == "Test AI app")
            .unwrap()
            .id;
        let agent = db.automation_agent_by_id(agent_id).unwrap().unwrap();
        assert!(agent.project_ids.contains(&new_project));
        // A folder already in Code Hangar is still refused.
        let again = app_action(
            &setup,
            "roots_add",
            json!({ "path": setup.root.join("old-project").to_string_lossy() }),
        )
        .unwrap_err();
        assert!(again.contains("already in Code Hangar"), "{again}");

        // A backup runs straight away into the AI backup folder.
        // The new folder's scan may still be running: the app is told to try again.
        let clock = Instant::now();
        let backup = loop {
            match app_action(
                &setup,
                "mutation_backup_start",
                json!({ "nodeId": setup.project_id }),
            ) {
                Err(busy) if busy.contains("Try again") => {
                    assert!(clock.elapsed() < Duration::from_secs(60), "{busy}");
                    std::thread::sleep(Duration::from_millis(50));
                }
                other => break other.unwrap(),
            }
        };
        assert!(backup["backupId"].is_string() || backup["backupId"].is_number());
        assert!(backups(&setup) >= 2, "the files were copied");

        // Pause stops every change; reading still works.
        db.set_mcp_read_only_mode(true).unwrap();
        let paused = app_action(
            &setup,
            "scan_start",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap_err();
        assert!(paused.contains("Pause"), "{paused}");
        assert!(app_action(
            &setup,
            "project_get",
            json!({ "projectId": setup.project_id })
        )
        .is_ok());
        db.set_mcp_read_only_mode(false).unwrap();
        // So does the bigger-changes switch.
        db.set_mcp_full_control_enabled(false).unwrap();
        assert!(app_action(
            &setup,
            "scan_start",
            json!({ "projectId": setup.project_id })
        )
        .is_err());
    }

    /// From the MCP server process a change is queued; the desktop's worker carries it
    /// out without asking anyone, and the app gets the result.
    #[test]
    fn app_changes_from_the_mcp_server_are_queued_and_done_by_the_desktop() {
        let setup = setup();
        let queued = app_action(
            &setup,
            "scan_start",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued");
        let id = queued["requestId"].as_i64().unwrap();
        ai_requests_tick(&setup.state, &mut |_| panic!("a free change asks nothing")).unwrap();
        let row = setup
            .state
            .db()
            .unwrap()
            .agent_request_get(id)
            .unwrap()
            .unwrap();
        assert_eq!(row.status, "approved", "{row:?}");
        let result: Value = serde_json::from_str(row.result_json.as_deref().unwrap()).unwrap();
        assert!(result["scanJob"].is_string(), "{result}");

        // A queued change for a project outside the app's projects fails at the desktop
        // too: the checks run again there.
        let outside = app_action(&setup, "scan_start", json!({ "projectId": 999_999 }));
        assert!(outside.is_err());
    }

    /// Code Hangar's own state and settings: lists hold only the app's projects, a
    /// folder outside them can't be paused, and folder settings keep their checks.
    #[test]
    fn app_settings_and_lists_stay_inside_the_apps_projects() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        // A second project the app was not given.
        let other_folder = setup.root.join("other-project");
        std::fs::create_dir_all(&other_folder).unwrap();
        std::fs::write(other_folder.join("a.txt"), "a").unwrap();
        add_and_scan(&setup.state, &other_folder);
        let roots = crate::roots_list(&setup.state).unwrap();
        assert!(roots.len() >= 2);

        let listed = app_action(&setup, "roots_list", json!({})).unwrap();
        let listed = listed.as_array().unwrap();
        assert_eq!(listed.len(), 1, "{listed:?}");
        let mine = listed[0]["id"].as_i64().unwrap();
        let other = roots.iter().find(|root| root.id != mine).unwrap().id;

        assert!(app_action(
            &setup,
            "roots_set_enabled",
            json!({ "rootId": other, "enabled": false })
        )
        .is_err());
        assert!(app_action(
            &setup,
            "roots_set_enabled",
            json!({ "rootId": mine, "enabled": false })
        )
        .is_ok());
        assert!(app_action(
            &setup,
            "roots_set_enabled",
            json!({ "rootId": mine, "enabled": true })
        )
        .is_ok());

        // Folder settings keep their checks: never inside a project.
        let inside = app_action(
            &setup,
            "set_ai_request_folder",
            json!({ "setting": "recovery_folder", "folder": setup.root.join("old-project").join("docs").to_string_lossy() }),
        )
        .unwrap_err();
        assert!(inside.contains("outside your projects"), "{inside}");
        let recovery = setup.root.join("ai-recovery");
        std::fs::create_dir_all(&recovery).unwrap();
        let queued = app_action(
            &setup,
            "set_ai_request_folder",
            json!({ "setting": "recovery_folder", "folder": recovery.to_string_lossy() }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued", "{queued}");
        // The person says Yes in Windows.
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        assert!(setup
            .state
            .db()
            .unwrap()
            .ai_request_settings_value()
            .unwrap()
            .recovery_folder
            .unwrap()
            .to_lowercase()
            .ends_with("ai-recovery"));
        let mode = app_action(
            &setup,
            "set_ai_move_delete_in_list",
            json!({ "inList": true }),
        )
        .unwrap();
        assert_eq!(mode["moveDeleteInList"], true);

        // Reads of Code Hangar's own state work; unknown arguments are refused.
        assert!(app_action(&setup, "zones_list", json!({})).is_ok());
        assert!(app_action(&setup, "mcp_read_only_mode", json!({})).is_ok());
        assert!(app_action(&setup, "zones_list", json!({ "all": true })).is_err());
    }

    /// A setting changed through the MCP server is carried out by the desktop worker,
    /// which already holds the policy lock: it must not take it again (that hung).
    #[test]
    fn a_queued_setting_change_runs_under_the_policy_lock_without_waiting_for_itself() {
        let setup = setup();
        let queued = app_action(
            &setup,
            "set_ai_move_delete_in_list",
            json!({ "inList": true }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued");
        let id = queued["requestId"].as_i64().unwrap();
        let (done, waited) = std::sync::mpsc::channel();
        let state = setup.state.clone();
        std::thread::spawn(move || {
            let outcome = ai_requests_tick(&state, &mut |_| Ok(Some(false)));
            let _ = done.send(outcome);
        });
        waited
            .recv_timeout(Duration::from_secs(60))
            .expect("the worker finished instead of waiting for its own lock")
            .unwrap();
        assert_eq!(status(&setup, id), "approved");
        assert!(
            setup
                .state
                .db()
                .unwrap()
                .ai_request_settings_value()
                .unwrap()
                .move_delete_in_list
        );
    }

    fn node_for(setup: &Setup, project_id: i64, relative: &str) -> i64 {
        let db = setup.state.db().unwrap();
        db.nav_node_for_relative_path(project_id, relative)
            .unwrap()
            .or_else(|| {
                db.nav_node_for_relative_path(project_id, &relative.replace('/', "\\"))
                    .unwrap()
            })
            .unwrap_or_else(|| panic!("{relative} was not indexed"))
    }

    /// Private files: the person decides in Windows, naming the app, the file and where
    /// the contents go; a Yes lets the app read that file once; the contents are never
    /// queued or stored; .ssh stays hidden even with a project permission.
    #[test]
    fn private_files_need_the_persons_yes_and_their_contents_are_never_stored() {
        let setup = setup();
        let secret_project = setup.root.join("secret-project");
        std::fs::create_dir_all(secret_project.join(".ssh")).unwrap();
        std::fs::write(secret_project.join(".env"), "API_TOKEN=very-secret-value\n").unwrap();
        std::fs::write(
            secret_project.join(".ssh").join("id_rsa"),
            "PRIVATE KEY MATERIAL\n",
        )
        .unwrap();
        std::fs::write(secret_project.join("README.md"), "# Secret project\n").unwrap();
        let project_id = add_and_scan(&setup.state, &secret_project);
        let db = setup.state.db().unwrap();
        // An app that may read file contents, for this project only.
        let token = "ai-v3-private-token";
        db.automation_register(
            "Private test app",
            &crate::automation_token_hash(token),
            &["read_structure".to_string(), "read_body".to_string()],
            &[project_id],
        )
        .unwrap();
        let app_action = |_: &Setup, action: &str, args: Value| -> Result<Value, String> {
            let response = crate::dispatch_agent_request(
                &setup.state,
                hangar_agent::AgentRequest {
                    protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                    request_id: "ai-v3-private".to_string(),
                    token: Some(token.to_string()),
                    method: hangar_agent::AgentMethod::AppAction,
                    params: json!({ "action": action, "args": args }),
                },
            );
            if response.ok {
                Ok(response.result.unwrap())
            } else {
                Err(response.error.unwrap_or_default())
            }
        };
        let env = node_for(&setup, project_id, ".env");
        // With Code Hangar's window closed, nothing is asked and nothing is allowed.
        setup.state.set_main_window_open(false);
        crate::ai_client_surface::desktop_heartbeat(&setup.state).unwrap();
        let no_window = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
        assert_eq!(no_window["status"], "queued");
        ai_requests_tick(&setup.state, &mut |_| {
            panic!("no question with the window closed")
        })
        .unwrap();
        assert_eq!(
            status(&setup, no_window["requestId"].as_i64().unwrap()),
            "rejected"
        );
        setup.state.set_main_window_open(true);
        db.desktop_heartbeat(chrono::Utc::now().timestamp_millis() - 20_000)
            .unwrap();
        // Private files are read only while Code Hangar is open on this PC.
        let closed = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap_err();
        assert!(closed.contains("must be open"), "{closed}");
        crate::ai_client_surface::desktop_heartbeat(&setup.state).unwrap();
        // Files inside .ssh never enter the catalog, so an app can't even name one.
        for relative in [".ssh/id_rsa", ".ssh\\id_rsa"] {
            assert!(db
                .nav_node_for_relative_path(project_id, relative)
                .unwrap()
                .is_none());
        }

        // The ordinary preview keeps it hidden.
        let preview = app_action(&setup, "file_preview", json!({ "nodeId": env })).unwrap();
        assert!(!preview.to_string().contains("very-secret-value"));

        // Asking queues a question; nothing is revealed yet.
        let queued = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
        assert_eq!(queued["status"], "queued");
        assert!(!queued.to_string().contains("very-secret-value"));
        // No: nothing is allowed.
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();
        assert_eq!(
            status(&setup, queued["requestId"].as_i64().unwrap()),
            "rejected"
        );
        let again = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
        assert_eq!(again["status"], "queued");

        // Yes: the question named the app, the file and where the contents go.
        let mut seen = String::new();
        ai_requests_tick(&setup.state, &mut |question| {
            seen = question.message.clone();
            Ok(Some(true))
        })
        .unwrap();
        assert!(seen.contains("Private test app"), "{seen}");
        assert!(seen.contains(".env"), "{seen}");
        assert!(seen.contains("go to Private test app"), "{seen}");
        let id = again["requestId"].as_i64().unwrap();
        assert_eq!(status(&setup, id), "approved");
        // The decision is recorded, never the contents.
        let row = db.agent_request_get(id).unwrap().unwrap();
        assert!(!format!("{row:?}").contains("very-secret-value"));

        // The next read gets the contents, once.
        let revealed = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
        assert!(
            revealed.to_string().contains("very-secret-value"),
            "{revealed}"
        );
        let once = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
        assert_eq!(once["status"], "queued", "a one-file permission is used up");
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();

        // A project permission until Code Hangar closes: repeated reads work...
        let ask = app_action(
            &setup,
            "allow_private_reads",
            json!({ "projectId": project_id }),
        )
        .unwrap();
        assert_eq!(ask["status"], "queued");
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        for _ in 0..2 {
            let read = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
            assert!(read.to_string().contains("very-secret-value"));
        }
        // Closing Code Hangar ends it at once: its "still open" signal goes quiet.
        let now = chrono::Utc::now().timestamp_millis();
        db.desktop_heartbeat(now - 20_000).unwrap();
        let quiet = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap_err();
        assert!(quiet.contains("must be open"), "{quiet}");
        crate::ai_client_surface::desktop_heartbeat(&setup.state).unwrap();
        // ...and starting the desktop withdraws it.
        crate::ai_client_surface::clear_private_grants(&setup.state).unwrap();
        let after = app_action(&setup, "file_reveal", json!({ "nodeId": env })).unwrap();
        assert_eq!(after["status"], "queued");

        // Pause stops new questions.
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();
        db.set_mcp_read_only_mode(true).unwrap();
        assert!(app_action(&setup, "file_reveal", json!({ "nodeId": env })).is_err());
    }

    /// Programs: an AI app can't approve a project check by itself; the person sees the
    /// command and its risks in Windows the first time, and only a Yes approves it.
    #[test]
    fn approving_a_project_check_for_an_ai_app_asks_the_person_with_the_command_and_risks() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let checked = setup.root.join("checked-project");
        std::fs::create_dir_all(&checked).unwrap();
        std::fs::write(
            checked.join("package.json"),
            r#"{"name":"checked","scripts":{"test":"echo ok"}}"#,
        )
        .unwrap();
        let project_id = add_and_scan(&setup.state, &checked);
        let db = setup.state.db().unwrap();
        let agent_id = db
            .automation_agents()
            .unwrap()
            .into_iter()
            .find(|agent| agent.name == "Test AI app")
            .unwrap()
            .id;
        db.automation_agent_grant_project(agent_id, project_id)
            .unwrap();

        let checks = app_action(
            &setup,
            "project_checks_detect",
            json!({ "projectId": project_id }),
        )
        .unwrap();
        let check = checks
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "npm:test")
            .unwrap_or_else(|| panic!("no npm:test check in {checks}"))
            .clone();
        assert_eq!(check["approved"], false);
        let args = json!({
            "projectId": project_id,
            "checkId": check["id"],
            "fingerprint": check["fingerprint"],
        });

        // Even in the running desktop, the approval waits for the person.
        let queued = app_action(&setup, "project_check_approve", args.clone()).unwrap();
        assert_eq!(queued["status"], "queued");
        // No: nothing is approved.
        let mut seen = String::new();
        ai_requests_tick(&setup.state, &mut |question| {
            seen = question.message.clone();
            Ok(Some(false))
        })
        .unwrap();
        assert!(seen.contains("Test AI app"), "{seen}");
        assert!(seen.contains("npm"), "{seen}");
        assert!(seen.contains("doesn't watch or undo"), "{seen}");
        let again = app_action(
            &setup,
            "project_checks_detect",
            json!({ "projectId": project_id }),
        )
        .unwrap();
        assert!(again.to_string().contains("\"approved\":false"));
        // Running an unapproved check is refused.
        assert!(app_action(
            &setup,
            "project_check_run",
            json!({
                "projectId": project_id,
                "nodeId": project_id,
                "checkId": check["id"],
                "fingerprint": check["fingerprint"],
            }),
        )
        .is_err());

        // Yes: approved.
        let queued = app_action(&setup, "project_check_approve", args).unwrap();
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        assert_eq!(
            status(&setup, queued["requestId"].as_i64().unwrap()),
            "approved"
        );
        let approved = app_action(
            &setup,
            "project_checks_detect",
            json!({ "projectId": project_id }),
        )
        .unwrap();
        assert!(approved
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["id"] == "npm:test" && check["approved"] == true));
        // Withdrawing an approval is a plain change.
        assert!(app_action(
            &setup,
            "project_check_revoke",
            json!({ "projectId": project_id, "checkId": "npm:test" }),
        )
        .is_ok());
    }

    /// Irreversible actions called as app actions take the person's request flow: never
    /// carried out straight away, even in the running desktop.
    #[test]
    fn app_moves_and_deletes_always_wait_for_the_person() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let recovery = setup.root.join("ai-recovery");
        std::fs::create_dir_all(&recovery).unwrap();
        setup
            .state
            .db()
            .unwrap()
            .set_ai_recovery_folder(Some(&recovery.to_string_lossy()))
            .unwrap();
        let notes = setup.root.join("old-project").join("notes.txt");

        let moved = app_action(
            &setup,
            "mutation_move_start",
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap();
        assert_eq!(moved["status"], "queued");
        assert_eq!(moved["kind"], "ai_move");
        assert!(notes.exists(), "nothing moved before the person answers");
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();
        assert_eq!(
            status(&setup, moved["requestId"].as_i64().unwrap()),
            "rejected"
        );
        assert!(notes.exists());

        let deleted = app_action(
            &setup,
            "mutation_delete_start",
            json!({ "nodeId": setup.project_id, "way": "recycle_bin" }),
        )
        .unwrap();
        assert_eq!(deleted["kind"], "ai_delete");
        // The person chose the request list: nothing is asked or done until they open it.
        setup
            .state
            .db()
            .unwrap()
            .set_ai_move_delete_in_list(true)
            .unwrap();
        ai_requests_tick(&setup.state, &mut |_| panic!("the list decides")).unwrap();
        assert_eq!(
            status(&setup, deleted["requestId"].as_i64().unwrap()),
            "pending"
        );
        assert!(notes.exists());
        // A way that doesn't exist is refused before anything is queued.
        assert!(app_action(
            &setup,
            "mutation_delete_start",
            json!({ "nodeId": setup.project_id, "way": "shred" }),
        )
        .is_err());
    }

    /// An app can't add, as a project of its own, a folder holding the person's backups:
    /// not even its old backup folder after moving the setting elsewhere.
    #[test]
    fn an_app_cant_add_a_folder_that_holds_the_persons_backups() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        app_action(
            &setup,
            "mutation_backup_start",
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap();
        let new_backups = setup.root.join("new-ai-backups");
        std::fs::create_dir_all(&new_backups).unwrap();
        app_action(
            &setup,
            "set_ai_request_folder",
            json!({ "setting": "backup_folder", "folder": new_backups.to_string_lossy() }),
        )
        .unwrap();
        // The person says Yes in Windows.
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        let old = setup.root.join("ai-backups");
        let refused = app_action(
            &setup,
            "roots_add",
            json!({ "path": old.to_string_lossy() }),
        )
        .unwrap_err();
        assert!(refused.contains("backups"), "{refused}");
        // Nor Code Hangar's own data folder (its database, copies of other apps' settings).
        let own = app_action(
            &setup,
            "roots_add",
            json!({ "path": setup.root.join("data").to_string_lossy() }),
        )
        .unwrap_err();
        assert!(own.contains("Code Hangar's own data"), "{own}");
    }

    /// An AI app edits a file like the person: the old text is kept as a previous version,
    /// a stale expectedContent changes nothing, and private files can't be edited.
    #[test]
    fn an_app_edits_files_keeping_the_old_copy_and_never_private_ones() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let notes_path = setup.root.join("old-project").join("notes.txt");
        let notes = node_for(&setup, setup.project_id, "notes.txt");

        // Stale: nothing is written.
        assert!(app_action(
            &setup,
            "write_file_content",
            json!({ "nodeId": notes, "content": "new\n", "expectedContent": "something else\n" }),
        )
        .is_err());
        assert_eq!(std::fs::read_to_string(&notes_path).unwrap(), "old notes\n");

        // Current: saved, and the old text is kept.
        app_action(
            &setup,
            "write_file_content",
            json!({ "nodeId": notes, "content": "new notes\n", "expectedContent": "old notes\n" }),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&notes_path).unwrap(), "new notes\n");
        let versions = app_action(
            &setup,
            "edit_snapshots_for_node",
            json!({ "nodeId": notes }),
        )
        .unwrap();
        assert!(!versions.as_array().unwrap().is_empty(), "{versions}");
        assert!(versions.to_string().contains("ai_app"), "{versions}");

        // The old copy can be put back; the text it replaces is kept as another old copy.
        let old_copy = versions.as_array().unwrap()[0]["id"].as_i64().unwrap();
        app_action(
            &setup,
            "edit_snapshot_restore",
            json!({ "snapshotId": old_copy }),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&notes_path).unwrap(), "old notes\n");
        let after = app_action(
            &setup,
            "edit_snapshots_for_node",
            json!({ "nodeId": notes }),
        )
        .unwrap();
        assert!(
            after.as_array().unwrap().len() > versions.as_array().unwrap().len(),
            "{after}"
        );
        // Comparing shows file text, so it needs the read_body permission this app lacks.
        assert!(app_action(
            &setup,
            "edit_snapshot_compare",
            json!({ "snapshotId": old_copy }),
        )
        .is_err());

        // A private file can't be edited.
        std::fs::write(setup.root.join("old-project").join(".env"), "TOKEN=x\n").unwrap();
        let project = setup.root.join("old-project");
        let job = crate::scan_start(
            &setup.state,
            Some(vec![
                crate::roots_list(&setup.state)
                    .unwrap()
                    .iter()
                    .find(|root| {
                        project
                            .to_string_lossy()
                            .to_lowercase()
                            .starts_with(&root.path.to_lowercase())
                    })
                    .unwrap()
                    .id,
            ]),
            Some("balanced".to_string()),
        )
        .unwrap();
        wait_for_scan(&setup.state, job);
        let env = node_for(&setup, setup.project_id, ".env");
        let refused = app_action(
            &setup,
            "write_file_content",
            json!({ "nodeId": env, "content": "TOKEN=y\n", "expectedContent": "TOKEN=x\n" }),
        )
        .unwrap_err();
        assert!(refused.contains("can't be edited"), "{refused}");
        assert_eq!(
            std::fs::read_to_string(setup.root.join("old-project").join(".env")).unwrap(),
            "TOKEN=x\n"
        );
    }

    /// Putting files back from a recovery folder is reversible: an app may do it, only for
    /// files that came from its projects.
    #[test]
    fn an_app_puts_its_projects_files_back_from_recovery() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let recovery = setup.root.join("ai-recovery");
        std::fs::create_dir_all(&recovery).unwrap();
        setup
            .state
            .db()
            .unwrap()
            .set_ai_recovery_folder(Some(&recovery.to_string_lossy()))
            .unwrap();
        let notes = setup.root.join("old-project").join("notes.txt");

        // The person moves the project's files to the recovery folder (an AI move, Yes).
        let moved = app_action(
            &setup,
            "mutation_move_start",
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap();
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        assert_eq!(
            status(&setup, moved["requestId"].as_i64().unwrap()),
            "approved"
        );
        assert!(!notes.exists(), "the file was moved");

        let listed = app_action(
            &setup,
            "mutation_restorable_entries",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap();
        let entry = listed["entries"]
            .as_array()
            .unwrap_or_else(|| panic!("no entries in {listed}"))
            .iter()
            .find(|entry| {
                entry["originalPath"]
                    .as_str()
                    .is_some_and(|path| path.ends_with("notes.txt"))
            })
            .unwrap_or_else(|| panic!("notes.txt not listed in {listed}"))
            .clone();
        let entry_id = entry["id"]
            .as_i64()
            .or_else(|| entry["entryId"].as_i64())
            .expect("entry id");

        // Another app, without this project, can't put it back.
        let other_token = "ai-v3-other-recovery";
        let other_folder = setup.root.join("unrelated");
        std::fs::create_dir_all(&other_folder).unwrap();
        std::fs::write(other_folder.join("u.txt"), "u").unwrap();
        let other_project = add_and_scan(&setup.state, &other_folder);
        setup
            .state
            .db()
            .unwrap()
            .automation_register(
                "Other app",
                &crate::automation_token_hash(other_token),
                &[
                    "read_structure".to_string(),
                    "build_plan".to_string(),
                    "execute_plan".to_string(),
                ],
                &[other_project],
            )
            .unwrap();
        let refused = crate::dispatch_agent_request(
            &setup.state,
            hangar_agent::AgentRequest {
                protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                request_id: "other".to_string(),
                token: Some(other_token.to_string()),
                method: hangar_agent::AgentMethod::AppAction,
                params: json!({ "action": "mutation_restore_start", "args": { "entryId": entry_id } }),
            },
        );
        assert!(!refused.ok);
        assert!(!notes.exists());

        // The app that has the project puts it back.
        app_action(
            &setup,
            "mutation_restore_start",
            json!({ "entryId": entry_id }),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "old notes\n");
    }

    /// Deleting Code Hangar's own data always waits for the person's Windows question: No
    /// changes nothing, Yes does it.
    #[test]
    fn deleting_code_hangars_own_data_asks_the_person_first() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        // A previous version to delete: an AI edit keeps the old text.
        let notes = node_for(&setup, setup.project_id, "notes.txt");
        app_action(
            &setup,
            "write_file_content",
            json!({ "nodeId": notes, "content": "new\n", "expectedContent": "old notes\n" }),
        )
        .unwrap();
        let versions = |setup: &Setup| {
            app_action(setup, "edit_snapshots_for_node", json!({ "nodeId": notes }))
                .unwrap()
                .as_array()
                .unwrap()
                .len()
        };
        assert!(versions(&setup) > 0);

        // Even in the running desktop, deleting versions waits for the person.
        let queued = app_action(
            &setup,
            "project_versions_delete",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued");
        let mut seen = String::new();
        ai_requests_tick(&setup.state, &mut |question| {
            seen = question.message.clone();
            Ok(Some(false))
        })
        .unwrap();
        assert!(seen.contains("previous versions"), "{seen}");
        assert!(versions(&setup) > 0, "No deletes nothing");
        app_action(
            &setup,
            "project_versions_delete",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap();
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        assert_eq!(versions(&setup), 0);

        // Removing the project from the list: No keeps it, Yes removes it (files stay).
        app_action(
            &setup,
            "projects_unregister",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap();
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();
        assert!(crate::project_get(&setup.state, setup.project_id)
            .unwrap()
            .is_some());
        app_action(
            &setup,
            "projects_unregister",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap();
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(true))).unwrap();
        assert!(crate::project_get(&setup.state, setup.project_id)
            .unwrap()
            .is_none());
        assert!(setup.root.join("old-project").join("notes.txt").exists());
    }

    /// The comment writes an AI app reaches through the app actions check its access
    /// generation like the dedicated tool does (with a stale generation 0
    /// they would always be refused).
    #[test]
    fn an_app_action_comment_is_written_with_the_apps_current_access() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let token = "ai-comment-test-token".to_string();
        db.automation_register(
            "Comment app",
            &crate::automation_token_hash(&token),
            &["read_structure", "comments_read", "comments_write"]
                .iter()
                .map(|scope| scope.to_string())
                .collect::<Vec<_>>(),
            &[setup.project_id],
        )
        .unwrap();
        db.set_comment_write_enabled(true).unwrap();
        // "Let AI apps make changes" is off from the start: comments keep their own switch,
        // when they are handed over as well as when they are written.
        db.set_mcp_full_control_enabled(false).unwrap();
        crate::ai_client_surface::desktop_heartbeat(&setup.state).unwrap();
        let response = crate::dispatch_agent_request(
            &setup.state,
            hangar_agent::AgentRequest {
                protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                request_id: "ai-v3-comment".to_string(),
                token: Some(token),
                method: hangar_agent::AgentMethod::AppAction,
                params: json!({
                    "action": "comment_add",
                    "args": {
                        "projectId": setup.project_id,
                        "nodeId": setup.project_id,
                        "body": "Looked at this."
                    }
                }),
            },
        );
        assert!(response.ok, "{:?}", response.error);
        // The AI app's server never writes it; it is handed to the
        // open desktop, which writes it, visibly and recorded.
        assert_eq!(response.result.as_ref().unwrap()["status"], "queued");
        let written = |body: &str| {
            db.comments_for_project_node(setup.project_id, setup.project_id)
                .unwrap()
                .iter()
                .any(|comment| comment.body == body)
        };
        assert!(!written("Looked at this."));
        // The dedicated comment tool is handed over the same way.
        let dedicated = crate::dispatch_agent_request(
            &setup.state,
            hangar_agent::AgentRequest {
                protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                request_id: "ai-v3-comment-dedicated".to_string(),
                token: Some("ai-comment-test-token".to_string()),
                method: hangar_agent::AgentMethod::CommentsAdd,
                params: json!({
                    "projectId": setup.project_id,
                    "nodeId": setup.project_id,
                    "body": "Dedicated note."
                }),
            },
        );
        assert!(dedicated.ok, "{:?}", dedicated.error);
        assert_eq!(dedicated.result.as_ref().unwrap()["status"], "queued");
        assert!(!written("Dedicated note."));

        // The desktop writes them, with "Let AI apps make changes" off too (comments keep
        // their own switch), and records each in the app's history.
        db.set_mcp_full_control_enabled(false).unwrap();
        setup.state.run_ai_actions_here();
        ai_requests_tick(&setup.state, &mut |_| panic!("no question for a comment")).unwrap();
        let started = Instant::now();
        while !(written("Looked at this.") && written("Dedicated note.")) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the desktop didn't write the comments"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let agent = db
            .automation_agents()
            .unwrap()
            .into_iter()
            .find(|agent| agent.name == "Comment app")
            .unwrap();
        let started = Instant::now();
        loop {
            let recorded = db
                .automation_activity_for_agent(agent.id, 50)
                .unwrap()
                .into_iter()
                .filter(|entry| {
                    entry.method == crate::ai_app_activity::APP_ACTION_METHOD
                        && entry.status == "allowed"
                })
                .count();
            if recorded >= 2 {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the comments weren't recorded"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // With the window closed to the clock the desktop still writes them; once Code
        // Hangar is quitting it refuses them.
        setup.state.set_main_window_open(false);
        crate::ai_client_surface::desktop_heartbeat(&setup.state).unwrap();
        let handed = crate::ai_client_surface::comment_write_via_desktop(
            &setup.state,
            &db,
            &agent,
            db.automation_authority_epoch(agent.id).unwrap().unwrap(),
            "comment_add",
            json!({ "projectId": setup.project_id, "nodeId": setup.project_id, "body": "x" }),
        )
        .unwrap();
        assert_eq!(handed["status"], "queued", "{handed}");
        crate::ai_client_surface::desktop_heartbeat_window_closed(&setup.state, true).unwrap();
        let refused = crate::ai_client_surface::comment_write_via_desktop(
            &setup.state,
            &db,
            &agent,
            db.automation_authority_epoch(agent.id).unwrap().unwrap(),
            "comment_add",
            json!({ "projectId": setup.project_id, "nodeId": setup.project_id, "body": "y" }),
        )
        .unwrap_err();
        assert!(refused.contains("Open Code Hangar first"), "{refused}");

        // The last lock, in the write itself, holds whatever was checked before it: the
        // comment switch, Pause and the app's comment permission. A comment never opens the
        // way for anything else while "Let AI apps make changes" is off.
        let file = |app: &AutomationAgentSummary, action: &str| {
            let epoch = db.automation_authority_epoch(app.id).unwrap().unwrap();
            crate::ai_client_surface::queue_change(&db, app, epoch, action, json!({}))
        };
        assert!(file(&agent, "comment_add").is_ok());
        let error = file(&agent, "pin_item").unwrap_err();
        assert!(
            error.contains("\"Let AI apps make changes\" is off"),
            "{error}"
        );
        db.set_comment_write_enabled(false).unwrap();
        let error = file(&agent, "comment_add").unwrap_err();
        assert!(
            error.contains("\"Let AI apps write comments\" is off"),
            "{error}"
        );
        db.set_comment_write_enabled(true).unwrap();
        db.set_mcp_read_only_mode(true).unwrap();
        let error = file(&agent, "comment_edit").unwrap_err();
        assert!(error.contains("Pause all AI changes"), "{error}");
        db.set_mcp_read_only_mode(false).unwrap();
        let other = db
            .automation_agents()
            .unwrap()
            .into_iter()
            .find(|agent| agent.name == "Test AI app")
            .unwrap();
        let error = file(&other, "comment_add").unwrap_err();
        assert!(error.contains("comments_write"), "{error}");
    }

    /// Code Hangar lives near the clock, and AI
    /// apps' acts work with it there, minimized or with its window closed. Only a Code Hangar
    /// that isn't running at all (or is quitting or restarting) refuses them: "Open Code
    /// Hangar first". Reads work either way.
    #[test]
    fn acts_work_near_the_clock_and_are_refused_only_when_code_hangar_is_not_running() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        // Near the clock: its "still running" signal, no window. An act is handed over.
        setup.state.set_main_window_open(false);
        let pin = json!({ "nodeId": setup.project_id, "itemKind": "project" });
        let queued = app_action(&setup, "pin_item", pin.clone()).unwrap();
        assert_eq!(queued["status"], "queued", "{queued}");
        let id = queued["requestId"].as_i64().unwrap();
        // The window closes to the clock: the desktop still carries it out.
        crate::ai_client_surface::desktop_heartbeat_window_closed(&setup.state, false).unwrap();
        assert!(!setup.state.main_window_open());
        ai_requests_tick(&setup.state, &mut |_| panic!("nothing is asked")).unwrap();
        let row = db.agent_request_get(id).unwrap().unwrap();
        assert_eq!(row.status, "approved", "{row:?}");
        // One more handed over, still waiting when Code Hangar quits.
        let late = app_action(&setup, "pin_item", pin.clone()).unwrap()["requestId"]
            .as_i64()
            .unwrap();

        // In the desktop itself, near the clock, an act runs too.
        setup.state.run_ai_actions_here();
        assert!(app_action(&setup, "pin_item", pin.clone()).is_ok());

        // Quitting or restarting: refused at once, the signal ends, nothing more is carried
        // out or written (the waiting one stays as it was; the next session refuses it).
        crate::ai_client_surface::desktop_heartbeat_window_closed(&setup.state, true).unwrap();
        assert!(setup.state.desktop_stopping());
        let error = app_action(&setup, "pin_item", pin).unwrap_err();
        assert!(error.contains("Open Code Hangar first"), "{error}");
        assert!(!error.to_lowercase().contains("window first"), "{error}");
        let now = chrono::Utc::now().timestamp_millis();
        assert!(!db.desktop_open(now, 15_000).unwrap());
        assert_eq!(
            ai_requests_tick(&setup.state, &mut |_| panic!("nothing is asked")).unwrap(),
            0
        );
        assert_eq!(status(&setup, late), "pending");
        assert!(!db.desktop_open(now, 15_000).unwrap());
    }

    /// A request that waits for the person's choice inside Code
    /// Hangar (the request list for moves and deletes, a permanent delete, a key to type)
    /// brings the window up; one Windows asks about, or the worker carries out at once, doesn't.
    #[test]
    fn requests_waiting_for_the_person_inside_code_hangar_are_found() {
        let setup = setup();
        let request = |id: i64, kind: &str, action: Option<&str>| AgentActionRequest {
            id,
            agent_id: Some(7),
            agent_name: "Claude".to_string(),
            kind: kind.to_string(),
            target_comment_id: None,
            proposed_body: None,
            detail: None,
            status: "pending".to_string(),
            created_at: String::new(),
            resolved_at: None,
            current_body: None,
            current_source: None,
            target_kind: None,
            target_id: None,
            project_id: None,
            payload_json: action.map(|action| json!({ "action": action, "args": {} }).to_string()),
            result_json: None,
            cross_scope: false,
        };
        // A comment change the app asked for is approved in Settings › AI assistance.
        assert!(waits_in_window(
            &request(1, "comment_edit", None),
            false,
            false
        ));
        // Moves and deletes wait in the list only when the person chose the list.
        assert!(waits_in_window(&request(1, "ai_move", None), true, false));
        assert!(!waits_in_window(&request(1, "ai_move", None), false, false));
        assert!(waits_in_window(&request(1, "ai_delete", None), true, false));
        // Backups, folders to add and folder settings never wait in the window.
        for kind in ["ai_backup", "ai_add_folder", "ai_setting"] {
            assert!(
                !waits_in_window(&request(1, kind, None), true, false),
                "{kind}"
            );
        }
        // A key to type waits; a permanent delete waits unless the person lets them run.
        assert!(waits_in_window(
            &request(1, "ai_action", Some("request_key_entry")),
            false,
            false
        ));
        let purge = request(1, "ai_action", Some("mutation_final_remove_start"));
        assert!(waits_in_window(&purge, false, false));
        assert!(!waits_in_window(&purge, false, true));
        // Other acts are carried out by the worker.
        assert!(!waits_in_window(
            &request(1, "ai_action", Some("pin_item")),
            true,
            false
        ));
        // Not an app's, or no longer waiting: never.
        let mut person = request(1, "ai_move", None);
        person.agent_id = None;
        assert!(!waits_in_window(&person, true, false));
        let mut done = request(1, "ai_move", None);
        done.status = "approved".to_string();
        assert!(!waits_in_window(&done, true, false));
        // Only requests filed in this desktop session (none before it begins).
        assert!(requests_waiting_in_window(&setup.state).unwrap().is_empty());
        assert!(!crate::ai_client_surface::filed_in_this_session(&request(
            1, "ai_move", None
        )));
    }

    /// A queued act nobody picked up expires after about 2 minutes
    /// instead of running later, unseen; entries the person keeps in their own lists don't.
    #[test]
    fn a_queued_act_expires_unless_it_waits_in_the_persons_list() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let pin = json!({ "nodeId": setup.project_id, "itemKind": "project" });
        let queued = app_action(&setup, "pin_item", pin).unwrap();
        let id = queued["requestId"].as_i64().unwrap();
        let row = db.agent_request_get(id).unwrap().unwrap();
        let created = chrono::DateTime::parse_from_rfc3339(&row.created_at)
            .unwrap()
            .timestamp_millis();
        let expires = db.agent_request_expires_at_ms(id).unwrap().unwrap();
        assert!(
            (expires - created - 120_000).abs() < 5_000,
            "{expires} vs {created}"
        );
        // One the desktop is asking the person about doesn't expire while they decide.
        let asked = app_action(
            &setup,
            "pin_item",
            json!({ "nodeId": setup.project_id, "itemKind": "project" }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        assert!(db.agent_request_picked_up(asked, created).unwrap());
        assert_eq!(db.agent_request_expires_at_ms(asked).unwrap(), None);
        // Not picked up in time (the desktop was closed): closed as expired, not carried out.
        db.agent_requests_expire(expires + 1).unwrap();
        let row = db.agent_request_get(id).unwrap().unwrap();
        assert_eq!(row.status, "rejected");
        assert!(row
            .result_json
            .unwrap_or_default()
            .contains("request_expired"));
        assert!(db
            .ai_requests_waiting(expires + 1, 0)
            .unwrap()
            .iter()
            .all(|(waiting, _, _)| *waiting != id));
    }

    /// The waiting list is read once per pass, and a question can
    /// stay open past a later request's time. That request is not carried out once its time
    /// ran out (with or without a question of its own); and one whose question couldn't be
    /// shown (another held the slot) keeps its expiry.
    #[test]
    fn a_request_that_expired_during_an_earlier_question_is_not_carried_out() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let folder_act = |name: &str| {
            let folder = setup.root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let queued = app_action(
                &setup,
                "set_ai_request_folder",
                json!({ "setting": "recovery_folder", "folder": folder.to_string_lossy() }),
            )
            .unwrap();
            assert_eq!(queued["status"], "queued", "{queued}");
            queued["requestId"].as_i64().unwrap()
        };
        let slot_busy = folder_act("recovery-first");
        let later_question = folder_act("recovery-later");
        let scan = app_action(
            &setup,
            "scan_start",
            json!({ "projectId": setup.project_id }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        let first_expiry = db.agent_request_expires_at_ms(slot_busy).unwrap();
        assert!(first_expiry.is_some());
        let expire_now = |id: i64| {
            assert!(db
                .agent_request_picked_up(id, chrono::Utc::now().timestamp_millis())
                .unwrap());
            db.agent_request_put_back(id, 1).unwrap();
        };
        let mut asked = Vec::new();
        ai_requests_tick(&setup.state, &mut |question| {
            asked.push(question.request_id);
            if question.request_id == slot_busy {
                // While this pass waited on the first question, the later requests' two
                // minutes ran out. The slot was busy, so nobody saw the first one.
                expire_now(later_question);
                expire_now(scan);
            }
            Ok(None)
        })
        .unwrap();
        // The expired question wasn't shown, and neither expired request was picked up
        // (which would have kept it from ever expiring) or carried out.
        assert_eq!(asked, vec![slot_busy]);
        for id in [later_question, scan] {
            assert_eq!(status(&setup, id), "pending");
            assert_eq!(db.agent_request_expires_at_ms(id).unwrap(), Some(1));
        }
        // Nobody saw the first question: its expiry is as it was.
        assert_eq!(status(&setup, slot_busy), "pending");
        assert_eq!(
            db.agent_request_expires_at_ms(slot_busy).unwrap(),
            first_expiry
        );
        db.agent_requests_expire(chrono::Utc::now().timestamp_millis())
            .unwrap();
        for id in [later_question, scan] {
            let row = db.agent_request_get(id).unwrap().unwrap();
            assert_eq!(row.status, "rejected");
            assert!(row
                .result_json
                .unwrap_or_default()
                .contains("request_expired"));
        }
        assert_eq!(status(&setup, slot_busy), "pending");
        // Picking up is refused for an expired request and for one no longer waiting.
        let first_expiry = first_expiry.unwrap();
        assert!(!db
            .agent_request_picked_up(scan, chrono::Utc::now().timestamp_millis())
            .unwrap());
        assert!(!db.agent_request_picked_up(slot_busy, first_expiry).unwrap());
        assert!(db
            .agent_request_picked_up(slot_busy, first_expiry - 1)
            .unwrap());
        // Answered: picked up for good.
        ai_requests_tick(&setup.state, &mut |_| Ok(Some(false))).unwrap();
        assert_eq!(status(&setup, slot_busy), "rejected");
    }

    /// A look at the window taken just before it closed, or before a
    /// restart or quit, can't say "open" after it; and nothing re-asserts the "still running"
    /// signal once Code Hangar is restarting or quitting. Closing to the clock keeps it.
    #[test]
    fn the_window_signal_is_not_reasserted_after_a_close_restart_or_quit() {
        let setup = setup();
        let state = &setup.state;
        let db = state.db().unwrap();
        let now = || chrono::Utc::now().timestamp_millis();
        crate::ai_client_surface::desktop_heartbeat(state).unwrap();
        // A look taken before a close.
        let seen = state.main_window_epoch();
        crate::ai_client_surface::desktop_heartbeat_window_closed(state, false).unwrap();
        assert_eq!(state.report_main_window(true, seen), (false, false));
        assert!(!state.main_window_open());
        // Closed to the clock: Code Hangar still runs, and says so.
        assert!(db.desktop_open(now(), 15_000).unwrap());
        assert!(!state.desktop_stopping());
        crate::ai_client_surface::desktop_heartbeat(state).unwrap();
        assert!(db.desktop_open(now(), 15_000).unwrap());
        // The window opened again: a fresh look counts.
        let seen = state.main_window_epoch();
        assert_eq!(state.report_main_window(true, seen), (true, true));
        // Restart or quit: no look and no beat brings either signal back.
        let seen = state.main_window_epoch();
        crate::ai_client_surface::desktop_heartbeat_window_closed(state, true).unwrap();
        assert!(state.desktop_stopping());
        assert!(!state.report_main_window(true, seen).0);
        assert!(!state.report_main_window(true, state.main_window_epoch()).0);
        crate::ai_client_surface::desktop_heartbeat(state).unwrap();
        assert!(!state.main_window_open());
        assert!(!db.desktop_open(now(), 15_000).unwrap());
        // The restart couldn't start the new Code Hangar, so this one
        // carries on: acts and the person's approvals work again, and the signal comes back.
        let stale = state.main_window_epoch();
        state.desktop_stop_cancelled();
        assert!(!state.desktop_stopping());
        assert!(crate::ai_client_surface::desktop_must_be_running(state).is_ok());
        // A look taken before the cancel still can't say "open"; a fresh one can.
        assert!(!state.report_main_window(true, stale).0);
        assert!(state.report_main_window(true, state.main_window_epoch()).0);
        crate::ai_client_surface::desktop_heartbeat(state).unwrap();
        assert!(db.desktop_open(now(), 15_000).unwrap());
    }

    /// A queued act filed before this desktop session started is
    /// refused, whatever its age.
    #[test]
    fn an_act_filed_before_this_session_is_refused() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let pin = json!({ "nodeId": setup.project_id, "itemKind": "project" });
        let queued = app_action(&setup, "pin_item", pin).unwrap();
        let id = queued["requestId"].as_i64().unwrap();
        let row = db.agent_request_get(id).unwrap().unwrap();
        // The session began after it was filed: the last earlier id is at least its own.
        let last_earlier = db.agent_request_max_id().unwrap();
        assert!(last_earlier >= id);
        assert!(crate::ai_client_surface::filed_before(
            &row,
            Some(last_earlier)
        ));
        assert!(!crate::ai_client_surface::filed_before(&row, Some(id - 1)));
        assert!(!crate::ai_client_surface::filed_before(&row, None));
        // The clock plays no part. A row whose recorded time is far
        // in the future (clock set back since) or unreadable is judged by its id alone.
        let mut future = row.clone();
        future.created_at = "2999-01-01T00:00:00Z".to_string();
        assert!(crate::ai_client_surface::filed_before(
            &future,
            Some(last_earlier)
        ));
        assert!(!crate::ai_client_surface::filed_before(
            &future,
            Some(id - 1)
        ));
        let mut unreadable = row.clone();
        unreadable.created_at = "not a time".to_string();
        assert!(!crate::ai_client_surface::filed_before(
            &unreadable,
            Some(id - 1)
        ));
        // A request filed after the session began is newer than every earlier id.
        let later = app_action(
            &setup,
            "pin_item",
            json!({ "nodeId": setup.project_id, "itemKind": "project" }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        let later_row = db.agent_request_get(later).unwrap().unwrap();
        assert!(!crate::ai_client_surface::filed_before(
            &later_row,
            Some(last_earlier)
        ));
    }

    /// An app reading a conversation's recorded changes sees only
    /// files inside its own projects, and never a private or protected one; the rest is
    /// counted, never named.
    #[test]
    fn an_apps_change_set_keeps_only_its_projects_ordinary_files() {
        let setup = setup();
        let other = setup.root.join("other-project");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x.txt"), "x").unwrap();
        let _other_id = add_and_scan(&setup.state, &other);
        let db = setup.state.db().unwrap();
        let agent = db
            .automation_agents()
            .unwrap()
            .into_iter()
            .find(|agent| agent.name == "Test AI app")
            .unwrap();
        let mine = setup.root.join("old-project");
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let edit = || hangar_core::SessionChangeEdit {
            source: "test".to_string(),
            summary: "test".to_string(),
            provenance: None,
            confidence: None,
            reality: None,
            request: None,
            hunks: Vec::new(),
            added_lines: 1,
            removed_lines: 0,
        };
        let file = |p: String| hangar_core::SessionFileChange {
            path: p,
            added_lines: 1,
            removed_lines: 0,
            edits: vec![edit()],
            reality: None,
            had_other_names: false,
        };
        let mut change_set = crate::session_changes::unsupported_change_set("chat.jsonl".into());
        change_set.files = vec![
            file(path(&mine.join("notes.txt"))),
            file(path(&mine.join(".env"))),
            file(path(&mine.join("keys").join("server.pem"))),
            file(path(&mine.join(".git").join("config"))),
            file(path(&mine.join("node_modules").join("a.js"))),
            file(path(&other.join("x.txt"))),
            file("C:\\Windows\\win.ini".to_string()),
            file("docs\\a.md".to_string()),
            file("..\\other-project\\x.txt".to_string()),
            // Rooted elsewhere (WSL, a bare root): never read as inside the project.
            file("/notes.txt".to_string()),
            file(r"\notes.txt".to_string()),
        ];
        // Linked to the app's project: a relative path is read against it.
        let safe = crate::ai_client_surface::app_safe_change_set(
            &setup.state,
            &agent,
            &[setup.project_id],
            change_set.clone(),
        )
        .unwrap();
        let kept: Vec<&str> = safe.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            kept,
            vec![path(&mine.join("notes.txt")).as_str(), "docs\\a.md"],
            "{kept:?}"
        );
        assert_eq!(safe.edit_count, 2);
        assert_eq!(safe.omitted_records, 9);
        // Not linked to the app's project: a relative path can't be placed, so it's left out.
        let unlinked =
            crate::ai_client_surface::app_safe_change_set(&setup.state, &agent, &[], change_set)
                .unwrap();
        assert_eq!(unlinked.files.len(), 1);
    }

    /// The AI app's server has no online AI, so it hands those reads to the window: the
    /// window's worker carries them out (any Windows question they cause says an AI app
    /// asked), with the app's access checked again; Pause stops them like any request.
    #[cfg(feature = "online_ai")]
    #[test]
    fn a_read_handed_to_the_window_runs_there_and_pause_stops_it() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        // In the window itself it simply runs.
        assert!(app_action(&setup, "ai_provider_get", json!({})).unwrap()["mode"].is_string());

        let agent = db.automation_agents().unwrap().into_iter().next().unwrap();
        let epoch = db.automation_authority_epoch(agent.id).unwrap().unwrap();
        let queue = |action: &str, args: Value| {
            crate::ai_client_surface::queue_change(&db, &agent, epoch, action, args).unwrap()
                ["requestId"]
                .as_i64()
                .unwrap()
        };
        // Not a status read (those run while paused, see STATUS_READS).
        let read = queue("decision_provider_get", json!({}));
        // This app has no read_body permission: refused when the window carries it out.
        let notes = node_for(&setup, setup.project_id, "notes.txt");
        let refused = queue("ai_explain_preview", json!({ "nodeId": notes }));

        // Paused: the window starts nothing, and nothing new can be filed.
        db.set_mcp_read_only_mode(true).unwrap();
        assert_eq!(
            ai_requests_tick(&setup.state, &mut |_| panic!("paused")).unwrap(),
            0
        );
        assert_eq!(status(&setup, read), "pending");
        assert!(crate::ai_client_surface::queue_change(
            &db,
            &agent,
            epoch,
            "decision_provider_get",
            json!({})
        )
        .is_err());
        db.set_mcp_read_only_mode(false).unwrap();

        let started =
            ai_requests_tick(&setup.state, &mut |_| panic!("a read asks nobody")).unwrap();
        assert_eq!(started, 2);
        let clock = Instant::now();
        while ["pending", "processing"].contains(&status(&setup, read).as_str())
            || ["pending", "processing"].contains(&status(&setup, refused).as_str())
        {
            assert!(
                clock.elapsed() < Duration::from_secs(30),
                "reads never finished"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(status(&setup, read), "approved");
        let row = db.agent_request_get(read).unwrap().unwrap();
        assert!(row.result_json.unwrap_or_default().contains("source"));
        assert_eq!(status(&setup, refused), "rejected");
        // Each runs once: the next pass starts nothing.
        assert_eq!(
            ai_requests_tick(&setup.state, &mut |_| panic!("nothing left")).unwrap(),
            0
        );
    }

    /// Nothing corrects an AI app's answer later, so it holds what is true now.
    #[test]
    fn an_app_is_never_given_an_old_answer_about_recent_use() {
        let setup = setup();
        let project = setup.root.join("old-project");
        crate::remember_past_app_use(&setup.state, &project.to_string_lossy());
        let shown = crate::projects_list_lite(&setup.state).unwrap();
        let shown = shown.iter().find(|item| item.id == setup.project_id);
        assert!(shown.unwrap().is_current, "the window shows what it knew");

        let told = app_action(&setup, "projects_list_lite", json!({})).unwrap();
        assert_eq!(told[0]["id"].as_i64(), Some(setup.project_id));
        assert_eq!(told[0]["isCurrent"], json!(false), "{told}");
        assert_eq!(told[0]["app"], json!(null), "{told}");
    }

    /// Finding files by name searches every project but answers only with the app's own.
    #[test]
    fn quick_open_and_recent_changes_stay_inside_the_apps_projects() {
        let setup = setup();
        let other = setup.root.join("someone-elses");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("notes.txt"), "theirs").unwrap();
        let other_id = add_and_scan(&setup.state, &other);

        let found = app_action(&setup, "quick_open", json!({ "query": "notes" })).unwrap();
        let found = found.as_array().unwrap();
        assert!(!found.is_empty(), "the app's own notes.txt is found");
        assert!(found
            .iter()
            .all(|item| item["projectId"].as_i64() == Some(setup.project_id)));

        assert!(app_action(
            &setup,
            "recent_file_changes",
            json!({ "projectId": other_id })
        )
        .is_err());
        assert!(app_action(
            &setup,
            "recent_file_changes",
            json!({ "projectId": setup.project_id })
        )
        .unwrap()
        .is_array());
    }

    /// A read the window had started when Code Hangar closed is closed as failed at the
    /// next start (the app gets an answer, its request limit isn't used up); a claimed
    /// change is left alone, never run again.
    #[test]
    fn reads_left_started_are_closed_and_changes_are_left_alone() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let agent = db.automation_agents().unwrap().into_iter().next().unwrap();
        let epoch = db.automation_authority_epoch(agent.id).unwrap().unwrap();
        let queue = |action: &str, args: Value| {
            crate::ai_client_surface::queue_change(&db, &agent, epoch, action, args).unwrap()
                ["requestId"]
                .as_i64()
                .unwrap()
        };
        let read = queue("ai_provider_get", json!({}));
        let change = queue(
            "pin_item",
            json!({ "nodeId": setup.project_id, "itemKind": "project" }),
        );
        for id in [read, change] {
            assert!(db
                .agent_request_transition(id, "pending", "processing")
                .unwrap());
        }
        assert_eq!(
            crate::ai_client_surface::close_interrupted_reads(&setup.state).unwrap(),
            1
        );
        assert_eq!(status(&setup, read), "rejected");
        assert_eq!(status(&setup, change), "processing");
        // Closed straight from claimed: a waiting request is never closed this way.
        let waiting = queue("ai_provider_get", json!({}));
        assert!(db
            .agent_request_fail_claimed_with_audit(
                waiting,
                Some(agent.id),
                &agent.name,
                "ai_action",
                "test"
            )
            .unwrap()
            .is_none());
        assert_eq!(status(&setup, waiting), "pending");
    }

    /// A file also held by a project the app wasn't given (one nested inside its own)
    /// keeps its text to that project: no preview, no search snippet, no private read.
    #[test]
    fn a_file_shared_with_a_withheld_project_keeps_its_text() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let other = setup.root.join("someone-elses");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x.txt"), "x").unwrap();
        let other_id = add_and_scan(&setup.state, &other);
        let notes = node_for(&setup, setup.project_id, "notes.txt");
        let a_md = node_for(&setup, setup.project_id, "docs/a.md");
        // notes.txt is also an item of the other project, as a nested project's file is.
        db.with_recovery_writer(|conn| {
            conn.execute(
                "INSERT INTO nav_item(project_id, node_id, path, display_path, display_name,
                                      item_kind, priority, sort_key, is_markdown)
                 VALUES(?1, ?2, 'notes.txt', 'notes.txt', 'notes.txt', 'file', 0, 'notes.txt', 0)",
                rusqlite::params![other_id, notes],
            )?;
            Ok(())
        })
        .unwrap();
        let token = "ai-reader-test-token".to_string();
        db.automation_register(
            "Reader app",
            &crate::automation_token_hash(&token),
            &["read_structure", "read_body"]
                .iter()
                .map(|scope| scope.to_string())
                .collect::<Vec<_>>(),
            &[setup.project_id],
        )
        .unwrap();
        let reader = |action: &str, args: Value| {
            let response = crate::dispatch_agent_request(
                &setup.state,
                hangar_agent::AgentRequest {
                    protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                    request_id: "ai-v3-reader".to_string(),
                    token: Some(token.clone()),
                    method: hangar_agent::AgentMethod::AppAction,
                    params: json!({ "action": action, "args": args }),
                },
            );
            if response.ok {
                Ok(response.result.unwrap())
            } else {
                Err(response.error.unwrap_or_default())
            }
        };
        // Its own file reads normally; the shared one doesn't.
        assert!(reader(
            "file_preview",
            json!({ "nodeId": a_md, "projectId": setup.project_id })
        )
        .is_ok());
        let refused = reader(
            "file_preview",
            json!({ "nodeId": notes, "projectId": setup.project_id }),
        )
        .unwrap_err();
        assert!(refused.contains("wasn't given"), "{refused}");
        assert!(reader("file_reveal", json!({ "nodeId": notes })).is_err());
        let found = reader(
            "search_documents",
            json!({ "projectId": setup.project_id, "query": "notes" }),
        )
        .unwrap();
        assert!(
            found["hits"]
                .as_array()
                .unwrap()
                .iter()
                .all(|hit| hit["nodeId"].as_i64() != Some(notes)),
            "{found}"
        );
    }

    /// Register an app with `scopes` on `projects` and return a caller for its token.
    fn reader_app<'a>(
        setup: &'a Setup,
        name: &str,
        scopes: &[&str],
        projects: &[i64],
    ) -> impl Fn(hangar_agent::AgentMethod, Value) -> Result<Value, String> + 'a {
        let token = format!("{name}-token");
        setup
            .state
            .db()
            .unwrap()
            .automation_register(
                name,
                &crate::automation_token_hash(&token),
                &scopes
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                projects,
            )
            .unwrap();
        move |method, params| {
            let response = crate::dispatch_agent_request(
                &setup.state,
                hangar_agent::AgentRequest {
                    protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                    request_id: "content-gate-test".to_string(),
                    token: Some(token.clone()),
                    method,
                    params,
                },
            );
            if response.ok {
                Ok(response.result.unwrap_or(Value::Null))
            } else {
                Err(response.error.unwrap_or_default())
            }
        }
    }

    fn action_params(action: &str, args: Value) -> Value {
        json!({ "action": action, "args": args })
    }

    /// "See project files and folders" (read_structure) promises names, sizes and dates,
    /// never what's inside: no README text, run command read from a manifest, matched or
    /// quoted body text reaches an app without read_body, through any read it can call.
    /// With read_body the summary and search read the text as before.
    #[test]
    fn read_structure_alone_returns_no_file_text() {
        let setup = setup();
        let project = setup.root.join("canary-project");
        std::fs::create_dir_all(project.join("docs")).unwrap();
        std::fs::write(
            project.join("README.md"),
            "# Readmetitlecanary\n\nReadmeexcerptcanary describes the project.\n",
        )
        .unwrap();
        std::fs::write(
            project.join("package.json"),
            r#"{"name":"pkgnamecanary","scripts":{"dev":"vite","test":"echo scriptcanary"}}"#,
        )
        .unwrap();
        std::fs::write(
            project.join("docs").join("guide.md"),
            "# Headingcanary\n\nBodycanary paragraph.\n",
        )
        .unwrap();
        let project_id = add_and_scan(&setup.state, &project);
        let canaries = [
            "Readmetitlecanary",
            "Readmeexcerptcanary",
            "pkgnamecanary",
            "scriptcanary",
            "npm run",
            "Headingcanary",
            "Bodycanary",
        ];
        let no_canary = |what: &str, answer: &Result<Value, String>| {
            let text = match answer {
                Ok(value) => value.to_string(),
                Err(error) => error.clone(),
            };
            for canary in canaries {
                assert!(
                    !text
                        .to_ascii_lowercase()
                        .contains(&canary.to_ascii_lowercase()),
                    "{what} returned {canary}: {text}"
                );
            }
        };
        let structure = reader_app(
            &setup,
            "Structure app",
            &["read_structure", "build_plan", "execute_plan"],
            &[project_id],
        );
        let act = |action: &str, args: Value| {
            structure(
                hangar_agent::AgentMethod::AppAction,
                action_params(action, args),
            )
        };

        // The summary keeps what file names say, and nothing a file says.
        let summary = act(
            "project_context_summary",
            json!({ "projectId": project_id }),
        );
        no_canary("project_context_summary", &summary);
        let summary = summary.unwrap();
        assert_eq!(summary["readmeTitle"], Value::Null);
        assert_eq!(summary["readmeExcerpt"], Value::Null);
        assert_eq!(summary["kinds"], json!(["Node.js"]));
        assert_eq!(summary["markdownFiles"], json!(["README.md"]));

        // Search matches names and paths only: a word of the text finds nothing, a file
        // name finds the file, with its name as title and no snippet.
        for query in ["bodycanary", "headingcanary", "readmeexcerptcanary"] {
            let found = act(
                "search_documents",
                json!({ "projectId": project_id, "query": query }),
            );
            no_canary("search_documents", &found);
            assert_eq!(found.unwrap()["hits"], json!([]), "{query}");
        }
        let by_name = act(
            "search_documents",
            json!({ "projectId": project_id, "query": "guide" }),
        );
        no_canary("search_documents by name", &by_name);
        let hits = by_name.unwrap()["hits"].as_array().unwrap().clone();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0]["title"], "guide.md");
        assert_eq!(hits[0]["snippet"], "");

        // Every other read this app can make about the project.
        for (action, args) in [
            ("projects_list", json!({})),
            ("projects_list_lite", json!({})),
            ("project_get", json!({ "projectId": project_id })),
            ("project_context_files", json!({ "projectId": project_id })),
            ("project_nav_tree", json!({ "projectId": project_id })),
            ("project_nav_children", json!({ "projectId": project_id })),
            ("project_git_status", json!({ "projectId": project_id })),
            ("project_checks_detect", json!({ "projectId": project_id })),
            ("cli_shortcut_state", json!({ "projectId": project_id })),
            ("recent_file_changes", json!({ "projectId": project_id })),
            (
                "mutation_restorable_entries",
                json!({ "projectId": project_id }),
            ),
            (
                "project_recoverable_summary",
                json!({ "projectId": project_id }),
            ),
            ("quick_open", json!({ "query": "guide" })),
            ("pinned_items_list", json!({})),
            ("recent_items_list", json!({})),
            ("roots_list", json!({})),
            ("project_review_checkpoints", json!({})),
        ] {
            no_canary(action, &act(action, args));
        }
        for (method, params) in [
            (
                hangar_agent::AgentMethod::AgentProjectContext,
                json!({ "projectId": project_id }),
            ),
            (
                hangar_agent::AgentMethod::ListContextFiles,
                json!({ "projectId": project_id }),
            ),
            (
                hangar_agent::AgentMethod::ListProjectNav,
                json!({ "projectId": project_id }),
            ),
            (hangar_agent::AgentMethod::ListCatalog, json!({})),
        ] {
            no_canary(&format!("{method:?}"), &structure(method, params));
        }

        // With read_body the text is there, as before.
        let reader = reader_app(
            &setup,
            "Body app",
            &["read_structure", "read_body"],
            &[project_id],
        );
        let read = |action: &str, args: Value| {
            reader(
                hangar_agent::AgentMethod::AppAction,
                action_params(action, args),
            )
            .unwrap()
        };
        let summary = read(
            "project_context_summary",
            json!({ "projectId": project_id }),
        );
        assert_eq!(summary["readmeTitle"], "Readmetitlecanary");
        assert!(summary["runCommands"]
            .as_array()
            .unwrap()
            .contains(&json!("npm run dev")));
        let found = read(
            "search_documents",
            json!({ "projectId": project_id, "query": "bodycanary" }),
        );
        let hits = found["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1, "{found}");
        assert!(hits[0]["snippet"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .contains("bodycanary"));
    }

    /// What a withheld project holds never shows in an app's own lists: not by taking the
    /// place of its docs, nor in a total that changes with the limit.
    #[test]
    fn a_withheld_project_takes_no_place_in_an_apps_lists() {
        let setup = setup();
        let outer = setup.root.join("theirs");
        let mine = outer.join("mine");
        for n in 0..7 {
            let old = mine.join(format!("old-{n}"));
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join("a.dat"), "x".repeat(20_000 + n)).unwrap();
        }
        std::fs::write(outer.join("README.md"), "# theirs\n").unwrap();
        let mine_id = add_and_scan(&setup.state, &mine);
        let app = reader_app(&setup, "Inner", &["read_structure"], &[mine_id]);
        let forgotten = |limit: usize| {
            app(
                hangar_agent::AgentMethod::AppAction,
                json!({ "action": "lost_project_candidates", "args": {
                    "projectId": mine_id, "limit": limit, "minSizeBytes": 0, "includePartial": true
                } }),
            )
            .unwrap()["total"]
                .as_i64()
                .unwrap()
        };
        assert!(forgotten(200) > 1);
        add_and_scan(&setup.state, &outer);
        assert_eq!(forgotten(1), forgotten(200));

        // The other way round: more docs than fit, in a project inside the app's own.
        let own = setup.root.join("old-project");
        let agents = own.join("Private").join(".claude").join("agents");
        std::fs::create_dir_all(&agents).unwrap();
        for n in 0..90 {
            std::fs::write(agents.join(format!("helper-{n}.md")), "# Helper\n").unwrap();
        }
        std::fs::write(own.join("NOTES.md"), "# Notes\n").unwrap();
        add_and_scan(&setup.state, &own.join("Private"));
        add_and_scan(&setup.state, &own);
        let app = reader_app(&setup, "Outer", &["read_structure"], &[setup.project_id]);
        let docs = app(
            hangar_agent::AgentMethod::AppAction,
            json!({ "action": "project_context_files", "args": { "projectId": setup.project_id } }),
        )
        .unwrap();
        let docs = docs["contextFiles"].as_array().unwrap();
        assert!(!docs.is_empty());
        assert!(!json!(docs).to_string().contains("helper-"), "{docs:?}");
    }

    /// `markdown read` (AgentReadBody) keeps a file of a project nested inside the app's
    /// own, that it wasn't given, to that project, like the file_preview action does; a
    /// read grant the person approved for that exact file still reads it.
    #[test]
    fn body_read_refuses_a_file_of_a_nested_ungranted_project() {
        let setup = setup();
        let db = setup.state.db().unwrap();
        let outer = setup.root.join("old-project");
        let private = outer.join("Private");
        std::fs::create_dir_all(&private).unwrap();
        // An ordinary file (not one Code Hangar treats as private by its name).
        std::fs::write(private.join("plan.md"), "# Nestedcanary\n\nnested body\n").unwrap();
        let private_id = add_and_scan(&setup.state, &private);
        // Scan the outer project again so it lists Private\plan.md too.
        assert_eq!(add_and_scan(&setup.state, &outer), setup.project_id);
        let secret = node_for(&setup, setup.project_id, "Private/plan.md");
        let memberships = db.node_project_ids(secret).unwrap();
        assert!(
            memberships.contains(&setup.project_id) && memberships.contains(&private_id),
            "{memberships:?}"
        );
        let a_md = node_for(&setup, setup.project_id, "docs/a.md");
        let reader = reader_app(
            &setup,
            "Outer reader",
            &["read_structure", "read_body"],
            &[setup.project_id],
        );
        let body = |node_id: i64| {
            reader(
                hangar_agent::AgentMethod::AgentReadBody,
                json!({ "nodeId": node_id }),
            )
        };

        // Its own file reads, with the project it holds it through.
        let own = body(a_md).unwrap();
        assert_eq!(own["projectId"].as_i64(), Some(setup.project_id));
        assert_eq!(own["state"], "ready", "{own}");
        // The nested project's file is refused on both routes, and nothing of it returns.
        let refused = body(secret).unwrap_err();
        assert!(refused.contains("wasn't given"), "{refused}");
        assert!(!refused.contains("Nestedcanary"));
        let refused = reader(
            hangar_agent::AgentMethod::AppAction,
            action_params("file_preview", json!({ "nodeId": secret })),
        )
        .unwrap_err();
        assert!(refused.contains("wasn't given"), "{refused}");

        // The person approved this app reading this exact file: that approval stands.
        let agent = db
            .automation_agents()
            .unwrap()
            .into_iter()
            .find(|agent| agent.name == "Outer reader")
            .unwrap();
        db.automation_grant_read(
            agent.id,
            secret,
            chrono::Utc::now().timestamp_millis() + 60_000,
        )
        .unwrap();
        let granted = body(secret).unwrap();
        assert!(granted.to_string().contains("Nestedcanary"), "{granted}");
        assert_eq!(granted["projectId"].as_i64(), Some(setup.project_id));
    }

    /// The node_relationships action gives the dedicated tool's answer: a link into a
    /// project the app wasn't given is left out on both routes, and the evidence text
    /// (copied from the linking file) only reaches an app that may read file contents.
    #[test]
    fn node_relationships_match_on_both_routes_and_keep_evidence_to_read_body() {
        let setup = setup();
        let target = setup.root.join("target-proj");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("t.md"), "# T\n").unwrap();
        let linker = setup.root.join("linker-proj");
        std::fs::create_dir_all(linker.join("docs")).unwrap();
        std::fs::write(linker.join("docs").join("b.md"), "# B\n").unwrap();
        std::fs::write(
            linker.join("docs").join("a.md"),
            "# A\n\n[Evidencelocalcanary](b.md) and [Evidencecrosscanary](../../target-proj/t.md)\n\n[gone](missing-Targetcanary.md)\n",
        )
        .unwrap();
        let target_id = add_and_scan(&setup.state, &target);
        let linker_id = add_and_scan(&setup.state, &linker);
        let a_md = node_for(&setup, linker_id, "docs/a.md");
        let b_md = node_for(&setup, linker_id, "docs/b.md");

        // Not vacuous: unfiltered, the link into the other project is there.
        let unfiltered = crate::node_relationships(&setup.state, linker_id, a_md).unwrap();
        assert!(
            unfiltered
                .outgoing
                .iter()
                .any(|edge| edge.project_id == target_id),
            "{unfiltered:?}"
        );

        let params = json!({ "projectId": linker_id, "nodeId": a_md });
        for (name, scopes, evidence) in [
            ("Graph app", &["read_structure", "read_graph"][..], false),
            (
                "Graph body app",
                &["read_structure", "read_graph", "read_body"][..],
                true,
            ),
        ] {
            let app = reader_app(&setup, name, scopes, &[linker_id]);
            let dedicated =
                app(hangar_agent::AgentMethod::NodeRelationships, params.clone()).unwrap();
            let action = app(
                hangar_agent::AgentMethod::AppAction,
                action_params("node_relationships", params.clone()),
            )
            .unwrap();
            assert_eq!(dedicated, action, "{name}: both routes give one answer");
            let outgoing = action["outgoing"].as_array().unwrap();
            assert!(
                outgoing
                    .iter()
                    .all(|edge| edge["projectId"].as_i64() == Some(linker_id)),
                "{name}: {action}"
            );
            let local = outgoing
                .iter()
                .find(|edge| edge["nodeId"].as_i64() == Some(b_md))
                .unwrap_or_else(|| panic!("{name}: the local link stays: {action}"));
            let text = action.to_string();
            assert!(!text.contains("Evidencecrosscanary"), "{name}: {text}");
            if evidence {
                assert!(
                    local["evidence"]
                        .as_str()
                        .is_some_and(|value| value.contains("Evidencelocalcanary")),
                    "{name}: {local}"
                );
                // Not vacuous: the unresolved link's target, as written, reaches a body app.
                assert!(text.contains("Targetcanary"), "{name}: {text}");
            } else {
                assert_eq!(local["evidence"], Value::Null, "{name}");
                assert!(!text.contains("Evidencelocalcanary"), "{name}: {text}");
                assert!(!text.contains("Targetcanary"), "{name}: {text}");
                let graph = app(
                    hangar_agent::AgentMethod::GetProjectGraph,
                    json!({ "projectId": linker_id }),
                )
                .unwrap()
                .to_string();
                assert!(!graph.contains("canary"), "{name}: {graph}");
            }
        }
    }

    fn check_ids(checks: &Value) -> Vec<String> {
        checks
            .as_array()
            .unwrap()
            .iter()
            .map(|check| check["id"].as_str().unwrap().to_string())
            .collect()
    }

    fn check_named<'a>(checks: &'a Value, id: &str) -> &'a Value {
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == id)
            .unwrap_or_else(|| panic!("no {id} in {checks}"))
    }

    /// Project checks for an app without read_body come from manifest file NAMES: whether
    /// package.json has a `test` or `build` script, or is valid JSON at all, is what's inside
    /// it, so both npm checks are offered either way, and the fingerprint handed out hashes
    /// the manifest's size and date, never its bytes. Approval still binds to the content:
    /// the person's view shows the same approval, and changing the file withdraws it.
    #[test]
    fn project_checks_without_read_body_come_from_names_and_hash_no_manifest_bytes() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let checked = setup.root.join("names-checks");
        std::fs::create_dir_all(&checked).unwrap();
        let manifest = checked.join("package.json");
        std::fs::write(
            &manifest,
            r#"{"name":"checkcanary","scripts":{"test":"echo checkcanary"}}"#,
        )
        .unwrap();
        let project_id = add_and_scan(&setup.state, &checked);
        let manifest_node = node_for(&setup, project_id, "package.json");
        let structure = reader_app(
            &setup,
            "Checks structure app",
            &["read_structure", "execute_plan"],
            &[project_id],
        );
        let body = reader_app(
            &setup,
            "Checks body app",
            &["read_structure", "read_body", "execute_plan"],
            &[project_id],
        );
        let detect_args =
            || action_params("project_checks_detect", json!({ "projectId": project_id }));

        // The person and a body app see the checks package.json declares: test, not build.
        let person =
            serde_json::to_value(crate::project_checks_detect(&setup.state, project_id).unwrap())
                .unwrap();
        let with_body = body(hangar_agent::AgentMethod::AppAction, detect_args()).unwrap();
        assert_eq!(person, with_body);
        assert!(
            check_ids(&person).contains(&"npm:test".to_string()),
            "{person}"
        );
        assert!(
            !check_ids(&person).contains(&"npm:build".to_string()),
            "{person}"
        );

        // From names alone: both npm checks, nothing of the file's text, and a fingerprint
        // that is not the content one.
        let names = structure(hangar_agent::AgentMethod::AppAction, detect_args()).unwrap();
        let ids = check_ids(&names);
        assert!(ids.contains(&"npm:test".to_string()), "{names}");
        assert!(ids.contains(&"npm:build".to_string()), "{names}");
        assert!(!names.to_string().contains("checkcanary"), "{names}");
        let names_test = check_named(&names, "npm:test").clone();
        let content_fingerprint = check_named(&person, "npm:test")["fingerprint"].clone();
        assert_ne!(names_test["fingerprint"], content_fingerprint);
        assert_eq!(names_test["fingerprint"].as_str().unwrap().len(), 64);

        // The structure app's approval request, answered Yes by the person.
        let queued = structure(
            hangar_agent::AgentMethod::AppAction,
            action_params(
                "project_check_approve",
                json!({
                    "projectId": project_id,
                    "checkId": "npm:test",
                    "fingerprint": names_test["fingerprint"],
                }),
            ),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued", "{queued}");
        let mut seen = String::new();
        ai_requests_tick(&setup.state, &mut |question| {
            seen = question.message.clone();
            Ok(Some(true))
        })
        .unwrap();
        assert!(seen.contains("npm test"), "{seen}");
        assert_eq!(
            status(&setup, queued["requestId"].as_i64().unwrap()),
            "approved"
        );
        let names = structure(hangar_agent::AgentMethod::AppAction, detect_args()).unwrap();
        assert_eq!(check_named(&names, "npm:test")["approved"], true, "{names}");
        assert_eq!(
            check_named(&names, "npm:build")["approved"],
            false,
            "{names}"
        );
        // Stored against the manifest's content: the person sees the same approval.
        let person = crate::project_checks_detect(&setup.state, project_id).unwrap();
        assert!(person
            .iter()
            .any(|check| check.id == "npm:test" && check.approved));

        // The manifest changes: the approval no longer holds, and running is refused
        // before anything is asked or run, with the old or the new fingerprint.
        std::fs::write(
            &manifest,
            r#"{"name":"checkcanary","scripts":{"test":"echo changed checkcanary"}}"#,
        )
        .unwrap();
        let changed = structure(hangar_agent::AgentMethod::AppAction, detect_args()).unwrap();
        let changed_test = check_named(&changed, "npm:test").clone();
        assert_eq!(changed_test["approved"], false, "{changed}");
        assert_ne!(changed_test["fingerprint"], names_test["fingerprint"]);
        for fingerprint in [&names_test["fingerprint"], &changed_test["fingerprint"]] {
            let refused = structure(
                hangar_agent::AgentMethod::AppAction,
                action_params(
                    "project_check_run",
                    json!({
                        "projectId": project_id,
                        "nodeId": manifest_node,
                        "checkId": "npm:test",
                        "fingerprint": fingerprint,
                    }),
                ),
            )
            .unwrap_err();
            assert!(refused.contains("Check refused"), "{refused}");
        }

        // Whether the file is valid JSON is what's inside it too.
        std::fs::write(&manifest, "{ not json checkcanary").unwrap();
        assert!(crate::project_checks_detect(&setup.state, project_id).is_err());
        let invalid = structure(hangar_agent::AgentMethod::AppAction, detect_args()).unwrap();
        assert!(
            check_ids(&invalid).contains(&"npm:test".to_string()),
            "{invalid}"
        );
        assert!(!invalid.to_string().contains("checkcanary"), "{invalid}");
    }

    /// What is read or hashed from a file's bytes reaches only an app that may read file
    /// contents: a graph node's model-header details, an old copy's hashes, a duplicate
    /// group's partial and full hashes and a review mark's Git fingerprint. The findings
    /// themselves (the graph, the old copies, which files are duplicates, the review date)
    /// stay for structure and graph readers, and both graph routes give one answer.
    #[test]
    fn content_hashes_and_model_header_details_need_read_body() {
        let setup = setup();
        let project = setup.root.join("model-proj");
        let models = project.join("models").join("checkpoints");
        std::fs::create_dir_all(&models).unwrap();
        let mut gguf = Vec::new();
        gguf.extend_from_slice(b"GGUF");
        gguf.extend_from_slice(&3u32.to_le_bytes());
        gguf.extend_from_slice(&7u64.to_le_bytes());
        gguf.extend_from_slice(&4u64.to_le_bytes());
        std::fs::write(models.join("local.gguf"), &gguf).unwrap();
        std::fs::write(project.join("notes.md"), "# Notes\n\nold text\n").unwrap();
        // Two byte-identical files: a duplicate group with a partial and a full hash.
        let twin = vec![b'x'; 4096];
        std::fs::write(project.join("twin-a.bin"), &twin).unwrap();
        std::fs::write(project.join("twin-b.bin"), &twin).unwrap();
        let project_id = add_and_scan(&setup.state, &project);
        let notes = node_for(&setup, project_id, "notes.md");
        let twin_a = node_for(&setup, project_id, "twin-a.bin");
        crate::write_file_content(&setup.state, notes, "# Notes\n\nnew text\n").unwrap();
        // A review mark with a Git fingerprint (a hash of the changed lines' text).
        setup
            .state
            .db()
            .unwrap()
            .set_project_review_checkpoint(project_id, 0, None, Some(&"f".repeat(64)), None)
            .unwrap();

        let model_details = |graph: &Value| -> Vec<String> {
            graph["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| {
                    node["path"]
                        .as_str()
                        .unwrap_or_default()
                        .ends_with("local.gguf")
                })
                .unwrap_or_else(|| panic!("no model node in {graph}"))["details"]
                .as_array()
                .unwrap()
                .iter()
                .map(|detail| detail.as_str().unwrap().to_string())
                .collect()
        };
        let params = json!({ "projectId": project_id });
        for (name, scopes, contents) in [
            (
                "Model graph app",
                &["read_structure", "read_graph"][..],
                false,
            ),
            (
                "Model body app",
                &["read_structure", "read_graph", "read_body"][..],
                true,
            ),
        ] {
            let app = reader_app(&setup, name, scopes, &[project_id]);
            let dedicated =
                app(hangar_agent::AgentMethod::GetProjectGraph, params.clone()).unwrap();
            let action = app(
                hangar_agent::AgentMethod::AppAction,
                action_params("project_graph_map", params.clone()),
            )
            .unwrap();
            assert_eq!(dedicated, action, "{name}: both routes give one answer");
            let details = model_details(&action);
            let snapshots = app(
                hangar_agent::AgentMethod::AppAction,
                action_params("edit_snapshots_for_node", json!({ "nodeId": notes })),
            )
            .unwrap();
            let first = snapshots[0].clone();
            assert!(first["createdAt"].is_string(), "{name}: {first}");
            assert!(first["bytes"].is_u64(), "{name}: {first}");
            let duplicates = app(
                hangar_agent::AgentMethod::AppAction,
                action_params("duplicate_candidates", json!({ "projectId": project_id })),
            )
            .unwrap();
            let group = duplicates["groups"]
                .as_array()
                .unwrap()
                .first()
                .unwrap_or_else(|| panic!("{name}: no duplicate group: {duplicates}"))
                .clone();
            assert_eq!(group["memberCount"], 2, "{name}: {group}");
            let confirmed = app(
                hangar_agent::AgentMethod::AppAction,
                action_params("confirm_duplicate_group", json!({ "nodeId": twin_a })),
            )
            .unwrap();
            let confirmed_group = confirmed["confirmedGroups"][0].clone();
            assert_eq!(confirmed_group["memberCount"], 2, "{name}: {confirmed}");
            let checkpoints = app(
                hangar_agent::AgentMethod::AppAction,
                action_params("project_review_checkpoints", json!({})),
            )
            .unwrap();
            let checkpoint = checkpoints
                .as_array()
                .unwrap()
                .iter()
                .find(|checkpoint| checkpoint["projectId"].as_i64() == Some(project_id))
                .unwrap_or_else(|| panic!("{name}: {checkpoints}"))
                .clone();
            assert!(checkpoint["reviewedAt"].is_string(), "{name}: {checkpoint}");
            if contents {
                assert!(
                    details.contains(&"GGUF v3".to_string()),
                    "{name}: {details:?}"
                );
                assert!(
                    first["blake3Before"]
                        .as_str()
                        .is_some_and(|hash| hash.len() == 64),
                    "{name}: {first}"
                );
                assert!(
                    group["hashPartial"]
                        .as_str()
                        .is_some_and(|hash| hash.len() == 64),
                    "{name}: {group}"
                );
                assert!(
                    confirmed_group["fullHash"]
                        .as_str()
                        .is_some_and(|hash| hash.len() == 64),
                    "{name}: {confirmed}"
                );
                assert!(
                    checkpoint["gitFingerprint"].is_string(),
                    "{name}: {checkpoint}"
                );
            } else {
                assert!(group["hashPartial"] == "", "{name}: {group}");
                assert!(confirmed_group["fullHash"] == "", "{name}: {confirmed}");
                assert_eq!(checkpoint["gitFingerprint"], Value::Null, "{name}");
                assert!(
                    details
                        .iter()
                        .all(|detail| !detail.contains("GGUF") && !detail.contains("tensor")),
                    "{name}: {details:?}"
                );
                let text = action.to_string();
                assert!(!text.contains("GGUF v"), "{name}: {text}");
                assert!(first["blake3Before"] == "", "{name}: {first}");
                assert!(
                    first["blake3After"] == "" || first["blake3After"].is_null(),
                    "{name}: {first}"
                );
            }
        }
    }

    /// The details allowlist keeps what a node's path gives (a cache's kind) and drops
    /// anything else, such as a model header's lines.
    #[test]
    fn graph_details_from_names_keep_path_details_only() {
        let node = |graph_kind: &str, path: &str, details: &[&str]| hangar_core::GraphNode {
            node_id: 1,
            project_id: 1,
            path: path.to_string(),
            display_name: "x".to_string(),
            item_kind: "directory".to_string(),
            graph_kind: graph_kind.to_string(),
            confidence: "High".to_string(),
            details: details.iter().map(|detail| detail.to_string()).collect(),
            physical_bytes: None,
            protected_or_sensitive: false,
            shared_project_ids: vec![1],
        };
        let mut cache = node(
            "cache",
            "p/.cache/huggingface",
            &[
                "Hugging Face cache",
                "Usually shared by multiple projects or tools",
                "GGUF v3",
            ],
        );
        crate::keep_graph_details_from_names(&mut cache);
        assert_eq!(
            cache.details,
            vec![
                "Hugging Face cache".to_string(),
                "Usually shared by multiple projects or tools".to_string()
            ]
        );
        let mut model = node(
            "model:checkpoint",
            "models/checkpoints/a.gguf",
            &["GGUF v3", "7 tensors"],
        );
        crate::keep_graph_details_from_names(&mut model);
        assert!(model.details.is_empty(), "{:?}", model.details);
    }

    /// Settings that protect the person: an AI app can make them stricter, never looser.
    #[test]
    fn an_app_can_turn_protections_on_but_not_off() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        assert!(app_action(
            &setup,
            "set_cli_ask_when_tool_updates",
            json!({ "enabled": false })
        )
        .is_err());
        app_action(
            &setup,
            "set_cli_ask_when_tool_updates",
            json!({ "enabled": true }),
        )
        .unwrap();
        // The AI folders: always the person's Windows question, never straight away.
        let folder = setup.root.join("new-backups");
        std::fs::create_dir_all(&folder).unwrap();
        let queued = app_action(
            &setup,
            "set_ai_request_folder",
            json!({ "setting": "backup_folder", "folder": folder.to_string_lossy() }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued", "{queued}");
        let mut asked = Vec::new();
        ai_requests_tick(&setup.state, &mut |question| {
            asked.push(question.message.clone());
            Ok(Some(false))
        })
        .unwrap();
        assert!(
            asked.iter().any(|text| text.contains("Test AI app")),
            "{asked:?}"
        );
        assert_ne!(
            setup
                .state
                .db()
                .unwrap()
                .ai_request_settings_value()
                .unwrap()
                .backup_folder
                .as_deref(),
            Some(folder.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn a_partly_deleted_backup_remains_pending_and_is_not_counted_as_deleted() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let backup = app_action(
            &setup,
            "mutation_backup_start",
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap();
        let queued = app_action(
            &setup,
            "mutation_delete_backup_start",
            json!({ "backupId": backup["backupId"] }),
        )
        .unwrap();
        let id = queued["requestId"].as_i64().unwrap();
        let facts = crate::ai_purge::ai_purge_backup_facts(&setup.state, vec![id]).unwrap();
        let edited = Path::new(&facts[0].facts.folder).join("notes.txt");
        assert_eq!(std::fs::read(&edited).unwrap(), b"old notes\n");
        std::fs::write(&edited, b"edited backup copy\n").unwrap();

        let outcome = crate::ai_purge::ai_purge_backups_confirmed(&setup.state, &facts).unwrap();
        assert_eq!(
            outcome.deleted, 0,
            "a backup still in Recovery is not deleted"
        );
        assert_eq!(outcome.problems.len(), 1);
        assert!(outcome.problems[0].contains("Recovery"));
        assert_eq!(outcome.closed_requests, 0);
        assert_eq!(status(&setup, id), "pending");
        assert_eq!(std::fs::read(&edited).unwrap(), b"edited backup copy\n");

        // Move the user's edited copy to safety, then finish the same request.
        std::fs::rename(&edited, setup.root.join("saved-notes.txt")).unwrap();
        let fresh = crate::ai_purge::ai_purge_backup_facts(&setup.state, vec![id]).unwrap();
        let retry = crate::ai_purge::ai_purge_backups_confirmed(&setup.state, &fresh).unwrap();
        assert_eq!(retry.deleted, 1);
        assert_eq!(retry.closed_requests, 1);
        assert!(retry.problems.is_empty());
        assert_eq!(status(&setup, id), "approved");
    }

    /// Permanent deletes AI apps ask for wait in one list: nothing is deleted or asked when
    /// the app asks; the person deletes the list at once; the very dangerous setting lets
    /// the window delete them straight away.
    #[test]
    fn permanent_deletes_wait_in_the_persons_list() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let backup_of = |setup: &Setup| {
            app_action(
                setup,
                "mutation_backup_start",
                json!({ "nodeId": setup.project_id }),
            )
            .unwrap()["backupId"]
                .as_i64()
                .unwrap()
        };
        let first = backup_of(&setup);

        // Asked: queued for the person, nothing deleted, nobody asked.
        let queued = app_action(
            &setup,
            "mutation_delete_backup_start",
            json!({ "backupId": first }),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued", "{queued}");
        assert_eq!(queued["waitsForPerson"], true);
        // One request per item.
        assert!(app_action(
            &setup,
            "mutation_delete_backup_start",
            json!({ "backupId": first }),
        )
        .unwrap_err()
        .contains("already in the person's list"));
        ai_requests_tick(&setup.state, &mut |_| {
            panic!("a permanent delete asks nobody one by one")
        })
        .unwrap();
        let list = crate::ai_purge::ai_purge_queue(&setup.state).unwrap();
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0].kind, "backup");
        assert!(!list[0].gone);
        let request_id = list[0].request_id;
        assert_eq!(status(&setup, request_id), "pending");

        // Something that isn't the app's: refused before the list.
        assert!(app_action(
            &setup,
            "mutation_final_remove_start",
            json!({ "entryId": 999_999 }),
        )
        .is_err());

        // The person deletes the list at once.
        let facts = crate::ai_purge::ai_purge_backup_facts(&setup.state, vec![request_id]).unwrap();
        let outcome = crate::ai_purge::ai_purge_backups_confirmed(&setup.state, &facts).unwrap();
        assert_eq!(outcome.deleted, 1, "{outcome:?}");
        assert_eq!(status(&setup, request_id), "approved");
        assert!(crate::ai_purge::ai_purge_queue(&setup.state)
            .unwrap()
            .is_empty());

        // "Let AI apps delete permanently" on: Windows asks the person at once, naming it.
        crate::ai_purge::set_ai_purge_without_asking(&setup.state, true).unwrap();
        let second = backup_of(&setup);
        let queued = app_action(
            &setup,
            "mutation_delete_backup_start",
            json!({ "backupId": second }),
        )
        .unwrap();
        let second_request = queued["requestId"].as_i64().unwrap();
        let mut asked = Vec::new();
        ai_requests_tick(&setup.state, &mut |question| {
            asked.push(question.message.clone());
            Ok(Some(true))
        })
        .unwrap();
        assert!(
            asked
                .iter()
                .any(|text| text.contains("delete this backup permanently")),
            "{asked:?}"
        );
        assert_eq!(status(&setup, second_request), "approved");
        assert!(
            crate::ai_purge::ai_purge_backup_facts(&setup.state, vec![second_request]).is_err()
        );
    }

    /// With "Let AI apps delete permanently" on, the delete reads the backup's facts again
    /// after the Windows Yes. What the question showed must still hold, or nothing is deleted.
    #[test]
    fn a_backup_delete_that_changes_during_the_question_is_not_carried_out() {
        // No real Windows question may open in a test: the change is made to the request's
        // own words, which is what the check compares.
        let setup = setup();
        setup.state.run_ai_actions_here();
        crate::ai_purge::set_ai_purge_without_asking(&setup.state, true).unwrap();
        let backup_id = app_action(
            &setup,
            "mutation_backup_start",
            json!({ "nodeId": setup.project_id }),
        )
        .unwrap()["backupId"]
            .as_i64()
            .unwrap();
        let purge = app_action(
            &setup,
            "mutation_delete_backup_start",
            json!({ "backupId": backup_id }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        let db = setup.state.db().unwrap();
        let request = db.agent_request_get(purge).unwrap().unwrap();
        let settings = db.ai_request_settings_value().unwrap();
        let shown = question_for(&setup.state, &request, false, &settings)
            .unwrap()
            .unwrap();
        assert!(shown.message.contains("delete this backup permanently"));
        assert!(question_still_matches(
            &setup.state,
            &request,
            false,
            &settings,
            &shown
        ));
        let mut changed = shown.clone();
        changed
            .message
            .push_str("\n\nThis backup holds the only copy of 1 file you deleted.");
        assert!(!question_still_matches(
            &setup.state,
            &request,
            false,
            &settings,
            &changed
        ));
        // Wired into the worker for permanent deletes only, before the request is carried out.
        let source = include_str!("ai_requests.rs");
        let worker = &source[source.find("pub fn ai_requests_tick(").unwrap()..];
        let guard = worker.find("!question_still_matches(").unwrap();
        assert!(
            guard
                < worker
                    .find("agent_request_resolve(state, request_id, approve")
                    .unwrap()
        );
        assert!(worker[..guard].contains("crate::ai_purge::is_purge(&request)"));
    }
    /// "Is a key saved?" is answered while "Let AI apps make changes" is off: status reads work
    /// like any read; sending text doesn't.
    #[test]
    fn status_reads_work_while_changes_are_off_or_paused() {
        let setup = setup();
        setup.state.run_ai_actions_here();
        let db = setup.state.db().unwrap();
        db.set_mcp_full_control_enabled(false).unwrap();
        for action in ["ai_key_status", "ai_provider_get", "internet_use_allowed"] {
            let read = app_action(&setup, action, json!({}));
            assert!(read.is_ok(), "{action} with changes off: {read:?}");
        }
        db.set_mcp_read_only_mode(true).unwrap();
        assert!(
            app_action(&setup, "ai_key_status", json!({})).is_ok(),
            "while paused"
        );
        // Sending a file to the AI still needs changes on and Pause off.
        let refused = app_action(
            &setup,
            "ai_explain_preview",
            json!({ "nodeId": setup.project_id }),
        );
        assert!(refused.is_err(), "{refused:?}");
    }
    /// Keys never pass through an AI app: it asks, the person types the key into Code Hangar,
    /// and the app learns only that a key is saved. Only the person changes the AI's address,
    /// and a key saved for one address is never sent to another.
    #[cfg(feature = "online_ai")]
    #[test]
    fn an_app_asks_for_a_key_and_the_person_types_it() {
        hangar_ai::vault::fake_vault_reset();
        let setup = setup();
        setup.state.run_ai_actions_here();
        let queued = app_action(&setup, "request_key_entry", json!({ "entry": "jev" })).unwrap();
        assert_eq!(queued["waitsForPerson"], true, "{queued}");
        let request_id = queued["requestId"].as_i64().unwrap();
        assert!(app_action(&setup, "request_key_entry", json!({ "entry": "elsewhere" })).is_err());
        ai_requests_tick(&setup.state, &mut |_| {
            panic!("a key to type asks nothing in Windows")
        })
        .unwrap();
        let waiting = crate::ai_client_surface::ai_key_entry_queue(&setup.state).unwrap();
        assert_eq!(waiting.len(), 1, "{waiting:?}");
        assert_eq!(waiting[0].entry, "jev");
        assert_eq!(status(&setup, request_id), "pending");

        // The person types it into Code Hangar: the request closes, and the app learns only that.
        crate::decision_provider::decision_provider_key_set(
            "synthetic-jev-key-00001".to_string(),
            Some("jev".to_string()),
            None,
        )
        .unwrap();
        assert!(crate::ai_client_surface::ai_key_entry_queue(&setup.state)
            .unwrap()
            .is_empty());
        assert_eq!(status(&setup, request_id), "approved");
        let row = setup
            .state
            .db()
            .unwrap()
            .agent_request_get(request_id)
            .unwrap()
            .unwrap();
        assert!(!row
            .result_json
            .unwrap_or_default()
            .contains("synthetic-jev-key"));

        // Changing where the person's AI requests go means seeing what they send: an app
        // without read_body can't.
        assert!(app_action(
            &setup,
            "ai_provider_set",
            json!({ "mode": "api", "baseUrl": "https://api.openai.com/v1", "model": "m", "format": "chat_completions" }),
        )
        .is_err());
        // The address changes; the key saved for the first one stays and isn't sent on.
        hangar_ai::vault::fake_vault_reset();
        crate::ai_provider_set(
            &setup.state,
            "api",
            "https://api.openai.com/v1",
            "m",
            "chat_completions",
        )
        .unwrap();
        crate::ai_key_set(
            &setup.state,
            "synthetic-general-key-0009",
            "https://api.openai.com/v1",
            true,
        )
        .unwrap();
        crate::ai_provider_set(
            &setup.state,
            "api",
            "https://example.invalid/v1",
            "m",
            "chat_completions",
        )
        .unwrap();
        assert!(!crate::ai_key_status(&setup.state).unwrap());
        assert!(hangar_ai::key_status_for("https://api.openai.com/v1"));

        // A General AI key request is for the address saved when the app asked: an address the
        // app sets afterwards doesn't redirect the key the person types.
        let asked = app_action(
            &setup,
            "request_key_entry",
            json!({ "entry": "general_ai" }),
        )
        .unwrap()["requestId"]
            .as_i64()
            .unwrap();
        crate::ai_provider_set(
            &setup.state,
            "api",
            "https://api.openai.com.evil.invalid/v1",
            "m",
            "chat_completions",
        )
        .unwrap();
        let facts = crate::ai_client_surface::ai_key_entry_facts(&setup.state, asked).unwrap();
        assert_eq!(facts.address.as_deref(), Some("https://example.invalid/v1"));
        crate::ai_client_surface::ai_key_entry_save(
            &setup.state,
            &facts,
            "synthetic-general-key-0010",
        )
        .unwrap();
        assert!(hangar_ai::key_status_for("https://example.invalid/v1"));
        assert!(!hangar_ai::key_status_for(
            "https://api.openai.com.evil.invalid/v1"
        ));
        assert_eq!(status(&setup, asked), "approved");
        hangar_ai::vault::fake_vault_reset();
    }

    const EVERY_READ: &[&str] = &[
        "read_structure",
        "read_body",
        "read_graph",
        "build_plan",
        "execute_plan",
    ];

    /// The same Code Hangar, seen by an app given only these projects.
    fn seen_with(mut setup: Setup, project_ids: &[i64]) -> Setup {
        setup.token = "only-these-projects-token".to_string();
        setup
            .state
            .db()
            .unwrap()
            .automation_register(
                "Another test AI app",
                &crate::automation_token_hash(&setup.token),
                &EVERY_READ
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                project_ids,
            )
            .unwrap();
        setup
    }

    fn item(setup: &Setup, project_id: i64, path: &str) -> i64 {
        setup
            .state
            .db()
            .unwrap()
            .nav_node_for_relative_path(project_id, path)
            .unwrap()
            .unwrap()
    }

    /// Links are worked out over every folder, so one folder's unfinished scan stops a check of
    /// any project. An app is told that, and never which folder: it can be a project it wasn't
    /// given. The person is told which.
    #[test]
    fn an_unfinished_folder_elsewhere_isnt_named_to_an_app() {
        let setup = setup();
        let project = setup.project_id;
        let setup = seen_with(setup, &[project]);
        setup.state.run_ai_actions_here();
        let elsewhere = setup.root.join("Withheld client name");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("x.md"), "x").unwrap();
        roots_add(&setup.state, elsewhere.to_string_lossy().into_owned()).unwrap();
        let note = item(&setup, project, "docs/a.md");
        let check = json!({ "nodeId": note, "actionLabel": "Review" });

        let mut told = Vec::new();
        for (action, args) in [
            ("operation_plan_build", check.clone()),
            ("risk_report_build_for_target", check.clone()),
            ("project_graph_map", json!({ "projectId": project })),
            ("node_recoverable_summary", json!({ "nodeId": note })),
            (
                "project_recoverable_summary",
                json!({ "projectId": project }),
            ),
        ] {
            told.push((action, app_action(&setup, action, args).unwrap_err()));
        }
        told.push((
            "node_relationships",
            file(
                &setup,
                hangar_agent::AgentMethod::NodeRelationships,
                json!({ "projectId": project, "nodeId": note }),
            )
            .unwrap_err(),
        ));
        told.push((
            "cleanup_inspect",
            file(
                &setup,
                hangar_agent::AgentMethod::CleanupInspect,
                json!({
                    "targetNodeId": note,
                    "actionLabel": "Review",
                    "operationClass": "backup_protected",
                }),
            )
            .unwrap_err(),
        ));

        // In the background too, whether the app or the person started the check.
        let finished = |job: &str| {
            let started = Instant::now();
            loop {
                let status =
                    app_action(&setup, "operation_plan_status", json!({ "jobId": job })).unwrap();
                if status["state"] != "running" {
                    return status.to_string();
                }
                assert!(started.elapsed() < Duration::from_secs(60), "{status}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let own = app_action(&setup, "operation_plan_start", check).unwrap();
        let own = own["jobId"].as_str().unwrap();
        told.push(("operation_plan_start", finished(own)));
        // Kept so already, not only as this answer reads it.
        let kept = crate::operation_plan_status(&setup.state, own.to_string()).unwrap();
        told.push(("the app's check as kept", kept.error.unwrap()));
        let persons =
            crate::operation_plan_start(&setup.state, note, "Review".to_string(), None).unwrap();
        told.push(("the person's check", finished(&persons)));

        for (action, text) in &told {
            assert!(!text.contains("Withheld client name"), "{action}: {text}");
            assert!(
                text.contains("one of its folders isn't fully read"),
                "{action}: {text}"
            );
        }
        let person = crate::node_recoverable_summary(&setup.state, note).unwrap_err();
        assert!(person.contains("Withheld client name"), "{person}");
        let own_job = crate::operation_plan_status(&setup.state, persons)
            .unwrap()
            .error
            .unwrap();
        assert!(own_job.contains("Withheld client name"), "{own_job}");
    }

    /// A folder chosen for an app's backups or moves can come to be inside a project later. The
    /// app is told so, and never which: it may not have been given it. The person is told.
    #[test]
    fn a_project_added_around_the_backup_folder_isnt_named_to_an_app() {
        let setup = setup();
        let folder = item(&setup, setup.project_id, "docs");
        let withheld = setup.root.join("Withheld client name");
        let kept = withheld.join("kept");
        std::fs::create_dir_all(&kept).unwrap();
        set_ai_request_folder(&setup.state, "backup_folder", &kept.to_string_lossy()).unwrap();
        std::fs::write(withheld.join("a.md"), "a\n").unwrap();
        add_and_scan(&setup.state, &withheld);
        let db = setup.state.db().unwrap();

        let person = backup_now(&setup.state, &db, folder).unwrap_err();
        assert!(person.contains("Withheld client name"), "{person}");
        setup.state.run_ai_actions_here();
        let told =
            app_action(&setup, "mutation_backup_start", json!({ "nodeId": folder })).unwrap_err();
        assert!(!told.contains("Withheld client name"), "{told}");
        assert!(
            told.contains("one of the projects in Code Hangar"),
            "{told}"
        );

        let plan =
            crate::operation_plan_build(&setup.state, folder, "Move".to_string(), None).unwrap();
        let moving = || {
            crate::ensure_new_recovery_folder_allowed(&setup.state, &plan, &kept.to_string_lossy())
                .unwrap_err()
        };
        // The folder itself is the app's to know; whose it now is, isn't.
        let person = moving();
        assert!(
            person.contains("Withheld client name, so a later"),
            "{person}"
        );
        let told = {
            let _app = hangar_core::AiCausedQuestions::begin_for_app("Test");
            moving()
        };
        assert!(
            told.contains("one of the projects in Code Hangar, so a later"),
            "{told}"
        );
    }

    /// What's elsewhere counts for the person's check. An app learns that something elsewhere
    /// links here, and neither how many files do nor the size of what is there.
    #[test]
    fn an_app_gets_no_size_and_no_count_from_projects_it_wasnt_given() {
        let setup = setup();
        let project = setup.project_id;
        let elsewhere = setup.root.join("withheld-project");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("big.png"), vec![7u8; 123_456]).unwrap();
        for name in ["one.md", "two.md", "three.md"] {
            std::fs::write(elsewhere.join(name), "![a](../old-project/art/used.png)\n").unwrap();
        }
        let art = setup.root.join("old-project").join("art");
        std::fs::create_dir_all(&art).unwrap();
        std::fs::write(art.join("used.png"), vec![1u8; 2_000]).unwrap();
        std::fs::write(
            art.join("uses.md"),
            "![big](../../withheld-project/big.png)\n",
        )
        .unwrap();
        add_and_scan(&setup.state, &elsewhere);
        let job = scan_start(&setup.state, None, Some("balanced".to_string())).unwrap();
        wait_for_scan(&setup.state, job);
        let setup = seen_with(setup, &[project]);
        let folder = item(&setup, project, "art");
        let used = item(&setup, project, "art/used.png");

        // The person's own check, so the numbers below are known to be there to leave out.
        let plan =
            crate::operation_plan_build(&setup.state, folder, "Review".to_string(), None).unwrap();
        assert!(plan.recoverable_bytes.orphaned_on_removal > 100_000);
        let person = crate::node_recoverable_summary(&setup.state, folder).unwrap();
        assert!(person.recoverable_bytes.orphaned_on_removal > 100_000);
        let status = crate::node_orphan_status(&setup.state, project, used).unwrap();
        assert_eq!(status.incoming_references, 3);

        for (action, args) in [
            ("node_recoverable_summary", json!({ "nodeId": folder })),
            (
                "project_recoverable_summary",
                json!({ "projectId": project }),
            ),
        ] {
            let summary = app_action(&setup, action, args).unwrap();
            assert_eq!(summary["recoverableBytes"]["orphanedOnRemoval"], 0);
            assert_eq!(
                summary["recoverableBytes"]["total"], summary["recoverableBytes"]["owned"],
                "{action}: {summary}"
            );
        }

        let status = app_action(
            &setup,
            "node_orphan_status",
            json!({ "projectId": project, "nodeId": used }),
        )
        .unwrap();
        assert_eq!(status["incomingReferences"], 0, "{status}");
        assert_eq!(status["isCandidate"], false, "{status}");
        assert_eq!(
            status["reason"],
            "Something links to this file in projects this app wasn't given."
        );

        let check = json!({ "nodeId": folder, "actionLabel": "Review" });
        let sure = |summary: &Value| -> u64 {
            ["high", "medium", "low", "unknown"]
                .iter()
                .map(|level| summary[level].as_u64().unwrap())
                .sum()
        };
        let seen = app_action(&setup, "operation_plan_build", check.clone()).unwrap();
        let rows = ["items", "sharedAssets", "danglingAfter"]
            .iter()
            .map(|list| seen[list].as_array().unwrap().len() as u64)
            .sum::<u64>();
        assert_eq!(sure(&seen["confidenceSummary"]), rows, "{seen}");
        let whole = serde_json::to_value(&plan.confidence_summary).unwrap();
        assert!(sure(&whole) > rows, "{whole}");
        let report = app_action(&setup, "risk_report_build_for_target", check.clone()).unwrap();
        assert_eq!(sure(&report["confidenceSummary"]), rows, "{report}");

        // What a second opinion on it would send says the same to the app, and all to the person.
        #[cfg(feature = "online_ai")]
        {
            // Jev at TypeSafe, as saved in Settings; nothing is sent.
            let settings = json!({
                "source": "jev",
                "jev": { "runsAt": "typesafe", "address": "", "model": "" },
            });
            crate::decision_provider_set(&setup.state, serde_json::from_value(settings).unwrap())
                .unwrap();
            setup.state.run_ai_actions_here();
            let job = app_action(&setup, "operation_plan_start", check).unwrap();
            let job = job["jobId"].as_str().unwrap().to_string();
            let started = Instant::now();
            while crate::operation_plan_status(&setup.state, job.clone())
                .unwrap()
                .state
                == "running"
            {
                assert!(started.elapsed() < Duration::from_secs(60));
                std::thread::sleep(Duration::from_millis(20));
            }
            let sent = app_action(
                &setup,
                "decision_provider_preview",
                json!({ "planJobId": job }),
            )
            .unwrap();
            let sent = sent["requestBody"].as_str().unwrap();
            assert!(
                sent.contains("Known affected references: 0, and some in other projects"),
                "{sent}"
            );
            assert_eq!(
                sent.matches("a file in another project").count(),
                1,
                "{sent}"
            );
            let person = crate::decision_provider_preview_in(
                &setup.state,
                &crate::DecisionContext::CleanupCheck { plan_job_id: job },
                None,
            )
            .unwrap()
            .request_body;
            assert!(person.contains("Known affected references: 3."), "{person}");
        }
    }

    /// A file with another name (a hard link) may also be a file of a project the app wasn't
    /// given. None of its text reaches the app by any way that reads it: the changes in Git, the
    /// project's card, its checks, or what its own AI would be sent. The person's stay whole.
    #[test]
    fn the_text_of_a_file_with_another_name_reaches_an_app_by_no_other_way() {
        const TEXT: &str = "WORDS OF ANOTHER PROJECT";
        let setup = setup();
        let project = setup.project_id;
        let folder = setup.root.join("old-project");
        let elsewhere = setup.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        for (name, body) in [
            ("README.md", format!("# {TEXT}\n\nA first paragraph with {TEXT}, long enough to be shown on the project's card.\n")),
            ("AGENTS.md", format!("# Notes\n\n{TEXT}\n")),
            ("package.json", format!("{{\"scripts\":{{\"dev\":\"{TEXT}\",\"test\":\"{TEXT}\"}}}}\n")),
            ("linked.md", format!("[{TEXT}](docs/a.md)\n\n[x](<{TEXT}.md>)\n")),
        ] {
            std::fs::write(elsewhere.join(name), body).unwrap();
            std::fs::write(folder.join(name), "{}\n").unwrap();
        }
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(args)
                .current_dir(&folder)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(done.status.success(), "{args:?}: {done:?}");
        };
        git(&["init", "--quiet"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["add", "--all"]);
        git(&["commit", "--quiet", "-m", "first"]);
        std::fs::write(folder.join("notes.txt"), "a change of its own\n").unwrap();
        let mut model = format!(
            "{{\"__metadata__\":{{\"title\":\"{TEXT}\"}},\"w\":{{\"dtype\":\"F16\",\"shape\":[1],\"data_offsets\":[0,2]}}}}"
        )
        .into_bytes();
        let mut header = (model.len() as u64).to_le_bytes().to_vec();
        header.append(&mut model);
        std::fs::write(elsewhere.join("m.safetensors"), &header).unwrap();
        std::fs::hard_link(
            elsewhere.join("m.safetensors"),
            folder.join("m.safetensors"),
        )
        .unwrap();
        for name in ["README.md", "AGENTS.md", "package.json", "linked.md"] {
            std::fs::remove_file(folder.join(name)).unwrap();
            std::fs::hard_link(elsewhere.join(name), folder.join(name)).unwrap();
        }
        let job = scan_start(&setup.state, None, Some("balanced".to_string())).unwrap();
        wait_for_scan(&setup.state, job);
        let setup = seen_with(setup, &[project]);
        setup.state.run_ai_actions_here();
        let args = json!({ "projectId": project });

        for (action, args) in [
            ("project_git_change_set", args.clone()),
            (
                "project_recap",
                json!({ "projectId": project, "sessionPaths": [] }),
            ),
        ] {
            let changes = app_action(&setup, action, args).unwrap();
            assert!(!changes.to_string().contains(TEXT), "{action}: {changes}");
            // A change in a file of its own is still shown, line by line.
            assert!(
                changes.to_string().contains("a change of its own"),
                "{changes}"
            );
            let readme = changes["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|file| file["path"].as_str().unwrap().ends_with("README.md"))
                .unwrap();
            assert_eq!(readme["edits"], json!([]), "{readme}");
            assert_eq!(readme["addedLines"], 0, "{readme}");
            assert!(
                readme["reality"]["note"]
                    .as_str()
                    .unwrap()
                    .contains("other names"),
                "{readme}"
            );
        }
        let card = app_action(&setup, "project_context_summary", args.clone()).unwrap();
        assert!(!card.to_string().contains(TEXT), "{card}");
        assert!(!card.to_string().contains("npm run"), "{card}");
        assert!(card.to_string().contains("README.md"), "{card}");
        let checks = app_action(&setup, "project_checks_detect", args.clone()).unwrap_err();
        assert!(checks.contains("other names"), "{checks}");
        #[cfg(feature = "online_ai")]
        {
            let sent = {
                let _app = hangar_core::AiCausedQuestions::begin_for_app("Test");
                crate::project_ai_summary_context(&setup.state, project).unwrap()
            };
            assert!(!sent.contains(TEXT), "{sent}");
            let persons = crate::project_ai_summary_context(&setup.state, project).unwrap();
            assert!(persons.contains(TEXT), "{persons}");
        }

        // What the file wrote as its links: their words, and a link that leads nowhere.
        let (note, linked) = (
            item(&setup, project, "docs/a.md"),
            item(&setup, project, "linked.md"),
        );
        for node in [note, linked] {
            let own = crate::node_relationships(&setup.state, project, node).unwrap();
            let own = serde_json::to_string(&own).unwrap();
            assert!(own.contains(TEXT), "{own}");
            let links = file(
                &setup,
                hangar_agent::AgentMethod::NodeRelationships,
                json!({ "projectId": project, "nodeId": node }),
            )
            .unwrap();
            assert!(!links.to_string().contains(TEXT), "{links}");
            assert!(links.to_string().contains("markdown"), "{links}");
        }
        // And what a model file says of itself in the project's map.
        let own = crate::project_graph_map(&setup.state, project, None).unwrap();
        assert!(serde_json::to_string(&own).unwrap().contains(TEXT));
        let map = app_action(&setup, "project_graph_map", args.clone()).unwrap();
        assert!(!map.to_string().contains(TEXT), "{map}");
        assert!(map.to_string().contains("m.safetensors"), "{map}");

        let check = json!({ "nodeId": linked, "actionLabel": "Review" });
        let own =
            crate::operation_plan_build(&setup.state, linked, "Review".to_string(), None).unwrap();
        assert!(own.dangling_after[0].missing_path.contains(TEXT));
        for action in ["operation_plan_build", "risk_report_build_for_target"] {
            let seen = app_action(&setup, action, check.clone()).unwrap();
            assert!(!seen.to_string().contains(TEXT), "{action}: {seen}");
            assert_eq!(seen["danglingAfter"].as_array().unwrap().len(), 1);
        }

        let person = crate::project_git_change_set(&setup.state, project).unwrap();
        let person = serde_json::to_string(&person).unwrap();
        assert!(person.contains(TEXT), "{person}");
        let person = crate::project_context_summary(&folder.to_string_lossy());
        assert!(person.readme_title.unwrap().contains(TEXT));
        // The person's look saved those changes. The link going away later doesn't make them
        // the app's: not when the file is gone, nor when another took its place.
        for name in ["README.md", "AGENTS.md"] {
            std::fs::remove_file(folder.join(name)).unwrap();
        }
        std::fs::write(folder.join("README.md"), "an ordinary file\n").unwrap();
        let mut saved = crate::project_review_ledger(&setup.state, project, None).unwrap();
        assert!(serde_json::to_string(&saved).unwrap().contains(TEXT));

        // Asked for by the app, they come without the text, and without going through this
        // PC's conversations: none of them was saved from one.
        let seen = app_action(&setup, "project_review_ledger", args.clone()).unwrap();
        assert_eq!(seen.as_array().unwrap().len(), saved.len(), "{seen}");
        assert!(!seen.to_string().contains(TEXT), "{seen}");
        assert!(seen.to_string().contains("a change of its own"), "{seen}");
        // Nor when it asks for that one file of each of them.
        for entry in &saved {
            let seen = app_action(
                &setup,
                "project_review_ledger",
                json!({ "projectId": project, "entryId": entry.id, "filePath": "README.md" }),
            )
            .unwrap();
            assert!(!seen.to_string().contains(TEXT), "{seen}");
        }
        assert_eq!(made_up_conversations::times_read(), 0);

        // Changes saved from a conversation the app didn't name are the person's to see.
        let mut talked = saved[0].change_set.clone();
        talked.files.retain(|file| file.path.contains("README"));
        setup
            .state
            .db()
            .unwrap()
            .store_review_evidence(project, "C:/chats/theirs.jsonl", Some(1), &talked)
            .unwrap();
        // Now one of them was: the app gets it only when the conversation is about its
        // projects alone, and still without the text.
        let from_git = seen;
        let conversation = |linked: Vec<String>| hangar_core::SessionDiscoveryCandidate {
            path: "C:/chats/theirs.jsonl".to_string(),
            display_name: "A made-up conversation".to_string(),
            source_kind: "test".to_string(),
            source_label: "Test".to_string(),
            session_kind: "chat".to_string(),
            confidence: "high".to_string(),
            linked_project_paths: linked,
            linked_registered_project_ids: vec![project],
            association: "cwd".to_string(),
            modified_ms: None,
        };
        let here = folder.to_string_lossy().to_string();
        let elsewhere = setup.root.join("not-given").to_string_lossy().to_string();
        for (list, theirs) in [
            (Vec::new(), 0),
            (vec![conversation(vec![here.clone(), elsewhere])], 0),
            (vec![conversation(vec![here])], 1),
        ] {
            made_up_conversations::set(list);
            let seen = app_action(&setup, "project_review_ledger", args.clone()).unwrap();
            assert_eq!(
                seen.as_array().unwrap().len(),
                from_git.as_array().unwrap().len() + theirs,
                "{seen}"
            );
            assert_eq!(
                seen.to_string().matches("theirs.jsonl").count() > 0,
                theirs > 0
            );
            assert!(!seen.to_string().contains(TEXT), "{seen}");
            // The same when it asks for that review by its id.
            let from_the_conversation = crate::project_review_ledger(&setup.state, project, None)
                .unwrap()
                .into_iter()
                .find(|entry| entry.source_ref == "C:/chats/theirs.jsonl")
                .unwrap();
            let seen = app_action(
                &setup,
                "project_review_ledger",
                json!({ "projectId": project, "entryId": from_the_conversation.id }),
            )
            .unwrap();
            assert_eq!(seen.as_array().unwrap().len(), theirs, "{seen}");
            assert!(!seen.to_string().contains(TEXT), "{seen}");
        }
        assert_eq!(made_up_conversations::times_read(), 6);
        let recap = crate::project_recap(&setup.state, project, Vec::new()).unwrap();
        assert!(serde_json::to_string(&recap).unwrap().contains(TEXT));
        let recap = app_action(
            &setup,
            "project_recap",
            json!({ "projectId": project, "sessionPaths": [] }),
        )
        .unwrap();
        assert!(!recap.to_string().contains(TEXT), "{recap}");
        assert!(
            recap["coverage"]["note"]
                .as_str()
                .unwrap()
                .contains("aren't given to an AI app"),
            "{recap}"
        );

        // Nor by searching for it: a scan keeps a file's words until the next one.
        let found = crate::search_documents(
            &setup.state,
            crate::DocumentSearchRequest {
                query: TEXT.to_string(),
                project_id: Some(project),
                indexed_kind: None,
                path_filter: None,
                name_filter: None,
                limit: None,
                include_fixture_projects: false,
                performance_mode: None,
            },
        )
        .unwrap();
        for name in ["README.md", "AGENTS.md"] {
            assert!(
                found.hits.iter().any(|hit| hit.path.ends_with(name)),
                "{found:?}"
            );
        }
        let found = app_action(
            &setup,
            "search_documents",
            json!({ "query": TEXT, "projectId": project }),
        )
        .unwrap();
        assert_eq!(found["hits"], json!([]), "{found}");

        for entry in &mut saved {
            crate::ai_client_surface::withhold_text_from_app(&mut entry.change_set, &folder);
        }
        let saved = serde_json::to_string(&saved).unwrap();
        assert!(!saved.contains(TEXT), "{saved}");
        assert!(saved.contains("a change of its own"), "{saved}");
    }

    /// The example projects come with the program: nothing of them is on the disk, so none of
    /// their files has another name there. An app given one reads it like any project.
    #[test]
    fn an_app_given_an_example_project_reads_it() {
        let setup = setup();
        let example = crate::projects_list(&setup.state)
            .unwrap()
            .into_iter()
            .find(|project| project.path == "fixture://markdown-project")
            .unwrap()
            .id;
        let setup = seen_with(setup, &[example]);
        let readme = item(&setup, example, "README.md");
        let read = file(
            &setup,
            hangar_agent::AgentMethod::AgentReadBody,
            json!({ "nodeId": readme }),
        )
        .unwrap();
        assert_eq!(read["state"], "ready", "{read}");
        let read = app_action(&setup, "file_preview", json!({ "nodeId": readme })).unwrap();
        assert_eq!(read["state"], "ready", "{read}");
    }
}
