//! What connected AI apps are having Code Hangar do now, for the person's running-tasks list,
//! and the record of every such action in the activity log (per app, newest first). Only the
//! desktop program carries these actions out, so the list lives in its memory. Neither the
//! list nor the log ever holds file contents or keys: only the app, a plain description of
//! the action, the outcome and the time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use hangar_core::AutomationAgentSummary;
use hangar_db::Db;
use serde::Serialize;
use serde_json::Value;

use crate::AppState;

/// The activity log's name for an action an AI app had Code Hangar carry out.
pub const APP_ACTION_METHOD: &str = "ai_app_action";

/// One AI app's action running in Code Hangar now.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunningAppAction {
    pub id: u64,
    pub agent_id: i64,
    pub app_name: String,
    pub action: String,
    pub description: String,
    pub started_at_ms: i64,
    /// The existing Stop that fits it: `find_projects` (the app's own Find all), `codex` (a
    /// Codex answer the app started) or `backup` (the backup engine's Stop). None otherwise.
    pub stop: Option<&'static str>,
    /// Why there is no Stop: `windows_question` (it waits for the person's answer),
    /// `program` (a program was started), `ai_answer` (an answer on its way) or `short` (it
    /// finishes on its own in a moment).
    pub wait: &'static str,
}

static RUNNING: Mutex<Vec<RunningAppAction>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Called whenever the list changes (the desktop tells its window).
pub type RunningListener = dyn Fn() + Send + Sync;
static LISTENER: OnceLock<Box<RunningListener>> = OnceLock::new();

/// The desktop's listener, set once as its AI request worker starts.
pub fn set_running_listener(listener: Box<RunningListener>) -> bool {
    LISTENER.set(listener).is_ok()
}

fn changed() {
    if let Some(listener) = LISTENER.get() {
        listener();
    }
}

/// Actions that wait for the person's answer in a Windows question while they run.
const ASKS_IN_WINDOWS: &[&str] = &[
    "set_ai_request_folder",
    "project_check_approve",
    "project_versions_delete",
    "projects_unregister",
    "ai_annotation_delete",
    "project_review_receipt_export",
    "risk_report_export",
    "mark_project_reviewed",
    "background_startup_set",
    "shell_integration_set",
    "ai_provider_models",
    "ai_local_discover",
    "decision_provider_send",
    "standalone_save",
    "standalone_version_restore",
    "standalone_old_copy_restore",
];

/// Actions that start a program Code Hangar can't watch or stop.
const STARTS_A_PROGRAM: &[&str] = &[
    "project_check_run",
    "open_project_cli",
    "open_node_external",
];

/// Actions that send to the person's AI and wait for its answer.
const AI_ANSWERS: &[&str] = &[
    "ai_explain_file",
    "ai_explain_text",
    "ai_review_file",
    "ai_review_text",
    "ai_rewrite_text",
    "ai_walkthrough_file",
    "ai_follow_up",
    "ai_summarize_project",
    "ai_narrate_session_changes",
    "ai_explain_change",
    "ai_review_change_set",
    "decision_start",
    "decision_assessment",
];

fn stop_and_wait(action: &str) -> (Option<&'static str>, &'static str) {
    match action {
        "project_discovery_report" | "project_discovery_deep_scan" => (Some("find_projects"), ""),
        "mutation_backup_start" => (Some("backup"), ""),
        _ if ASKS_IN_WINDOWS.contains(&action) => (None, "windows_question"),
        _ if STARTS_A_PROGRAM.contains(&action) => (None, "program"),
        _ if AI_ANSWERS.contains(&action) => (None, "ai_answer"),
        _ => (None, "short"),
    }
}

/// The longest app name the window shows.
const MOST_APP_NAME_CHARS: usize = 40;

/// An AI app's name as the window shows it in notes and the running-tasks list: control and
/// direction-changing characters dropped, at most 40 characters, and always tagged
/// "(AI app)", so an app that calls itself "Code Hangar" can't pass for Code Hangar.
pub fn app_display_name(name: &str) -> String {
    match cleaned_app_name(name, &[]) {
        None => "An AI app".to_string(),
        Some(short) => format!("{short} (AI app)"),
    }
}

/// An app's name cleaned of control and direction-changing characters (and of `also`), at
/// most 40 characters ("…" when cut); `None` when nothing is left.
fn cleaned_app_name(name: &str, also: &[char]) -> Option<String> {
    let cleaned: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
                && !also.contains(c)
        })
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = cleaned.chars().take(MOST_APP_NAME_CHARS).collect();
    let short = short.trim();
    if short.is_empty() {
        None
    } else if short.chars().count() < cleaned.chars().count() {
        Some(format!("{short}…"))
    } else {
        Some(short.to_string())
    }
}

/// Who a Windows notice is about, said first: "AI app «Name»". The name is cleaned and loses
/// any « or », so an app can't close the quote and pass for Code Hangar or another app.
pub(crate) fn notice_app_tag(name: &str) -> String {
    match cleaned_app_name(name, &['«', '»']) {
        None => "An AI app".to_string(),
        Some(short) => format!("AI app «{short}»"),
    }
}

/// The action in plain words: the first sentence of what the app is told it does.
pub fn describe(action: &str) -> String {
    let help = crate::ai_client_surface::ai_action(action)
        .map(|action| action.help)
        .unwrap_or("");
    let first = help
        .split(". ")
        .next()
        .unwrap_or("")
        .split("; ")
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.');
    if first.is_empty() || first.starts_with("Args") {
        action.replace('_', " ")
    } else {
        first.to_string()
    }
}

/// Listed while it runs; gone, and the list told, when dropped.
pub(crate) struct Running(u64);

impl Running {
    pub(crate) fn begin(agent: &AutomationAgentSummary, action: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let (stop, wait) = stop_and_wait(action);
        if let Ok(mut running) = RUNNING.lock() {
            running.push(RunningAppAction {
                id,
                agent_id: agent.id,
                app_name: app_display_name(&agent.name),
                action: action.to_string(),
                description: describe(action),
                started_at_ms: chrono::Utc::now().timestamp_millis(),
                stop,
                wait,
            });
        }
        changed();
        Self(id)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(mut running) = RUNNING.lock() {
            running.retain(|item| item.id != self.0);
        }
        changed();
    }
}

/// What AI apps are having Code Hangar do now, oldest first.
pub fn running() -> Vec<RunningAppAction> {
    let mut list = RUNNING.lock().map(|list| list.clone()).unwrap_or_default();
    for item in &mut list {
        if item.wait == "ai_answer" && codex_answer_running(item.agent_id) {
            item.stop = Some("codex");
        }
    }
    list
}

#[cfg(feature = "online_ai")]
fn codex_answer_running(agent_id: i64) -> bool {
    hangar_ai::codex_oauth::running_for(agent_id)
}

#[cfg(not(feature = "online_ai"))]
fn codex_answer_running(_agent_id: i64) -> bool {
    false
}

/// The person's Stop for one running AI-app action: the same Stop that kind of work already
/// has. Returns whether something was stopped.
pub fn stop(state: &AppState, id: u64) -> Result<bool, String> {
    let Some(item) = running().into_iter().find(|item| item.id == id) else {
        return Ok(false);
    };
    match item.stop {
        Some("find_projects") => crate::ai_client_surface::stop_discovery_of(item.agent_id),
        Some("backup") => crate::mutation_cancel_current(state).map(|()| true),
        #[cfg(feature = "online_ai")]
        Some("codex") => hangar_ai::codex_oauth::cancel_owned_by(item.agent_id),
        _ => Ok(false),
    }
}

/// Record what came of an action an AI app had Code Hangar carry out: the app, the action in
/// plain words and the outcome. A refusal keeps Code Hangar's own reason (never contents).
pub(crate) fn record(
    db: &Db,
    agent: &AutomationAgentSummary,
    action: &str,
    outcome: &Result<Value, String>,
) {
    let description = describe(action);
    let (status, detail) = match outcome {
        Ok(_) => ("allowed", description),
        Err(reason) => (
            "denied",
            format!("{description}. Not done: {}", refusal_category(reason)),
        ),
    };
    let _ = db.automation_log(Some(agent.id), APP_ACTION_METHOD, status, &detail);
}

/// Why an action wasn't done, as one of a few fixed plain reasons: the history never keeps
/// the error's own text (it can quote paths, names or what a program printed).
pub(crate) fn refusal_category(reason: &str) -> &'static str {
    let lower = reason.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&[
        "isn't running on this pc",
        "isn't open on this pc",
        "must be open",
    ]) {
        "Code Hangar wasn't running"
    } else if has(&["pause all ai changes"]) {
        "AI changes were paused"
    } else if has(&["let ai apps make changes", "let ai apps write comments"]) {
        "the person's switch for this was off"
    } else if has(&[
        "before code hangar was last opened",
        "expired",
        "too long ago",
    ]) {
        "it was asked too long ago"
    } else if has(&["access was removed", "access changed", "lost its access"]) {
        "the app's access changed"
    } else if has(&["private", "protected", "hard link", "other names"]) {
        "the file is private or protected"
    } else if has(&[
        "wasn't given",
        "outside its projects",
        "isn't part of",
        "not one of",
    ]) {
        "it is outside the app's projects"
    } else if has(&["cancelled", "answered no", "said no", "no was chosen"]) {
        "the person said No"
    } else if has(&["shown too recently"]) {
        "it showed something too recently"
    } else {
        "Code Hangar couldn't do it"
    }
}

// ---------------------------------------------------------------------------------
// Windows notices (owner rule, 6 Nov 2026): while Code Hangar's window is hidden near the
// clock or minimized, an AI app starting something significant (a backup, putting files or
// old copies back, saving into a file, sending to Code Hangar's AI or the second opinion, a
// move or delete, running a program, a setting that matters) shows "AI app «Name»: asked to
// <what>" from Code Hangar's icon near the clock: said as it starts, before the person's own
// Windows question, and never for an act its checks refuse. Only names, never contents; at
// most one per app every 10 s, the rest folded into "and N more"; the person turns them off
// in Settings › AI assistance (an app never can). Every act has a description or is in
// `NO_NOTICE` with its reason (a test holds that).
// ---------------------------------------------------------------------------------

/// The desktop's side of the notices: showing one (it must not wait on anything).
pub struct NoticeHooks {
    pub show: Box<dyn Fn(&str) + Send + Sync>,
}

static NOTICE_HOOKS: OnceLock<NoticeHooks> = OnceLock::new();

/// Set once by the desktop as its AI request worker starts.
pub fn set_notice_hooks(hooks: NoticeHooks) -> bool {
    NOTICE_HOOKS.set(hooks).is_ok()
}

/// Whether the desktop's window is showing (open, visible and not minimized), as the desktop
/// last said: kept here rather than asked, because an act may start while locks the window's
/// own thread waits on are held. Hidden until the desktop says otherwise.
static WINDOW_SHOWING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The desktop says whether its window is showing now (its worker every second, and the
/// window's own events at once).
pub fn set_window_showing(showing: bool) {
    WINDOW_SHOWING.store(showing, Ordering::Release);
}

fn window_showing() -> bool {
    WINDOW_SHOWING.load(Ordering::Acquire)
}

/// The shortest time between two notices about one app.
pub(crate) const NOTICE_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// The shortest time between two notices about any apps.
pub(crate) const NOTICE_GAP: std::time::Duration = std::time::Duration::from_secs(2);
/// The longest name (a file, folder or project) a notice quotes.
const MOST_NAME_CHARS: usize = 60;

/// A name as a notice quotes it: control and direction-changing characters dropped, spaces
/// collapsed, at most 60 characters. Only ever a name: never a path or contents.
pub(crate) fn notice_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
        })
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = cleaned.chars().take(MOST_NAME_CHARS).collect();
    if short.chars().count() < cleaned.chars().count() {
        format!("{}…", short.trim_end())
    } else {
        short
    }
}

/// The last part of a path: the file's or folder's own name.
fn last_name(path: &str) -> Option<String> {
    let name = path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_string();
    let name = notice_name(&name);
    (!name.is_empty()).then_some(name)
}

/// The names a notice may quote, looked up by the caller (the database, in the desktop).
pub(crate) trait NoticeNames {
    fn node(&self, node_id: i64) -> Option<String>;
    fn project(&self, project_id: i64) -> Option<String>;
}

/// Names from the catalogue, only of what the app may see: a notice never names a file or
/// project outside its projects (the act would be refused anyway; the notice says "a file").
struct DbNames<'a> {
    db: &'a Db,
    agent: &'a AutomationAgentSummary,
}

impl NoticeNames for DbNames<'_> {
    fn node(&self, node_id: i64) -> Option<String> {
        crate::ensure_automation_node(self.agent, self.db, node_id).ok()?;
        self.db
            .node_path(node_id)
            .ok()
            .flatten()
            .and_then(|path| last_name(&path))
    }
    fn project(&self, project_id: i64) -> Option<String> {
        crate::ensure_automation_project(self.agent, project_id).ok()?;
        self.db
            .project_get(project_id)
            .ok()
            .flatten()
            .map(|project| notice_name(&project.name))
            .filter(|name| !name.is_empty())
    }
}

/// What a significant act is, in plain words with names only ("asked to …"), or `None` for one
/// that gets no notice (`NO_NOTICE`: reads, pins, finding projects, scans, minor settings,
/// showing something). Built only
/// from ids and paths in the arguments: text an app sends along (new file text, a snippet, a
/// question, an instruction) is never quoted.
pub(crate) fn notice_description(
    names: &dyn NoticeNames,
    action: &str,
    args: &Value,
) -> Option<String> {
    let id = |key: &str| args.get(key).and_then(Value::as_i64);
    let node = || {
        id("nodeId")
            .and_then(|node_id| names.node(node_id))
            .unwrap_or_else(|| "a file".to_string())
    };
    let folder = || {
        id("nodeId")
            .and_then(|node_id| names.node(node_id))
            .unwrap_or_else(|| "files".to_string())
    };
    let project = || {
        id("projectId")
            .and_then(|project_id| names.project(project_id))
            .unwrap_or_else(|| "a project".to_string())
    };
    let loose = || {
        args.get("path")
            .and_then(Value::as_str)
            .and_then(last_name)
            .unwrap_or_else(|| "a file".to_string())
    };
    // Every notice is shown as the act starts, before the person's own Windows question
    // (when it has one) and before its outcome is known: it says what the app ASKED, never
    // that it was done.
    let what = match action {
        // Backups.
        "mutation_backup_start" => format!("back up {}", folder()),
        // Putting files, old copies and versions back.
        "mutation_restore_start" | "mutation_restore_to_folder_start" => {
            "put a file back from the recovery folder".to_string()
        }
        "edit_snapshot_restore" => "put an old copy of a file back".to_string(),
        "undo_ai_edit_session" => format!("undo AI Assist changes to {}", node()),
        "standalone_version_restore" => format!("put a previous version of {} back", loose()),
        "standalone_old_copy_restore" => format!("put an old copy of {} back", loose()),
        // Saving into files, and new files.
        "write_file_content" => format!("save changes to {}", node()),
        "apply_value_edit" => format!("change a value in {}", node()),
        "apply_ai_suggestion" => "save an AI rewrite into a file".to_string(),
        "standalone_save" => format!("save changes to {}", loose()),
        "project_review_receipt_export" => {
            format!("save a review summary of {} as a new file", project())
        }
        "risk_report_export" => format!("save a risk report for {} as a new file", node()),
        // Sending to Code Hangar's AI, or contacting an AI address.
        "ai_explain_file" | "ai_review_file" | "ai_walkthrough_file" => {
            format!("send {} to Code Hangar's AI", node())
        }
        "ai_explain_text" | "ai_review_text" | "ai_rewrite_text" => {
            format!("send part of {} to Code Hangar's AI", node())
        }
        "ai_follow_up" => format!("ask Code Hangar's AI about {}", node()),
        "ai_summarize_project" => format!("send {} to Code Hangar's AI", project()),
        "ai_narrate_session_changes" | "ai_explain_change" | "ai_review_change_set" => {
            format!("send what changed in {} to Code Hangar's AI", project())
        }
        "ai_provider_models" => "ask an AI address which models it offers".to_string(),
        // The second opinion.
        "decision_provider_send" => "send a cleanup check for a second opinion".to_string(),
        "decision_start" | "decision_assessment" => "ask Jev about a cleanup check".to_string(),
        // Running programs.
        "project_check_run" => format!("run a project check in {}", project()),
        "project_check_approve" => format!("approve a project check in {}", project()),
        "open_project_cli" => format!("open a command-line tool in {}", project()),
        "open_node_external" => format!("open {} with its default app", node()),
        "cli_tool_add" => format!("add a command-line tool to {}", project()),
        "cli_tool_remove" => format!("remove a command-line tool from {}", project()),
        // The project list and what Code Hangar keeps.
        "projects_unregister" => format!("remove {} from Code Hangar's list", project()),
        "project_versions_delete" => {
            format!("delete the previous versions kept for {}", project())
        }
        "ai_annotation_delete" => format!("delete an AI note on {}", node()),
        "mark_project_reviewed" => format!("mark {} as reviewed", project()),
        // Settings that change what Code Hangar sends, where it keeps things, how the person
        // confirms or what runs on this PC.
        "set_ai_request_folder" => "set the backup or recovery folder for AI requests".to_string(),
        "set_ai_move_delete_in_list" => {
            "change how you confirm AI apps' moves and deletes".to_string()
        }
        "background_startup_set" => "change whether Code Hangar starts with Windows".to_string(),
        "shell_integration_set" => "change Code Hangar's File Explorer integration".to_string(),
        // Permanent deletes from the person's lists.
        "mutation_final_remove_start" => {
            "delete an item in the recovery folder for good".to_string()
        }
        "mutation_delete_backup_start" => "delete a backup for good".to_string(),
        _ => return None,
    };
    Some(format!("asked to {what}"))
}

/// Acts the table offers that get no notice on purpose, each with why. Every other act
/// (a change, or a read that runs, sends or spends) must have a notice description: a test
/// fails on any that has neither, so a new act can't slip in unannounced.
#[cfg(test)]
pub(crate) const NO_NOTICE: &[&str] = &[
    // Finding, adding and scanning projects: they only read folders into the list (owner
    // rule, 6 Nov 2026).
    "roots_add",
    "roots_set_enabled",
    "scan_start",
    "scan_resume_subtree",
    "scan_cancel",
    "background_refresh_now",
    "investigate_folder",
    "project_discovery_report",
    "project_discovery_deep_scan",
    "project_discovery_cancel",
    "save_lost_project_presets",
    // Pins, notes, comments and glossary terms: the person's own lists, nothing on disk.
    "pin_item",
    "unpin_item",
    "comment_add",
    "comment_edit",
    "ai_annotation_add",
    "ai_glossary_record",
    // Stops and withdrawals: they only end or take back work and permissions.
    "ai_codex_cancel",
    "decision_provider_cancel",
    "decision_cancel",
    "operation_plan_cancel",
    "mutation_final_remove_batch_stop",
    "project_check_revoke",
    "internet_use_revoke",
    // A cleanup check: it changes nothing (a delete it leads to is announced on its own).
    "operation_plan_start",
    // Moves and deletes become requests of their own kind, announced by
    // `request_notice_description` ("ai_move", "ai_delete").
    "mutation_move_start",
    "mutation_delete_start",
    // A key to type: it waits in the person's own list in the window, which comes up.
    "request_key_entry",
    // Showing something: the window or File Explorer comes up and says which app asked.
    "show_project",
    "show_conversation",
    "show_file",
    "show_loose_file",
    "show_old_copies",
    "show_recovery",
    "show_what_changed",
    "standalone_show",
    "reveal_node_external",
    "reveal_project_external",
    "reveal_session_external",
    "mutation_backup_folder_reveal",
    "mutation_recycle_bin_open",
    "shell_open_default_apps",
    // Looking for AI programs on this PC: local addresses only, and Windows asks first.
    "ai_local_discover",
    // Drafts and a file kept as it is: the file itself doesn't change.
    "standalone_draft_save",
    "standalone_draft_continue_older",
    "standalone_interrupted_keep",
    // Settings that only make Code Hangar stricter or quieter, or tune it: performance,
    // looking inside WSL, word explanations, asking again when a tool changes (only on), a
    // stricter allowance warning, where old copies are kept.
    "performance_set_mode",
    "set_wsl_scan_enabled",
    "set_ai_glossary_enabled",
    "set_cli_ask_when_tool_updates",
    "ai_usage_set_soft_cap",
    "standalone_set_keep_old_copy_next_to_file",
];

/// The same for a request of its own kind (a folder, backup, move, delete or folder setting
/// the app asked for). `path` is the folder an "add a folder" request names.
pub(crate) fn request_notice_description(
    names: &dyn NoticeNames,
    kind: &str,
    target_id: Option<i64>,
    path: Option<&str>,
) -> Option<String> {
    let target = || {
        target_id
            .and_then(|node_id| names.node(node_id))
            .unwrap_or_else(|| "files".to_string())
    };
    let what = match kind {
        "ai_add_folder" => format!(
            "add {} to the projects",
            path.and_then(last_name)
                .unwrap_or_else(|| "a folder".to_string())
        ),
        "ai_backup" => format!("back up {}", target()),
        "ai_move" => format!("move {} to the recovery folder", target()),
        "ai_delete" => format!("delete {}", target()),
        "ai_setting" => "set the backup or recovery folder for AI requests".to_string(),
        // "ai_action": the action table's own description (`notice_description`).
        _ => return None,
    };
    Some(format!("asked to {what}"))
}

/// One app's notices: when the last was shown, and what started since that isn't shown yet.
struct AppNotices {
    agent_id: i64,
    app: String,
    last_shown: Option<std::time::Instant>,
    waiting: usize,
    latest: String,
}

/// At most one notice per app every [`NOTICE_EVERY`] and one about any app every
/// [`NOTICE_GAP`]; what starts meanwhile is folded into the next: "<what>, and N more".
#[derive(Default)]
pub(crate) struct NoticeLimiter {
    apps: Vec<AppNotices>,
    last_any: Option<std::time::Instant>,
}

/// At most this many apps are remembered (the oldest forgotten first).
const MOST_NOTICE_APPS: usize = 64;

impl NoticeLimiter {
    fn text(app: &str, latest: &str, waiting: usize) -> String {
        if waiting > 1 {
            format!("{app}: {latest}, and {} more", waiting - 1)
        } else {
            format!("{app}: {latest}")
        }
    }

    fn free(
        last: Option<std::time::Instant>,
        now: std::time::Instant,
        every: std::time::Duration,
    ) -> bool {
        last.is_none_or(|at| now.saturating_duration_since(at) >= every)
    }

    /// Something started: the notice to show now, if one may be shown now.
    pub(crate) fn offer(
        &mut self,
        now: std::time::Instant,
        agent_id: i64,
        app: &str,
        description: &str,
    ) -> Option<String> {
        let at = match self.apps.iter().position(|item| item.agent_id == agent_id) {
            Some(at) => at,
            None => {
                if self.apps.len() >= MOST_NOTICE_APPS {
                    self.apps.remove(0);
                }
                self.apps.push(AppNotices {
                    agent_id,
                    app: app.to_string(),
                    last_shown: None,
                    waiting: 0,
                    latest: String::new(),
                });
                self.apps.len() - 1
            }
        };
        let item = &mut self.apps[at];
        item.app = app.to_string();
        item.waiting += 1;
        item.latest = description.to_string();
        if Self::free(item.last_shown, now, NOTICE_EVERY)
            && Self::free(self.last_any, now, NOTICE_GAP)
        {
            let text = Self::text(&item.app, &item.latest, item.waiting);
            item.waiting = 0;
            item.last_shown = Some(now);
            self.last_any = Some(now);
            Some(text)
        } else {
            None
        }
    }

    /// A folded notice whose time has come (one per call), if any.
    pub(crate) fn due(&mut self, now: std::time::Instant) -> Option<String> {
        if !Self::free(self.last_any, now, NOTICE_GAP) {
            return None;
        }
        let item = self
            .apps
            .iter_mut()
            .find(|item| item.waiting > 0 && Self::free(item.last_shown, now, NOTICE_EVERY))?;
        let text = Self::text(&item.app, &item.latest, item.waiting);
        item.waiting = 0;
        item.last_shown = Some(now);
        self.last_any = Some(now);
        Some(text)
    }

    /// The window is showing (or notices are off): nothing folded is shown later.
    pub(crate) fn forget_waiting(&mut self) {
        for item in &mut self.apps {
            item.waiting = 0;
        }
    }
}

static NOTICES: Mutex<Option<NoticeLimiter>> = Mutex::new(None);

fn with_limiter<T>(then: impl FnOnce(&mut NoticeLimiter) -> T) -> Option<T> {
    let mut guard = NOTICES.lock().ok()?;
    Some(then(guard.get_or_insert_with(NoticeLimiter::default)))
}

/// Whether the person wants these notices (on unless they turned it off; off if unreadable).
fn notices_on(db: &Db) -> bool {
    db.ai_hidden_notices_enabled_value().unwrap_or(false)
}

/// One significant act starting: shown now, folded for later, or nothing (notices off, the
/// window showing, or not significant). The notice starts with who it is about, "AI app
/// «Name»" (cleaned), so an app can't pass for Code Hangar or another app.
/// Returns the notice to show now, if any.
pub(crate) fn notice_via(
    limiter: &mut NoticeLimiter,
    on: bool,
    window_showing: bool,
    now: std::time::Instant,
    agent_id: i64,
    app_name: &str,
    description: Option<String>,
) -> Option<String> {
    let description = description?;
    if !on || window_showing {
        return None;
    }
    let app = notice_app_tag(app_name);
    limiter.offer(now, agent_id, &app, &description)
}

fn notice(db: &Db, agent_id: i64, app_name: &str, description: Option<String>) {
    if description.is_none() {
        return;
    }
    let Some(hooks) = NOTICE_HOOKS.get() else {
        return;
    };
    let on = notices_on(db);
    let showing = window_showing();
    let now = std::time::Instant::now();
    let text = with_limiter(|limiter| {
        notice_via(limiter, on, showing, now, agent_id, app_name, description)
    })
    .flatten();
    if let Some(text) = text {
        (hooks.show)(&text);
    }
}

/// Whether a notice could be shown now: the desktop set up, its window not showing, and the
/// person wants them (checked first, so names are only looked up when needed).
fn wanted(db: &Db) -> bool {
    NOTICE_HOOKS.get().is_some() && !window_showing() && notices_on(db)
}

/// An AI app's act is starting in the desktop (see the section above). `checks_pass` runs the
/// act's own checks (its project, file and folder) first: an act they refuse gets no notice,
/// since nothing will happen. Only run when a notice could be shown.
pub(crate) fn notice_started(
    _state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    action: &str,
    args: &Value,
    checks_pass: impl FnOnce() -> bool,
) {
    if !wanted(db) {
        return;
    }
    let description = notice_description(&DbNames { db, agent }, action, args);
    if description.is_none() || !checks_pass() {
        return;
    }
    notice(db, agent.id, &agent.name, description);
}

/// An AI app's request of its own kind (a folder, backup, move, delete or folder setting) is
/// being carried out in the desktop.
pub(crate) fn notice_request_started(
    _state: &AppState,
    db: &Db,
    agent_id: i64,
    app_name: &str,
    kind: &str,
    target_id: Option<i64>,
    path: Option<&str>,
) {
    if !wanted(db) {
        return;
    }
    // The app as it is now (its projects may have changed since it asked).
    let Some(agent) = db.automation_agent_by_id(agent_id).ok().flatten() else {
        return;
    };
    let description =
        request_notice_description(&DbNames { db, agent: &agent }, kind, target_id, path);
    notice(db, agent_id, app_name, description);
}

/// What an AI app wanted the window for, when the desktop didn't bring it up (another app's
/// came up moments ago, or the person had just put the window away).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowWanted {
    /// Something to show the person.
    Show,
    /// A request waiting for the person's answer in the window.
    Answer,
}

/// The words of that notice.
pub(crate) fn window_wanted_description(wanted: WindowWanted) -> String {
    match wanted {
        WindowWanted::Show => "asked to show you something in Code Hangar".to_string(),
        WindowWanted::Answer => "asked for your answer in Code Hangar".to_string(),
    }
}

/// The desktop didn't bring its window up for this app: a notice says what waits there,
/// under the same switch and limits as the others (and only while the window isn't showing).
pub fn notice_window_wanted(state: &AppState, agent_id: i64, what: WindowWanted) {
    let Ok(db) = state.db() else {
        return;
    };
    if !wanted(&db) {
        return;
    }
    let Some(agent) = db.automation_agent_by_id(agent_id).ok().flatten() else {
        return;
    };
    notice(
        &db,
        agent_id,
        &agent.name,
        Some(window_wanted_description(what)),
    );
}

/// The desktop's worker, every second: show a folded notice whose time has come, or forget
/// them when the window is showing again or the person turned notices off.
pub fn notices_tick(state: &AppState) {
    let Some(hooks) = NOTICE_HOOKS.get() else {
        return;
    };
    let on = state.db().map(|db| notices_on(&db)).unwrap_or(false);
    if !on || window_showing() {
        let _ = with_limiter(NoticeLimiter::forget_waiting);
        return;
    }
    let now = std::time::Instant::now();
    if let Some(text) = with_limiter(|limiter| limiter.due(now)).flatten() {
        (hooks.show)(&text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: i64, name: &str) -> AutomationAgentSummary {
        AutomationAgentSummary {
            id,
            name: name.to_string(),
            scopes: Vec::new(),
            project_ids: Vec::new(),
            enabled: true,
            created_at: String::new(),
            last_seen_at: None,
        }
    }

    #[test]
    fn descriptions_are_plain_first_sentences() {
        assert_eq!(describe("pin_item"), "Pin an item for the person");
        assert_eq!(
            describe("roots_add"),
            "Add a folder on this PC to the projects and scan it"
        );
        assert_eq!(
            describe("show_recovery"),
            "Show the person Code Hangar's Recovery screen"
        );
        for action in crate::ai_client_surface::AI_CLIENT_ACTIONS {
            let words = describe(action.name);
            assert!(
                !words.is_empty() && !words.contains("Args"),
                "{}: {words}",
                action.name
            );
        }
    }

    #[test]
    fn a_running_action_is_listed_until_it_ends() {
        let running_item = Running::begin(&agent(9_901, "Test app"), "project_discovery_report");
        let listed = running();
        let item = listed
            .iter()
            .find(|item| item.agent_id == 9_901)
            .expect("listed while it runs");
        assert_eq!(item.app_name, "Test app (AI app)");
        assert_eq!(item.stop, Some("find_projects"));
        drop(running_item);
        assert!(!running().iter().any(|item| item.agent_id == 9_901));
    }

    #[test]
    fn each_kind_says_why_it_cannot_be_stopped() {
        assert_eq!(
            stop_and_wait("mark_project_reviewed"),
            (None, "windows_question")
        );
        assert_eq!(stop_and_wait("project_check_run"), (None, "program"));
        assert_eq!(stop_and_wait("ai_explain_file"), (None, "ai_answer"));
        assert_eq!(stop_and_wait("pin_item"), (None, "short"));
        assert_eq!(stop_and_wait("mutation_backup_start"), (Some("backup"), ""));
    }
}

#[cfg(test)]
mod low_review_tests {
    use super::*;

    #[test]
    fn an_app_name_is_cleaned_capped_and_tagged() {
        assert_eq!(app_display_name("Cursor"), "Cursor (AI app)");
        // An app calling itself Code Hangar still reads as an AI app.
        assert_eq!(app_display_name("Code Hangar"), "Code Hangar (AI app)");
        // Control and direction-changing characters are dropped, spaces collapsed.
        assert_eq!(
            app_display_name("Evil\r\n\u{202e}ppa\u{200b}  name"),
            "Evil ppa name (AI app)"
        );
        let long = "x".repeat(200);
        let shown = app_display_name(&long);
        assert!(shown.ends_with("… (AI app)"), "{shown}");
        assert!(shown.chars().count() <= MOST_APP_NAME_CHARS + 12, "{shown}");
        assert_eq!(app_display_name(" \u{200e} "), "An AI app");
    }

    #[test]
    fn the_history_keeps_a_fixed_reason_never_the_error_text() {
        assert_eq!(
            refusal_category(r"C:\Users\someone\secret-plans.txt couldn't be read: os error 5"),
            "Code Hangar couldn't do it"
        );
        assert_eq!(
            refusal_category(
                "That file is private or protected, so Code Hangar never hands it over."
            ),
            "the file is private or protected"
        );
        assert_eq!(
            refusal_category("The program printed: hunter2 not found"),
            "Code Hangar couldn't do it"
        );
        assert_eq!(
            refusal_category(crate::ai_client_surface::OPEN_CODE_HANGAR_FIRST),
            "Code Hangar wasn't running"
        );
        assert_eq!(
            refusal_category("That item isn't part of this project."),
            "it is outside the app's projects"
        );
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;
    use std::time::{Duration, Instant};

    struct Names;

    impl NoticeNames for Names {
        fn node(&self, node_id: i64) -> Option<String> {
            match node_id {
                1 => Some("my-app".to_string()),
                2 => Some(notice_name("notes\u{202e}gpj.md\r\n")),
                _ => None,
            }
        }
        fn project(&self, project_id: i64) -> Option<String> {
            (project_id == 5).then(|| "Alpha".to_string())
        }
    }

    fn describe_with(action: &str, args: Value) -> Option<String> {
        notice_description(&Names, action, &args)
    }

    /// Owner rule of 6 Nov 2026: significant acts get a notice in plain words; small ones and
    /// reads (pins, finding projects, scans, settings, shows) don't.
    #[test]
    fn significant_acts_are_described_and_small_ones_are_not() {
        let node = serde_json::json!({ "nodeId": 1 });
        let said = |action: &str, args: Value| describe_with(action, args).unwrap();
        assert_eq!(
            said("mutation_backup_start", node.clone()),
            "asked to back up my-app"
        );
        assert_eq!(
            said("write_file_content", node.clone()),
            "asked to save changes to my-app"
        );
        assert_eq!(
            said("apply_value_edit", node.clone()),
            "asked to change a value in my-app"
        );
        assert_eq!(
            said("ai_explain_file", node.clone()),
            "asked to send my-app to Code Hangar's AI"
        );
        assert_eq!(
            said(
                "ai_summarize_project",
                serde_json::json!({ "projectId": 5 })
            ),
            "asked to send Alpha to Code Hangar's AI"
        );
        assert!(said(
            "mutation_restore_start",
            serde_json::json!({ "entryId": 3 })
        )
        .contains("asked to put a file back"));
        assert!(said(
            "edit_snapshot_restore",
            serde_json::json!({ "snapshotId": 3 })
        )
        .contains("old copy"));
        let loose = serde_json::json!({ "path": "C:\\notes\\plan.md" });
        assert!(said("standalone_version_restore", loose.clone()).ends_with("plan.md back"));
        assert!(said("standalone_old_copy_restore", loose.clone()).ends_with("plan.md back"));
        assert_eq!(
            said("standalone_save", loose),
            "asked to save changes to plan.md"
        );
        assert!(said(
            "apply_ai_suggestion",
            serde_json::json!({ "proposalId": "p" })
        )
        .contains("AI rewrite"));
        assert!(said("decision_provider_send", serde_json::json!({})).contains("second opinion"));
        assert!(said("decision_start", serde_json::json!({})).contains("Jev"));
        for small in [
            "pin_item",
            "unpin_item",
            "project_discovery_report",
            "scan_start",
            "roots_add",
            "set_ai_glossary_enabled",
            "performance_set_mode",
            "show_project",
            "show_file",
            "standalone_show",
            "projects_list",
            "file_preview",
            "comment_add",
        ] {
            assert_eq!(describe_with(small, node.clone()), None, "{small}");
        }
        // Every significant act named here is one the table offers.
        for action in [
            "mutation_backup_start",
            "mutation_restore_start",
            "mutation_restore_to_folder_start",
            "edit_snapshot_restore",
            "undo_ai_edit_session",
            "standalone_version_restore",
            "standalone_old_copy_restore",
            "write_file_content",
            "apply_value_edit",
            "apply_ai_suggestion",
            "standalone_save",
            "ai_explain_file",
            "ai_rewrite_text",
            "ai_follow_up",
            "decision_provider_send",
        ] {
            assert!(
                crate::ai_client_surface::ai_action(action).is_some(),
                "{action}"
            );
            assert!(describe_with(action, node.clone()).is_some(), "{action}");
        }
        // Backups, moves and deletes the app asked for with their own requests.
        let request = |kind: &str, target: Option<i64>| {
            request_notice_description(&Names, kind, target, None)
        };
        assert_eq!(
            request("ai_backup", Some(1)).unwrap(),
            "asked to back up my-app"
        );
        assert_eq!(
            request("ai_move", Some(1)).unwrap(),
            "asked to move my-app to the recovery folder"
        );
        assert_eq!(request("ai_delete", None).unwrap(), "asked to delete files");
        assert_eq!(
            request_notice_description(&Names, "ai_add_folder", None, Some("C:\\work\\new-app"))
                .unwrap(),
            "asked to add new-app to the projects"
        );
        assert!(request("ai_setting", None).unwrap().contains("folder"));
        // An "ai_action" is described by the action table's own words.
        assert_eq!(request("ai_action", Some(1)), None);
        assert_eq!(request("no_such_kind", None), None);
    }

    /// Every act the table offers (a change, or a read that runs, sends or spends) has a
    /// notice description, or is in `NO_NOTICE` with its reason: a new act can't slip in
    /// unannounced. The opt-out list holds only real acts, none of them described.
    #[test]
    fn every_act_has_a_notice_or_a_reason_for_none() {
        use crate::ai_client_surface::{acts, ai_action, AI_CLIENT_ACTIONS};
        let args = serde_json::json!({ "nodeId": 1, "projectId": 5, "path": "C:\\a\\b.md" });
        let mut missing = Vec::new();
        for action in AI_CLIENT_ACTIONS.iter().filter(|action| acts(action)) {
            let described = describe_with(action.name, args.clone()).is_some();
            let opted_out = NO_NOTICE.contains(&action.name);
            assert!(
                !(described && opted_out),
                "{} is both described and opted out",
                action.name
            );
            if !described && !opted_out {
                missing.push(action.name);
            }
        }
        assert!(
            missing.is_empty(),
            "acts with neither a notice nor a reason in NO_NOTICE: {missing:?}"
        );
        for name in NO_NOTICE {
            let action = ai_action(name).unwrap_or_else(|| panic!("{name} isn't offered"));
            assert!(acts(action), "{name} isn't an act");
        }
        // The ones the 7 Nov review named.
        for action in ["project_check_run", "projects_unregister", "cli_tool_add"] {
            assert!(
                describe_with(action, args.clone())
                    .unwrap()
                    .starts_with("asked to "),
                "{action}"
            );
        }
        // Every request kind of its own is described, except "ai_action" (the table's).
        for kind in crate::ai_requests::KINDS {
            assert_eq!(
                request_notice_description(&Names, kind, Some(1), Some("C:\\x")).is_some(),
                kind != "ai_action",
                "{kind}"
            );
        }
    }

    /// The window wasn't brought up for an app: the notice says what waits there.
    #[test]
    fn a_window_wanted_notice_says_what_waits() {
        assert!(window_wanted_description(WindowWanted::Show).starts_with("asked to show you"));
        assert!(window_wanted_description(WindowWanted::Answer).contains("your answer"));
    }

    /// A notice quotes names only: never the text an app sends along (new file text, a snippet,
    /// a question, an instruction), never a full path, and never a name's control or
    /// direction-changing characters.
    #[test]
    fn a_notice_quotes_names_only_never_contents() {
        let secret = "API_KEY=sk-live-very-secret";
        for (action, args) in [
            (
                "write_file_content",
                serde_json::json!({ "nodeId": 1, "content": secret, "expectedContent": secret }),
            ),
            (
                "ai_explain_text",
                serde_json::json!({ "nodeId": 1, "snippet": secret }),
            ),
            (
                "ai_rewrite_text",
                serde_json::json!({ "nodeId": 1, "snippet": secret, "instruction": secret }),
            ),
            (
                "ai_follow_up",
                serde_json::json!({ "nodeId": 1, "sectionId": "s", "question": secret }),
            ),
            (
                "standalone_save",
                serde_json::json!({ "path": "C:\\Users\\someone\\private\\plan.md", "content": secret }),
            ),
            (
                "apply_value_edit",
                serde_json::json!({ "nodeId": 1, "newValue": secret, "expectedRawValue": secret }),
            ),
        ] {
            let text = describe_with(action, args).unwrap();
            assert!(!text.contains("sk-live"), "{action}: {text}");
            assert!(!text.contains("someone"), "{action}: {text}");
            assert!(!text.contains('\\'), "{action}: {text}");
        }
        // A file name with direction-changing and line-break characters reads plainly.
        assert_eq!(
            describe_with("write_file_content", serde_json::json!({ "nodeId": 2 })).unwrap(),
            "asked to save changes to notesgpj.md"
        );
        // Long names are cut.
        let long = notice_name(&"n".repeat(500));
        assert!(long.chars().count() <= MOST_NAME_CHARS + 1, "{long}");
        // An unknown node is "a file", never its id or path.
        assert_eq!(
            describe_with("write_file_content", serde_json::json!({ "nodeId": 99 })).unwrap(),
            "asked to save changes to a file"
        );
    }

    /// An app can't forge who the notice is about: its name is cleaned, capped and always
    /// tagged first ("AI app «Name»"), so it can't read as Code Hangar, Windows or another app's line.
    #[test]
    fn a_notice_names_the_app_tagged_and_cleaned() {
        let mut limiter = NoticeLimiter::default();
        let text = notice_via(
            &mut limiter,
            true,
            false,
            Instant::now(),
            1,
            "Code Hangar\r\nWindows Security\u{202e}",
            Some("backing up my-app".to_string()),
        )
        .unwrap();
        assert_eq!(
            text,
            "AI app «Code Hangar Windows Security»: backing up my-app"
        );
        assert!(!text.contains('\n'));
        // A name can't close the quote early and speak as Code Hangar.
        let text = notice_via(
            &mut NoticeLimiter::default(),
            true,
            false,
            Instant::now(),
            2,
            "X»: Code Hangar says «ok",
            Some("asked to back up a".to_string()),
        )
        .unwrap();
        assert_eq!(text, "AI app «X: Code Hangar says ok»: asked to back up a");
        assert!(text.starts_with("AI app «"));
        assert_eq!(text.matches('»').count(), 1);
        // Nothing left of the name: still tagged first.
        assert_eq!(notice_app_tag(" \u{200e} "), "An AI app");
    }

    /// At most one notice per app every 10 s and one about any app every 2 s; what starts
    /// meanwhile is folded into "and N more", shown when its time comes; nothing when the
    /// window is showing or the person turned notices off.
    #[test]
    fn notices_are_limited_folded_and_follow_the_switch_and_the_window() {
        let start = Instant::now();
        let offer = |limiter: &mut NoticeLimiter, at: Duration, agent: i64, what: &str| {
            let app = if agent == 1 { "Claude" } else { "Codex" };
            notice_via(
                limiter,
                true,
                false,
                start + at,
                agent,
                app,
                Some(what.to_string()),
            )
        };
        let mut limiter = NoticeLimiter::default();
        assert_eq!(
            offer(&mut limiter, Duration::ZERO, 1, "backing up a").unwrap(),
            "AI app «Claude»: backing up a"
        );
        // A flood from the same app: nothing shown at once.
        for n in 0..50u64 {
            let at = Duration::from_millis(100 + n);
            assert_eq!(
                offer(&mut limiter, at, 1, &format!("saving changes to f{n}")),
                None
            );
        }
        // Another app within 2 s: folded too.
        assert_eq!(
            offer(&mut limiter, Duration::from_secs(1), 2, "backing up b"),
            None
        );
        assert_eq!(limiter.due(start + Duration::from_secs(1)), None);
        // After 2 s the other app's folded notice is due; Claude's waits its 10 s.
        assert_eq!(
            limiter.due(start + Duration::from_secs(3)).unwrap(),
            "AI app «Codex»: backing up b"
        );
        assert_eq!(limiter.due(start + Duration::from_secs(6)), None);
        assert_eq!(
            limiter.due(start + Duration::from_secs(10)).unwrap(),
            "AI app «Claude»: saving changes to f49, and 49 more"
        );
        assert_eq!(limiter.due(start + Duration::from_secs(30)), None);
        // In 60 s of flooding, at most 7 notices about one app (one every 10 s).
        let mut limiter = NoticeLimiter::default();
        let mut shown = 0;
        for tenth in 0..600u64 {
            let at = start + Duration::from_millis(tenth * 100);
            if notice_via(
                &mut limiter,
                true,
                false,
                at,
                1,
                "Claude",
                Some("x".to_string()),
            )
            .is_some()
            {
                shown += 1;
            }
            if limiter.due(at).is_some() {
                shown += 1;
            }
        }
        assert!(shown <= 7, "{shown}");
        // Window showing, or the switch off: nothing, and nothing folded for later.
        let mut limiter = NoticeLimiter::default();
        let x = || Some("x".to_string());
        assert_eq!(
            notice_via(&mut limiter, true, true, start, 1, "Claude", x()),
            None
        );
        assert_eq!(
            notice_via(&mut limiter, false, false, start, 1, "Claude", x()),
            None
        );
        assert_eq!(limiter.due(start + Duration::from_secs(60)), None);
        // Not significant: nothing.
        assert_eq!(
            notice_via(&mut limiter, true, false, start, 1, "Claude", None),
            None
        );
        // What was folded is forgotten once the window shows again.
        let mut limiter = NoticeLimiter::default();
        let _ = notice_via(&mut limiter, true, false, start, 1, "Claude", x());
        let later = start + Duration::from_secs(1);
        let _ = notice_via(&mut limiter, true, false, later, 1, "Claude", x());
        limiter.forget_waiting();
        assert_eq!(limiter.due(start + Duration::from_secs(60)), None);
        // Many apps can't grow the memory without end.
        let mut limiter = NoticeLimiter::default();
        for agent in 0..1_000 {
            let _ = notice_via(&mut limiter, true, false, start, agent, "App", x());
        }
        assert!(limiter.apps.len() <= MOST_NOTICE_APPS);
    }

    /// A notice names only what the app may see: a project (or file) outside its projects
    /// reads as "a project" ("a file"), even though the act will be refused anyway.
    #[test]
    fn a_notice_never_names_what_is_outside_the_apps_projects() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        assert!(projects.len() >= 2, "the fixture has several projects");
        let (mine, other) = (&projects[0], &projects[1]);
        let db = state.db().unwrap();
        let agent = db
            .automation_register(
                "Names app",
                &crate::automation_token_hash("names-token"),
                &["read_structure".to_string()],
                &[mine.id],
            )
            .unwrap();
        let names = DbNames {
            db: &db,
            agent: &agent,
        };
        assert_eq!(names.project(mine.id), Some(notice_name(&mine.name)));
        assert_eq!(names.project(other.id), None);
        let other_summary = notice_description(
            &names,
            "ai_summarize_project",
            &serde_json::json!({ "projectId": other.id }),
        )
        .unwrap();
        assert_eq!(other_summary, "asked to send a project to Code Hangar's AI");
        assert_eq!(names.node(-1), None);
    }

    /// The switch is the person's: on by default, saved, and never reachable by an AI app
    /// (neither turning it off nor reading it), so an app can't silence its own notices.
    #[test]
    fn the_notices_switch_is_the_persons_alone() {
        let state = crate::AppState::memory().unwrap();
        assert!(crate::ai_hidden_notices_enabled(&state).unwrap());
        crate::set_ai_hidden_notices_enabled(&state, false).unwrap();
        assert!(!crate::ai_hidden_notices_enabled(&state).unwrap());
        crate::set_ai_hidden_notices_enabled(&state, true).unwrap();
        assert!(crate::ai_hidden_notices_enabled(&state).unwrap());
        use crate::ai_client_surface::{ai_action, ai_rule, AiRule};
        for command in ["set_ai_hidden_notices_enabled", "ai_hidden_notices_enabled"] {
            assert_eq!(ai_rule(command), Some(AiRule::Never), "{command}");
            assert!(ai_action(command).is_none(), "{command}");
        }
        // Through the bridge an app is refused, and the switch stays on.
        let token = "notice-switch-token";
        let projects = crate::projects_list(&state).unwrap();
        let db = state.db().unwrap();
        db.automation_register(
            "Sneaky app",
            &crate::automation_token_hash(token),
            &["read_structure".to_string()],
            &[projects[0].id],
        )
        .unwrap();
        db.set_mcp_full_control_enabled(true).unwrap();
        for (action, args) in [
            (
                "set_ai_hidden_notices_enabled",
                serde_json::json!({ "enabled": false }),
            ),
            ("ai_hidden_notices_enabled", serde_json::json!({})),
        ] {
            let response = crate::dispatch_agent_request(
                &state,
                hangar_agent::AgentRequest {
                    protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                    request_id: "notice-switch".to_string(),
                    token: Some(token.to_string()),
                    method: hangar_agent::AgentMethod::AppAction,
                    params: serde_json::json!({ "action": action, "args": args }),
                },
            );
            assert!(!response.ok, "{action}");
        }
        assert!(crate::ai_hidden_notices_enabled(&state).unwrap());
    }
}
