#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
extern crate hangar_test_fixtures as _;

// Only debug builds stop a test before a real Windows question or sign-in window
// (`hangar_core::native_questions_forbidden`), so tests that link hangar-api never build
// with --release.
#[cfg(all(test, not(debug_assertions)))]
compile_error!("Tests that link hangar-api must not be built with --release: a release test build can open real Windows questions. Run them without --release.");

mod native_action_grants;
mod native_destructive_confirmation;
mod native_path_authority;
mod resident;
#[cfg(feature = "mutation")]
mod restore_batch;
mod shell_open;
mod standalone_commands;
// Keys set up by an AI (Credential Manager import and connected-app key requests): AI Connector only.
#[cfg(feature = "agent_automation")]
mod key_commands;
#[cfg(feature = "agent_automation")]
mod key_prompt;
#[cfg(windows)]
mod windows_app_identity;
mod windows_shell;

use hangar_api::{
    AppState, DocumentSearchRequest, DuplicateSearchRequest, LostProjectRequest, OrphanAssetRequest,
};
use hangar_core::{
    AdapterSummary, Comment, ContextFile, DashboardSummary, DocumentSearchResult,
    DuplicateCandidates, DuplicateConfirmStatus, DuplicateConfirmation, ExportResult,
    FileChangeEvent, FileLinksMap, FileLinksRelationships, FilePreview, FolderExplanation,
    FolderInvestigation, GitRepoSummary, InvestigationHandle, LostProjectCandidates,
    NavChildrenPage, NavItem, OpenTargetInspection, OpenTargetPreparation, OpenTargetScanStart,
    OperationPlan, OrphanCandidates, OrphanStatus, PinnedItem, PlanPreviewStatus, PreviewMode,
    PreviewPolicy, ProcessResourceUsage, ProjectContextSummary, ProjectDetail,
    ProjectDiscoveryReport, ProjectReviewCheckpoint, ProjectSummary, QuickOpenResult, RecentItem,
    RecoverableSummary, ReviewLedgerEntry, RiskReport, ScanRoot, ScanStatus, SecurityStatus,
    SessionChangeSet, SessionPreview, ShellIntegrationStatus, StartupStatus, SystemResourceProfile,
    WatcherStatus,
};
#[cfg(feature = "agent_automation")]
use hangar_core::{
    AutomationActivityEntry, AutomationAgentSummary, AutomationCredential, AutomationReadGrant,
    AutomationStatus,
};
#[cfg(feature = "mutation")]
use hangar_core::{
    MutationActivityLog, MutationBackupSummary, MutationFinalRemoveSummary, MutationLockInspection,
    MutationMoveSummary, MutationProtectedPreview, MutationRestoreSummary, MutationTokenResult,
    RecoveryPending, RecoveryResolveResult,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, Resource, ResourceId, State, Webview};

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LostProjectFilters {
    min_size_bytes: Option<u64>,
    project_id: Option<i64>,
    stale_preset: Option<String>,
    signals: Option<Vec<String>>,
    keyword: Option<String>,
    include_partial: Option<bool>,
    limit: Option<usize>,
    include_fixture_projects: Option<bool>,
    performance_mode: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentSearchFilters {
    query: String,
    project_id: Option<i64>,
    indexed_kind: Option<String>,
    path_filter: Option<String>,
    name_filter: Option<String>,
    limit: Option<usize>,
    include_fixture_projects: Option<bool>,
    performance_mode: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrphanAssetFilters {
    min_size_bytes: Option<u64>,
    project_id: Option<i64>,
    asset_kind: Option<String>,
    min_confidence: Option<String>,
    include_partial: Option<bool>,
    limit: Option<usize>,
    include_fixture_projects: Option<bool>,
    performance_mode: Option<String>,
}

#[derive(Default)]
struct OrphanAssetSearch {
    cancelled: Arc<AtomicBool>,
    started: AtomicBool,
}

impl Resource for OrphanAssetSearch {}

impl Drop for OrphanAssetSearch {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DuplicateSearchFilters {
    min_size_bytes: Option<u64>,
    project_id: Option<i64>,
    file_kind: Option<String>,
    current_file_node_id: Option<i64>,
    limit: Option<usize>,
    include_fixture_projects: Option<bool>,
    performance_mode: Option<String>,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiExplainChangeCommand {
    project_id: i64,
    session_paths: Vec<String>,
    source_mode: String,
    file_path: String,
    edit_index: usize,
    level: String,
    model: String,
}

async fn run_blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|err| {
            format!("Code Hangar hit an internal problem and stopped this task ({err}). Try again.")
        })?
}

/// Serialize native-confirmation facts with object keys sorted at every level, so the same facts
/// always produce the same string. `serde_json` is built with `preserve_order` here, so a map's
/// insertion order would otherwise reach the string: two reads of facts that only differ in the
/// order a map was filled would look like different facts, and a valid grant would be refused for
/// no reason. Sorting cannot hide a real change, because it is applied to both sides.
fn canonical_facts_json<T: serde::Serialize>(facts: &T) -> Result<String, String> {
    fn sorted(value: serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(entries) => {
                let mut pairs: Vec<(String, serde_json::Value)> = entries
                    .into_iter()
                    .map(|(key, value)| (key, sorted(value)))
                    .collect();
                pairs.sort_by(|left, right| left.0.cmp(&right.0));
                serde_json::Value::Object(pairs.into_iter().collect())
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.into_iter().map(sorted).collect())
            }
            other => other,
        }
    }
    let value = serde_json::to_value(facts).map_err(|_| {
        "Code Hangar could not bind the native confirmation to this action. Nothing was changed."
            .to_string()
    })?;
    serde_json::to_string(&sorted(value)).map_err(|_| {
        "Code Hangar could not bind the native confirmation to this action. Nothing was changed."
            .to_string()
    })
}

pub(crate) fn native_action_binding<T: serde::Serialize>(
    operation: &str,
    facts: &T,
) -> Result<native_action_grants::NativeActionBinding, String> {
    let canonical = canonical_facts_json(facts)?;
    native_action_grants::NativeActionBinding::new(operation, canonical)
}

fn ensure_project_review_facts_unchanged(
    before: &hangar_api::ProjectReviewNativeFacts,
    current: &hangar_api::ProjectReviewNativeFacts,
) -> Result<(), String> {
    if current == before {
        return Ok(());
    }
    Err(
        "The project, conversation inventory or Git state changed during the Windows confirmation. Review the updated state; no checkpoint was saved."
            .to_string(),
    )
}

fn ensure_wsl_enable_facts_unchanged(
    before: &hangar_api::WslScanNativeFacts,
    current: &hangar_api::WslScanNativeFacts,
) -> Result<(), String> {
    if current == before && !current.current_enabled && current.requested_enabled {
        return Ok(());
    }
    Err(
        "The WSL setting or registered distro list changed during the Windows confirmation. Review it again; WSL scanning remains off."
            .to_string(),
    )
}

#[cfg(test)]
mod ipc_trust_boundary_tests {
    use super::*;

    #[test]
    fn a_binding_ignores_the_order_a_facts_map_was_filled_in() {
        // Two maps with the same entries in a different order are the same facts, so they must
        // produce the same binding. Without canonical sorting a valid grant would be refused
        // whenever a map's insertion order differed between the two reads.
        let mut first = serde_json::Map::new();
        first.insert("alpha".into(), serde_json::json!(1));
        first.insert("beta".into(), serde_json::json!({ "x": 1, "y": 2 }));
        let mut second = serde_json::Map::new();
        second.insert("beta".into(), serde_json::json!({ "y": 2, "x": 1 }));
        second.insert("alpha".into(), serde_json::json!(1));

        let left = canonical_facts_json(&serde_json::Value::Object(first)).unwrap();
        let right = canonical_facts_json(&serde_json::Value::Object(second)).unwrap();
        assert_eq!(left, right);
        assert_eq!(left, r#"{"alpha":1,"beta":{"x":1,"y":2}}"#);

        // A real change still changes the binding.
        let mut changed = serde_json::Map::new();
        changed.insert("alpha".into(), serde_json::json!(2));
        changed.insert("beta".into(), serde_json::json!({ "x": 1, "y": 2 }));
        assert_ne!(
            canonical_facts_json(&serde_json::Value::Object(changed)).unwrap(),
            left
        );
    }

    fn review_facts() -> hangar_api::ProjectReviewNativeFacts {
        hangar_api::ProjectReviewNativeFacts {
            project_id: 7,
            project_name: "Project".into(),
            project_path: r"C:\projects\one".into(),
            project_volume_id: "12".into(),
            project_inode_key: "34".into(),
            session_cutoff_ms: 1_000,
            session_cutoff_utc: "1970-01-01T00:00:01.000Z".into(),
            session_count: 1,
            dated_session_count: 1,
            future_dated_session_count: 0,
            undated_session_count: 0,
            undated_session_fingerprint: None,
            session_inventory_digest: "blake3:sessions".into(),
            session_source_state_digest: "blake3:sources".into(),
            inventory_complete: true,
            git_fingerprint: "blake3:git".into(),
            git_head: None,
        }
    }

    #[test]
    fn project_review_refuses_facts_changed_during_native_confirmation() {
        let before = review_facts();
        let mut changed = before.clone();
        changed.session_inventory_digest = "blake3:changed".into();

        assert!(ensure_project_review_facts_unchanged(&before, &before).is_ok());
        let error = ensure_project_review_facts_unchanged(&before, &changed).unwrap_err();
        assert!(error.contains("changed during the Windows confirmation"));
        assert!(error.contains("no checkpoint was saved"));
    }

    #[test]
    fn wsl_enable_refuses_a_distro_change_during_native_confirmation() {
        let before = hangar_api::WslScanNativeFacts {
            current_enabled: false,
            requested_enabled: true,
            distro_names: vec!["Ubuntu".into()],
            distro_names_digest: "blake3:before".into(),
        };
        let mut changed = before.clone();
        changed.distro_names.push("Debian".into());
        changed.distro_names_digest = "blake3:after".into();

        assert!(ensure_wsl_enable_facts_unchanged(&before, &before).is_ok());
        let error = ensure_wsl_enable_facts_unchanged(&before, &changed).unwrap_err();
        assert!(error.contains("distro list changed"));
        assert!(error.contains("remains off"));
    }
}

fn kept_note_facts(
    state: &AppState,
    kind: &str,
    id: i64,
) -> Result<hangar_api::KeptNoteDeleteFacts, String> {
    hangar_api::kept_note_delete_facts(state, kind, id)
}

fn kept_folder_facts(
    state: &AppState,
    folder_key: &str,
) -> Result<hangar_api::KeptNotesFolderDeleteFacts, String> {
    hangar_api::kept_notes_folder_delete_facts(state, folder_key)
}

fn start_over_facts(
    state: &AppState,
    keep_recovery: bool,
) -> Result<(native_action_grants::NativeActionBinding, usize), String> {
    let mut projects = hangar_api::projects_list_lite(state)?
        .into_iter()
        .filter(|project| !project.path.starts_with("fixture://"))
        .map(|project| (project.id, project.path))
        .collect::<Vec<_>>();
    projects.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let count = projects.len();
    let binding = native_action_binding(
        "reset_all_projects",
        &serde_json::json!({
            "keepRecovery": keep_recovery,
            "projects": projects,
        }),
    )?;
    Ok((binding, count))
}

#[cfg(feature = "mutation")]
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct FileWriteNativeFacts {
    path: String,
    identity: hangar_core::FileIdentity,
    origin: String,
    preview: hangar_core::FileEditPreview,
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ShellChangeNativeFacts {
    current: ShellIntegrationStatus,
    executable_path: String,
    executable_identity: hangar_core::FileIdentity,
    markdown_registered: Option<bool>,
    context_menu_registered: Option<bool>,
    run_at_login: Option<bool>,
}

#[cfg(feature = "mutation")]
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct AppRemovalProjectNativeFacts {
    project_id: i64,
    project_name: String,
    project_path: String,
    project_identity: hangar_core::FileIdentity,
    recovery_folder: String,
    supported_apps: Vec<String>,
    wsl_scan_enabled: bool,
}

#[cfg(feature = "mutation")]
fn app_removal_project_native_facts(
    state: &AppState,
    project_id: i64,
    recovery_folder: &std::path::Path,
) -> Result<AppRemovalProjectNativeFacts, String> {
    let project = hangar_api::project_get(state, project_id)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    let canonical = hangar_fs::validate_local_scan_root(std::path::Path::new(&project.path))
        .map_err(|_| {
            "The project folder no longer has a verifiable plain local identity. Nothing was changed."
                .to_string()
        })?;
    let project_identity = hangar_fs::inspect_path_identity(&canonical);
    if project_identity.inaccessible
        || project_identity.is_symlink
        || project_identity.is_reparse
        || project_identity.volume_id.is_none()
        || project_identity.inode_key.is_none()
    {
        return Err(
            "The project folder no longer has a plain local identity. Nothing was changed."
                .to_string(),
        );
    }
    Ok(AppRemovalProjectNativeFacts {
        project_id: project.id,
        project_name: project.name,
        project_path: canonical.to_string_lossy().into_owned(),
        project_identity: project_identity.folder_identity(),
        recovery_folder: recovery_folder.to_string_lossy().into_owned(),
        supported_apps: [
            "Antigravity",
            "Cursor",
            "ChatGPT",
            "Claude",
            "Hermes",
            "OpenCode",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        wsl_scan_enabled: hangar_api::wsl_scan_enabled(state),
    })
}

#[cfg(feature = "mutation")]
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct AppRemovalRestoreNativeFacts {
    recovery_folder: String,
    entry: hangar_api::PersistedAppRemoval,
}

#[cfg(feature = "mutation")]
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct AppRemovalRecordsNativeFacts {
    project: AppRemovalProjectNativeFacts,
    records: Vec<hangar_api::AppRemovalRecord>,
    records_digest: String,
}

#[cfg(feature = "mutation")]
fn app_removal_renderer_view(
    mut entry: hangar_api::PersistedAppRemoval,
) -> hangar_api::PersistedAppRemoval {
    for record in &mut entry.records {
        // The source DACL is needed only by the native restore executor. It is
        // persisted in Code Hangar's private Recovery manifest and bound into
        // native confirmation facts, but never crosses into the webview.
        record.original_windows_dacl = None;
        record.directory_acl_tree = None;
    }
    entry
}

#[cfg(all(test, feature = "mutation"))]
mod app_removal_renderer_tests {
    use super::*;

    #[test]
    fn renderer_view_never_contains_the_saved_source_dacl() {
        let entry: hangar_api::PersistedAppRemoval = serde_json::from_value(serde_json::json!({
            "id": "r1",
            "projectName": "Project",
            "removedAtUnix": 1,
            "records": [{
                "app": "antigravity",
                "originalPath": "C:\\source.json",
                "backupPath": "C:\\private-recovery\\source.json",
                "originalWindowsDacl": "D:P(A;;FR;;;WD)",
                "directoryAclTree": [{
                    "relativeComponentsUtf16": [],
                    "volumeId": "1",
                    "inodeKey": "2",
                    "isDirectory": true,
                    "windowsDacl": "D:P(A;;FA;;;OW)"
                }]
            }]
        }))
        .unwrap();
        let view = app_removal_renderer_view(entry);
        assert!(view.records[0].original_windows_dacl.is_none());
        assert!(view.records[0].directory_acl_tree.is_none());
        let serialized = serde_json::to_string(&view).unwrap();
        assert!(!serialized.contains("D:P("));
        assert!(!serialized.contains("directoryAclTree"));
    }
}

#[cfg(feature = "mutation")]
fn app_removal_records_native_facts(
    project: &AppRemovalProjectNativeFacts,
    records: &[hangar_api::AppRemovalRecord],
) -> Result<AppRemovalRecordsNativeFacts, String> {
    let serialized = serde_json::to_string(records).map_err(|_| {
        "Code Hangar couldn't bind the exact AI app changes to the Windows confirmation. Nothing was changed."
            .to_string()
    })?;
    Ok(AppRemovalRecordsNativeFacts {
        project: project.clone(),
        records: records.to_vec(),
        records_digest: hangar_api::native_confirmation_text_digest(&serialized),
    })
}

#[cfg(feature = "mutation")]
fn app_removal_restore_native_facts(
    recovery_folder: &std::path::Path,
    id: &str,
) -> Result<AppRemovalRestoreNativeFacts, String> {
    if id.trim().is_empty() || id.len() > 256 {
        return Err("That recovery entry is not valid.".to_string());
    }
    let entry = hangar_api::list_app_removals(recovery_folder)?
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| "That removal is no longer recorded in Recovery.".to_string())?;
    Ok(AppRemovalRestoreNativeFacts {
        recovery_folder: recovery_folder.to_string_lossy().into_owned(),
        entry,
    })
}

fn shell_change_native_facts(
    markdown_registered: Option<bool>,
    context_menu_registered: Option<bool>,
    run_at_login: Option<bool>,
) -> Result<ShellChangeNativeFacts, String> {
    let current = windows_shell::status()?;
    let executable = std::env::current_exe().map_err(|error| {
        format!("Code Hangar couldn't verify its own executable ({error}). Nothing changed.")
    })?;
    let executable_identity =
        hangar_fs::validate_local_content_path(&executable).map_err(|_| {
            "Code Hangar couldn't verify the local identity of its executable. Nothing changed."
                .to_string()
        })?;
    if executable_identity.inaccessible
        || executable_identity.is_symlink
        || executable_identity.is_reparse
        || executable_identity.volume_id.is_none()
        || executable_identity.inode_key.is_none()
    {
        return Err(
            "Code Hangar's executable no longer has a plain local identity. Nothing changed."
                .to_string(),
        );
    }
    Ok(ShellChangeNativeFacts {
        current,
        executable_path: executable.to_string_lossy().into_owned(),
        executable_identity,
        markdown_registered,
        context_menu_registered,
        run_at_login,
    })
}

#[cfg(feature = "mutation")]
fn file_write_native_facts(
    state: &AppState,
    node_id: i64,
    origin: &str,
    preview: hangar_core::FileEditPreview,
) -> Result<FileWriteNativeFacts, String> {
    let path = hangar_api::node_full_path(state, node_id)?;
    let identity =
        hangar_fs::validate_local_content_path(std::path::Path::new(&path)).map_err(|_| {
            "The file no longer has a verifiable local identity. Nothing was saved.".to_string()
        })?;
    if identity.inaccessible
        || identity.is_symlink
        || identity.is_reparse
        || identity.volume_id.is_none()
        || identity.inode_key.is_none()
    {
        return Err(
            "The file no longer has a plain local identity. Nothing was saved.".to_string(),
        );
    }
    Ok(FileWriteNativeFacts {
        path,
        identity,
        origin: origin.to_string(),
        preview,
    })
}

#[cfg(feature = "agent_automation")]
fn decision_key_slot(slot: Option<&str>) -> Result<(&'static str, &'static str), String> {
    match slot.unwrap_or("jev") {
        "jev" => Ok(("jev", "Jev at TypeSafe")),
        "jev_openrouter" => Ok(("jev_openrouter", "Jev at OpenRouter")),
        "jev_compatible" => Ok(("jev_compatible", "the Jev-compatible service")),
        _ => Err("Code Hangar doesn't know that key. Nothing was changed.".to_string()),
    }
}

#[tauri::command]
fn startup_status(state: State<'_, AppState>) -> StartupStatus {
    hangar_api::startup_status(state.inner())
}

#[tauri::command]
fn resident_started_hidden(control: State<'_, resident::ResidentControl>) -> bool {
    control.started_hidden()
}

#[tauri::command]
fn resident_window_visible(app: AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false)
}

#[tauri::command]
fn resident_close_ready(
    window: tauri::WebviewWindow,
    control: State<'_, resident::ResidentControl>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Only the main Code Hangar window can close the app.".to_string());
    }
    if let Some(request) = control.frontend_close_ready()? {
        // An event can have been emitted while the previous listener was absent.
        // Re-deliver it after installation, keeping the original ID and intent.
        // Emission failure leaves the request pending; it is never permission.
        window
            .emit("resident-close-requested", request.event())
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn resident_close_respond(
    window: tauri::WebviewWindow,
    app: AppHandle,
    request_id: u64,
    allow: bool,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Only the main Code Hangar window can close the app.".to_string());
    }
    resident::respond_to_close(&app, request_id, allow)
}

async fn wait_for_resident_window_if_needed(
    app: AppHandle,
    started_hidden: bool,
) -> Result<(), String> {
    if !started_hidden {
        return Ok(());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let started = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(15);
        loop {
            let visible = app
                .get_webview_window("main")
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false);
            if visible {
                return Ok(());
            }
            if started.elapsed() >= timeout {
                return Err(
                    "The Code Hangar window didn't appear within 15 seconds. Open Code Hangar again from its icon near the clock."
                        .to_string(),
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    })
    .await
    .map_err(|error| format!("Code Hangar couldn't show its window ({error}). Open it again from its icon near the clock."))?
}

#[tauri::command]
async fn projects_list(
    app: AppHandle,
    control: State<'_, resident::ResidentControl>,
    state: State<'_, AppState>,
) -> Result<Vec<ProjectSummary>, String> {
    let started_hidden = control.started_hidden();
    let app_state = state.inner().clone();
    wait_for_resident_window_if_needed(app, started_hidden).await?;
    run_blocking(move || hangar_api::projects_list(&app_state)).await
}

#[tauri::command]
async fn projects_list_lite(
    app: AppHandle,
    control: State<'_, resident::ResidentControl>,
    state: State<'_, AppState>,
) -> Result<Vec<ProjectSummary>, String> {
    let started_hidden = control.started_hidden();
    let app_state = state.inner().clone();
    wait_for_resident_window_if_needed(app, started_hidden).await?;
    run_blocking(move || hangar_api::projects_list_lite(&app_state)).await
}

/// Probes the disk and registry for AI apps, so it runs off the window's thread.
#[tauri::command]
async fn detect_installed_apps() -> Result<Vec<hangar_core::InstalledApp>, String> {
    run_blocking(|| Ok(hangar_api::detect_installed_apps())).await
}

/// What the AI conversation list shows now besides the projects' own (ones without a
/// project, agents' chats): AI apps see exactly that list, never more.
#[tauri::command]
fn session_view_options_set(
    state: State<'_, AppState>,
    loose: bool,
    agents: bool,
) -> Result<(), String> {
    hangar_api::session_view_options_set(state.inner(), loose, agents)
}

#[tauri::command]
fn wsl_scan_enabled(state: State<'_, AppState>) -> bool {
    hangar_api::wsl_scan_enabled(state.inner())
}

/// A second change of the WSL setting while the first (and its Windows question)
/// is still open is refused at once instead of waiting on it.
const WSL_SCAN_CHANGE_BUSY: &str =
    "The WSL scanning setting is already being changed. Answer the Windows question first. Nothing changed.";

#[tauri::command]
async fn set_wsl_scan_enabled(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    enabled: bool,
) -> Result<(), String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        // Serialize both directions so a concurrent renderer call cannot disable
        // and re-enable the preference around the native-facts recheck.
        static WSL_SCAN_CHANGE: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        let _change = WSL_SCAN_CHANGE
            .get_or_init(|| std::sync::Mutex::new(()))
            .try_lock()
            .map_err(|_| WSL_SCAN_CHANGE_BUSY.to_string())?;

        // Turning local WSL access off reduces authority and remains immediate.
        // Re-applying ON is also a no-op, so it needs no new confirmation.
        if !enabled || hangar_api::wsl_scan_enabled(&state) {
            return hangar_api::set_wsl_scan_enabled(&state, enabled);
        }

        let before = hangar_api::wsl_scan_enable_native_facts(&state)?;
        let binding = native_action_binding("wsl_scan_enable", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_wsl_scan_enable(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. WSL scanning remains off.",
        )?;
        let current = hangar_api::wsl_scan_enable_native_facts(&state)?;
        let current_binding = native_action_binding("wsl_scan_enable", &current)?;
        grants.consume(&token, &current_binding)?;
        ensure_wsl_enable_facts_unchanged(&before, &current)?;
        hangar_api::set_wsl_scan_enabled(&state, true)?;
        if !hangar_api::wsl_scan_enabled(&state) {
            return Err(
                "Code Hangar could not verify that WSL scanning was enabled. Discovery did not start."
                    .to_string(),
            );
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn projects_cached_snapshot(
    state: State<'_, AppState>,
) -> Result<Vec<ProjectSummary>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || Ok(hangar_api::projects_cached_snapshot(&app_state))).await
}

#[tauri::command]
async fn cache_discovery_snapshot(
    state: State<'_, AppState>,
    snapshot: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::cache_discovery_snapshot(&app_state, snapshot);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn read_discovery_snapshot(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || Ok(hangar_api::read_discovery_snapshot(&app_state))).await
}

#[tauri::command]
async fn save_lost_project_presets(
    state: State<'_, AppState>,
    presets_json: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::save_lost_project_presets(&app_state, presets_json)).await
}

#[tauri::command]
async fn save_remembered_folders(
    state: State<'_, AppState>,
    folders_json: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::save_remembered_folders(&app_state, folders_json)).await
}

#[tauri::command]
async fn read_remembered_folders(state: State<'_, AppState>) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::read_remembered_folders(&app_state)).await
}

#[tauri::command]
async fn read_lost_project_presets(state: State<'_, AppState>) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::read_lost_project_presets(&app_state)).await
}

#[tauri::command]
async fn project_get(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<Option<ProjectDetail>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_get(&app_state, project_id)).await
}

/// A local, no-network "what this project does" summary from its README + manifests.
/// Read-only; available in every edition.
#[tauri::command]
async fn project_context_summary(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<ProjectContextSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let project = hangar_api::project_get(&app_state, project_id)?
            .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
        Ok(hangar_api::project_context_summary(&project.path))
    })
    .await
}

#[tauri::command]
async fn project_nav_tree(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<Vec<NavItem>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_nav_tree(&app_state, project_id)).await
}

#[tauri::command]
async fn project_nav_children(
    state: State<'_, AppState>,
    project_id: i64,
    parent_nav_id: Option<i64>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<NavChildrenPage, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::project_nav_children(&app_state, project_id, parent_nav_id, limit, offset)
    })
    .await
}

#[tauri::command]
async fn project_nav_path(
    state: State<'_, AppState>,
    project_id: i64,
    node_id: i64,
) -> Result<Vec<NavItem>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_nav_path(&app_state, project_id, node_id)).await
}

#[tauri::command]
async fn project_git_status(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<GitRepoSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_git_status(&app_state, project_id)).await
}

#[tauri::command]
async fn folder_explanation(
    state: State<'_, AppState>,
    nav_id: i64,
) -> Result<Option<FolderExplanation>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::folder_explanation(&app_state, nav_id)).await
}

#[tauri::command]
async fn investigate_folder(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
    performance_mode: Option<String>,
) -> Result<InvestigationHandle, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_folder_or_prompt(
            &path,
            native_path_authority::PathCapability::InvestigateTree,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::investigate_folder(&app_state, path, performance_mode)
    })
    .await
}

#[tauri::command]
async fn investigation_report(
    state: State<'_, AppState>,
    root_id: i64,
) -> Result<FolderInvestigation, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::investigation_report(&app_state, root_id)).await
}

#[tauri::command]
async fn discard_investigation(state: State<'_, AppState>, root_id: i64) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::discard_investigation(&app_state, root_id)).await
}

#[tauri::command]
async fn node_full_path(state: State<'_, AppState>, node_id: i64) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::node_full_path(&app_state, node_id)).await
}

#[tauri::command]
async fn open_node_external(state: State<'_, AppState>, node_id: i64) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::open_node_external(&app_state, node_id)).await
}

#[tauri::command]
async fn reveal_node_external(state: State<'_, AppState>, node_id: i64) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::reveal_node_external(&app_state, node_id)).await
}

#[tauri::command]
async fn reveal_project_external(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::reveal_project_external(&app_state, project_id)).await
}

#[tauri::command]
async fn reveal_session_external(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<(), String> {
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = authorize_session_reference(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::reveal_session_external(path)
    })
    .await
}

/// The tools one project's shortcut offers, which of them this PC has, and which the project
/// has chosen.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn cli_shortcut_state(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<hangar_api::CliShortcutState, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::cli_shortcut_state(&app_state, project_id)).await
}

/// Whether the person has allowed Code Hangar to connect to the internet.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn internet_use_allowed(state: State<'_, AppState>) -> Result<bool, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::internet_use_allowed(&app_state)).await
}

/// Take back the internet Yes: the next online request asks again. There is no command
/// that turns it on; only the Windows question does.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn internet_use_revoke(state: State<'_, AppState>) -> Result<bool, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::internet_use_revoke(&app_state)).await
}

/// Whether opening a project's tool asks Windows again after the tool updates.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn cli_ask_when_tool_updates(state: State<'_, AppState>) -> Result<bool, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::cli_ask_when_tool_updates(&app_state)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn set_cli_ask_when_tool_updates(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::set_cli_ask_when_tool_updates(&app_state, enabled)).await
}

/// Add a tool to one project's shortcut: a name Code Hangar knows, or a bare command name.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn cli_tool_add(
    state: State<'_, AppState>,
    project_id: i64,
    tool_id: String,
) -> Result<hangar_api::CliShortcutState, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::cli_tool_add(&app_state, project_id, tool_id)).await
}

/// Take a tool off one project's shortcut. Nothing is uninstalled.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn cli_tool_remove(
    state: State<'_, AppState>,
    project_id: i64,
    tool_id: String,
) -> Result<hangar_api::CliShortcutState, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::cli_tool_remove(&app_state, project_id, tool_id)).await
}

/// Starts one of a project's tools in that project's own folder, in a console window of its own.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn open_project_cli(
    state: State<'_, AppState>,
    project_id: i64,
    tool_id: Option<String>,
) -> Result<hangar_api::CliSessionOpened, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::open_project_cli_session(&app_state, project_id, tool_id))
        .await
}

#[tauri::command]
async fn dashboard_summary(
    state: State<'_, AppState>,
    include_fixture_projects: Option<bool>,
) -> Result<DashboardSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::dashboard_summary_filtered(&app_state, include_fixture_projects.unwrap_or(true))
    })
    .await
}

#[tauri::command]
async fn adapters_list(state: State<'_, AppState>) -> Result<Vec<AdapterSummary>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::adapters_list(&app_state)).await
}

#[tauri::command]
async fn project_context_files(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<Vec<ContextFile>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_context_files(&app_state, project_id)).await
}

#[tauri::command]
async fn file_preview(
    state: State<'_, AppState>,
    node_id: i64,
    project_id: Option<i64>,
    mode: PreviewMode,
    record_recent: Option<bool>,
    policy: Option<PreviewPolicy>,
) -> Result<FilePreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::file_preview(&app_state, node_id, project_id, mode, record_recent, policy)
    })
    .await
}

#[tauri::command]
async fn file_reveal(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    node_id: i64,
    project_id: Option<i64>,
    mode: PreviewMode,
    policy: Option<PreviewPolicy>,
) -> Result<FilePreview, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::file_reveal_native_facts(
            &app_state,
            node_id,
            project_id,
            mode.clone(),
            policy,
        )?;
        let binding = native_action_binding("file_reveal", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_protected_file_reveal(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. Protected file contents were not revealed.",
        )?;
        let current = hangar_api::file_reveal_native_facts(
            &app_state,
            node_id,
            project_id,
            mode.clone(),
            Some(PreviewPolicy {
                allow_sensitive_reveal: before.allow_sensitive_reveal,
                relax_non_strong_protected_preview: before.relax_non_strong_protected_preview,
            }),
        )?;
        let current_binding = native_action_binding("file_reveal", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::file_reveal_exact(&app_state, &before)
    })
    .await
}

#[tauri::command]
async fn quick_open(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<QuickOpenResult>, String> {
    let app_state = state.inner().clone();
    let turn = hangar_api::quick_open_turn(&app_state);
    run_blocking(move || hangar_api::quick_open_typed(&app_state, query, limit, &turn)).await
}

#[tauri::command]
fn performance_set_mode(mode: Option<String>) -> Result<(), String> {
    hangar_api::performance_set_mode(mode)
}

#[tauri::command]
fn system_resource_profile() -> SystemResourceProfile {
    hangar_api::system_resource_profile()
}

#[tauri::command]
fn process_resource_usage() -> ProcessResourceUsage {
    hangar_api::process_resource_usage()
}

fn authorize_session_reference(
    authority: &native_path_authority::NativePathAuthorizations,
    session_reference: &str,
) -> Result<native_path_authority::AuthorizedLocalPath, String> {
    // The backend has already refused any file outside the AI apps' own session stores, which
    // are the read surface the person chose when they looked for AI conversations. Reading one
    // of those files is Code Hangar's everyday job, so it is pinned and verified but not asked
    // about in Windows: a native question per conversation, hidden behind the window and answered
    // one file at a time, would make What changed and the transcripts unusable.
    let backing = hangar_api::allowed_session_backing_path(session_reference)?;
    authority.authorize_session_store_file(&backing)
}

/// Authorize the folder an export is about to be written into. Every export destination comes
/// from the webview, so the person sees the exact folder in a native question before any file is
/// created — the same rule the backup, move and restore destinations already follow. The exported
/// file itself is new (the backend writes it with create-new), so the folder is what is authorized.
fn authorize_export_destination(
    authority: &native_path_authority::NativePathAuthorizations,
    export_path: &str,
) -> Result<native_path_authority::AuthorizedLocalPath, String> {
    let parent = std::path::Path::new(export_path)
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .ok_or_else(|| "Choose a folder for the exported file.".to_string())?;
    let folder = parent.to_string_lossy().into_owned();
    let guard = authority.authorize_folder_or_prompt(
        &folder,
        native_path_authority::PathCapability::WriteDestination,
        |facts, capability| {
            native_destructive_confirmation::confirm_local_path_access(facts, capability.label())
        },
    )?;
    guard.verify()?;
    Ok(guard)
}

fn authorize_session_references(
    authority: &native_path_authority::NativePathAuthorizations,
    session_references: &[String],
) -> Result<Vec<native_path_authority::AuthorizedLocalPath>, String> {
    session_references
        .iter()
        .map(|path| authorize_session_reference(authority, path))
        .collect()
}

#[tauri::command]
async fn session_preview(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
    reveal: bool,
    max_bytes: Option<u64>,
    load_full: Option<bool>,
) -> Result<SessionPreview, String> {
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = authorize_session_reference(&path_authority, &path)?;
        if guard.is_directory() {
            return Err("A session transcript must be a regular local file.".to_string());
        }
        let load_full = load_full.unwrap_or(false);
        if !reveal && !load_full {
            // The ordinary surface is always bounded and redacted; renderer
            // byte-limit overrides cannot silently widen it.
            guard.verify()?;
            return hangar_api::session_preview_window(path, false, None, false);
        }
        // Read before asking, and only what was read then is shown: the app that owns the file
        // may write to it while the question is open, and the person hasn't said yes to that. A
        // path outside the AI apps' own stores is refused here, before any question. The file
        // isn't hashed whole: one conversation can live in a database of several gigabytes.
        let preview = hangar_api::session_preview_window(path, reveal, max_bytes, load_full)?;
        guard.verify()?;
        if !native_destructive_confirmation::confirm_session_content_reveal(
            guard.facts(),
            reveal,
            load_full,
        )? {
            return Err(
                "Cancelled in Windows. The session transcript was not revealed.".to_string(),
            );
        }
        Ok(preview)
    })
    .await
}

#[tauri::command]
async fn session_change_set(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<SessionChangeSet, String> {
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = authorize_session_reference(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::session_change_set(path)
    })
    .await
}

#[tauri::command]
async fn project_session_change_set(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    path: String,
) -> Result<SessionChangeSet, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = authorize_session_reference(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::project_session_change_set(&app_state, project_id, path)
    })
    .await
}

#[tauri::command]
async fn project_git_change_set(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<SessionChangeSet, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_git_change_set(&app_state, project_id)).await
}

#[tauri::command]
async fn project_review_checkpoint(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<Option<ProjectReviewCheckpoint>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_review_checkpoint(&app_state, project_id)).await
}

#[tauri::command]
async fn project_review_checkpoints(
    state: State<'_, AppState>,
) -> Result<Vec<ProjectReviewCheckpoint>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_review_checkpoints(&app_state)).await
}

#[tauri::command]
async fn mark_project_reviewed(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    project_id: i64,
) -> Result<ProjectReviewCheckpoint, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || mark_project_reviewed_after_yes(&app_state, &grants, project_id)).await
}

/// Mark a project as reviewed after the person's Windows question (the window's command and
/// an AI app's request share it).
fn mark_project_reviewed_after_yes(
    app_state: &AppState,
    grants: &native_action_grants::NativeActionGrants,
    project_id: i64,
) -> Result<ProjectReviewCheckpoint, String> {
    let before = hangar_api::project_review_native_facts(app_state, project_id)?;
    let binding = native_action_binding("mark_project_reviewed", &before)?;
    let token = native_destructive_confirmation::run_after_yes(
        || native_destructive_confirmation::confirm_project_review(&before),
        || grants.issue(binding.clone()),
        "Cancelled in Windows. The project was not marked as reviewed.",
    )?;
    hangar_api::mark_project_reviewed_authorized(
        app_state,
        project_id,
        before.session_cutoff_ms,
        |current| {
            let current_binding = native_action_binding("mark_project_reviewed", current)?;
            grants.consume(&token, &current_binding)?;
            ensure_project_review_facts_unchanged(&before, current)
        },
    )
}

#[tauri::command]
async fn project_review_ledger(
    state: State<'_, AppState>,
    project_id: i64,
    limit: Option<usize>,
) -> Result<Vec<ReviewLedgerEntry>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_review_ledger(&app_state, project_id, limit)).await
}

#[tauri::command]
async fn project_recap(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    session_paths: Vec<String>,
) -> Result<SessionChangeSet, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guards = authorize_session_references(&path_authority, &session_paths)?;
        for guard in &guards {
            guard.verify()?;
        }
        let result = hangar_api::project_recap(&app_state, project_id, session_paths);
        drop(guards);
        result
    })
    .await
}

#[tauri::command]
async fn project_review_receipt_export(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    session_paths: Vec<String>,
    scope: String,
    path: String,
) -> Result<ExportResult, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guards = authorize_session_references(&path_authority, &session_paths)?;
        for guard in &guards {
            guard.verify()?;
        }
        // The output path comes from the webview too, so it is authorized like the inputs: the
        // person sees the exact folder natively before the receipt is written there.
        let output_guard = authorize_export_destination(&path_authority, &path)?;
        let result = hangar_api::project_review_receipt_export(
            &app_state,
            project_id,
            session_paths,
            scope,
            path,
        );
        drop(output_guard);
        drop(guards);
        result
    })
    .await
}

#[tauri::command]
async fn watcher_status(
    state: State<'_, AppState>,
    focused_project_id: Option<i64>,
    current_node_id: Option<i64>,
) -> Result<WatcherStatus, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::watcher_status(&app_state, focused_project_id, current_node_id)
    })
    .await
}

#[tauri::command]
async fn recent_file_changes(
    state: State<'_, AppState>,
    project_id: Option<i64>,
    limit: Option<usize>,
) -> Result<Vec<FileChangeEvent>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::recent_file_changes(&app_state, project_id, limit)).await
}

#[tauri::command]
async fn search_documents(
    state: State<'_, AppState>,
    filters: DocumentSearchFilters,
) -> Result<DocumentSearchResult, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::search_documents(
            &app_state,
            DocumentSearchRequest {
                query: filters.query,
                project_id: filters.project_id,
                indexed_kind: filters.indexed_kind,
                path_filter: filters.path_filter,
                name_filter: filters.name_filter,
                limit: filters.limit,
                include_fixture_projects: filters.include_fixture_projects.unwrap_or(false),
                performance_mode: filters.performance_mode,
            },
        )
    })
    .await
}

/// "Include code" in Search inside files: reads the code files of the
/// projects searched, live. Read-only; Stop is `search_code_cancel`.
#[tauri::command]
async fn search_code(
    state: State<'_, AppState>,
    filters: DocumentSearchFilters,
) -> Result<DocumentSearchResult, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::search_code(
            &app_state,
            hangar_api::CodeSearchRequest {
                query: filters.query,
                project_id: filters.project_id,
                path_filter: filters.path_filter,
                name_filter: filters.name_filter,
                limit: filters.limit,
            },
        )
    })
    .await
}

#[tauri::command]
fn search_code_cancel() {
    hangar_api::search_code_cancel();
}

/// The deep levels of Search inside files (AI conversations; everything,
/// databases included). Runs in the background; poll `deep_search_status`.
#[tauri::command]
fn deep_search_start(
    state: State<'_, AppState>,
    query: String,
    project_id: Option<i64>,
    everything: bool,
    include_generated: Option<bool>,
    path_filter: Option<String>,
    name_filter: Option<String>,
) -> Result<String, String> {
    hangar_api::deep_search_start_filtered(
        state.inner(),
        hangar_api::DeepSearchRequest {
            query,
            project_id,
            everything,
            include_generated: include_generated.unwrap_or(false),
        },
        path_filter.as_deref(),
        name_filter.as_deref(),
    )
}

#[tauri::command]
fn deep_search_status(job_id: String, from: usize) -> Result<hangar_api::DeepSearchStatus, String> {
    hangar_api::deep_search_status(&job_id, from)
}

#[tauri::command]
fn deep_search_cancel(job_id: String) {
    hangar_api::deep_search_cancel(&job_id);
}

/// Show one result in File Explorer: the search's own record says where it is.
#[tauri::command]
async fn deep_search_reveal(job_id: String, hit_id: u64) -> Result<(), String> {
    run_blocking(move || hangar_api::deep_search_reveal(&job_id, hit_id)).await
}

#[tauri::command]
async fn resolve_local_link(
    state: State<'_, AppState>,
    project_id: i64,
    from_node_id: i64,
    target: String,
) -> Result<Option<i64>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::resolve_local_link(&app_state, project_id, from_node_id, target)
    })
    .await
}

// The page's own reads: they show links while a scan is unfinished, with which
// folders may make them out of date. Cleanup checks, space you could free and
// connected apps keep the refusing `hangar_api::project_graph_map` and
// `hangar_api::node_relationships`.
#[tauri::command]
async fn node_relationships(
    state: State<'_, AppState>,
    project_id: i64,
    node_id: i64,
) -> Result<FileLinksRelationships, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::node_relationships_for_display(&app_state, project_id, node_id)
    })
    .await
}

#[tauri::command]
async fn project_graph_map(
    state: State<'_, AppState>,
    project_id: i64,
    limit: Option<usize>,
    check_folders: Option<bool>,
) -> Result<FileLinksMap, String> {
    let app_state = state.inner().clone();
    // A "Load all items" batch passes false: only the first load looks at every folder.
    let check_folders = check_folders.unwrap_or(true);
    run_blocking(move || {
        hangar_api::project_graph_map_for_display(&app_state, project_id, limit, check_folders)
    })
    .await
}

#[tauri::command]
async fn graph_orphans(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<OrphanCandidates, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::graph_orphans(&app_state, limit)).await
}

#[tauri::command]
fn orphan_asset_search_prepare(webview: Webview) -> ResourceId {
    webview.resources_table().add(OrphanAssetSearch::default())
}

#[tauri::command]
fn orphan_asset_search_cancel(webview: Webview, search_id: ResourceId) {
    let _ = webview
        .resources_table()
        .take::<OrphanAssetSearch>(search_id);
}

#[tauri::command]
async fn orphan_asset_candidates(
    state: State<'_, AppState>,
    webview: Webview,
    filters: OrphanAssetFilters,
    search_id: Option<ResourceId>,
) -> Result<OrphanCandidates, String> {
    let cancel = if let Some(id) = search_id {
        let search = webview
            .resources_table()
            .get::<OrphanAssetSearch>(id)
            .map_err(|_| "That search was stopped. Run it again to keep looking.".to_string())?;
        if search.started.swap(true, Ordering::Relaxed) {
            return Err("That search is already running.".to_string());
        }
        Some(Arc::clone(&search.cancelled))
    } else {
        None
    };
    let app_state = state.inner().clone();
    let worker_cancel = cancel.clone();
    let result = run_blocking(move || {
        hangar_api::orphan_asset_search(
            &app_state,
            OrphanAssetRequest {
                min_size_bytes: filters.min_size_bytes,
                project_id: filters.project_id,
                asset_kind: filters.asset_kind,
                min_confidence: filters.min_confidence,
                include_partial: filters.include_partial,
                limit: filters.limit,
                include_fixture_projects: filters.include_fixture_projects.unwrap_or(false),
                performance_mode: filters.performance_mode,
            },
            worker_cancel,
        )
    })
    .await;

    if let (Some(id), Some(cancel)) = (search_id, cancel) {
        let mut resources = webview.resources_table();
        if resources
            .get::<OrphanAssetSearch>(id)
            .is_ok_and(|current| Arc::ptr_eq(&current.cancelled, &cancel))
        {
            let _ = resources.take::<OrphanAssetSearch>(id);
        }
    }
    result
}

#[tauri::command]
async fn node_orphan_status(
    state: State<'_, AppState>,
    project_id: i64,
    node_id: i64,
) -> Result<OrphanStatus, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::node_orphan_status(&app_state, project_id, node_id)).await
}

#[tauri::command]
async fn lost_project_candidates(
    state: State<'_, AppState>,
    filters: LostProjectFilters,
) -> Result<LostProjectCandidates, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::lost_project_candidates(
            &app_state,
            LostProjectRequest {
                min_size_bytes: filters.min_size_bytes,
                project_id: filters.project_id,
                stale_preset: filters.stale_preset,
                signals: filters.signals.unwrap_or_default(),
                keyword: filters.keyword,
                include_partial: filters.include_partial.unwrap_or(false),
                limit: filters.limit.unwrap_or(50),
                include_fixture_projects: filters.include_fixture_projects.unwrap_or(false),
                performance_mode: filters.performance_mode,
            },
        )
    })
    .await
}

#[tauri::command]
async fn duplicate_candidates(
    state: State<'_, AppState>,
    filters: DuplicateSearchFilters,
) -> Result<DuplicateCandidates, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::duplicate_candidates(
            &app_state,
            DuplicateSearchRequest {
                min_size_bytes: filters.min_size_bytes,
                project_id: filters.project_id,
                file_kind: filters.file_kind,
                current_file_node_id: filters.current_file_node_id,
                limit: filters.limit,
                include_fixture_projects: filters.include_fixture_projects.unwrap_or(false),
                performance_mode: filters.performance_mode,
            },
        )
    })
    .await
}

#[tauri::command]
async fn confirm_duplicate_group(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<DuplicateConfirmation, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::confirm_duplicate_group(&app_state, node_id)).await
}

#[tauri::command]
async fn project_recoverable_summary(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<RecoverableSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_recoverable_summary(&app_state, project_id)).await
}

#[tauri::command]
async fn node_recoverable_summary(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<RecoverableSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::node_recoverable_summary(&app_state, node_id)).await
}

#[tauri::command]
async fn operation_plan_build(
    state: State<'_, AppState>,
    target_node_id: i64,
    action_label: String,
    performance_mode: Option<String>,
) -> Result<OperationPlan, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::operation_plan_build(&app_state, target_node_id, action_label, performance_mode)
    })
    .await
}

#[tauri::command]
fn operation_plan_start(
    state: State<'_, AppState>,
    target_node_id: i64,
    action_label: String,
    performance_mode: Option<String>,
) -> Result<String, String> {
    hangar_api::operation_plan_start(
        state.inner(),
        target_node_id,
        action_label,
        performance_mode,
    )
}

#[tauri::command]
fn model_pack_list(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    #[cfg(feature = "local_intelligence")]
    {
        serde_json::to_value(hangar_api::model_pack_list(state.inner())?).map_err(|e| e.to_string())
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = state;
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
async fn model_pack_import(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "local_intelligence")]
    {
        let state = state.inner().clone();
        let path_authority = path_authority.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let guard = path_authority.authorize_exact_or_prompt(
                &path,
                native_path_authority::PathCapability::ImportFile,
                |facts, capability| {
                    native_destructive_confirmation::confirm_local_path_access(
                        facts,
                        capability.label(),
                    )
                },
            )?;
            guard.verify()?;
            serde_json::to_value(hangar_api::model_pack_import(&state, path)?)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = (state, path_authority, path);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
async fn model_pack_activate(state: State<'_, AppState>, profile: String) -> Result<(), String> {
    #[cfg(feature = "local_intelligence")]
    {
        let state = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            hangar_api::model_pack_activate(&state, profile)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = (state, profile);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
fn decision_start(state: State<'_, AppState>, plan_job_id: String) -> Result<String, String> {
    #[cfg(feature = "local_intelligence")]
    {
        hangar_api::decision_start(state.inner(), plan_job_id)
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = (state, plan_job_id);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
fn decision_status(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "local_intelligence")]
    {
        serde_json::to_value(hangar_api::decision_status(state.inner(), job_id)?)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = (state, job_id);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
fn decision_cancel(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    #[cfg(feature = "local_intelligence")]
    {
        hangar_api::decision_cancel(state.inner(), job_id)
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = (state, job_id);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
// `slot` is "jev" (Jev at TypeSafe, the default when absent), "jev_openrouter" (Jev at
// OpenRouter, kept for https://openrouter.ai only) or "jev_compatible" (Jev at another address,
// saved for, and only ever sent to, the origin of `address`).
#[tauri::command]
async fn decision_provider_key_set(
    grants: State<'_, native_action_grants::NativeActionGrants>,
    key: String,
    slot: Option<String>,
    address: Option<String>,
) -> Result<(), String> {
    #[cfg(feature = "agent_automation")]
    {
        let grants = grants.inner().clone();
        run_blocking(move || {
            let before = hangar_api::decision_provider_key_set_facts(
                &key,
                slot.as_deref(),
                address.as_deref(),
            )?;
            if before.previous_fingerprint.is_some() {
                let binding = native_action_binding("decision_provider_key_set", &before)?;
                let token = native_destructive_confirmation::run_after_yes(
                    || {
                        native_destructive_confirmation::confirm_credential_replacement(
                            &before.label,
                            before.destination_origin.as_deref(),
                        )
                    },
                    || grants.issue(binding.clone()),
                    "Cancelled in Windows. The saved key was kept.",
                )?;
                let current = hangar_api::decision_provider_key_set_facts(
                    &key,
                    slot.as_deref(),
                    address.as_deref(),
                )?;
                let current_binding =
                    native_action_binding("decision_provider_key_set", &current)?;
                grants.consume(&token, &current_binding)?;
                if current != before {
                    return Err("The credential or destination changed during the Windows confirmation. Review it again; nothing was saved.".to_string());
                }
            }
            hangar_api::decision_provider_key_set_exact(
                key,
                slot,
                address,
                before.previous_fingerprint,
            )
        })
        .await
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (grants, key, slot, address);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
async fn decision_provider_key_clear(
    grants: State<'_, native_action_grants::NativeActionGrants>,
    slot: Option<String>,
) -> Result<(), String> {
    #[cfg(feature = "agent_automation")]
    {
        let grants = grants.inner().clone();
        run_blocking(move || {
            let (slot_tag, label) = decision_key_slot(slot.as_deref())?;
            let normalized = Some(slot_tag.to_string());
            let saved = hangar_api::decision_provider_key_status(normalized.clone(), None);
            if !saved {
                return Ok(());
            }
            let fingerprint = hangar_api::decision_provider_key_fingerprint(normalized.clone())?
                .ok_or_else(|| "The saved key changed before confirmation. Review it again; nothing was removed.".to_string())?;
            let before = serde_json::json!({
                "slot": slot_tag,
                "saved": true,
                "credentialFingerprint": fingerprint.clone(),
            });
            let binding = native_action_binding("decision_provider_key_clear", &before)?;
            let token = native_destructive_confirmation::run_after_yes(
                || native_destructive_confirmation::confirm_key_clear(label, None),
                || grants.issue(binding.clone()),
                "Cancelled in Windows. The saved key was kept.",
            )?;
            let current = serde_json::json!({
                "slot": slot_tag,
                "saved": hangar_api::decision_provider_key_status(normalized.clone(), None),
                "credentialFingerprint": hangar_api::decision_provider_key_fingerprint(normalized.clone())?,
            });
            let current_binding =
                native_action_binding("decision_provider_key_clear", &current)?;
            grants.consume(&token, &current_binding)?;
            hangar_api::decision_provider_key_clear_exact(normalized, &fingerprint)
        })
        .await
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (grants, slot);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
fn decision_provider_key_status(slot: Option<String>, address: Option<String>) -> bool {
    #[cfg(feature = "agent_automation")]
    {
        hangar_api::decision_provider_key_status(slot, address)
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (slot, address);
        false
    }
}
#[tauri::command]
fn decision_provider_get(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    #[cfg(feature = "agent_automation")]
    {
        serde_json::to_value(hangar_api::decision_provider_get(state.inner())?)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = state;
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
// `key`, when the person typed one, is only checked here (by the rules key_set uses) so a
// refused setting or key leaves the settings and every key slot as they were; the key itself is
// saved afterwards with decision_provider_key_set.
#[tauri::command]
fn decision_provider_set(
    state: State<'_, AppState>,
    config: hangar_core::SecondOpinionConfig,
    key: Option<String>,
) -> Result<(), String> {
    #[cfg(feature = "agent_automation")]
    {
        hangar_api::decision_provider_set_checking_key(state.inner(), config, key)
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (state, config, key);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
// Stop for the Second opinion send on its way for this place: nothing is sent if sending hasn't
// started, and a Codex session is told to stop. The place is `context` (see hangar_api::
// DecisionContext); without it, `plan_job_id` names a Review & clean cleanup check.
#[tauri::command]
// `send_id` names the one send to stop, so a Stop pressed before that send is registered
// still reaches it.
fn decision_provider_cancel(
    state: State<'_, AppState>,
    plan_job_id: Option<String>,
    context: Option<serde_json::Value>,
    send_id: Option<String>,
) -> bool {
    #[cfg(feature = "agent_automation")]
    {
        hangar_api::decision_context(plan_job_id, context)
            .map(|context| {
                hangar_api::decision_provider_cancel_send(
                    state.inner(),
                    &context,
                    send_id.as_deref(),
                )
            })
            .unwrap_or(false)
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (state, plan_job_id, context, send_id);
        false
    }
}
#[tauri::command]
// `ask` is the AI entry picked for this ask ("jev" or "general"); absent, the saved default.
// `context` names the place asked from; without it, `plan_job_id` names a cleanup check.
// Rebuilding the findings reads the disk, so it runs off the main thread.
async fn decision_provider_preview(
    state: State<'_, AppState>,
    plan_job_id: Option<String>,
    context: Option<serde_json::Value>,
    ask: Option<String>,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "agent_automation")]
    {
        let context = hangar_api::decision_context(plan_job_id, context)?;
        let state = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            serde_json::to_value(hangar_api::decision_provider_preview_in(
                &state, &context, ask,
            )?)
            .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (state, plan_job_id, context, ask);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
/// Send a second-opinion request the person (or an AI app) approved, after the request is
/// rebuilt and matches exactly and the person says Yes in Windows to this send (the window's
/// command and an AI app's request share it; for an app the question names it and is guarded).
#[cfg(feature = "agent_automation")]
fn decision_provider_send_after_yes(
    state: &AppState,
    context: &hangar_api::DecisionContext,
    approved: serde_json::Value,
    send_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let approved: hangar_api::DecisionDisclosure =
        serde_json::from_value(approved).map_err(|e| {
            format!("Code Hangar couldn't read the approved request, so nothing was sent ({e}).")
        })?;
    let ask = match approved.source.as_str() {
        "jev" | "jev_openrouter" | "jev_compatible" => "jev",
        "explain_ai" => "general",
        _ => {
            return Err(
                "The selected Second opinion entry is no longer valid. Nothing was sent."
                    .to_string(),
            )
        }
    };
    let exact = hangar_api::decision_provider_preview_in(state, context, Some(ask.to_string()))?;
    if exact != approved {
        return Err("The request changed since you saw it, so nothing was sent. Look at the request again, then send.".to_string());
    }
    if !native_destructive_confirmation::confirm_second_opinion_send(
        &exact.source,
        &exact.answered_by,
        &exact.destination,
        exact.request_body.len(),
        &hangar_api::native_confirmation_text_digest(&exact.request_body),
        &exact.evidence_fingerprint,
    )? {
        return Err("Cancelled in Windows. Nothing was sent.".to_string());
    }
    serde_json::to_value(hangar_api::decision_provider_send_as(
        state, context, exact, send_id,
    )?)
    .map_err(|e| e.to_string())
}
#[tauri::command]
async fn decision_provider_send(
    state: State<'_, AppState>,
    plan_job_id: Option<String>,
    context: Option<serde_json::Value>,
    approved: serde_json::Value,
    send_id: Option<String>,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "agent_automation")]
    {
        let context = hangar_api::decision_context(plan_job_id, context)?;
        let state = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            decision_provider_send_after_yes(&state, &context, approved, send_id.as_deref())
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(feature = "agent_automation"))]
    {
        let _ = (state, plan_job_id, context, approved, send_id);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
fn decision_assessment(
    state: State<'_, AppState>,
    plan_job_id: String,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "local_intelligence")]
    {
        serde_json::to_value(hangar_api::decision_assessment(state.inner(), plan_job_id)?)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(feature = "local_intelligence"))]
    {
        let _ = (state, plan_job_id);
        Err("This feature isn't included in this version of Code Hangar.".into())
    }
}
#[tauri::command]
fn operation_plan_status(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<PlanPreviewStatus, String> {
    hangar_api::operation_plan_status(state.inner(), job_id)
}

#[tauri::command]
fn operation_plan_cancel(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    hangar_api::operation_plan_cancel(state.inner(), job_id)
}

#[tauri::command]
fn confirm_duplicate_group_start(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<String, String> {
    hangar_api::confirm_duplicate_group_start(state.inner(), node_id)
}

#[tauri::command]
fn confirm_duplicate_group_status(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<DuplicateConfirmStatus, String> {
    hangar_api::confirm_duplicate_group_status(state.inner(), job_id)
}

#[tauri::command]
fn confirm_duplicate_group_cancel(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), String> {
    hangar_api::confirm_duplicate_group_cancel(state.inner(), job_id)
}

#[tauri::command]
async fn risk_report_build(
    state: State<'_, AppState>,
    plan: OperationPlan,
    performance_mode: Option<String>,
) -> Result<RiskReport, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::risk_report_build(&app_state, plan, performance_mode)).await
}

#[tauri::command]
async fn risk_report_build_for_target(
    state: State<'_, AppState>,
    target_node_id: i64,
    action_label: String,
    performance_mode: Option<String>,
) -> Result<RiskReport, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::risk_report_build_for_target(
            &app_state,
            target_node_id,
            action_label,
            performance_mode,
        )
    })
    .await
}

#[tauri::command]
async fn risk_report_export(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    report: RiskReport,
    path: String,
) -> Result<ExportResult, String> {
    let authority = path_authority.inner().clone();
    run_blocking(move || {
        // The destination comes from the webview, so it is authorized like every other write
        // destination: the person sees the exact folder natively before anything is written.
        let guard = authorize_export_destination(&authority, &path)?;
        let result = hangar_api::risk_report_export(report, path);
        drop(guard);
        result
    })
    .await
}

#[tauri::command]
async fn diagnostics_export(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<ExportResult, String> {
    let app_state = state.inner().clone();
    let authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = authorize_export_destination(&authority, &path)?;
        let result = hangar_api::diagnostics_export(&app_state, path);
        drop(guard);
        result
    })
    .await
}

#[tauri::command]
async fn recent_items_list(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<RecentItem>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::recent_items_list(&app_state, limit)).await
}

#[tauri::command]
async fn pinned_items_list(state: State<'_, AppState>) -> Result<Vec<PinnedItem>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::pinned_items_list(&app_state)).await
}

#[tauri::command]
fn pin_item(
    state: State<'_, AppState>,
    node_id: i64,
    item_kind: String,
    project_id: Option<i64>,
) -> Result<(), String> {
    hangar_api::pin_item(state.inner(), node_id, item_kind, project_id)
}

#[tauri::command]
fn unpin_item(
    state: State<'_, AppState>,
    node_id: i64,
    item_kind: String,
    project_id: Option<i64>,
) -> Result<(), String> {
    hangar_api::unpin_item(state.inner(), node_id, item_kind, project_id)
}

#[tauri::command]
async fn comments_for_node(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<Vec<Comment>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::comments_for_node(&app_state, node_id)).await
}

#[tauri::command]
async fn comments_count_for_node(state: State<'_, AppState>, node_id: i64) -> Result<i64, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::comments_count_for_node(&app_state, node_id)).await
}

#[tauri::command]
async fn comment_add(
    state: State<'_, AppState>,
    node_id: i64,
    body: String,
) -> Result<Comment, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        // The person's own comment is a Code Hangar note, not a change to any
        // file, so it saves without a Windows question. AI apps never reach
        // this command: they write through the
        // connector under their own name, behind the comment-writing switch.
        let facts = hangar_api::comment_add_native_facts(&app_state, node_id, &body)?;
        hangar_api::comment_add_human_confirmed(&app_state, &facts)
    })
    .await
}

#[tauri::command]
async fn comment_edit(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    comment_id: i64,
    body: String,
) -> Result<Comment, String> {
    let body = body.trim().to_string();
    if body.is_empty() {
        return Err("Write something in the comment first.".to_string());
    }
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::comment_for_native_confirmation(&app_state, comment_id)?;
        let binding = native_action_binding(
            "comment_edit",
            &serde_json::json!({ "comment": &before, "newBody": &body }),
        )?;
        let token = native_destructive_confirmation::run_after_yes(
            || {
                native_destructive_confirmation::confirm_comment_edit(
                    &before.author,
                    &before.body,
                    &body,
                )
            },
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The comment was not changed.",
        )?;
        let current = hangar_api::comment_for_native_confirmation(&app_state, comment_id)?;
        let current_binding = native_action_binding(
            "comment_edit",
            &serde_json::json!({ "comment": &current, "newBody": &body }),
        )?;
        grants.consume(&token, &current_binding)?;
        hangar_api::comment_edit_confirmed(&app_state, &current, body)
    })
    .await
}

#[tauri::command]
async fn comment_delete(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    comment_id: i64,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::comment_for_native_confirmation(&app_state, comment_id)?;
        let binding = native_action_binding("comment_delete", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || {
                native_destructive_confirmation::confirm_comment_delete(
                    &before.author,
                    &before.body,
                )
            },
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The comment was not deleted.",
        )?;
        let current = hangar_api::comment_for_native_confirmation(&app_state, comment_id)?;
        let current_binding = native_action_binding("comment_delete", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::comment_delete_confirmed(&app_state, &current)
    })
    .await
}

#[tauri::command]
fn comment_write_enabled(state: State<'_, AppState>) -> Result<bool, String> {
    hangar_api::comment_write_enabled(state.inner())
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
async fn set_comment_write_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    run_blocking(move || {
        if enabled
            && !native_destructive_confirmation::confirm_connector_setting(
                "Code Hangar: let AI apps write comments?",
                "Turn on Let AI apps write comments?\n\nA connected app can then add comments as itself, and edit only its own, on projects it may see. It also needs Write its own comments in What it may do.\n\nYes turns this on. No leaves the switch as it is.",
            )?
        {
            return Err("Cancelled in Windows. AI comment writes were not enabled.".to_string());
        }
        hangar_api::set_comment_write_enabled(&state, enabled)
    })
    .await
}

// The MCP total-control / read-only toggles are meaningful only to the connector server, which
// exists solely in the agent_automation edition. Gating the commands (and their registrations)
// keeps the base build's IPC command table free of any MCP/connector vocabulary; the frontend
// reaches them via optionalCommand, which falls back (false / no-op) when they are absent.
#[cfg(feature = "agent_automation")]
#[tauri::command]
fn mcp_full_control_enabled(state: State<'_, AppState>) -> Result<bool, String> {
    hangar_api::mcp_full_control_enabled(state.inner())
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn set_mcp_full_control_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    run_blocking(move || {
        if enabled
            && !native_destructive_confirmation::confirm_connector_setting(
                "Code Hangar: let AI apps make changes?",
                "Turn on Let AI apps make changes?\n\nConnected apps can then do what you can do in Code Hangar, in the projects you gave them and as far as What it may do allows: add and scan folders, back up files, edit files (the old text is kept), put files back and change settings other than their own permissions. These run without asking you each time. Moving or deleting files, deleting Code Hangar's own data and reading private files still wait for your yes, and Code Hangar checks everything again.\n\nYes turns this on. No leaves the switch as it is.",
            )?
        {
            return Err("Cancelled in Windows. Let AI apps make changes stays off.".to_string());
        }
        hangar_api::set_mcp_full_control_enabled(&state, enabled)
    })
    .await
}

// Requests from AI apps: where AI-requested backups and moves go, and how moves and
// deletes are confirmed. The person's own folder change is confirmed in Windows, showing
// the current and the new folder (AI tools change them through their own actions).
#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_request_settings(
    state: State<'_, AppState>,
) -> Result<hangar_api::AiRequestSettings, String> {
    hangar_api::ai_request_settings(state.inner())
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn set_ai_request_folder(
    state: State<'_, AppState>,
    setting: String,
    folder: String,
) -> Result<hangar_api::AiRequestSettings, String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    run_blocking(move || {
        let (title, message) = hangar_api::ai_request_folder_question(&state, &setting, &folder)?;
        if !native_destructive_confirmation::confirm_connector_setting(&title, &message)? {
            return Err("Cancelled in Windows. The folder was not changed.".to_string());
        }
        hangar_api::set_ai_request_folder(&state, &setting, &folder)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
fn set_ai_move_delete_in_list(
    state: State<'_, AppState>,
    in_list: bool,
) -> Result<hangar_api::AiRequestSettings, String> {
    hangar_api::set_ai_move_delete_in_list(state.inner(), in_list)
}

// Permanent deletes AI apps asked for: one list, deleted at once by the person. Only the
// person reaches these commands; AI tools have no action for them.
/// Open Windows' own key window for an AI app's key request (the card's button, after the
/// person closed the window that opened by itself). The key goes from that window straight into
/// Code Hangar's key store; neither the page nor the AI app ever sees it.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_key_entry_prompt(
    state: State<'_, AppState>,
    request_id: i64,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let item = hangar_api::ai_client_surface::ai_key_entry_facts(&app_state, request_id)?;
        Ok(prompt_and_save_key(&app_state, &item)?
            .unwrap_or_else(|| "Closed. No key was saved.".to_string()))
    })
    .await
}

/// Windows' key window for one request, naming the app and exactly where the key is sent;
/// then the save. `None` when the person closes it.
#[cfg(feature = "agent_automation")]
fn prompt_and_save_key(
    state: &AppState,
    item: &hangar_api::ai_client_surface::AiKeyEntryItem,
) -> Result<Option<String>, String> {
    prompt_and_save_key_with(state, item, key_prompt::prompt_key)
}

/// The same, with the window injected (tests). The key window takes the one shared slot every
/// Windows question takes, so it never stacks with another question.
#[cfg(feature = "agent_automation")]
fn prompt_and_save_key_with(
    state: &AppState,
    item: &hangar_api::ai_client_surface::AiKeyEntryItem,
    prompt: impl FnOnce(&str, &str) -> Result<Option<zeroize::Zeroizing<String>>, String>,
) -> Result<Option<String>, String> {
    let safe = native_destructive_confirmation::dialog_safe_text;
    let (label, goes_to) = match (item.entry.as_str(), item.address.as_deref()) {
        ("general_ai", Some(address)) => (
            format!(
                "General AI at {}",
                safe(item.host.as_deref().unwrap_or(address))
            ),
            safe(address),
        ),
        ("jev", _) => (
            "Jev at TypeSafe".to_string(),
            "Jev at TypeSafe (its fixed service)".to_string(),
        ),
        ("jev_openrouter", _) => (
            "Jev at OpenRouter".to_string(),
            "Jev at OpenRouter (its fixed service)".to_string(),
        ),
        _ => {
            return Err(
                "Code Hangar doesn't know what this key is for. Nothing was saved.".to_string(),
            )
        }
    };
    let app = safe(&item.app_name);
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first, then open the key window again. Nothing was saved.".to_string()
    })?;
    let Some(key) = prompt(
        &format!("Code Hangar: a key for {label}"),
        &format!(
            "{app} asks you for the key of {label}.\n\nIt is sent only to: {goes_to}\n\n{app} never sees the key: type it in the password field. If that isn't the service the key is for, close this window."
        ),
    )?
    else {
        return Ok(None);
    };
    hangar_api::ai_client_surface::ai_key_entry_save(state, item, &key).map(Some)
}

/// The keys AI apps asked the person to type into Code Hangar (the app never sees them).
#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_key_entry_queue(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::ai_client_surface::AiKeyEntryItem>, String> {
    hangar_api::ai_client_surface::ai_key_entry_queue(state.inner())
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_purge_queue(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::ai_purge::AiPurgeItem>, String> {
    hangar_api::ai_purge::ai_purge_queue(state.inner())
}

/// Close the list's requests whose items are gone (after the person's Recovery delete).
#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_purge_settle(state: State<'_, AppState>) -> Result<usize, String> {
    hangar_api::ai_purge::ai_purge_settle(state.inner())
}

/// Delete the backups in the list after the person reviews every page in Windows.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_purge_delete_backups(
    state: State<'_, AppState>,
    request_ids: Vec<i64>,
) -> Result<hangar_api::ai_purge::AiPurgeOutcome, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let facts = hangar_api::ai_purge::ai_purge_backup_facts(&app_state, request_ids)?;
        if facts.is_empty() {
            return Err("There are no backups in the list to delete.".to_string());
        }
        if !native_destructive_confirmation::confirm_ai_purge_backups(&facts, |message| {
            native_destructive_confirmation::confirm_connector_setting(
                "Code Hangar: delete backups permanently?",
                message,
            )
        })? {
            return Err("Not deleted: you said no in Windows.".to_string());
        }
        hangar_api::ai_purge::ai_purge_backups_confirmed(&app_state, &facts)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_purge_without_asking(state: State<'_, AppState>) -> Result<bool, String> {
    hangar_api::ai_purge::ai_purge_without_asking(state.inner())
}

/// Dangerous: turning it on is asked in Windows after the window's two warnings.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn set_ai_purge_without_asking(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    run_blocking(move || {
        let waiting = if enabled {
            hangar_api::ai_purge::ai_purge_queue(&state)?
                .iter()
                .filter(|item| !item.gone)
                .count()
        } else {
            0
        };
        let backlog = if waiting > 0 {
            format!(
                "\n\nThe {waiting} {} already in your list will then be asked about, one by one.",
                if waiting == 1 { "item" } else { "items" }
            )
        } else {
            String::new()
        };
        if enabled
            && !native_destructive_confirmation::confirm_connector_setting(
                "Code Hangar: let AI apps delete permanently?",
                &format!("DANGEROUS. Code Hangar recommends leaving this off.\n\nWith this on, when a connected AI app asks to delete permanently an item in a recovery folder, or a backup, from its projects, Windows asks you at once, naming what goes, as when you delete in Code Hangar. Yes deletes it for good; nothing can bring it back. It stays on until you turn it off.{backlog}\n\nMake a backup somewhere AI apps can't reach first.\n\nYes turns this on. No leaves it off."),
            )?
        {
            return Err("Cancelled in Windows. It stays off.".to_string());
        }
        hangar_api::ai_purge::set_ai_purge_without_asking(&state, enabled)
    })
    .await
}

// Private-file permissions given to AI apps, listed in Settings with a Stop button. Only
// the person reaches these commands; AI tools have no action for them.
#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_private_grants(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::ai_client_surface::PrivateGrant>, String> {
    hangar_api::ai_client_surface::private_grants(state.inner())
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_private_grant_stop(state: State<'_, AppState>, grant_id: i64) -> Result<bool, String> {
    hangar_api::ai_client_surface::stop_private_grant(state.inner(), grant_id)
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
fn mcp_read_only_mode(state: State<'_, AppState>) -> Result<bool, String> {
    hangar_api::mcp_read_only_mode(state.inner())
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn set_mcp_read_only_mode(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    run_blocking(move || {
        if !enabled
            && !native_destructive_confirmation::confirm_connector_setting(
                "Code Hangar: turn off Pause all AI changes?",
                "Turn off Pause all AI changes?\n\nConnected apps can then write comments and ask for changes again, as far as your other switches and What it may do allow.\n\nYes turns the pause off. No keeps AI changes paused.",
            )?
        {
            return Err("Cancelled in Windows. AI changes remain paused.".to_string());
        }
        hangar_api::set_mcp_read_only_mode(&state, enabled)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn mcp_appconfig_status() -> Result<Vec<hangar_api::HostStatus>, String> {
    run_blocking(hangar_api::mcp_appconfig_status).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn mcp_appconfig_register(
    state: State<'_, AppState>,
    host_id: String,
    project_ids: Vec<i64>,
) -> Result<hangar_api::HostStatus, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        if project_ids.is_empty() {
            return Err("Choose at least one project before connecting an AI app.".to_string());
        }
        let exact = hangar_api::mcp_appconfig_confirmation_facts(&app_state, &host_id, &project_ids)?;
        if !native_destructive_confirmation::confirm_connector_config(&exact, true)? {
            return Err("Cancelled in Windows. The AI app was not connected.".to_string());
        }
        let current = hangar_api::mcp_appconfig_confirmation_facts(&app_state, &host_id, &project_ids)?;
        if current != exact {
            return Err("The AI app or selected projects changed during the Windows confirmation. Review them again; nothing was connected.".to_string());
        }
        hangar_api::mcp_appconfig_register(&app_state, host_id, exact.project_ids)
    }).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn mcp_appconfig_remove(
    state: State<'_, AppState>,
    host_id: String,
) -> Result<hangar_api::HostStatus, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let exact = hangar_api::mcp_appconfig_confirmation_facts(&app_state, &host_id, &[])?;
        if !native_destructive_confirmation::confirm_connector_config(&exact, false)? {
            return Err("Cancelled in Windows. The AI app remains connected.".to_string());
        }
        let current = hangar_api::mcp_appconfig_confirmation_facts(&app_state, &host_id, &[])?;
        if current != exact {
            return Err("The AI app config changed during the Windows confirmation. Review it again; nothing was disconnected.".to_string());
        }
        hangar_api::mcp_appconfig_remove(&app_state, host_id)
    }).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn agent_requests_pending(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_core::AgentActionRequest>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::agent_requests_pending(&app_state)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn agent_request_resolve(
    state: State<'_, AppState>,
    request_id: i64,
    approve: bool,
    inputs: hangar_api::ResolveInputs,
) -> Result<hangar_core::AgentActionRequest, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        if !approve {
            return hangar_api::agent_request_resolve(&app_state, request_id, false, inputs);
        }
        let exact = hangar_api::agent_request_native_facts(&app_state, request_id)?;
        if !native_destructive_confirmation::confirm_agent_approval(&exact, &inputs)? {
            return Err("Cancelled in Windows. The connected app request remains pending.".to_string());
        }
        let current = hangar_api::agent_request_native_facts(&app_state, request_id)?;
        if current != exact {
            return Err("The connected app request changed during the Windows confirmation. Review it again; nothing was approved.".to_string());
        }
        hangar_api::agent_request_resolve(&app_state, request_id, true, inputs)
    })
    .await
}

/// AI Assist (connector edition): read-only preview of an "explain this file" send — what
/// blocks it (sensitive path / secret content) and its size/cost. Nothing leaves the machine.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_explain_preview(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<hangar_api::AiExplainPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_explain_preview(&app_state, node_id)).await
}

/// AI Assist: explain a file with the configured provider (a local model server or an external
/// API). Re-runs the send-gate server-side and refuses if blocked. Any key is read inside
/// hangar-ai, never via JS.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_explain_file(
    state: State<'_, AppState>,
    node_id: i64,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_explain_file(&app_state, node_id, &level, &model)).await
}

/// AI Assist: explain a free-text code selection (no inventory node) with the configured provider.
/// Re-runs the secret send-gate server-side on the exact snippet and refuses if blocked.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_explain_text(
    state: State<'_, AppState>,
    node_id: i64,
    snippet: String,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_explain_text(&app_state, node_id, &snippet, &level, &model))
        .await
}

/// AI Assist: ask what to verify in a file. This is advisory text only and
/// reuses the exact inventory, project-boundary and secret gates from Explain.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_review_file(
    state: State<'_, AppState>,
    node_id: i64,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_review_file(&app_state, node_id, &level, &model)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_review_text(
    state: State<'_, AppState>,
    node_id: i64,
    snippet: String,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_review_text(&app_state, node_id, &snippet, &level, &model))
        .await
}

/// AI Assist: credential-free literal disclosure of the exact request body. The prompt is rebuilt
/// from fresh gated bytes; the webview supplies only the lens/options and an optional selection.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_send_disclosure(
    state: State<'_, AppState>,
    node_id: i64,
    snippet: Option<String>,
    lens: String,
    level: String,
    model: String,
) -> Result<hangar_core::AiSendDisclosure, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_send_disclosure(
            &app_state,
            node_id,
            snippet.as_deref(),
            &lens,
            &level,
            &model,
        )
    })
    .await
}

/// AI Assist: bounded text deltas for the primary reading lenses. Local providers stream; remote
/// APIs retain the single-response behavior and emit that response as one channel message.
#[cfg(feature = "agent_automation")]
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn ai_read_stream(
    state: State<'_, AppState>,
    node_id: i64,
    snippet: Option<String>,
    lens: String,
    level: String,
    model: String,
    approved_url: String,
    on_event: tauri::ipc::Channel<String>,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_read_stream(
            &app_state,
            node_id,
            snippet.as_deref(),
            &lens,
            &level,
            &model,
            &approved_url,
            |delta| {
                on_event.send(delta.to_string()).map_err(|error| {
                    format!("The AI answer couldn't be shown in the window ({error}).")
                })
            },
        )
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_walkthrough_preview(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<hangar_core::AiWalkthroughPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_walkthrough_preview(&app_state, node_id)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_walkthrough_file(
    state: State<'_, AppState>,
    node_id: i64,
    section_ids: Vec<String>,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_walkthrough_file(&app_state, node_id, section_ids, &level, &model)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_follow_up_preview(
    state: State<'_, AppState>,
    node_id: i64,
    section_id: String,
    conversation_id: Option<String>,
    question: String,
) -> Result<hangar_api::AiExplainPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_follow_up_preview(
            &app_state,
            node_id,
            &section_id,
            conversation_id.as_deref(),
            &question,
        )
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_follow_up(
    state: State<'_, AppState>,
    node_id: i64,
    section_id: String,
    conversation_id: Option<String>,
    question: String,
    level: String,
    model: String,
) -> Result<hangar_core::AiFollowUpResult, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_follow_up(
            &app_state,
            node_id,
            &section_id,
            conversation_id.as_deref(),
            &question,
            &level,
            &model,
        )
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_glossary_state(
    state: State<'_, AppState>,
) -> Result<hangar_core::AiGlossaryState, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_glossary_state(&app_state)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn set_ai_glossary_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<hangar_core::AiGlossaryState, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::set_ai_glossary_enabled(&app_state, enabled)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_glossary_record(
    state: State<'_, AppState>,
    terms: Vec<String>,
) -> Result<hangar_core::AiGlossaryState, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_glossary_record(&app_state, terms)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_annotations_for_node(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<Vec<hangar_core::CodeAnnotation>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_annotations_for_node(&app_state, node_id)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_annotation_add(
    state: State<'_, AppState>,
    node_id: i64,
    snippet: String,
    note: String,
) -> Result<hangar_core::CodeAnnotation, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_annotation_add(&app_state, node_id, &snippet, &note)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_annotation_delete(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    node_id: i64,
    annotation_id: i64,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::ai_annotation_delete_facts(&app_state, node_id, annotation_id)?;
        let binding = native_action_binding("ai_annotation_delete", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_annotation_delete(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The annotation was kept.",
        )?;
        let current = hangar_api::ai_annotation_delete_facts(&app_state, node_id, annotation_id)?;
        let current_binding = native_action_binding("ai_annotation_delete", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::ai_annotation_delete_confirmed(&app_state, &current)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_change_set_preview(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    session_paths: Vec<String>,
    source_mode: String,
    file_path: Option<String>,
    edit_index: Option<usize>,
) -> Result<hangar_api::AiExplainPreview, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guards = if source_mode == "git" {
            if !session_paths.is_empty() {
                return Err("Git review cannot carry hidden session paths.".to_string());
            }
            Vec::new()
        } else {
            authorize_session_references(&path_authority, &session_paths)?
        };
        for guard in &guards {
            guard.verify()?;
        }
        let result = hangar_api::ai_change_set_preview(
            &app_state,
            project_id,
            session_paths,
            &source_mode,
            file_path.as_deref(),
            edit_index,
        );
        drop(guards);
        result
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_narrate_session_changes(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    session_paths: Vec<String>,
    source_mode: String,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guards = if source_mode == "git" {
            if !session_paths.is_empty() {
                return Err("Git review cannot carry hidden session paths.".to_string());
            }
            Vec::new()
        } else {
            authorize_session_references(&path_authority, &session_paths)?
        };
        for guard in &guards {
            guard.verify()?;
        }
        let result = hangar_api::ai_narrate_session_changes(
            &app_state,
            project_id,
            session_paths,
            &source_mode,
            &level,
            &model,
        );
        drop(guards);
        result
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_explain_change(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    request: AiExplainChangeCommand,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guards = if request.source_mode == "git" {
            if !request.session_paths.is_empty() {
                return Err("Git review cannot carry hidden session paths.".to_string());
            }
            Vec::new()
        } else {
            authorize_session_references(&path_authority, &request.session_paths)?
        };
        for guard in &guards {
            guard.verify()?;
        }
        let result = hangar_api::ai_explain_change(
            &app_state,
            request.project_id,
            request.session_paths,
            &request.source_mode,
            hangar_api::AiRecordedEditSelector {
                file_path: &request.file_path,
                edit_index: request.edit_index,
            },
            &request.level,
            &request.model,
        );
        drop(guards);
        result
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_review_change_set(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    session_paths: Vec<String>,
    source_mode: String,
    level: String,
    model: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guards = if source_mode == "git" {
            if !session_paths.is_empty() {
                return Err("Git review cannot carry hidden session paths.".to_string());
            }
            Vec::new()
        } else {
            authorize_session_references(&path_authority, &session_paths)?
        };
        for guard in &guards {
            guard.verify()?;
        }
        let result = hangar_api::ai_review_change_set(
            &app_state,
            project_id,
            session_paths,
            &source_mode,
            &level,
            &model,
        );
        drop(guards);
        result
    })
    .await
}

/// Local edition: write manually edited UTF-8 text back to an inventoried file. Reuses the same
/// protected-file gate and writes atomically.
/// Available only in editions with local disk actions (mutation); the caller keeps the prior
/// content for Undo.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn file_edit_preview(
    state: State<'_, AppState>,
    node_id: i64,
    content: String,
    expected_content: Option<String>,
) -> Result<hangar_core::FileEditPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::file_edit_preview(&app_state, node_id, &content, expected_content.as_deref())
    })
    .await
}

/// The one project whose files the person allowed Code Hangar to save to, with
/// one Windows question, until editing is turned off, the project changes or
/// Code Hangar closes. Saves of the person's own reviewed changes in it don't ask
/// again; everything else (other projects, AI apps' changes) still does.
#[derive(Default)]
#[cfg_attr(not(feature = "mutation"), allow(dead_code))]
struct EditingSession(std::sync::Mutex<Option<i64>>);

#[cfg_attr(not(feature = "mutation"), allow(dead_code))]
impl EditingSession {
    fn project(&self) -> Option<i64> {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set(&self, project: Option<i64>) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = project;
    }
}

/// Whether this save is covered by the editing question: the person's own
/// reviewed change (text, value or its undo) to a file of the project they
/// turned editing on for.
#[cfg(feature = "mutation")]
fn editing_session_covers(
    state: &AppState,
    session: &EditingSession,
    node_id: i64,
    origin: &str,
) -> bool {
    matches!(origin, "manual" | "value" | "restore")
        && session.project().is_some_and(|project| {
            hangar_api::node_in_project(state, node_id, project).unwrap_or(false)
        })
}

/// Turn on editing for one project: asks Windows once, then the person's own
/// reviewed saves in that project don't ask again until editing is off.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn editing_session_start(
    state: State<'_, AppState>,
    session: State<'_, EditingSession>,
    project_id: i64,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    if session.project() == Some(project_id) {
        return Ok(());
    }
    // Another project's editing ends before this one is asked about.
    session.set(None);
    let project = run_blocking(move || {
        hangar_api::projects_list_lite(&app_state)?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or_else(|| "This project is no longer in Code Hangar's list.".to_string())
    })
    .await?;
    let name = project.name.clone();
    let path = project.path.clone();
    let yes = run_blocking(move || {
        native_destructive_confirmation::confirm_editing_session(&name, &path)
    })
    .await?;
    if !yes {
        return Err("Cancelled in Windows. Editing stays off.".to_string());
    }
    session.set(Some(project_id));
    Ok(())
}

/// Turn editing off: the next save in any project asks again.
#[cfg(feature = "mutation")]
#[tauri::command]
fn editing_session_end(session: State<'_, EditingSession>) {
    session.set(None);
}

#[cfg(feature = "mutation")]
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn write_file_content(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    session: State<'_, EditingSession>,
    node_id: i64,
    content: String,
    origin: Option<String>,
    expected_content: Option<String>,
    reviewed_after_hash: Option<String>,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    let covered = editing_session_covers(
        &app_state,
        session.inner(),
        node_id,
        origin.as_deref().unwrap_or("manual"),
    );
    run_blocking(move || {
        let origin = origin.as_deref().unwrap_or("manual");
        let preview = hangar_api::file_edit_preview(
            &app_state,
            node_id,
            &content,
            expected_content.as_deref(),
        )?;
        if origin == "manual"
            && reviewed_after_hash.as_deref() != Some(preview.after_hash.as_str())
        {
            return Err(
                "Not saved: the draft no longer matches the reviewed change. Review it again."
                    .to_string(),
            );
        }
        let before = file_write_native_facts(&app_state, node_id, origin, preview)?;
        let binding = native_action_binding("write_file_content", &before)?;
        // Editing turned on for this project already asked Windows for the person's own saves.
        let token = if covered {
            grants.issue(binding.clone())?
        } else {
            native_destructive_confirmation::run_after_yes(
                || native_destructive_confirmation::confirm_file_write(&before),
                || grants.issue(binding.clone()),
                "Cancelled in Windows. The file was not changed.",
            )?
        };
        let current_preview = hangar_api::file_edit_preview(
            &app_state,
            node_id,
            &content,
            expected_content.as_deref(),
        )?;
        let current = file_write_native_facts(&app_state, node_id, origin, current_preview)?;
        let current_binding = native_action_binding("write_file_content", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The file or reviewed change changed during the Windows confirmation. Review it again; nothing was saved.".to_string());
        }
        hangar_api::write_reviewed_file_content(
            &app_state,
            node_id,
            &content,
            origin,
            expected_content.as_deref(),
            reviewed_after_hash.as_deref(),
        )
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn edit_snapshots_for_node(
    state: State<'_, AppState>,
    node_id: i64,
    limit: usize,
    before_id: Option<i64>,
) -> Result<Vec<hangar_core::EditSnapshotSummary>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::edit_snapshots_for_node_page(&app_state, node_id, limit, before_id)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_versions_summary(
    state: State<'_, AppState>,
) -> Result<hangar_api::ProjectVersionsSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_versions_summary(&app_state)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_versions_delete(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    project_id: Option<i64>,
    older_than_days: Option<u32>,
) -> Result<hangar_api::ProjectVersionsCleanup, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before =
            hangar_api::project_versions_delete_facts(&app_state, project_id, older_than_days)?;
        if before.targets.is_empty() {
            return Ok(hangar_api::ProjectVersionsCleanup {
                removed: 0,
                removed_bytes: 0,
                kept: 0,
                message: "There were no previous versions to delete. Nothing changed.".to_string(),
            });
        }
        let binding = native_action_binding("project_versions_delete", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_project_versions_delete(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The previous versions were kept.",
        )?;
        let current = hangar_api::project_versions_delete_revalidate(&app_state, &before)?;
        let current_binding = native_action_binding("project_versions_delete", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::project_versions_delete_confirmed(&app_state, &current)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn edit_snapshot_restore(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    snapshot_id: i64,
    reviewed_current_hash: Option<String>,
) -> Result<hangar_core::EditSnapshotRestoreResult, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::edit_snapshot_restore_native_facts(&app_state, snapshot_id)?;
        if reviewed_current_hash
            .as_ref()
            .is_some_and(|hash| hash != &before.current_hash)
        {
            return Err(
                "The file changed since this comparison. Compare it again before restoring."
                    .to_string(),
            );
        }
        if before.comparison.already_current {
            return Err("This previous version already matches the current file. Nothing was changed."
                .to_string());
        }
        let binding = native_action_binding("edit_snapshot_restore", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_edit_snapshot_restore(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The current file was kept.",
        )?;
        let current = hangar_api::edit_snapshot_restore_native_facts(&app_state, snapshot_id)?;
        let current_binding = native_action_binding("edit_snapshot_restore", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The file or previous version changed during the Windows confirmation. Review it again; nothing was restored.".to_string());
        }
        hangar_api::edit_snapshot_restore_confirmed(&app_state, &current)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn edit_snapshot_compare(
    state: State<'_, AppState>,
    snapshot_id: i64,
) -> Result<hangar_core::EditSnapshotComparison, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::edit_snapshot_compare(&app_state, snapshot_id)).await
}

/// Recovery: previous versions kept by Start over that no listed file leads
/// to. Read-only.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn edit_snapshots_unlinked(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::UnlinkedPreviousVersion>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::edit_snapshots_unlinked(&app_state)).await
}

/// Recovery: delete one of those versions (its record and Code Hangar's own
/// saved copy only).
#[cfg(feature = "mutation")]
#[tauri::command]
async fn edit_snapshot_delete_unlinked(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    snapshot_id: i64,
) -> Result<hangar_api::UnlinkedPreviousVersionDeleted, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::edit_snapshots_unlinked(&app_state)?
            .into_iter()
            .find(|version| version.id == snapshot_id)
            .ok_or_else(|| {
                "That previous version is no longer in Recovery. Nothing was deleted.".to_string()
            })?;
        let binding = native_action_binding("edit_snapshot_delete_unlinked", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || {
                native_destructive_confirmation::confirm_unlinked_previous_version_delete(&before)
            },
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The previous version was kept.",
        )?;
        let current = hangar_api::edit_snapshots_unlinked(&app_state)?
            .into_iter()
            .find(|version| version.id == snapshot_id)
            .ok_or_else(|| {
                "That previous version changed during the Windows confirmation. Nothing was deleted."
                    .to_string()
            })?;
        let current_binding = native_action_binding("edit_snapshot_delete_unlinked", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::edit_snapshot_delete_unlinked_confirmed(&app_state, &current)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn editable_values(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<hangar_core::EditableValueSet, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::editable_values(&app_state, node_id)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn apply_value_edit(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    session: State<'_, EditingSession>,
    node_id: i64,
    request: hangar_core::ValueEditRequest,
    reviewed_after_hash: String,
) -> Result<hangar_core::ValueEditResult, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    let covered = editing_session_covers(&app_state, session.inner(), node_id, "value");
    run_blocking(move || {
        let preview = hangar_api::preview_value_edit(&app_state, node_id, &request)?;
        if reviewed_after_hash != preview.after_hash {
            return Err(
                "Value not saved: the proposed file no longer matches the reviewed change. Review it again."
                    .to_string(),
            );
        }
        let before = file_write_native_facts(&app_state, node_id, "value", preview)?;
        let binding = native_action_binding("apply_value_edit", &before)?;
        let token = if covered {
            grants.issue(binding.clone())?
        } else {
            native_destructive_confirmation::run_after_yes(
                || native_destructive_confirmation::confirm_file_write(&before),
                || grants.issue(binding.clone()),
                "Cancelled in Windows. The value was not changed.",
            )?
        };
        let current_preview = hangar_api::preview_value_edit(&app_state, node_id, &request)?;
        let current = file_write_native_facts(&app_state, node_id, "value", current_preview)?;
        let current_binding = native_action_binding("apply_value_edit", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The file or proposed value changed during the Windows confirmation. Review it again; nothing was saved.".to_string());
        }
        hangar_api::apply_reviewed_value_edit(&app_state, node_id, &request, &reviewed_after_hash)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn preview_value_edit(
    state: State<'_, AppState>,
    node_id: i64,
    request: hangar_core::ValueEditRequest,
) -> Result<hangar_core::FileEditPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::preview_value_edit(&app_state, node_id, &request)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn static_correction_check(
    state: State<'_, AppState>,
    node_id: i64,
) -> Result<hangar_core::CorrectionStaticCheckReport, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::static_correction_check(&app_state, node_id)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_checks_detect(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<Vec<hangar_core::ProjectCheckDefinition>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_checks_detect(&app_state, project_id)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_check_approve(
    state: State<'_, AppState>,
    project_id: i64,
    check_id: String,
    fingerprint: String,
) -> Result<hangar_core::ProjectCheckDefinition, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::project_check_approve(&app_state, project_id, &check_id, &fingerprint)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_check_revoke(
    state: State<'_, AppState>,
    project_id: i64,
    check_id: String,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_check_revoke(&app_state, project_id, &check_id)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_check_run(
    state: State<'_, AppState>,
    project_id: i64,
    node_id: i64,
    check_id: String,
    fingerprint: String,
) -> Result<hangar_core::ControlledCheckRun, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::project_check_run(&app_state, project_id, node_id, &check_id, &fingerprint)
    })
    .await
}

/// AI Assist: return one staged replacement proposal for a unique selected passage. This provider
/// command is read-only; a separate explicit local command applies the opaque proposal.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_rewrite_text(
    state: State<'_, AppState>,
    node_id: i64,
    snippet: String,
    instruction: String,
    level: String,
    model: String,
) -> Result<hangar_core::AiRewriteProposal, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_rewrite_text(&app_state, node_id, &snippet, &instruction, &level, &model)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn apply_ai_suggestion(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    proposal_id: String,
) -> Result<hangar_core::AiSuggestionApplyResult, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::ai_suggestion_apply_facts(&app_state, &proposal_id)?;
        let binding = native_action_binding("apply_ai_suggestion", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_ai_suggestion_apply(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The AI suggestion was not written to the file.",
        )?;
        let current = hangar_api::ai_suggestion_apply_facts(&app_state, &proposal_id)?;
        let current_binding = native_action_binding("apply_ai_suggestion", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The suggestion, file or review context changed during the Windows confirmation. Review it again; nothing was saved.".to_string());
        }
        hangar_api::apply_ai_suggestion_confirmed(&app_state, &current)
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_edit_sessions_for_node(
    state: State<'_, AppState>,
    node_id: i64,
    limit: usize,
) -> Result<Vec<hangar_core::AiEditSessionSummary>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_edit_sessions_for_node(&app_state, node_id, limit)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn undo_ai_edit_session(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    node_id: i64,
    session_id: String,
) -> Result<hangar_core::EditSnapshotRestoreResult, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before =
            hangar_api::ai_session_undo_native_facts(&app_state, node_id, &session_id)?;
        if before.restore.comparison.already_current {
            return Err("The file already matches its state before this AI edit session. Nothing was changed."
                .to_string());
        }
        let binding = native_action_binding("undo_ai_edit_session", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_ai_session_undo(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The AI edits were kept.",
        )?;
        let current =
            hangar_api::ai_session_undo_native_facts(&app_state, node_id, &session_id)?;
        let current_binding = native_action_binding("undo_ai_edit_session", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The AI edit session, file or previous version changed during the Windows confirmation. Review it again; nothing was restored.".to_string());
        }
        hangar_api::ai_session_undo_confirmed(&app_state, &current)
    })
    .await
}

/// AI Assist: an optional AI-enriched project summary, built from the same local context the
/// no-network summary uses and sent through the secret send-gate to the configured provider.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_summarize_project(
    state: State<'_, AppState>,
    project_id: i64,
    level: String,
    model: String,
) -> Result<hangar_core::AiProjectSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_summarize_project(&app_state, project_id, &level, &model))
        .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_summarize_project_preview(
    state: State<'_, AppState>,
    project_id: i64,
    level: String,
) -> Result<hangar_api::AiExplainPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_summarize_project_preview(&app_state, project_id, &level))
        .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_summarize_project_disclosure(
    state: State<'_, AppState>,
    project_id: i64,
    level: String,
    model: String,
) -> Result<hangar_core::AiSendDisclosure, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::ai_summarize_project_disclosure(&app_state, project_id, &level, &model)
    })
    .await
}

/// General AI: save the online service's API key to the OS keychain (never to the app DB/logs),
/// tied to the origin of `address` (the online service address on screen), whichever option is
/// active. Returns what to tell the person, never the key.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_key_set(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    key: String,
    address: String,
    _replace_confirmed: bool,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::ai_key_set_native_facts(&key, &address)?;
        // Asked only when this replaces a key: this service's own, or one an earlier build
        // saved without a service. Keys for other services are kept.
        if before.previous_binding != "none" {
            let binding = native_action_binding("ai_key_set", &before)?;
            let token = native_destructive_confirmation::run_after_yes(
                || {
                    native_destructive_confirmation::confirm_credential_replacement(
                        "General AI",
                        Some(&before.destination_origin),
                    )
                },
                || grants.issue(binding.clone()),
                "Cancelled in Windows. The saved key was kept.",
            )?;
            let current = hangar_api::ai_key_set_native_facts(&key, &address)?;
            let current_binding = native_action_binding("ai_key_set", &current)?;
            grants.consume(&token, &current_binding)?;
            if current != before {
                return Err("The General AI credential or destination changed during the Windows confirmation. Review it again; nothing was saved.".to_string());
            }
        }
        hangar_api::ai_key_set_exact(
            &app_state,
            &key,
            &address,
            &before.previous_fingerprints,
        )
    })
    .await
}

/// General AI: whether a key is saved for the saved online service address (never returns the
/// key).
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_key_status(state: State<'_, AppState>) -> Result<bool, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_key_status(&app_state)).await
}

/// General AI: after the person confirmed it, use the saved key for the online service address
/// saved now (`shown_host` is the service they were shown).
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_key_use_for_online(
    state: State<'_, AppState>,
    shown_host: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let exact = hangar_api::ai_key_rebind_native_facts(&app_state, &shown_host)?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_ai_key_rebind(&exact),
            || {
                let current = hangar_api::ai_key_rebind_native_facts(&app_state, &shown_host)?;
                if current != exact {
                    return Err("The saved key or online service changed during the Windows confirmation. Review it again; nothing was changed.".to_string());
                }
                hangar_api::ai_key_use_for_online_confirmed(&app_state, &exact)
            },
            "Cancelled in Windows. The saved key was not rebound.",
        )
    }).await
}

/// General AI: the three options side by side, the active one and the online key's state
/// (never the key).
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_general_options_get(
    state: State<'_, AppState>,
) -> Result<hangar_core::GeneralAiOptionsView, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_general_options_get(&app_state)).await
}

/// General AI: one click to make an option active with the details already saved for it.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_general_option_use(state: State<'_, AppState>, mode: String) -> Result<String, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_general_option_use(&app_state, &mode)).await
}

/// AI Assist: remove the saved key.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_key_clear(
    grants: State<'_, native_action_grants::NativeActionGrants>,
) -> Result<(), String> {
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = hangar_api::ai_key_clear_snapshot()?;
        let (fingerprints, hosts, unidentified) = &before;
        if fingerprints.iter().all(Option::is_none) {
            return Ok(());
        }
        if hosts.is_empty() && !unidentified {
            return Err("Couldn't identify the saved General AI keys. Nothing was removed.".into());
        }
        let binding = native_action_binding("ai_key_clear", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_general_key_clear(hosts, *unidentified),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. All General AI keys were kept.",
        )?;
        let current = hangar_api::ai_key_clear_snapshot()?;
        let current_binding = native_action_binding("ai_key_clear", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::ai_key_clear_exact(fingerprints)
    })
    .await
}

/// AI Assist: the configured provider (mode/base_url/model/format). Never returns the API key.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_provider_get(
    state: State<'_, AppState>,
) -> Result<hangar_api::AiProviderConfig, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::ai_provider_get(&app_state)).await
}

/// AI Assist: persist the provider configuration. A local provider's endpoint is loopback-
/// validated before it is stored.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_provider_set(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    mode: String,
    base_url: String,
    model: String,
    format: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before_pin = if mode.trim() == "codex" || format.trim() == "codex_oauth" {
            Some(hangar_api::pin_codex_executable(&base_url)?)
        } else {
            None
        };
        let before = hangar_api::ai_provider_set_native_facts(
            &app_state,
            &mode,
            &base_url,
            &model,
            &format,
            before_pin.as_ref().map(|pin| pin.facts().clone()),
        )?;
        if before.current == before.requested {
            return Ok(());
        }
        let binding = native_action_binding("ai_provider_set", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_ai_provider_set(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The AI provider setting was kept.",
        )?;
        let current_pin = if before.requested.mode == "codex" {
            Some(hangar_api::pin_codex_executable(
                &before.requested.base_url,
            )?)
        } else {
            None
        };
        let current = hangar_api::ai_provider_set_native_facts(
            &app_state,
            &before.requested.mode,
            &before.requested.base_url,
            &before.requested.model,
            &before.requested.format,
            current_pin.as_ref().map(|pin| pin.facts().clone()),
        )?;
        let current_binding = native_action_binding("ai_provider_set", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err(
                "The AI provider or Codex executable changed during the Windows confirmation. Review it again; nothing was saved."
                    .to_string(),
            );
        }
        let result = hangar_api::ai_provider_set_exact(&app_state, &before);
        drop(current_pin);
        drop(before_pin);
        result
    })
    .await
}

/// AI Assist: a minimal reachability check against a provider DRAFT (sends a fixed ping). Probes
/// the supplied fields without persisting them, so checking connectivity never overwrites the
/// saved config.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_provider_test(
    mode: String,
    base_url: String,
    model: String,
    format: String,
) -> Result<String, String> {
    run_blocking(move || hangar_api::ai_provider_test(&mode, &base_url, &model, &format)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
fn ai_codex_cancel() -> Result<bool, String> {
    hangar_api::ai_codex_cancel()
}

/// AI Assist: best-effort model list for a provider DRAFT (drives the model dropdown). Read-only;
/// does not persist.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_provider_models(
    mode: String,
    base_url: String,
    model: String,
    format: String,
) -> Result<Vec<String>, String> {
    run_blocking(move || ai_provider_models_after_yes(&mode, &base_url, &model, &format)).await
}

/// The models an AI address offers, after the person's Windows question (the window's command
/// and an AI app's request share it).
#[cfg(feature = "agent_automation")]
fn ai_provider_models_after_yes(
    mode: &str,
    base_url: &str,
    model: &str,
    format: &str,
) -> Result<Vec<String>, String> {
    let exact = hangar_api::ai_models_native_facts(mode, base_url, model, format)?;
    native_destructive_confirmation::run_after_yes(
        || native_destructive_confirmation::confirm_ai_models(&exact),
        || {
            let current = hangar_api::ai_models_native_facts(mode, base_url, model, format)?;
            if current != exact {
                return Err("The AI service or saved key changed during the Windows confirmation. Review it again; nothing was sent.".to_string());
            }
            hangar_api::ai_provider_models(mode, base_url, model, format)
        },
        "Cancelled in Windows. The AI service was not contacted.",
    )
}

/// AI Assist: explicit loopback-only discovery. No probe runs until the user presses the button.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_local_discover() -> Result<Vec<hangar_core::AiLocalProviderCandidate>, String> {
    run_blocking(ai_local_discover_after_yes).await
}

/// Local AI discovery after the person's Windows question (the window's command and an AI
/// app's request share it).
#[cfg(feature = "agent_automation")]
fn ai_local_discover_after_yes() -> Result<Vec<hangar_core::AiLocalProviderCandidate>, String> {
    let exact = hangar_api::ai_local_discovery_native_facts()?;
    native_destructive_confirmation::run_after_yes(
        || native_destructive_confirmation::confirm_ai_local_discovery(&exact),
        || {
            let current = hangar_api::ai_local_discovery_native_facts()?;
            if current != exact {
                return Err("The local AI discovery targets changed during the Windows confirmation. Nothing was contacted.".to_string());
            }
            Ok(hangar_api::ai_local_discover())
        },
        "Cancelled in Windows. No local AI address was contacted.",
    )
}

/// AI Assist: in-memory token estimates for this app session. No prompts or response bodies are
/// retained; the optional projection is read-only and only drives the soft-cap warning.
#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_usage_status(
    projected_input_tokens: Option<u64>,
    projected_output_tokens: Option<u64>,
) -> Result<hangar_api::AiUsageStatus, String> {
    run_blocking(move || {
        Ok(hangar_api::ai_usage_status(
            projected_input_tokens,
            projected_output_tokens,
        ))
    })
    .await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_usage_set_soft_cap(
    soft_cap_tokens: Option<u64>,
) -> Result<hangar_api::AiUsageStatus, String> {
    run_blocking(move || hangar_api::ai_usage_set_soft_cap(soft_cap_tokens)).await
}

#[cfg(feature = "agent_automation")]
#[tauri::command]
async fn ai_usage_reset() -> Result<hangar_api::AiUsageStatus, String> {
    run_blocking(move || Ok(hangar_api::ai_usage_reset())).await
}

#[tauri::command]
async fn roots_list(state: State<'_, AppState>) -> Result<Vec<ScanRoot>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::roots_list(&app_state)).await
}

#[tauri::command]
async fn roots_add(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<ScanRoot, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_folder_or_prompt(
            &path,
            native_path_authority::PathCapability::RegisterProject,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::roots_add(&app_state, path)
    })
    .await
}

/// Explorer: this PC's drives and what the last measurement of each found. Read-only.
#[tauri::command]
async fn explorer_drives(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::ExplorerDrive>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::explorer_drives(&app_state)).await
}

/// Explorer: one folder's contents with sizes and colors. Reads names, sizes and
/// dates only, never a file's contents.
#[tauri::command]
async fn explorer_list(
    state: State<'_, AppState>,
    path: String,
) -> Result<hangar_api::ExplorerListing, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::explorer_list(&app_state, path)).await
}

/// Explorer: measure a whole drive in the background.
#[tauri::command]
async fn explorer_measure_drive(
    state: State<'_, AppState>,
    drive: String,
) -> Result<hangar_api::ExplorerMeasureProgress, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::explorer_measure_drive(&app_state, drive)).await
}

/// Explorer: re-measure one folder in the background (Rescan sizes).
#[tauri::command]
async fn explorer_measure_folder(
    state: State<'_, AppState>,
    path: String,
) -> Result<hangar_api::ExplorerMeasureProgress, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::explorer_measure_folder(&app_state, path)).await
}

/// Explorer: after Find all and Refresh, measure the internal drives on their own.
#[tauri::command]
async fn explorer_measure_auto(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::explorer_measure_auto(&app_state)).await
}

/// Explorer: what the measurements are doing.
#[tauri::command]
async fn explorer_measure_status(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::ExplorerMeasureProgress>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || Ok(hangar_api::explorer_measure_status(&app_state))).await
}

/// Explorer: stop a drive's measurement; what it measured is kept.
#[tauri::command]
async fn explorer_measure_stop(state: State<'_, AppState>, drive: String) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::explorer_measure_stop(&app_state, drive)).await
}

/// Explorer: Show in File Explorer by path (a real folder or file on this PC's
/// drives; links and network drives are refused).
#[tauri::command]
async fn explorer_reveal(path: String) -> Result<(), String> {
    run_blocking(move || hangar_api::explorer_reveal(path)).await
}

/// Refresh: where each project's folder is now. Read-only.
#[tauri::command]
async fn projects_location_check(
    state: State<'_, AppState>,
) -> Result<Vec<hangar_api::ProjectLocation>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::projects_location_check(&app_state)).await
}

/// Check again: one project's folder. Read-only.
#[tauri::command]
async fn project_location_check(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<hangar_api::ProjectLocation, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_location_check(&app_state, project_id)).await
}

/// Locate…: the same path on another drive. Read-only.
#[tauri::command]
async fn project_locate_suggestions(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<Vec<String>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_locate_suggestions(&app_state, project_id)).await
}

/// Follow a project moved on the same drive. The backend finds the new path itself
/// from the folder's recorded identity; nothing from the window chooses it.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_follow_move(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<hangar_api::ProjectLocation, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::project_follow_move(&app_state, project_id)).await
}

/// Locate…: point a project whose folder is gone at a folder the person chose. Windows
/// asks first, exactly as for adding a folder picked by hand.
#[cfg(feature = "mutation")]
#[tauri::command]
async fn project_relocate_to(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    project_id: i64,
    path: String,
) -> Result<hangar_api::ProjectLocation, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_folder_or_prompt(
            &path,
            native_path_authority::PathCapability::RegisterProject,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::project_relocate_to(&app_state, project_id, path)
    })
    .await
}

// Stable named IPC options, as for project_discovery_deep_scan below.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn project_discovery_report(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    limit: Option<usize>,
    session_limit: Option<usize>,
    include_loose_sessions: Option<bool>,
    include_agents: Option<bool>,
    include_technical_candidates: Option<bool>,
    session_inventory_only: Option<bool>,
    cancellable: Option<bool>,
) -> Result<Option<ProjectDiscoveryReport>, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let kind = native_path_authority::DiscoveryRunKind::AppsAndSessions;
        // Find all my projects can be stopped; a stopped run answers null.
        if cancellable.unwrap_or(false) && !session_inventory_only.unwrap_or(false) {
            let report = hangar_api::project_discovery_report_cancellable(
                &app_state,
                limit,
                session_limit,
                include_loose_sessions,
                include_agents,
                include_technical_candidates,
            )?;
            match &report {
                Some(report) => {
                    vouch_for_discovered_projects(&app_state, &path_authority, kind, report)
                }
                None => path_authority.clear_discovered_projects(kind),
            }
            return Ok(report);
        }
        if session_inventory_only.unwrap_or(false) {
            // Reads conversations only; it proposes no projects, so it vouches for none.
            return hangar_api::project_session_inventory(
                &app_state,
                limit,
                session_limit,
                include_loose_sessions,
                include_agents,
                include_technical_candidates,
            )
            .map(Some);
        }
        // Background refreshes vouch for nothing: only the person's own Find all (above) or
        // folder search does, so the time limit on what was found is a real one.
        hangar_api::project_discovery_report(
            &app_state,
            limit,
            session_limit,
            include_loose_sessions,
            include_agents,
            include_technical_candidates,
        )
        .map(Some)
    })
    .await
}

/// The project folders the person's own discovery just returned that can still be added
/// become addable without a second Windows question: the backend found them itself, and adding
/// one (by the automatic add or the person's Add click) is the consent. Recorded are only the
/// folders the automatic add would take — not in Code Hangar, not inside or around one, not a
/// tool or system folder — and never one holding Code Hangar's data, backups, recovery copies,
/// kept notes or credentials (`discovered_folder_needs_question`): those still ask.
fn vouch_for_discovered_projects(
    app_state: &AppState,
    authority: &native_path_authority::NativePathAuthorizations,
    kind: native_path_authority::DiscoveryRunKind,
    report: &ProjectDiscoveryReport,
) {
    authority.vouch_for_discovered_projects(
        kind,
        report
            .candidates
            .iter()
            .filter(|candidate| {
                !candidate.already_registered
                    && candidate.overlap_kind == "none"
                    && candidate.project_kind != "technical_candidate"
                    && !hangar_api::discovered_folder_needs_question(app_state, &candidate.path)
            })
            .map(|candidate| candidate.path.as_str()),
    );
}

/// After a stopped Find all my projects: what it found asks Windows again before being added.
#[tauri::command]
fn project_discovery_forget_found(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
) {
    path_authority
        .inner()
        .clear_discovered_projects(native_path_authority::DiscoveryRunKind::AppsAndSessions);
}

// Tauri exposes these as stable named options to the current discovery UI.
// A wrapper object would be an IPC payload change rather than a local cleanup.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn project_discovery_deep_scan(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    root_path: String,
    limit: Option<usize>,
    session_limit: Option<usize>,
    include_loose_sessions: Option<bool>,
    include_agents: Option<bool>,
    include_technical_candidates: Option<bool>,
) -> Result<ProjectDiscoveryReport, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_folder_or_prompt(
            &root_path,
            native_path_authority::PathCapability::InvestigateTree,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        let report = hangar_api::project_discovery_deep_scan(
            &app_state,
            root_path,
            limit,
            session_limit,
            include_loose_sessions,
            include_agents,
            include_technical_candidates,
        )?;
        drop(guard);
        vouch_for_discovered_projects(
            &app_state,
            &path_authority,
            native_path_authority::DiscoveryRunKind::FolderSearch,
            &report,
        );
        Ok(report)
    })
    .await
}

/// Read-only: the step a running folder search is on, for the progress line.
#[tauri::command]
fn project_discovery_step() -> Option<String> {
    hangar_api::project_discovery_step()
}

/// Stops a running Find all my projects while it reads the AI apps' lists.
/// Reading only: stopping changes nothing. Returns whether one was running.
#[tauri::command]
fn project_discovery_cancel() -> bool {
    hangar_api::project_discovery_cancel()
}

#[tauri::command]
fn roots_set_enabled(
    state: State<'_, AppState>,
    root_id: i64,
    enabled: bool,
) -> Result<ScanRoot, String> {
    hangar_api::roots_set_enabled(state.inner(), root_id, enabled)
}

/// Remove from Code Hangar. The frontend sends `{ rootId, keepNotes }`: the
/// person's choice for the project's notes and comments. Without a choice they
/// are kept, because keeping loses nothing.
#[tauri::command]
async fn roots_unregister(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    root_id: i64,
    keep_notes: Option<bool>,
) -> Result<(), String> {
    let keep_notes = keep_notes.unwrap_or(true);
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        if keep_notes {
            return hangar_api::roots_remove_from_list(&app_state, root_id, true);
        }
        hangar_api::roots_remove_from_list_authorized(&app_state, root_id, |facts| {
            let binding = native_action_binding("roots_unregister_delete_notes", facts)?;
            let token = native_destructive_confirmation::run_after_yes(
                || {
                    native_destructive_confirmation::confirm_unregister_delete_notes_authorized(
                        "project folder",
                        facts,
                    )
                },
                || grants.issue(binding.clone()),
                "Cancelled in Windows. The project folder and its notes remain in Code Hangar.",
            )?;
            grants.consume(&token, &binding)
        })
    })
    .await
}

#[tauri::command]
async fn projects_unregister(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    project_id: i64,
    keep_notes: Option<bool>,
) -> Result<(), String> {
    let keep_notes = keep_notes.unwrap_or(true);
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        if keep_notes {
            return hangar_api::projects_remove_from_list(&app_state, project_id, true);
        }
        hangar_api::projects_remove_from_list_authorized(&app_state, project_id, |facts| {
            let binding = native_action_binding("projects_unregister_delete_notes", facts)?;
            let token = native_destructive_confirmation::run_after_yes(
                || {
                    native_destructive_confirmation::confirm_unregister_delete_notes_authorized(
                        "project", facts,
                    )
                },
                || grants.issue(binding.clone()),
                "Cancelled in Windows. The project and its notes remain in Code Hangar.",
            )?;
            grants.consume(&token, &binding)
        })
    })
    .await
}

/// How many notes and comments removing this project from the list affects.
#[tauri::command]
fn project_removal_summary(
    state: State<'_, AppState>,
    project_id: i64,
) -> Result<hangar_api::ProjectRemovalInfo, String> {
    hangar_api::project_removal_summary(state.inner(), project_id)
}

/// Kept notes from removed projects that haven't come back (Settings ›
/// Project folders). Reads only.
#[tauri::command]
fn kept_notes_waiting(state: State<'_, AppState>) -> Result<Vec<hangar_api::KeptNoteInfo>, String> {
    hangar_api::kept_notes_waiting(state.inner())
}

/// Delete one kept note for good, when the person asks. Never touches files.
#[tauri::command]
async fn kept_note_delete(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    kind: String,
    id: i64,
) -> Result<u64, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = kept_note_facts(&app_state, &kind, id)?;
        let binding = native_action_binding("kept_note_delete", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || {
                native_destructive_confirmation::confirm_kept_note_delete(
                    &before.note.folder,
                    &before.note.item_path,
                    &before.note.preview,
                )
            },
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The kept note was not deleted.",
        )?;
        let current = kept_note_facts(&app_state, &kind, id)?;
        let current_binding = native_action_binding("kept_note_delete", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::kept_note_delete_confirmed(&app_state, &current)
    })
    .await
}

/// Delete every waiting kept note of one folder, when the person asks.
#[tauri::command]
async fn kept_notes_delete_folder(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    folder_key: String,
) -> Result<u64, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = kept_folder_facts(&app_state, &folder_key)?;
        let binding = native_action_binding("kept_notes_delete_folder", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || {
                native_destructive_confirmation::confirm_kept_notes_folder_delete(
                    &before.folder,
                    before.notes.len(),
                )
            },
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The kept notes were not deleted.",
        )?;
        let current = kept_folder_facts(&app_state, &folder_key)?;
        let current_binding = native_action_binding("kept_notes_delete_folder", &current)?;
        grants.consume(&token, &current_binding)?;
        hangar_api::kept_notes_delete_folder_confirmed(&app_state, &current)
    })
    .await
}

/// Start over. The frontend sends `{ keepRecovery }`; Tauri maps it to
/// `keep_recovery`. Keeping Recovery copies what Recovery needs before the
/// request is saved, so this runs off the UI thread.
#[tauri::command]
async fn reset_all_projects(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    keep_recovery: bool,
) -> Result<u64, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let (binding, project_count) = start_over_facts(&app_state, keep_recovery)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_start_over(project_count, keep_recovery),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. Code Hangar did not start over.",
        )?;
        let (current, _) = start_over_facts(&app_state, keep_recovery)?;
        grants.consume(&token, &current)?;
        hangar_api::reset_all_projects(&app_state, keep_recovery)
    })
    .await
}

/// Whether a start over is still waiting for a restart (Settings › Project
/// folders offers "Cancel start over" while it does).
#[tauri::command]
fn start_over_status(state: State<'_, AppState>) -> hangar_api::StartOverStatus {
    hangar_api::start_over_status(state.inner())
}

/// Cancel start over: withdraw the waiting request and its saved copy of
/// Recovery. Nothing is erased.
#[tauri::command]
async fn cancel_start_over(
    state: State<'_, AppState>,
) -> Result<hangar_api::StartOverCancelResult, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::cancel_start_over(&app_state)).await
}

#[tauri::command]
fn compact_database(state: State<'_, AppState>) -> Result<(), String> {
    hangar_api::compact_database(state.inner())
}

/// Whether to suggest shrinking the data file, read off the window's thread.
/// Code Hangar never shrinks on its own.
#[tauri::command]
async fn data_file_shrink_suggestion(
    state: State<'_, AppState>,
) -> Result<Option<hangar_api::ShrinkSuggestion>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::data_file_shrink_suggestion(&app_state)).await
}

/// "Not now" on that suggestion: asked again only after another 500 MB is unused.
#[tauri::command]
async fn data_file_shrink_suggestion_dismiss(state: State<'_, AppState>) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::data_file_shrink_suggestion_dismiss(&app_state)).await
}

/// Whether a shrink waits for the next start (Settings shows it with "Don't shrink").
#[tauri::command]
fn data_file_shrink_pending(state: State<'_, AppState>) -> Result<bool, String> {
    hangar_api::data_file_shrink_pending(state.inner())
}

/// "Don't shrink": takes back a shrink that waits for the next start.
#[tauri::command]
fn data_file_shrink_withdraw(state: State<'_, AppState>) -> Result<(), String> {
    hangar_api::data_file_shrink_withdraw(state.inner())
}

fn authorize_restart_with(
    grants: &native_action_grants::NativeActionGrants,
    mut read_state: impl FnMut() -> Result<(hangar_api::StartOverStatus, bool), String>,
    confirm_start_over: impl FnOnce(Option<bool>) -> Result<bool, String>,
    confirm_shrink: impl FnOnce() -> Result<bool, String>,
) -> Result<&'static str, String> {
    let (start_over_before, shrink_before) = read_state()?;
    if start_over_before.waiting {
        let binding = native_action_binding("restart_app", &start_over_before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || confirm_start_over(start_over_before.keep_recovery),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. Code Hangar was not restarted.",
        )?;
        let (start_over_current, _) = read_state()?;
        let current_binding = native_action_binding("restart_app", &start_over_current)?;
        grants.consume(&token, &current_binding)?;
        return Ok("starting over");
    }
    if shrink_before {
        let binding = native_action_binding("restart_app_shrink", &(false, true))?;
        let token = native_destructive_confirmation::run_after_yes(
            confirm_shrink,
            || grants.issue(binding.clone()),
            "Cancelled in Windows. Code Hangar was not restarted.",
        )?;
        let (start_over_current, shrink_current) = read_state()?;
        let current_binding = native_action_binding(
            "restart_app_shrink",
            &(start_over_current.waiting, shrink_current),
        )?;
        grants.consume(&token, &current_binding)?;
        return Ok("shrinking its data file");
    }
    Err(
        "Code Hangar has no confirmed Start over or data-file shrink waiting. It was not restarted."
            .to_string(),
    )
}

#[tauri::command]
async fn restart_app(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
) -> Result<(), String> {
    // Relaunch: spawn a fresh instance, then hard-exit this one so it releases
    // the database file handle. (AppHandle::restart() does not reliably terminate
    // the outgoing process here, which would leave the file locked.) The new
    // instance applies the waiting Start over or data-file shrink at startup.
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let reason = authorize_restart_with(
            &grants,
            || {
                Ok((
                    hangar_api::start_over_status(&app_state),
                    hangar_api::data_file_shrink_pending(&app_state)?,
                ))
            },
            native_destructive_confirmation::confirm_restart_for_start_over,
            native_destructive_confirmation::confirm_restart_for_shrink,
        )?;
        let exe = std::env::current_exe()
            .map_err(|error| format!("Code Hangar couldn't find its executable: {error}"))?;
        // process::exit skips RunEvent::Exit: stop and wait for the background threads
        // (bounded) BEFORE the new instance exists, so none of them still holds the
        // data file while it starts. The new instance then waits for this process
        // to end completely (CODEHANGAR_RESTART_AFTER_PID) before continuing.
        #[cfg(feature = "agent_automation")]
        let _ = hangar_api::ai_client_surface::desktop_heartbeat_window_closed(&app_state, true);
        app_state.shutdown_background_work(BACKGROUND_SHUTDOWN_WAIT);
        if let Err(error) = std::process::Command::new(exe)
            .env(
                shell_open::RESTART_AFTER_PID_ENV,
                std::process::id().to_string(),
            )
            .spawn()
        {
            // This Code Hangar carries on: AI apps' acts, and the person's approvals of
            // them, work again instead of being refused as "on its way out".
            #[cfg(feature = "agent_automation")]
            app_state.desktop_stop_cancelled();
            return Err(format!(
                "Code Hangar couldn't start a new process: {error}. Exit Code Hangar from its icon near the clock, then open it again to finish {reason}."
            ));
        }
        std::process::exit(0);
    })
    .await
}

#[tauri::command]
fn shell_open_take_pending(
    inbox: State<'_, shell_open::ShellOpenInbox>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
) -> Vec<String> {
    let paths = inbox.take_pending();
    path_authority.trust_shell_paths(&paths);
    paths
}

#[tauri::command]
async fn inspect_open_target(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<OpenTargetInspection, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = path_authority.authorize_exact_or_prompt(
            &path,
            native_path_authority::PathCapability::ViewExact,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::inspect_open_target(&app_state, path)
    })
    .await
    .map_err(|err| {
        format!(
            "Code Hangar hit an internal problem while checking what to open ({err}). Try again."
        )
    })?
}

#[tauri::command]
async fn open_local_file_preview(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
    mode: PreviewMode,
    policy: Option<PreviewPolicy>,
) -> Result<Option<hangar_api::DirectFilePreview>, String> {
    let path_authority = path_authority.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = path_authority.authorize_exact_or_prompt(
            &path,
            native_path_authority::PathCapability::ViewExact,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::open_local_file_preview(path, mode, policy)
    })
    .await
    .map_err(|err| {
        format!("Code Hangar hit an internal problem while showing the file ({err}). Try again.")
    })?
}

#[tauri::command]
async fn open_local_file_preview_full(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
    mode: PreviewMode,
    policy: Option<PreviewPolicy>,
) -> Result<Option<hangar_api::DirectFilePreview>, String> {
    let path_authority = path_authority.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = path_authority.authorize_exact_or_prompt(
            &path,
            native_path_authority::PathCapability::ViewExact,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::open_local_file_preview_full(path, mode, policy)
    })
    .await
    .map_err(|err| {
        format!(
            "Code Hangar hit an internal problem while showing the whole file ({err}). Try again."
        )
    })?
}

#[tauri::command]
async fn prepare_open_target(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
    open_mode: String,
    manual_root: Option<String>,
    performance_mode: Option<String>,
) -> Result<OpenTargetPreparation, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let target_guard = path_authority.authorize_exact_or_prompt(
            &path,
            native_path_authority::PathCapability::ViewExact,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        let inspection = hangar_api::inspect_open_target(&app_state, path.clone())?;
        let register_root = match open_mode.trim().to_ascii_lowercase().as_str() {
            "manual" => manual_root.as_deref(),
            "automatic" if inspection.known_project_root.is_none() => {
                Some(inspection.automatic_project_root.as_str())
            }
            _ => None,
        };
        let root_guard = register_root
            .map(|root| {
                path_authority.authorize_folder_or_prompt(
                    root,
                    native_path_authority::PathCapability::RegisterProject,
                    |facts, capability| {
                        native_destructive_confirmation::confirm_local_path_access(
                            facts,
                            capability.label(),
                        )
                    },
                )
            })
            .transpose()?;
        target_guard.verify()?;
        if let Some(guard) = &root_guard {
            guard.verify()?;
        }
        hangar_api::prepare_open_target(&app_state, path, open_mode, manual_root, performance_mode)
    })
    .await
    .map_err(|err| {
        format!("Code Hangar hit an internal problem while opening it ({err}). Try again.")
    })?
}

#[tauri::command]
async fn start_open_target_scan(
    state: State<'_, AppState>,
    root_id: i64,
    performance_mode: Option<String>,
) -> Result<OpenTargetScanStart, String> {
    let app_state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        hangar_api::start_open_target_scan(&app_state, root_id, performance_mode)
    })
    .await
    .map_err(|err| {
        format!("Code Hangar hit an internal problem while starting the scan ({err}). Try again.")
    })?
}

#[tauri::command]
async fn resolve_open_target(
    state: State<'_, AppState>,
    project_id: i64,
    path: String,
) -> Result<Option<i64>, String> {
    let app_state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        hangar_api::resolve_open_target(&app_state, project_id, path)
    })
    .await
    .map_err(|err| format!("Code Hangar hit an internal problem while finding the project folder ({err}). Try again."))?
}

#[tauri::command]
async fn open_target_preview(
    state: State<'_, AppState>,
    project_id: i64,
    path: String,
    mode: PreviewMode,
    policy: Option<PreviewPolicy>,
) -> Result<FilePreview, String> {
    let app_state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        hangar_api::open_target_preview(&app_state, project_id, path, mode, policy)
    })
    .await
    .map_err(|err| {
        format!("Code Hangar hit an internal problem while showing the file ({err}). Try again.")
    })?
}

#[tauri::command]
fn shell_integration_status() -> Result<ShellIntegrationStatus, String> {
    windows_shell::status()
}

/// Off the window's thread: its Windows question waits on a worker.
#[tauri::command]
async fn shell_integration_set(
    grants: State<'_, native_action_grants::NativeActionGrants>,
    markdown_registered: bool,
    context_menu_registered: bool,
) -> Result<ShellIntegrationStatus, String> {
    let grants = grants.inner().clone();
    run_blocking(move || {
        shell_integration_change(&grants, markdown_registered, context_menu_registered)
    })
    .await
}

/// The File Explorer integration change, after the person's Windows question (the window's
/// command and an AI app's request share it).
fn shell_integration_change(
    grants: &native_action_grants::NativeActionGrants,
    markdown_registered: bool,
    context_menu_registered: bool,
) -> Result<ShellIntegrationStatus, String> {
    let before = shell_change_native_facts(
        Some(markdown_registered),
        Some(context_menu_registered),
        None,
    )?;
    let binding = native_action_binding("shell_integration_set", &before)?;
    let token = native_destructive_confirmation::run_after_yes(
        || native_destructive_confirmation::confirm_shell_integration_change(&before),
        || grants.issue(binding.clone()),
        "Cancelled in Windows. File Explorer integration was not changed.",
    )?;
    let current = shell_change_native_facts(
        Some(markdown_registered),
        Some(context_menu_registered),
        None,
    )?;
    let current_binding = native_action_binding("shell_integration_set", &current)?;
    grants.consume(&token, &current_binding)?;
    if current != before {
        return Err("The executable or File Explorer registration changed during the Windows confirmation. Review it again; nothing was changed.".to_string());
    }
    windows_shell::set(markdown_registered, context_menu_registered)
}

/// Off the window's thread: its Windows question waits on a worker.
#[tauri::command]
async fn background_startup_set(
    grants: State<'_, native_action_grants::NativeActionGrants>,
    enabled: bool,
) -> Result<ShellIntegrationStatus, String> {
    let grants = grants.inner().clone();
    run_blocking(move || background_startup_change(&grants, enabled)).await
}

/// Start with Windows on or off, after the person's Windows question (the window's command
/// and an AI app's request share it).
fn background_startup_change(
    grants: &native_action_grants::NativeActionGrants,
    enabled: bool,
) -> Result<ShellIntegrationStatus, String> {
    let before = shell_change_native_facts(None, None, Some(enabled))?;
    let binding = native_action_binding("background_startup_set", &before)?;
    let token = native_destructive_confirmation::run_after_yes(
        || native_destructive_confirmation::confirm_background_startup_change(&before),
        || grants.issue(binding.clone()),
        "Cancelled in Windows. Start with Windows was not changed.",
    )?;
    let current = shell_change_native_facts(None, None, Some(enabled))?;
    let current_binding = native_action_binding("background_startup_set", &current)?;
    grants.consume(&token, &current_binding)?;
    if current != before {
        return Err("The executable or Start with Windows registration changed during the Windows confirmation. Review it again; nothing was changed.".to_string());
    }
    windows_shell::set_run_at_login(enabled)
}

#[tauri::command]
fn background_refresh_now(state: State<'_, AppState>) -> Result<Option<String>, String> {
    hangar_api::background_refresh_once(state.inner(), true)
}

#[tauri::command]
fn shell_default_guide_dismiss() -> Result<ShellIntegrationStatus, String> {
    windows_shell::dismiss_default_guide()
}

#[tauri::command]
fn shell_open_default_apps() -> Result<(), String> {
    windows_shell::open_default_apps()
}

/// Opens the Recycle Bin's Properties, so Windows makes its settings for a drive: the
/// person's own click (Review & clean), never an AI app's.
#[tauri::command]
fn recycle_bin_open_properties() -> Result<(), String> {
    windows_shell::open_recycle_bin_properties()
}

#[tauri::command]
fn scan_start(
    state: State<'_, AppState>,
    root_ids: Option<Vec<i64>>,
    performance_mode: Option<String>,
) -> Result<String, String> {
    hangar_api::scan_start(state.inner(), root_ids, performance_mode)
}

#[tauri::command]
fn scan_resume_subtree(
    state: State<'_, AppState>,
    nav_id: i64,
    performance_mode: Option<String>,
) -> Result<String, String> {
    hangar_api::scan_resume_subtree(state.inner(), nav_id, performance_mode)
}

#[tauri::command]
fn scan_cancel(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    hangar_api::scan_cancel(state.inner(), job_id)
}

#[tauri::command]
fn scan_status(state: State<'_, AppState>, job_id: String) -> Result<ScanStatus, String> {
    hangar_api::scan_status(state.inner(), job_id)
}

#[tauri::command]
async fn zones_list(state: State<'_, AppState>) -> Result<Vec<hangar_core::ProtectedZone>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::zones_list(&app_state)).await
}

#[tauri::command]
fn security_status() -> Result<SecurityStatus, String> {
    hangar_api::security_status()
}

#[tauri::command]
#[cfg(feature = "mutation")]
fn mutation_mode_status() -> Result<bool, String> {
    hangar_api::mutation_mode_status()
}

#[tauri::command]
#[cfg(feature = "mutation")]
fn mutation_final_remove_enabled(state: State<'_, AppState>) -> bool {
    hangar_api::mutation_final_remove_enabled(state.inner())
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_set_final_remove_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    // Off the window's thread: a Windows question waits here, and the window
    // stays usable meanwhile.
    let state = state.inner().clone();
    run_blocking(move || {
        if enabled
            && !hangar_api::mutation_final_remove_enabled(&state)
            && !native_destructive_confirmation::confirm_enable_final_remove()?
        {
            return Err(
                "Cancelled in Windows. Permanent-removal requests remain disabled.".to_string(),
            );
        }
        hangar_api::set_final_remove_enabled(&state, enabled)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn recovery_pending(state: State<'_, AppState>) -> Result<RecoveryPending, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::recovery_pending(&app_state)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn recovery_resolve(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    decision: String,
) -> Result<RecoveryResolveResult, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let decision = decision.trim().to_ascii_lowercase();
        let before = hangar_api::recovery_pending(&app_state)?;
        if !before.pending || before.operations.is_empty() {
            return Err("No unfinished action is waiting for recovery. Nothing changed.".to_string());
        }
        let binding = native_action_binding(
            "recovery_resolve",
            &serde_json::json!({ "decision": &decision, "pending": &before }),
        )?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_recovery_resolve(&before, &decision),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. Recovery was not changed.",
        )?;
        let current = hangar_api::recovery_pending(&app_state)?;
        let current_binding = native_action_binding(
            "recovery_resolve",
            &serde_json::json!({ "decision": &decision, "pending": &current }),
        )?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("Recovery changed during the Windows confirmation. Review it again; nothing was changed.".to_string());
        }
        hangar_api::recovery_resolve_exact(&app_state, &current, decision)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
fn mutation_token_issue(
    _state: State<'_, AppState>,
    action: String,
) -> Result<MutationTokenResult, String> {
    if action != "enter_mutation_mode" {
        return Err("This action uses its own exact native confirmation.".to_string());
    }
    // Compatibility receipt for existing UI flows.  It deliberately carries
    // no mutation authority; each start command creates its real one-use API
    // token only after an exact native facts prompt and revalidation.
    Ok(MutationTokenResult {
        action,
        token: "native-exact-confirmation-required".to_string(),
    })
}

/// `purpose: "delete"` is Review & clean's "Back up, then delete": private
/// files are not copied and stay in the project. `unlisted` (that backup only):
/// the folders the scan keeps as one item that the person ticked in the Delete
/// dialog, so the backup covers their files too.
#[tauri::command]
#[cfg(feature = "mutation")]
#[allow(clippy::too_many_arguments)]
async fn mutation_backup_start(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    plan: OperationPlan,
    destination_root: String,
    level: String,
    allow_same_volume: Option<bool>,
    include_protected: bool,
    _token: String,
    purpose: Option<String>,
    unlisted: Option<hangar_api::UnlistedInclude>,
) -> Result<MutationBackupSummary, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let unlisted = unlisted.unwrap_or_default();
        // This destination is pinned here rather than through the path-authority grant cache,
        // deliberately: the destructive confirmation below shows the destination and binds its
        // exact identity into the single-use grant, and the backend re-checks it after Yes. So it
        // gets its own identity-bound native authorization instead of a second, cached one. A
        // restore destination, which has no such confirmation of its own, does go through
        // `authorize_folder_or_prompt`.
        let destination_pin = hangar_api::pin_local_user_path(&destination_root)?;
        if !destination_pin.is_directory() {
            return Err("Choose a direct local folder for the backup.".to_string());
        }
        let before = hangar_api::mutation_transfer_native_facts(
            &app_state,
            "backup",
            &plan,
            destination_pin.facts().clone(),
            Some(level.clone()),
            allow_same_volume,
            include_protected,
            purpose.clone(),
            unlisted,
            None,
        )?;
        // "Back up, then delete" (not past a link hold): one Windows question
        // for both steps. Its Yes is held for the delete only for this backup,
        // this target and the number of files shown; otherwise the delete is
        // asked about separately.
        let delete_after = purpose.as_deref() == Some("delete") && before.file_count > 0;
        // An earlier backup's held Yes never outlives the start of another one.
        hangar_api::backup_then_delete_forget(&app_state);
        let target_node_id = plan.target.node_id;
        let binding = native_action_binding("mutation_backup_start", &before)?;
        let native_token = native_destructive_confirmation::run_after_yes(
            || {
                if delete_after {
                    native_destructive_confirmation::confirm_backup_then_delete(&before)
                } else {
                    native_destructive_confirmation::confirm_mutation_transfer(&before)
                }
            },
            || grants.issue(binding.clone()),
            "Cancelled in Windows. No backup was started.",
        )?;
        // Taken now, checked after the re-read: re-hashing a large backup can outlast the
        // grant's short life, and the grant never leaves this function.
        let approved = grants.take_fresh(&native_token)?;
        destination_pin.verify()?;
        let current = hangar_api::mutation_transfer_native_facts(
            &app_state,
            "backup",
            &plan,
            destination_pin.facts().clone(),
            Some(level.clone()),
            allow_same_volume,
            include_protected,
            purpose.clone(),
            unlisted,
            None,
        )?;
        let current_binding = native_action_binding("mutation_backup_start", &current)?;
        if approved != current_binding {
            return Err(
                "The action no longer matches its Windows question. Nothing was changed."
                    .to_string(),
            );
        }
        if current != before {
            return Err("The backup scope changed during the Windows confirmation. Review it again; nothing was copied.".to_string());
        }
        let api_token =
            hangar_api::mutation_token_issue(&app_state, "enter_mutation_mode".to_string())?.token;
        let result = hangar_api::mutation_backup_start_including(
            &app_state,
            plan,
            destination_root,
            level,
            allow_same_volume,
            include_protected,
            api_token,
            purpose,
            unlisted,
        );
        // Held even when some files weren't copied: the check after the
        // backup then lists other files, so the delete waits for a click.
        if let Ok(summary) = &result {
            if delete_after && summary.verified {
                hangar_api::backup_then_delete_preapprove(
                    &app_state,
                    target_node_id,
                    current.delete_set_blake3.clone(),
                    summary.backup_id,
                );
            }
        }
        drop(destination_pin);
        result
    })
    .await
}

/// Poll what the running backup or move is on. Cheap and read-only: the engines
/// publish a snapshot between files, so this never touches the disk or journal.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_progress_status(
    state: State<'_, AppState>,
) -> Result<Option<hangar_core::MutationProgress>, String> {
    hangar_api::mutation_progress_status(state.inner())
}

/// Ask the running backup or move to stop at its next file boundary.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_cancel_current(state: State<'_, AppState>) -> Result<(), String> {
    hangar_api::mutation_cancel_current(state.inner())
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_move_start(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    plan: OperationPlan,
    holding_root: String,
    verified_backup_id: i64,
    include_protected: bool,
    _token: String,
) -> Result<MutationMoveSummary, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let destination_pin = hangar_api::pin_local_user_path(&holding_root)?;
        if !destination_pin.is_directory() {
            return Err("Choose a direct local Recovery folder.".to_string());
        }
        let before = hangar_api::mutation_transfer_native_facts(
            &app_state,
            "move",
            &plan,
            destination_pin.facts().clone(),
            None,
            None,
            include_protected,
            None,
            hangar_api::UnlistedInclude::default(),
            Some(verified_backup_id),
        )?;
        let binding = native_action_binding("mutation_move_start", &before)?;
        let native_token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_mutation_transfer(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. No files were moved.",
        )?;
        // Taken now, checked after the re-read: re-hashing a large backup can outlast the
        // grant's short life, and the grant never leaves this function.
        let approved = grants.take_fresh(&native_token)?;
        destination_pin.verify()?;
        let current = hangar_api::mutation_transfer_native_facts(
            &app_state,
            "move",
            &plan,
            destination_pin.facts().clone(),
            None,
            None,
            include_protected,
            None,
            hangar_api::UnlistedInclude::default(),
            Some(verified_backup_id),
        )?;
        let current_binding = native_action_binding("mutation_move_start", &current)?;
        if approved != current_binding {
            return Err(
                "The action no longer matches its Windows question. Nothing was changed."
                    .to_string(),
            );
        }
        if current != before {
            return Err("The move scope changed during the Windows confirmation. Review it again; nothing was moved.".to_string());
        }
        let api_token =
            hangar_api::mutation_token_issue(&app_state, "enter_mutation_mode".to_string())?.token;
        let result = hangar_api::mutation_move_start(
            &app_state,
            plan,
            holding_root,
            verified_backup_id,
            include_protected,
            api_token,
        );
        drop(destination_pin);
        result
    })
    .await
}

/// Remove a project from the AI apps that register it (Antigravity for now), backing up
/// each app's registration first so it can be restored. The backup lives in a managed
/// folder under the app's data dir, so the user does not have to pick a location. The
/// removal is also persisted so it can always be recovered from the Recover view, even
/// after navigation or an app restart (not only via the in-session Undo).
#[tauri::command]
#[cfg(feature = "mutation")]
async fn remove_project_from_apps(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    project_id: i64,
) -> Result<Option<hangar_api::PersistedAppRemoval>, String> {
    let data_dir = app.path().app_data_dir().map_err(|err| err.to_string())?;
    let backup_dir = data_dir.join(hangar_api::APP_REMOVAL_BACKUPS_FOLDER);
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        // A backup saved now could be erased by the waiting restart
        // ("Erase Recovery too"), so this waits like every file action.
        hangar_api::ensure_no_start_over_waiting(&app_state)?;
        let before =
            app_removal_project_native_facts(&app_state, project_id, &backup_dir)?;
        let binding = native_action_binding("remove_project_from_apps", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_app_removal(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The AI app registrations were not changed.",
        )?;
        let current =
            app_removal_project_native_facts(&app_state, project_id, &backup_dir)?;
        let current_binding = native_action_binding("remove_project_from_apps", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The project, its identity or the WSL scope changed during the Windows confirmation. Review it again; no AI app registration was changed.".to_string());
        }
        // From here until the apps' files are written, no start over can be
        // saved, and none may be waiting (checked again under the hold).
        let _no_start_over = hangar_api::hold_off_start_over(&app_state)?;
        // The Hermes step enumerates WSL state DBs behind the gated wsl_distros();
        // sync the persisted opt-in first so an opted-in user's removal covers WSL
        // even when this is the first attribution-bearing call of the process.
        hangar_api::sync_wsl_scan_flag(&app_state);
        let (outcome, persisted) =
            hangar_api::remove_project_app_registrations_persisted_authorized(
            &current.project_path,
            &backup_dir,
            &current.project_name,
            |records| {
                let exact = app_removal_records_native_facts(&current, records)?;
                let exact_binding =
                    native_action_binding("remove_project_from_app_exact", &exact)?;
                let exact_token = native_destructive_confirmation::run_after_yes(
                    || native_destructive_confirmation::confirm_app_removal_records(&exact),
                    || grants.issue(exact_binding.clone()),
                    "Cancelled in Windows. This AI app registration was not changed.",
                )?;
                grants.consume(&exact_token, &exact_binding)
            },
        )?;
        if outcome.warnings.is_empty() {
            Ok(persisted.map(app_removal_renderer_view))
        } else {
            Err(format!(
                "Made {} {} to AI app project lists, but some apps couldn't be updated: {}. Close those apps and try again. Everything removed so far can be restored from Recovery.",
                outcome.records.len(),
                if outcome.records.len() == 1 { "change" } else { "changes" },
                outcome.warnings.join("; ")
            ))
        }
    })
    .await
}

/// Every "remove from AI apps" still pending recovery, for the Recover view.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn app_removals_list(
    app: tauri::AppHandle,
) -> Result<Vec<hangar_api::PersistedAppRemoval>, String> {
    let data_dir = app.path().app_data_dir().map_err(|err| err.to_string())?;
    let backup_dir = data_dir.join(hangar_api::APP_REMOVAL_BACKUPS_FOLDER);
    // Off the window's thread: the list may wait up to 3 s for another Code Hangar
    // process's lock on it, and the window stays usable meanwhile.
    run_blocking(move || {
        hangar_api::list_app_removals(&backup_dir)
            .map(|entries| entries.into_iter().map(app_removal_renderer_view).collect())
    })
    .await
}

/// Recover a persisted "remove from AI apps" by id: restore the registry files and clear it.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn app_removal_restore(
    app: tauri::AppHandle,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    id: String,
) -> Result<(), String> {
    let data_dir = app.path().app_data_dir().map_err(|err| err.to_string())?;
    let backup_dir = data_dir.join(hangar_api::APP_REMOVAL_BACKUPS_FOLDER);
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before = app_removal_restore_native_facts(&backup_dir, &id)?;
        let binding = native_action_binding("app_removal_restore", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_app_removal_restore(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The AI app registrations were not restored.",
        )?;
        let current = app_removal_restore_native_facts(&backup_dir, &id)?;
        let current_binding = native_action_binding("app_removal_restore", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err("The Recovery entry changed during the Windows confirmation. Review it again; no AI app registration was restored.".to_string());
        }
        hangar_api::restore_app_removal_confirmed(&backup_dir, &current.entry)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_preview_protected(
    state: State<'_, AppState>,
    plan: OperationPlan,
) -> Result<MutationProtectedPreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_preview_protected(&app_state, plan)).await
}

/// Read-only: can the recovery folder the person just picked be used for this
/// plan? `Err` is the plain reason (for example, it's on another drive).
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_recovery_folder_check(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    plan: OperationPlan,
    holding_root: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_folder_or_prompt(
            &holding_root,
            native_path_authority::PathCapability::WriteDestination,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::mutation_recovery_folder_check(&app_state, plan, holding_root)
    })
    .await
}

/// Review & clean › Delete, step 1: review one cleanup check for one mode.
/// Read-only; the reviewed list is held in memory for 5 minutes.
/// One strict request object keeps legacy or misspelled authority fields from
/// being silently ignored. `past_link_hold` may reuse an existing approval;
/// `link_hold_approval` is the backend-issued one-shot capability from the
/// exact completed check. When present, the backend consumes it before this
/// command opens a default-No native Windows question built only from retained
/// server facts. Only native Yes reaches a fresh full-context check and may
/// record the local approval. Ordinary and automatic rechecks send no
/// capability. `unlisted` names the folders kept as one item that the person
/// ticked to list now.
#[cfg(feature = "mutation")]
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MutationDeleteCheckRequest {
    plan: OperationPlan,
    mode: String,
    #[serde(default)]
    backup_id: Option<i64>,
    #[serde(default)]
    past_link_hold: bool,
    #[serde(default)]
    unlisted: hangar_api::UnlistedInclude,
    #[serde(default)]
    link_hold_approval: Option<hangar_api::LinkHoldApprovalCapability>,
}

#[cfg(all(test, feature = "mutation"))]
mod mutation_delete_check_request_tests {
    use super::MutationDeleteCheckRequest;

    #[test]
    fn the_retired_boolean_authority_is_rejected_by_the_ipc_contract() {
        let error = serde_json::from_value::<MutationDeleteCheckRequest>(serde_json::json!({
            "approveLinkHold": true
        }))
        .unwrap_err()
        .to_string();
        assert!(error.contains("approveLinkHold"), "{error}");
        assert!(error.contains("unknown field"), "{error}");
    }
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_delete_check(
    state: State<'_, AppState>,
    request: MutationDeleteCheckRequest,
) -> Result<hangar_api::DeleteCheck, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let MutationDeleteCheckRequest {
            plan,
            mode,
            backup_id,
            past_link_hold,
            unlisted,
            link_hold_approval,
        } = request;
        let Some(capability) = link_hold_approval else {
            return hangar_api::mutation_delete_check_including(
                &app_state,
                plan,
                mode,
                backup_id,
                past_link_hold,
                unlisted,
            );
        };

        // The API spends the capability before it asks Windows and keeps the
        // post-Yes continuation private. No desktop or renderer call can
        // obtain that continuation and skip the default-No question.
        hangar_api::mutation_delete_check_including_native_approval(
            &app_state,
            plan,
            mode,
            backup_id,
            past_link_hold,
            capability,
            unlisted,
        )
    })
    .await
}

/// Review & clean › Delete, step 2: a single-use grant for the exact reviewed
/// list, mode and count the person was shown.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_delete_confirm(
    state: State<'_, AppState>,
    preview_id: String,
    digest: String,
    mode: String,
    shown_count: u64,
    acknowledged: bool,
) -> Result<hangar_api::DeleteGrant, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        // The public API owns the default-No question, the fresh comparison
        // after Yes, and the private grant issuer. IPC cannot call the raw
        // post-Yes half.
        hangar_api::mutation_delete_confirm(
            &app_state,
            preview_id,
            digest,
            mode,
            shown_count,
            acknowledged,
        )
    })
    .await
}

/// Review & clean › Delete, step 3: run the confirmed delete. Blocking; Stop
/// is `mutation_cancel_current`.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_delete_start(
    state: State<'_, AppState>,
    grant: String,
    preview_id: String,
    digest: String,
    mode: String,
) -> Result<hangar_api::DeleteSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::mutation_delete_start(&app_state, grant, preview_id, digest, mode)
    })
    .await
}

/// Read-only: can the folder picked for "Back up, then delete" hold the backup?
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_backup_folder_check(
    state: State<'_, AppState>,
    plan: OperationPlan,
    destination: String,
    unlisted_bytes: Option<u64>,
) -> Result<hangar_api::BackupFolderCheck, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        // Read-only (free space, drive, where it is), so no Windows question
        // here: the person just picked this folder, and the backup's own
        // Windows question names it and pins its identity before any copy.
        let pin = hangar_api::pin_local_user_path(&destination)?;
        if !pin.is_directory() {
            return Err("Choose a local folder for the backup.".to_string());
        }
        pin.verify()?;
        hangar_api::mutation_backup_folder_check_for(
            &app_state,
            plan,
            destination,
            unlisted_bytes.unwrap_or(0),
        )
    })
    .await
}

/// Show a backup's folder in File Explorer. The path comes from Code Hangar's
/// own records, never from the webview.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_backup_folder_reveal(
    state: State<'_, AppState>,
    backup_id: i64,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_backup_folder_reveal(&app_state, backup_id)).await
}

/// Open the Windows Recycle Bin (a fixed argument; nothing from the webview).
#[tauri::command]
#[cfg(feature = "mutation")]
fn mutation_recycle_bin_open() -> Result<(), String> {
    hangar_api::mutation_recycle_bin_open()
}

/// Read-only: where the items of one Recycle Bin send are now.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_recycle_status(
    state: State<'_, AppState>,
    operation_id: i64,
) -> Result<Vec<hangar_api::RecycleStatusRow>, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_recycle_status(&app_state, operation_id)).await
}

/// Recovery › Backups › Delete backup…, step 1: what deleting this backup
/// would mean. Read-only.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_delete_backup_check(
    state: State<'_, AppState>,
    backup_id: i64,
) -> Result<hangar_api::BackupDeleteFacts, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_delete_backup_check(&app_state, backup_id)).await
}

/// Recovery › Backups › Delete backup…, step 2: delete it, only if the facts
/// still match the ones the person confirmed.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_delete_backup_start(
    state: State<'_, AppState>,
    backup_id: i64,
    digest: String,
    acknowledged_only_copy_files: u64,
    token: String,
) -> Result<hangar_api::BackupDeleteSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let facts = hangar_api::mutation_delete_backup_check(&app_state, backup_id)?;
        native_destructive_confirmation::check_backup_request(
            &facts,
            backup_id,
            &digest,
            acknowledged_only_copy_files,
        )?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_backup_delete(&facts),
            || {
                let current = hangar_api::mutation_delete_backup_check(&app_state, backup_id)?;
                if current != facts {
                    return Err("Recovery changed during the Windows confirmation. Review the updated backup facts; nothing was deleted.".to_string());
                }
                hangar_api::mutation_delete_backup_start(
                    &app_state,
                    backup_id,
                    digest,
                    acknowledged_only_copy_files,
                    token,
                )
            },
            "Backup deletion was cancelled in Windows. Nothing was deleted.",
        )
    })
    .await
}

/// Recovery › Backups › Forget this backup…: only for a backup whose list of
/// files is gone, after the person says yes in Windows. Deletes nothing; Code Hangar
/// stops protecting the files in that folder.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_delete_backup_forget(
    state: State<'_, AppState>,
    backup_id: i64,
    digest: String,
    acknowledged_only_copy_files: u64,
) -> Result<hangar_api::BackupForgotten, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let facts = hangar_api::mutation_delete_backup_check(&app_state, backup_id)?;
        native_destructive_confirmation::check_forget_request(
            &facts,
            backup_id,
            &digest,
            acknowledged_only_copy_files,
        )?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_backup_forget(&facts),
            || {
                let current = hangar_api::mutation_delete_backup_check(&app_state, backup_id)?;
                if current != facts {
                    return Err("Recovery changed during the Windows question. Nothing changed. Open Delete backup again.".to_string());
                }
                hangar_api::mutation_delete_backup_forget(
                    &app_state,
                    backup_id,
                    digest,
                    acknowledged_only_copy_files,
                )
            },
            "You said no in Windows. Code Hangar still protects that backup's folder.",
        )
    })
    .await
}

/// Read-only: can the folder the person just picked for "Restore to another
/// folder..." be used for this held file? `Err` is the plain reason (for example,
/// it's on another drive).
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_restore_folder_check(
    state: State<'_, AppState>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    entry_id: i64,
    destination_root: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_folder_or_prompt(
            &destination_root,
            native_path_authority::PathCapability::WriteDestination,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::mutation_restore_folder_check(&app_state, entry_id, destination_root)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_restore_start(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    batches: State<'_, restore_batch::RestoreBatchApprovals>,
    entry_id: i64,
    token: String,
) -> Result<MutationRestoreSummary, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    let batches = batches.inner().clone();
    run_blocking(move || {
        // Restore all: the person already answered one Windows question for this exact
        // file. Its facts are read again now and must still be the approved ones.
        if let Some(approved) = batches.take(&token, entry_id) {
            let current = hangar_api::mutation_restore_native_facts(&app_state, entry_id, None)?;
            if current != approved {
                return Err("This file's copy or its place changed after you approved Restore all, so it wasn't restored. It's still in the recovery folder.".to_string());
            }
            let api_token =
                hangar_api::mutation_token_issue(&app_state, "enter_mutation_mode".to_string())?
                    .token;
            return hangar_api::mutation_restore_start(&app_state, entry_id, api_token);
        }
        let before = hangar_api::mutation_restore_native_facts(&app_state, entry_id, None)?;
        let binding = native_action_binding("mutation_restore_start", &before)?;
        let native_token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_mutation_restore(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The held copy was not restored.",
        )?;
        let current = hangar_api::mutation_restore_native_facts(&app_state, entry_id, None)?;
        let current_binding = native_action_binding("mutation_restore_start", &current)?;
        grants.consume(&native_token, &current_binding)?;
        if current != before {
            return Err("The held copy or restore destination changed during the Windows confirmation. Review it again; nothing was restored.".to_string());
        }
        let api_token =
            hangar_api::mutation_token_issue(&app_state, "enter_mutation_mode".to_string())?.token;
        hangar_api::mutation_restore_start(&app_state, entry_id, api_token)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_restore_to_folder_start(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    entry_id: i64,
    destination_root: String,
    _token: String,
) -> Result<MutationRestoreSummary, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let destination_guard = path_authority.authorize_folder_or_prompt(
            &destination_root,
            native_path_authority::PathCapability::WriteDestination,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        let before = hangar_api::mutation_restore_native_facts(
            &app_state,
            entry_id,
            Some(destination_guard.facts().clone()),
        )?;
        let binding = native_action_binding("mutation_restore_to_folder_start", &before)?;
        let native_token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_mutation_restore(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The held copy was not restored.",
        )?;
        destination_guard.verify()?;
        let current = hangar_api::mutation_restore_native_facts(
            &app_state,
            entry_id,
            Some(destination_guard.facts().clone()),
        )?;
        let current_binding =
            native_action_binding("mutation_restore_to_folder_start", &current)?;
        grants.consume(&native_token, &current_binding)?;
        if current != before {
            return Err("The held copy or restore destination changed during the Windows confirmation. Review it again; nothing was restored.".to_string());
        }
        let api_token =
            hangar_api::mutation_token_issue(&app_state, "enter_mutation_mode".to_string())?.token;
        let result = hangar_api::mutation_restore_to_folder_start(
            &app_state,
            entry_id,
            destination_root,
            api_token,
        );
        drop(destination_guard);
        result
    })
    .await
}

/// Restore all: one Windows question for the exact list of files. Yes returns a
/// batch approval that `mutation_restore_start` accepts once per listed file.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_restore_batch_approve(
    state: State<'_, AppState>,
    batches: State<'_, restore_batch::RestoreBatchApprovals>,
    entry_ids: Vec<i64>,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let batches = batches.inner().clone();
    run_blocking(move || {
        let mut ids = entry_ids;
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Err("There are no files to restore. Nothing changed.".to_string());
        }
        let facts = ids
            .iter()
            .map(|id| hangar_api::mutation_restore_native_facts(&app_state, *id, None))
            .collect::<Result<Vec<_>, _>>()?;
        native_destructive_confirmation::run_after_yes(
            || restore_batch::confirm(&facts),
            || batches.issue(facts.clone()),
            "Cancelled in Windows. Nothing was restored.",
        )
    })
    .await
}

/// Read-only: every file of one Recovery group still in the recovery folder, on
/// every page, so Restore all can state the real total. Each file is still
/// restored through `mutation_restore_start`, with its own one-use permission.
#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_restorable_entries(
    state: State<'_, AppState>,
    scope: hangar_api::RestorableEntriesScope,
) -> Result<hangar_api::MutationRestorableEntries, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_restorable_entries(&app_state, scope)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_final_remove_start(
    state: State<'_, AppState>,
    entry_id: i64,
    token: String,
) -> Result<MutationFinalRemoveSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_final_remove_start(&app_state, entry_id, token)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_final_remove_preview(
    state: State<'_, AppState>,
    scope: hangar_api::FinalRemoveScope,
) -> Result<hangar_api::FinalRemovePreview, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_final_remove_preview(&app_state, scope)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_final_remove_confirm(
    state: State<'_, AppState>,
    preview_id: String,
    preview_digest: String,
    selected_topology_group_ids: Vec<String>,
) -> Result<hangar_api::FinalRemoveConfirmationToken, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let facts = hangar_api::mutation_final_remove_confirmation_facts(
            &app_state,
            &preview_id,
            &preview_digest,
            selected_topology_group_ids.clone(),
        )?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_permanent_delete(&facts),
            || {
                let current = hangar_api::mutation_final_remove_confirmation_facts(
                    &app_state,
                    &preview_id,
                    &preview_digest,
                    selected_topology_group_ids.clone(),
                )?;
                if current != facts {
                    return Err("The permanent-delete review changed while the Windows confirmation was open. Nothing was deleted. Press Refresh in Recovery.".to_string());
                }
                hangar_api::mutation_final_remove_confirm(
                    &app_state,
                    preview_id,
                    preview_digest,
                    selected_topology_group_ids,
                )
            },
            "Permanent deletion was cancelled in Windows. Nothing was deleted.",
        )
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_final_remove_batch_start(
    state: State<'_, AppState>,
    request: hangar_api::FinalRemoveBatchStartRequest,
) -> Result<hangar_api::FinalRemoveBatchStartSummary, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_final_remove_batch_start(&app_state, request)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_final_remove_batch_status(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<hangar_api::FinalRemoveBatchStatus, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_final_remove_batch_status(&app_state, job_id)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_final_remove_batch_stop(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_final_remove_batch_stop(&app_state, job_id)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_recovery_dashboard(
    state: State<'_, AppState>,
) -> Result<hangar_api::MutationRecoveryDashboard, String> {
    let app_state = state.inner().clone();
    run_blocking(move || hangar_api::mutation_recovery_dashboard(&app_state)).await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_activity_log(
    state: State<'_, AppState>,
    limit: Option<usize>,
    stored_before_id: Option<i64>,
    backup_before_id: Option<i64>,
    operation_before_id: Option<i64>,
) -> Result<MutationActivityLog, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        hangar_api::mutation_activity_log_pages(
            &app_state,
            limit,
            stored_before_id,
            backup_before_id,
            operation_before_id,
        )
    })
    .await
}

#[tauri::command]
#[cfg(feature = "mutation")]
async fn mutation_lock_inspect_path(
    path_authority: State<'_, native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<MutationLockInspection, String> {
    let path_authority = path_authority.inner().clone();
    run_blocking(move || {
        let guard = path_authority.authorize_exact_or_prompt(
            &path,
            native_path_authority::PathCapability::ViewExact,
            |facts, capability| {
                native_destructive_confirmation::confirm_local_path_access(
                    facts,
                    capability.label(),
                )
            },
        )?;
        guard.verify()?;
        hangar_api::mutation_lock_inspect_path(path)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
fn automation_status(state: State<'_, AppState>) -> Result<AutomationStatus, String> {
    hangar_api::automation_status(state.inner())
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
async fn automation_register(
    state: State<'_, AppState>,
    name: String,
    scopes: Vec<String>,
    project_ids: Vec<i64>,
) -> Result<AutomationCredential, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let exact = hangar_api::automation_registration_native_facts(&app_state, &name, &scopes, &project_ids)?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_automation_register(&exact),
            || {
                let current = hangar_api::automation_registration_native_facts(&app_state, &name, &scopes, &project_ids)?;
                if current != exact {
                    return Err("The AI tool scope changed during the Windows confirmation. Review it again; no access key was created.".to_string());
                }
                hangar_api::automation_register(&app_state, exact.name.clone(), exact.scopes.clone(), exact.project_ids.clone())
            },
            "Cancelled in Windows. No AI access key was created.",
        )
    }).await
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
async fn automation_cli_pair(
    state: State<'_, AppState>,
    profile: String,
    scopes: Vec<String>,
    project_ids: Vec<i64>,
) -> Result<hangar_api::AutomationCliPairing, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let exact_profile = hangar_api::automation_cli_profile(&profile)?;
        let exact_name = hangar_api::automation_cli_agent_name(&exact_profile)?;
        let exact = hangar_api::automation_registration_native_facts(
            &app_state,
            &exact_name,
            &scopes,
            &project_ids,
        )?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_automation_register(&exact),
            || {
                let current_profile = hangar_api::automation_cli_profile(&profile)?;
                let current_name = hangar_api::automation_cli_agent_name(&current_profile)?;
                let current = hangar_api::automation_registration_native_facts(
                    &app_state,
                    &current_name,
                    &scopes,
                    &project_ids,
                )?;
                if current != exact || current_profile != exact_profile {
                    return Err(
                        "The CLI profile, its permissions or its projects changed during the Windows confirmation. Review it again; no CLI credential was created."
                            .to_string(),
                    );
                }
                hangar_api::automation_cli_pair(
                    &app_state,
                    current_profile,
                    current.scopes,
                    current.project_ids,
                )
            },
            "Cancelled in Windows. No CLI credential was created.",
        )
    })
    .await
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
fn automation_agents(state: State<'_, AppState>) -> Result<Vec<AutomationAgentSummary>, String> {
    hangar_api::automation_agents(state.inner())
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
async fn automation_revoke(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    agent_id: i64,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before =
            hangar_api::automation_agent_action_native_facts(&app_state, agent_id, "revoke")?;
        // Bound to which AI tool, not to its activity: an app still making calls while
        // the question is open must still lose its access.
        let binding = native_action_binding("automation_revoke", &before.revoke_identity())?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_automation_revoke(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. This AI tool still has its existing access.",
        )?;
        let current =
            hangar_api::automation_agent_action_native_facts(&app_state, agent_id, "revoke")?;
        let current_binding =
            native_action_binding("automation_revoke", &current.revoke_identity())?;
        grants.consume(&token, &current_binding)?;
        if current.revoke_identity() != before.revoke_identity() {
            return Err(
                "The AI tool, its access or its activity changed during the Windows confirmation. Review it again; nothing was revoked."
                    .to_string(),
            );
        }
        hangar_api::automation_revoke_confirmed(&app_state, &current)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
async fn automation_forget_revoked(
    state: State<'_, AppState>,
    grants: State<'_, native_action_grants::NativeActionGrants>,
    agent_id: i64,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    let grants = grants.inner().clone();
    run_blocking(move || {
        let before =
            hangar_api::automation_agent_action_native_facts(&app_state, agent_id, "forget")?;
        let binding = native_action_binding("automation_forget_revoked", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_automation_forget_revoked(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The revoked AI-tool record was kept.",
        )?;
        let current =
            hangar_api::automation_agent_action_native_facts(&app_state, agent_id, "forget")?;
        let current_binding = native_action_binding("automation_forget_revoked", &current)?;
        grants.consume(&token, &current_binding)?;
        if current != before {
            return Err(
                "The revoked AI tool or its audit history changed during the Windows confirmation. Review it again; nothing was forgotten."
                    .to_string(),
            );
        }
        hangar_api::automation_forget_revoked_confirmed(&app_state, &current)
    })
    .await
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
async fn automation_grant_read(
    state: State<'_, AppState>,
    agent_id: i64,
    node_id: i64,
    minutes: Option<u64>,
) -> Result<AutomationReadGrant, String> {
    let app_state = state.inner().clone();
    run_blocking(move || {
        let exact = hangar_api::automation_read_native_facts(&app_state, agent_id, node_id, minutes)?;
        native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_automation_read(&exact),
            || {
                let current = hangar_api::automation_read_native_facts(&app_state, agent_id, node_id, minutes)?;
                if current != exact {
                    return Err("The AI tool or file changed during the Windows confirmation. Review it again; no access was granted.".to_string());
                }
                hangar_api::automation_grant_read(&app_state, agent_id, node_id, Some(exact.minutes))
            },
            "Cancelled in Windows. No file-read access was granted.",
        )
    }).await
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
fn automation_activity(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<AutomationActivityEntry>, String> {
    hangar_api::automation_activity(state.inner(), limit)
}

/// One AI app's own history, for the person (Settings › AI assistance).
#[tauri::command]
#[cfg(feature = "agent_automation")]
fn automation_activity_for_app(
    state: State<'_, AppState>,
    agent_id: i64,
    limit: Option<usize>,
) -> Result<Vec<AutomationActivityEntry>, String> {
    hangar_api::automation_activity_for_app(state.inner(), agent_id, limit)
}

/// What AI apps are having Code Hangar do now, for the running-tasks list.
#[tauri::command]
#[cfg(feature = "agent_automation")]
fn ai_app_actions_running() -> Vec<hangar_api::ai_app_activity::RunningAppAction> {
    hangar_api::ai_app_activity::running()
}

/// The person's Stop for one AI app's running action (the Stop that kind of work already has).
#[tauri::command]
#[cfg(feature = "agent_automation")]
fn ai_app_action_stop(state: State<'_, AppState>, id: u64) -> Result<bool, String> {
    hangar_api::ai_app_activity::stop(state.inner(), id)
}

/// What AI apps asked Code Hangar to show the person, waiting for the window to show it (it
/// may have only just opened).
#[cfg(feature = "agent_automation")]
static AI_APP_SHOWS: std::sync::Mutex<Vec<serde_json::Value>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "agent_automation")]
fn push_ai_app_show(app: &tauri::AppHandle<tauri::Wry>, kind: &str, args: &serde_json::Value) {
    let mut shown = serde_json::json!({ "kind": kind });
    for key in ["appName", "projectId", "nodeId", "path", "label"] {
        if let Some(value) = args.get(key) {
            shown[key] = value.clone();
        }
    }
    if let Ok(mut pending) = AI_APP_SHOWS.lock() {
        // Only the latest few: an app can't pile up screens for later.
        if pending.len() >= 5 {
            pending.remove(0);
        }
        pending.push(shown);
    }
    // Brought up for the app only within the limits (never taking the keyboard); otherwise
    // the taskbar button flashes or a notice says so, and it shows when the person opens it.
    resident::raise_for_ai_app(
        app,
        args.get("agentId").and_then(serde_json::Value::as_i64),
        hangar_api::ai_app_activity::WindowWanted::Show,
    );
    let _ = app.emit("ai-app-show-available", ());
}

/// "Tell me when an AI app starts something while Code Hangar is hidden" (Settings › AI
/// assistance, and the History panel's one-click Turn off). The person's alone.
#[tauri::command]
#[cfg(feature = "agent_automation")]
fn ai_hidden_notices_enabled(state: State<'_, AppState>) -> Result<bool, String> {
    hangar_api::ai_hidden_notices_enabled(state.inner())
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
fn set_ai_hidden_notices_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    hangar_api::set_ai_hidden_notices_enabled(state.inner(), enabled)
}

#[tauri::command]
#[cfg(feature = "agent_automation")]
fn ai_app_show_take() -> Vec<serde_json::Value> {
    AI_APP_SHOWS
        .lock()
        .map(|mut pending| std::mem::take(&mut *pending))
        .unwrap_or_default()
}

/// Each AI app's own permissions to read files and folders outside the projects (as long as
/// the person's): one app's Yes never lets another app, or the person's window, in, and
/// the person's own Yes never lets an app in.
#[cfg(feature = "agent_automation")]
fn ai_path_authority(
    agent_id: i64,
) -> Result<native_path_authority::NativePathAuthorizations, String> {
    static BY_APP: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<i64, native_path_authority::NativePathAuthorizations>,
        >,
    > = std::sync::OnceLock::new();
    Ok(BY_APP
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "Local path authorization state is unavailable.".to_string())?
        .entry(agent_id)
        .or_default()
        .clone())
}

/// An AI app's request for an action only this program can carry out. hangar-api has
/// already checked the app, its scope, its projects and the arguments. Whatever asks the
/// person in the window asks here too; opening Windows' Default apps asks nothing.
#[cfg(feature = "agent_automation")]
fn run_ai_desktop_action(
    state: &AppState,
    app: &tauri::AppHandle<tauri::Wry>,
    action: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    // hangar-api marks every request it hands here as caused by the app (named): the
    // questions below then say so and guard against a quick Yes. Never shown otherwise.
    if !hangar_core::ai_caused_questions() {
        return Err(
            "Code Hangar's program carries out only AI apps' requests here. Nothing was done."
                .to_string(),
        );
    }
    let flag = |name: &str| {
        args.get(name)
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| format!("This request is missing {name}."))
    };
    let text = |name: &str| {
        args.get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("This request is missing {name}."))
    };
    let grants = app.state::<native_action_grants::NativeActionGrants>();
    fn value<T: serde::Serialize>(result: Result<T, String>) -> Result<serde_json::Value, String> {
        result.and_then(|value| serde_json::to_value(value).map_err(|error| error.to_string()))
    }
    match action {
        "background_startup_set" => {
            value(background_startup_change(grants.inner(), flag("enabled")?))
        }
        "shell_integration_set" => value(shell_integration_change(
            grants.inner(),
            flag("markdownRegistered")?,
            flag("contextMenuRegistered")?,
        )),
        "shell_integration_status" => value(windows_shell::status()),
        "shell_open_default_apps" => {
            windows_shell::open_default_apps()?;
            Ok(serde_json::json!({ "opened": true }))
        }
        "mark_project_reviewed" => {
            let project_id = args
                .get("projectId")
                .and_then(serde_json::Value::as_i64)
                .ok_or_else(|| "This request is missing projectId.".to_string())?;
            value(mark_project_reviewed_after_yes(
                state,
                grants.inner(),
                project_id,
            ))
        }
        "ai_provider_models" => value(ai_provider_models_after_yes(
            &text("mode")?,
            &text("baseUrl")?,
            &text("model")?,
            &text("format")?,
        )),
        "ai_local_discover" => value(ai_local_discover_after_yes()),
        // The window's own per-send Windows question, then the send.
        "decision_provider_send" => {
            let context = hangar_api::decision_context(Some(text("planJobId")?), None)?;
            let approved = args
                .get("approved")
                .cloned()
                .ok_or_else(|| "This request is missing approved.".to_string())?;
            let send_id = args
                .get("sendId")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            decision_provider_send_after_yes(state, &context, approved, send_id.as_deref())
        }
        // A file outside the projects, shown to the person in the Viewer, exactly as Open with
        // Code Hangar hands one over (hangar-api checked the path for this app first).
        "standalone_show" => {
            // Windows spelling, so the Viewer and its questions show the path as Windows does.
            let path = text("path")?.replace('/', "\\");
            if hangar_api::pin_local_user_path(&path)?.is_directory() {
                return Err("Name a file to show. Nothing was opened.".to_string());
            }
            let label = std::path::Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            // The Viewer's first question about this file's folder names the app.
            // The window's tagged label ("Claude (AI app)"): the question adds its own tag.
            let shown_by = args
                .get("appName")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .trim()
                .trim_end_matches("(AI app)")
                .trim_end();
            standalone_commands::note_ai_shown_file(&path, shown_by);
            app.state::<shell_open::ShellOpenInbox>().push_many([path]);
            // The window says which app showed it, and comes up only within the AI apps'
            // limits (never taking the keyboard).
            if let Some(app_name) = args.get("appName") {
                let note = serde_json::json!({
                    "appName": app_name,
                    "label": label,
                    "agentId": args.get("agentId"),
                });
                push_ai_app_show(app, "loose_file", &note);
            } else {
                resident::raise_for_ai_app(
                    app,
                    args.get("agentId").and_then(serde_json::Value::as_i64),
                    hangar_api::ai_app_activity::WindowWanted::Show,
                );
            }
            let _ = app.emit("shell-open-available", ());
            Ok(serde_json::json!({ "shown": true }))
        }
        // Showing the person something in the window: hangar-api checked it is the app's to
        // show; the window comes to the front, shows it and says which app asked.
        "show_project" | "show_conversation" | "show_file" | "show_old_copies"
        | "show_recovery" | "show_what_changed" => {
            push_ai_app_show(app, action.trim_start_matches("show_"), args);
            Ok(serde_json::json!({ "shown": true }))
        }
        // The Viewer's actions, with the person's own Windows questions, through this app's own
        // path permissions (never the person's, never another app's).
        viewer
            if viewer.starts_with("standalone_")
                || viewer == "open_local_file_preview"
                || viewer == "explorer_list" =>
        {
            let agent_id = args
                .get("agentId")
                .and_then(serde_json::Value::as_i64)
                .ok_or_else(|| "This request is missing the app.".to_string())?;
            let authority = ai_path_authority(agent_id)?;
            standalone_commands::run_for_ai(state, &authority, grants.inner(), viewer, args)
        }
        other => Err(format!(
            "Code Hangar's program doesn't carry out {other:?} for AI apps."
        )),
    }
}

/// Every second: ask about the requests AI tools filed (a Windows question, unless the
/// person already accepted it in the AI app), then carry them out as the person. A
/// question waits while another Windows question is open.
#[cfg(feature = "agent_automation")]
fn start_ai_request_worker(state: AppState, app: tauri::AppHandle<tauri::Wry>) {
    // This process carries out AI tools' actions (the MCP server queues them here).
    state.run_ai_actions_here();
    // The "still running" signal also has its own thread. The worker below waits on every
    // Windows question it shows, and a question left open longer than
    // DESKTOP_OPEN_WITHIN_MS made AI apps hear "Code Hangar isn't running" and ended their
    // private-file permissions. It writes nothing while Code
    // Hangar is quitting or restarting (`desktop_heartbeat` checks), nor before the session
    // has begun.
    {
        let state = state.clone();
        let _ = std::thread::Builder::new()
            .name("ai-desktop-heartbeat".to_string())
            .spawn(move || loop {
                if hangar_api::ai_client_surface::desktop_session_started() {
                    let _ = hangar_api::ai_client_surface::desktop_heartbeat(&state);
                }
                std::thread::sleep(std::time::Duration::from_secs(4));
            });
    }
    // The actions only this program can carry out (Windows settings and the person's own
    // Windows questions that live here), for AI apps' requests.
    {
        let state = state.clone();
        let app = app.clone();
        hangar_api::ai_client_surface::set_desktop_action_hook(Box::new(move |action, args| {
            run_ai_desktop_action(&state, &app, action, &args)
        }));
    }
    // What AI apps are having Code Hangar do shows in the running-tasks list as it changes.
    {
        let app = app.clone();
        hangar_api::ai_app_activity::set_running_listener(Box::new(move || {
            let _ = app.emit("ai-app-actions-changed", ());
        }));
    }
    // While the window is closed to the clock or minimized, a significant act an AI app starts
    // shows a Windows notice from Code Hangar's icon.
    {
        let notice_app = app.clone();
        hangar_api::ai_app_activity::set_notice_hooks(hangar_api::ai_app_activity::NoticeHooks {
            // On its own thread: an act never waits on Windows to show it.
            show: Box::new(move |text| {
                let app = notice_app.clone();
                let text = text.to_string();
                let _ = std::thread::Builder::new()
                    .name("code-hangar-ai-notice".to_string())
                    .spawn(move || resident::show_notice(&app, &text));
            }),
        });
    }
    // A private-file permission "until you close Code Hangar's window" never outlives the session it
    // was given in: withdraw every one as the desktop starts.
    let _ = hangar_api::ai_client_surface::clear_private_grants(&state);
    let _ = std::thread::Builder::new()
        .name("code-hangar-ai-requests".to_string())
        .spawn(move || {
            let mut last_heartbeat: Option<std::time::Instant> = None;
            let mut swept = false;
            let mut session_begun = false;
            let mut raised_for: std::collections::HashSet<i64> = Default::default();
            let mut key_windows_opened: std::collections::HashSet<i64> = Default::default();
            let key_window_open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if !state.startup_status().state.eq("ready") {
                    continue;
                }
                // Acts an AI app queued before this session started are refused, never
                // carried out: the last request id so far is noted before anything runs.
                if !session_begun {
                    session_begun =
                        hangar_api::ai_client_surface::desktop_session_begin(&state).is_ok();
                    if !session_begun {
                        continue;
                    }
                }
                // Reads an earlier session had started and couldn't finish: closed, so the
                // AI app gets an answer.
                if !swept {
                    swept = hangar_api::ai_client_surface::close_interrupted_reads(&state).is_ok();
                }
                // Private-file permissions last "until you close Code Hangar's window": with
                // no window (closed to the clock) they end, and none are asked for. AI apps'
                // acts don't need the window, only Code Hangar running. The look is ordered
                // against a close, restart or quit: one taken just before can't say "open"
                // after it.
                let epoch = state.main_window_epoch();
                let main_window = app.get_webview_window("main");
                let window_open = main_window.is_some();
                // Whether the person sees the window now (notices are for when they don't).
                hangar_api::ai_app_activity::set_window_showing(
                    main_window.as_ref().is_some_and(resident::window_showing),
                );
                drop(main_window);
                let (window_open, window_changed) = state.report_main_window(window_open, epoch);
                // "Code Hangar is running": acts and private-file permissions count only while
                // it is. A window opening or closing is said at once, not at the next beat.
                if window_changed
                    || last_heartbeat
                        .is_none_or(|beat| beat.elapsed() >= std::time::Duration::from_secs(5))
                {
                    let _ = hangar_api::ai_client_surface::desktop_heartbeat(&state);
                    if !window_open {
                        let _ = hangar_api::ai_client_surface::clear_private_grants(&state);
                    }
                    last_heartbeat = Some(std::time::Instant::now());
                }
                if native_destructive_confirmation::native_question_open() {
                    continue;
                }
                // Every question shown while carrying out AI requests, the delete's own
                // included, was caused by an AI app.
                let _ai_caused = hangar_core::AiCausedQuestions::begin();
                let _ = hangar_api::ai_requests_tick(&state, &mut |question| {
                    native_destructive_confirmation::windows_yes_no_when_free(
                        &question.title,
                        &question.message,
                    )
                });
                // Notices folded while the window was hidden: shown when their time comes.
                hangar_api::ai_app_activity::notices_tick(&state);
                // A request that waits for the person's choice inside Code Hangar (the request
                // list, a permanent delete, a key to type, a comment change) is said once per
                // request, so nothing waits unseen while Code Hangar is near the clock. The
                // window comes up without taking the keyboard, at most
                // once every 30 s across all apps and not for an app the person just put away;
                // otherwise the taskbar button flashes or a notice says so.
                if !state.desktop_stopping() {
                    if let Ok(waiting) = hangar_api::requests_waiting_in_window(&state) {
                        raised_for
                            .retain(|id| waiting.iter().any(|(waiting_id, _)| waiting_id == id));
                        let mut apps: Vec<i64> = Vec::new();
                        for (request_id, agent_id) in waiting {
                            if raised_for.insert(request_id) && !apps.contains(&agent_id) {
                                apps.push(agent_id);
                            }
                        }
                        for agent_id in &apps {
                            resident::raise_for_ai_app(
                                &app,
                                Some(*agent_id),
                                hangar_api::ai_app_activity::WindowWanted::Answer,
                            );
                        }
                        if !apps.is_empty() {
                            let _ = app.emit("ai-requests-waiting", ());
                        }
                    }
                }
                // A key an AI app asked for: Windows' own key window opens once, in its own
                // thread so this worker (and its heartbeat) keeps going while the person types.
                // Never while another Windows question is open (it would stack): tried again
                // on a later beat.
                if window_open
                    && !key_window_open.load(std::sync::atomic::Ordering::Acquire)
                    && !native_destructive_confirmation::native_question_open()
                {
                    if let Ok(items) = hangar_api::ai_client_surface::ai_key_entry_queue(&state) {
                        if let Some(item) = items
                            .into_iter()
                            .find(|item| !key_windows_opened.contains(&item.request_id))
                        {
                            key_windows_opened.insert(item.request_id);
                            key_window_open.store(true, std::sync::atomic::Ordering::Release);
                            let state = state.clone();
                            let open = key_window_open.clone();
                            let _ = std::thread::Builder::new()
                                .name("code-hangar-ai-key".to_string())
                                .spawn(move || {
                                    let _ = prompt_and_save_key(&state, &item);
                                    open.store(false, std::sync::atomic::Ordering::Release);
                                });
                        }
                    }
                }
            }
        });
}

#[cfg(feature = "mutation")]
fn restore_batch_state() -> restore_batch::RestoreBatchApprovals {
    restore_batch::RestoreBatchApprovals::default()
}

/// The Local edition without file actions has no Restore all.
#[cfg(not(feature = "mutation"))]
struct NoRestoreBatches;

#[cfg(not(feature = "mutation"))]
fn restore_batch_state() -> NoRestoreBatches {
    NoRestoreBatches
}

fn main() {
    // The current folder can be one somebody else filled (a cloned project, a downloaded
    // folder): never load a library from it.
    #[cfg(windows)]
    // SAFETY: an empty, NUL-terminated string, which only takes that folder out of the search.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW([0_u16].as_ptr());
    }
    // First, while this process has one thread: read the restart hand-off and
    // take it out of the environment, so no child process inherits it.
    let restart_after = shell_open::take_restart_after_pid();
    // Before anything is created: when started as administrator, Windows would make
    // Code Hangar's files belong to the Administrators group, and its private storage
    // (which must belong to you) would refuse to open. Best effort; the storage check
    // itself still decides.
    let _ = hangar_fs::own_new_objects_as_current_user();
    // Before any thread can touch the encrypted catalog: no OpenSSL teardown at exit.
    hangar_api::init_crypto();
    let context = tauri::generate_context!();
    #[cfg(windows)]
    if let Err(_error) = windows_app_identity::set_current(&context.config().identifier) {
        eprintln!(
            "Code Hangar couldn't set up its Windows app identity; raw OS details were not logged."
        );
    }
    if let Err(_error) = hangar_fs::enable_cloud_placeholder_visibility() {
        eprintln!("Code Hangar couldn't set up its online-only file protection; raw OS details were not logged.");
    }
    let (initial_shell_paths, shell_open_refusal) = shell_open::paths_from_process_args();
    let background_requested = shell_open::background_start_requested();
    let start_hidden = background_requested && initial_shell_paths.is_empty();
    let activate_existing = shell_open::should_activate_existing_instance(
        background_requested,
        !initial_shell_paths.is_empty(),
    );
    match shell_open::become_primary_or_forward(
        initial_shell_paths.clone(),
        activate_existing,
        restart_after,
    ) {
        Ok(true) => {
            // Say why a location wasn't opened, without holding up start-up.
            if let Some(reason) = shell_open_refusal {
                std::thread::spawn(move || shell_open::show_open_refused(reason));
            }
        }
        Ok(false) => {
            if let Some(reason) = shell_open_refusal {
                shell_open::show_open_refused(reason);
            }
            return;
        }
        Err(error) => {
            eprintln!("Code Hangar couldn't establish its single-instance channel; raw details were not logged.");
            // A quiet sign-in start stays quiet; a launch the person asked for
            // gets a visible reason instead of an app that never appears.
            if !start_hidden {
                shell_open::show_startup_error(&error);
            }
            return;
        }
    }

    let builder = tauri::Builder::<tauri::Wry>::default()
        .manage(native_action_grants::NativeActionGrants::default())
        .manage(EditingSession::default())
        .manage(restore_batch_state())
        .manage(native_path_authority::NativePathAuthorizations::default())
        .plugin(tauri_plugin_dialog::init::<tauri::Wry>())
        .on_window_event(resident::handle_window_event)
        .setup(move |app| {
            let data_dir = app.path().app_data_dir()?;
            // Classify the drive before the first path probe, reject a redirected
            // profile/junction/cloud directory, and hold both this directory and
            // its parent without delete sharing for the process lifetime.
            let data_guard =
                hangar_api::prepare_private_app_storage(&data_dir).map_err(|error| {
                    // Say why before the process ends: without this the app just vanished.
                    shell_open::show_startup_error(&error);
                    std::io::Error::other(error)
                })?;
            let shell_inbox = shell_open::ShellOpenInbox::new(data_guard.path())
                .map_err(std::io::Error::other)?;
            data_guard.verify().map_err(std::io::Error::other)?;
            let db_path = data_guard.path().join("codehangar.sqlite3");
            let state = AppState::open_desktop(db_path).map_err(std::io::Error::other)?;
            #[cfg(feature = "agent_automation")]
            let automation_session = {
                hangar_api::bind_automation_cli_credential_namespace(
                    &state,
                    app.config().identifier.as_str(),
                )
                .map_err(std::io::Error::other)?;
                hangar_api::harden_connected_app_config_permissions()
                    .map_err(std::io::Error::other)?;
                hangar_api::start_desktop_local_automation(&state, &data_guard)
                    .map_err(std::io::Error::other)?
            };
            // Nothing leaves this PC until the person answers the first-use internet question.
            #[cfg(feature = "agent_automation")]
            hangar_api::install_internet_gate(state.clone());
            // Requests from AI apps: carry out the requests AI tools filed, once the person
            // confirms them (docs/ai-apps-reference.md).
            #[cfg(feature = "agent_automation")]
            {
                // The webview keeps its own data here: an AI app may never add it.
                if let Ok(webview_data) = app.path().app_local_data_dir() {
                    state.add_own_data_folder(&webview_data);
                }
                start_ai_request_worker(state.clone(), app.handle().clone());
            }
            let placement_dir = data_guard.path().to_path_buf();
            #[cfg(feature = "agent_automation")]
            app.manage(automation_session);
            app.manage(data_guard);
            app.manage(shell_inbox);
            app.manage(state.clone());
            {
                let app = app.handle().clone();
                hangar_api::set_project_apps_listener(Box::new(move || {
                    let _ = app.emit("project-apps-changed", ());
                }));
            }
            if let Some(window) = app.get_webview_window("main") {
                resident::record_question_owner(&window);
            }
            resident::setup(app, state, start_hidden, placement_dir)?;
            shell_open::initialize_primary(app.handle().clone(), initial_shell_paths.clone());
            Ok(())
        });

    #[cfg(not(feature = "mutation"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        startup_status,
        resident_started_hidden,
        resident_window_visible,
        resident_close_ready,
        resident_close_respond,
        shell_open_take_pending,
        open_local_file_preview,
        open_local_file_preview_full,
        standalone_commands::standalone_open,
        standalone_commands::standalone_list_folder,
        standalone_commands::standalone_resolve_link,
        standalone_commands::standalone_project_suggestion,
        inspect_open_target,
        prepare_open_target,
        start_open_target_scan,
        resolve_open_target,
        open_target_preview,
        shell_integration_status,
        shell_integration_set,
        background_startup_set,
        background_refresh_now,
        shell_default_guide_dismiss,
        shell_open_default_apps,
        recycle_bin_open_properties,
        projects_list,
        projects_list_lite,
        detect_installed_apps,
        wsl_scan_enabled,
        session_view_options_set,
        set_wsl_scan_enabled,
        projects_cached_snapshot,
        cache_discovery_snapshot,
        read_discovery_snapshot,
        save_lost_project_presets,
        read_lost_project_presets,
        save_remembered_folders,
        read_remembered_folders,
        project_get,
        project_context_summary,
        project_nav_tree,
        project_nav_children,
        project_nav_path,
        project_git_status,
        folder_explanation,
        investigate_folder,
        investigation_report,
        discard_investigation,
        node_full_path,
        open_node_external,
        reveal_node_external,
        reveal_project_external,
        reveal_session_external,
        dashboard_summary,
        adapters_list,
        project_context_files,
        file_preview,
        file_reveal,
        quick_open,
        performance_set_mode,
        system_resource_profile,
        process_resource_usage,
        session_preview,
        session_change_set,
        project_session_change_set,
        project_git_change_set,
        project_review_checkpoint,
        project_review_checkpoints,
        mark_project_reviewed,
        project_review_ledger,
        project_recap,
        project_review_receipt_export,
        watcher_status,
        recent_file_changes,
        search_documents,
        search_code,
        search_code_cancel,
        deep_search_start,
        deep_search_status,
        deep_search_cancel,
        deep_search_reveal,
        resolve_local_link,
        node_relationships,
        project_graph_map,
        graph_orphans,
        orphan_asset_candidates,
        orphan_asset_search_prepare,
        orphan_asset_search_cancel,
        node_orphan_status,
        lost_project_candidates,
        duplicate_candidates,
        confirm_duplicate_group,
        confirm_duplicate_group_start,
        confirm_duplicate_group_status,
        confirm_duplicate_group_cancel,
        project_recoverable_summary,
        node_recoverable_summary,
        operation_plan_build,
        operation_plan_start,
        operation_plan_status,
        decision_assessment,
        decision_provider_key_set,
        decision_provider_key_clear,
        decision_provider_key_status,
        decision_provider_get,
        decision_provider_set,
        decision_provider_preview,
        decision_provider_send,
        decision_provider_cancel,
        decision_start,
        decision_status,
        decision_cancel,
        model_pack_list,
        model_pack_import,
        model_pack_activate,
        operation_plan_cancel,
        risk_report_build,
        risk_report_build_for_target,
        risk_report_export,
        diagnostics_export,
        recent_items_list,
        pinned_items_list,
        pin_item,
        unpin_item,
        comments_for_node,
        comments_count_for_node,
        comment_add,
        comment_edit,
        comment_delete,
        comment_write_enabled,
        project_discovery_report,
        project_discovery_deep_scan,
        project_discovery_step,
        project_discovery_cancel,
        project_discovery_forget_found,
        roots_list,
        roots_add,
        projects_location_check,
        project_location_check,
        project_locate_suggestions,
        explorer_drives,
        explorer_list,
        explorer_measure_auto,
        explorer_measure_drive,
        explorer_measure_folder,
        explorer_measure_status,
        explorer_measure_stop,
        explorer_reveal,
        roots_set_enabled,
        roots_unregister,
        projects_unregister,
        project_removal_summary,
        kept_notes_waiting,
        kept_note_delete,
        kept_notes_delete_folder,
        reset_all_projects,
        start_over_status,
        cancel_start_over,
        compact_database,
        data_file_shrink_pending,
        data_file_shrink_suggestion,
        data_file_shrink_suggestion_dismiss,
        data_file_shrink_withdraw,
        restart_app,
        scan_start,
        scan_resume_subtree,
        scan_cancel,
        scan_status,
        zones_list,
        security_status
    ]);

    #[cfg(all(feature = "mutation", not(feature = "agent_automation")))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        startup_status,
        resident_started_hidden,
        resident_window_visible,
        resident_close_ready,
        resident_close_respond,
        shell_open_take_pending,
        open_local_file_preview,
        open_local_file_preview_full,
        standalone_commands::standalone_open,
        standalone_commands::standalone_list_folder,
        standalone_commands::standalone_resolve_link,
        standalone_commands::standalone_project_suggestion,
        inspect_open_target,
        prepare_open_target,
        start_open_target_scan,
        resolve_open_target,
        open_target_preview,
        shell_integration_status,
        shell_integration_set,
        background_startup_set,
        background_refresh_now,
        shell_default_guide_dismiss,
        shell_open_default_apps,
        recycle_bin_open_properties,
        projects_list,
        projects_list_lite,
        detect_installed_apps,
        wsl_scan_enabled,
        session_view_options_set,
        set_wsl_scan_enabled,
        projects_cached_snapshot,
        cache_discovery_snapshot,
        read_discovery_snapshot,
        save_lost_project_presets,
        read_lost_project_presets,
        save_remembered_folders,
        read_remembered_folders,
        project_get,
        project_context_summary,
        project_nav_tree,
        project_nav_children,
        project_nav_path,
        project_git_status,
        folder_explanation,
        investigate_folder,
        investigation_report,
        discard_investigation,
        node_full_path,
        open_node_external,
        reveal_node_external,
        reveal_project_external,
        reveal_session_external,
        dashboard_summary,
        adapters_list,
        project_context_files,
        file_preview,
        file_reveal,
        quick_open,
        performance_set_mode,
        system_resource_profile,
        process_resource_usage,
        session_preview,
        session_change_set,
        project_session_change_set,
        project_git_change_set,
        project_review_checkpoint,
        project_review_checkpoints,
        mark_project_reviewed,
        project_review_ledger,
        project_recap,
        project_review_receipt_export,
        watcher_status,
        recent_file_changes,
        search_documents,
        search_code,
        search_code_cancel,
        deep_search_start,
        deep_search_status,
        deep_search_cancel,
        deep_search_reveal,
        resolve_local_link,
        node_relationships,
        project_graph_map,
        graph_orphans,
        orphan_asset_candidates,
        orphan_asset_search_prepare,
        orphan_asset_search_cancel,
        node_orphan_status,
        lost_project_candidates,
        duplicate_candidates,
        confirm_duplicate_group,
        confirm_duplicate_group_start,
        confirm_duplicate_group_status,
        confirm_duplicate_group_cancel,
        project_recoverable_summary,
        node_recoverable_summary,
        operation_plan_build,
        operation_plan_start,
        operation_plan_status,
        decision_assessment,
        decision_provider_key_set,
        decision_provider_key_clear,
        decision_provider_key_status,
        decision_provider_get,
        decision_provider_set,
        decision_provider_preview,
        decision_provider_send,
        decision_provider_cancel,
        decision_start,
        decision_status,
        decision_cancel,
        model_pack_list,
        model_pack_import,
        model_pack_activate,
        operation_plan_cancel,
        risk_report_build,
        risk_report_build_for_target,
        risk_report_export,
        diagnostics_export,
        recent_items_list,
        pinned_items_list,
        pin_item,
        unpin_item,
        comments_for_node,
        comments_count_for_node,
        comment_add,
        comment_edit,
        comment_delete,
        comment_write_enabled,
        project_discovery_report,
        project_discovery_deep_scan,
        project_discovery_step,
        project_discovery_cancel,
        project_discovery_forget_found,
        roots_list,
        roots_add,
        projects_location_check,
        project_location_check,
        project_locate_suggestions,
        explorer_drives,
        explorer_list,
        explorer_measure_auto,
        explorer_measure_drive,
        explorer_measure_folder,
        explorer_measure_status,
        explorer_measure_stop,
        explorer_reveal,
        project_follow_move,
        project_relocate_to,
        roots_set_enabled,
        roots_unregister,
        projects_unregister,
        project_removal_summary,
        kept_notes_waiting,
        kept_note_delete,
        kept_notes_delete_folder,
        reset_all_projects,
        start_over_status,
        cancel_start_over,
        compact_database,
        data_file_shrink_pending,
        data_file_shrink_suggestion,
        data_file_shrink_suggestion_dismiss,
        data_file_shrink_withdraw,
        restart_app,
        scan_start,
        scan_resume_subtree,
        scan_cancel,
        scan_status,
        zones_list,
        security_status,
        mutation_mode_status,
        mutation_final_remove_enabled,
        mutation_set_final_remove_enabled,
        recovery_pending,
        recovery_resolve,
        mutation_token_issue,
        mutation_backup_start,
        mutation_move_start,
        mutation_progress_status,
        mutation_cancel_current,
        remove_project_from_apps,
        app_removals_list,
        app_removal_restore,
        mutation_preview_protected,
        mutation_recovery_folder_check,
        mutation_delete_check,
        mutation_delete_confirm,
        mutation_delete_start,
        mutation_backup_folder_check,
        mutation_backup_folder_reveal,
        mutation_recycle_bin_open,
        mutation_recycle_status,
        mutation_delete_backup_check,
        mutation_delete_backup_start,
        mutation_delete_backup_forget,
        mutation_restore_folder_check,
        mutation_restore_start,
        mutation_restore_batch_approve,
        mutation_restore_to_folder_start,
        mutation_restorable_entries,
        mutation_final_remove_start,
        mutation_final_remove_preview,
        mutation_final_remove_confirm,
        mutation_final_remove_batch_start,
        mutation_final_remove_batch_status,
        mutation_final_remove_batch_stop,
        mutation_recovery_dashboard,
        mutation_activity_log,
        mutation_lock_inspect_path,
        file_edit_preview,
        editing_session_start,
        editing_session_end,
        write_file_content,
        standalone_commands::standalone_review,
        standalone_commands::standalone_save,
        standalone_commands::standalone_versions,
        standalone_commands::standalone_version_compare,
        standalone_commands::standalone_version_restore,
        standalone_commands::standalone_version_delete,
        standalone_commands::standalone_interrupted_keep,
        standalone_commands::standalone_versions_summary,
        standalone_commands::standalone_versions_erase_all,
        standalone_commands::standalone_old_copies,
        standalone_commands::standalone_old_copy_compare,
        standalone_commands::standalone_old_copy_restore,
        standalone_commands::standalone_old_copies_folder_open,
        standalone_commands::standalone_viewer_settings,
        standalone_commands::standalone_set_keep_old_copy_next_to_file,
        standalone_commands::standalone_draft_save,
        standalone_commands::standalone_draft_read,
        standalone_commands::standalone_draft_discard,
        standalone_commands::standalone_draft_continue_older,
        standalone_commands::standalone_draft_delete_older,
        edit_snapshots_for_node,
        edit_snapshot_restore,
        edit_snapshot_compare,
        edit_snapshots_unlinked,
        edit_snapshot_delete_unlinked,
        project_versions_summary,
        project_versions_delete,
        editable_values,
        preview_value_edit,
        apply_value_edit,
        static_correction_check,
        project_checks_detect,
        project_check_approve,
        project_check_revoke,
        project_check_run,
        cli_shortcut_state,
        cli_ask_when_tool_updates,
        set_cli_ask_when_tool_updates,
        cli_tool_add,
        cli_tool_remove,
        open_project_cli
    ]);

    #[cfg(feature = "agent_automation")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        startup_status,
        resident_started_hidden,
        resident_window_visible,
        resident_close_ready,
        resident_close_respond,
        shell_open_take_pending,
        open_local_file_preview,
        open_local_file_preview_full,
        standalone_commands::standalone_open,
        standalone_commands::standalone_list_folder,
        standalone_commands::standalone_resolve_link,
        standalone_commands::standalone_project_suggestion,
        inspect_open_target,
        prepare_open_target,
        start_open_target_scan,
        resolve_open_target,
        open_target_preview,
        shell_integration_status,
        shell_integration_set,
        background_startup_set,
        background_refresh_now,
        shell_default_guide_dismiss,
        shell_open_default_apps,
        recycle_bin_open_properties,
        projects_list,
        projects_list_lite,
        detect_installed_apps,
        wsl_scan_enabled,
        session_view_options_set,
        set_wsl_scan_enabled,
        projects_cached_snapshot,
        cache_discovery_snapshot,
        read_discovery_snapshot,
        save_lost_project_presets,
        read_lost_project_presets,
        save_remembered_folders,
        read_remembered_folders,
        project_get,
        project_context_summary,
        project_nav_tree,
        project_nav_children,
        project_nav_path,
        project_git_status,
        folder_explanation,
        investigate_folder,
        investigation_report,
        discard_investigation,
        node_full_path,
        open_node_external,
        reveal_node_external,
        reveal_project_external,
        reveal_session_external,
        dashboard_summary,
        adapters_list,
        project_context_files,
        file_preview,
        file_reveal,
        quick_open,
        performance_set_mode,
        system_resource_profile,
        process_resource_usage,
        session_preview,
        session_change_set,
        project_session_change_set,
        project_git_change_set,
        project_review_checkpoint,
        project_review_checkpoints,
        mark_project_reviewed,
        project_review_ledger,
        project_recap,
        project_review_receipt_export,
        watcher_status,
        recent_file_changes,
        search_documents,
        search_code,
        search_code_cancel,
        deep_search_start,
        deep_search_status,
        deep_search_cancel,
        deep_search_reveal,
        resolve_local_link,
        node_relationships,
        project_graph_map,
        graph_orphans,
        orphan_asset_candidates,
        orphan_asset_search_prepare,
        orphan_asset_search_cancel,
        node_orphan_status,
        lost_project_candidates,
        duplicate_candidates,
        confirm_duplicate_group,
        confirm_duplicate_group_start,
        confirm_duplicate_group_status,
        confirm_duplicate_group_cancel,
        project_recoverable_summary,
        node_recoverable_summary,
        operation_plan_build,
        operation_plan_start,
        operation_plan_status,
        decision_assessment,
        decision_provider_key_set,
        decision_provider_key_clear,
        decision_provider_key_status,
        decision_provider_get,
        decision_provider_set,
        decision_provider_preview,
        decision_provider_send,
        decision_provider_cancel,
        decision_start,
        decision_status,
        decision_cancel,
        model_pack_list,
        model_pack_import,
        model_pack_activate,
        operation_plan_cancel,
        risk_report_build,
        risk_report_build_for_target,
        risk_report_export,
        diagnostics_export,
        recent_items_list,
        pinned_items_list,
        pin_item,
        unpin_item,
        comments_for_node,
        comments_count_for_node,
        comment_add,
        comment_edit,
        comment_delete,
        comment_write_enabled,
        set_comment_write_enabled,
        project_discovery_report,
        project_discovery_deep_scan,
        project_discovery_step,
        project_discovery_cancel,
        project_discovery_forget_found,
        roots_list,
        roots_add,
        projects_location_check,
        project_location_check,
        project_locate_suggestions,
        explorer_drives,
        explorer_list,
        explorer_measure_auto,
        explorer_measure_drive,
        explorer_measure_folder,
        explorer_measure_status,
        explorer_measure_stop,
        explorer_reveal,
        project_follow_move,
        project_relocate_to,
        roots_set_enabled,
        roots_unregister,
        projects_unregister,
        project_removal_summary,
        kept_notes_waiting,
        kept_note_delete,
        kept_notes_delete_folder,
        reset_all_projects,
        start_over_status,
        cancel_start_over,
        compact_database,
        data_file_shrink_pending,
        data_file_shrink_suggestion,
        data_file_shrink_suggestion_dismiss,
        data_file_shrink_withdraw,
        restart_app,
        scan_start,
        scan_resume_subtree,
        scan_cancel,
        scan_status,
        zones_list,
        security_status,
        mutation_mode_status,
        mutation_final_remove_enabled,
        mutation_set_final_remove_enabled,
        recovery_pending,
        recovery_resolve,
        mutation_token_issue,
        mutation_backup_start,
        mutation_move_start,
        mutation_progress_status,
        mutation_cancel_current,
        remove_project_from_apps,
        app_removals_list,
        app_removal_restore,
        mutation_preview_protected,
        mutation_recovery_folder_check,
        mutation_delete_check,
        mutation_delete_confirm,
        mutation_delete_start,
        mutation_backup_folder_check,
        mutation_backup_folder_reveal,
        mutation_recycle_bin_open,
        mutation_recycle_status,
        mutation_delete_backup_check,
        mutation_delete_backup_start,
        mutation_delete_backup_forget,
        mutation_restore_folder_check,
        mutation_restore_start,
        mutation_restore_batch_approve,
        mutation_restore_to_folder_start,
        mutation_restorable_entries,
        mutation_final_remove_start,
        mutation_final_remove_preview,
        mutation_final_remove_confirm,
        mutation_final_remove_batch_start,
        mutation_final_remove_batch_status,
        mutation_final_remove_batch_stop,
        mutation_recovery_dashboard,
        mutation_activity_log,
        mutation_lock_inspect_path,
        file_edit_preview,
        editing_session_start,
        editing_session_end,
        write_file_content,
        standalone_commands::standalone_review,
        standalone_commands::standalone_save,
        standalone_commands::standalone_versions,
        standalone_commands::standalone_version_compare,
        standalone_commands::standalone_version_restore,
        standalone_commands::standalone_version_delete,
        standalone_commands::standalone_interrupted_keep,
        standalone_commands::standalone_versions_summary,
        standalone_commands::standalone_versions_erase_all,
        standalone_commands::standalone_old_copies,
        standalone_commands::standalone_old_copy_compare,
        standalone_commands::standalone_old_copy_restore,
        standalone_commands::standalone_old_copies_folder_open,
        standalone_commands::standalone_viewer_settings,
        standalone_commands::standalone_set_keep_old_copy_next_to_file,
        standalone_commands::standalone_draft_save,
        standalone_commands::standalone_draft_read,
        standalone_commands::standalone_draft_discard,
        standalone_commands::standalone_draft_continue_older,
        standalone_commands::standalone_draft_delete_older,
        edit_snapshots_for_node,
        edit_snapshot_restore,
        edit_snapshot_compare,
        edit_snapshots_unlinked,
        edit_snapshot_delete_unlinked,
        project_versions_summary,
        project_versions_delete,
        editable_values,
        preview_value_edit,
        apply_value_edit,
        static_correction_check,
        project_checks_detect,
        project_check_approve,
        project_check_revoke,
        project_check_run,
        cli_shortcut_state,
        cli_ask_when_tool_updates,
        set_cli_ask_when_tool_updates,
        cli_tool_add,
        cli_tool_remove,
        open_project_cli,
        automation_status,
        automation_register,
        automation_cli_pair,
        automation_agents,
        automation_revoke,
        automation_forget_revoked,
        automation_grant_read,
        automation_activity,
        automation_activity_for_app,
        ai_app_actions_running,
        ai_app_action_stop,
        ai_app_show_take,
        ai_hidden_notices_enabled,
        set_ai_hidden_notices_enabled,
        mcp_appconfig_status,
        mcp_appconfig_register,
        mcp_appconfig_remove,
        agent_requests_pending,
        agent_request_resolve,
        mcp_full_control_enabled,
        set_mcp_full_control_enabled,
        ai_request_settings,
        set_ai_request_folder,
        set_ai_move_delete_in_list,
        ai_private_grants,
        ai_private_grant_stop,
        ai_key_entry_queue,
        ai_key_entry_prompt,
        ai_purge_queue,
        ai_purge_settle,
        ai_purge_delete_backups,
        ai_purge_without_asking,
        set_ai_purge_without_asking,
        mcp_read_only_mode,
        set_mcp_read_only_mode,
        ai_explain_preview,
        ai_explain_file,
        ai_explain_text,
        ai_review_file,
        ai_review_text,
        ai_send_disclosure,
        ai_read_stream,
        ai_walkthrough_preview,
        ai_walkthrough_file,
        ai_follow_up_preview,
        ai_follow_up,
        ai_glossary_state,
        set_ai_glossary_enabled,
        ai_glossary_record,
        ai_annotations_for_node,
        ai_annotation_add,
        ai_annotation_delete,
        ai_change_set_preview,
        ai_narrate_session_changes,
        ai_explain_change,
        ai_review_change_set,
        ai_rewrite_text,
        apply_ai_suggestion,
        ai_edit_sessions_for_node,
        undo_ai_edit_session,
        ai_summarize_project,
        ai_summarize_project_preview,
        ai_summarize_project_disclosure,
        ai_key_set,
        ai_key_status,
        ai_key_clear,
        ai_key_use_for_online,
        ai_general_options_get,
        ai_general_option_use,
        ai_provider_get,
        ai_provider_set,
        internet_use_allowed,
        internet_use_revoke,
        ai_provider_test,
        ai_codex_cancel,
        ai_provider_models,
        ai_local_discover,
        ai_usage_status,
        ai_usage_set_soft_cap,
        ai_usage_reset,
        key_commands::key_import_found,
        key_commands::key_import_accept,
        key_commands::key_import_discard
    ]);

    let app = builder
        .build(context)
        .expect("error while building Code Hangar");
    app.run(|app_handle, event| match event {
        tauri::RunEvent::ExitRequested { api, .. } => {
            let control = app_handle.state::<resident::ResidentControl>();
            if !control.is_quitting() {
                // The resident `--background` path intentionally owns no WebView
                // until first use. Closing/destroying the last window must not
                // terminate the native tray service.
                api.prevent_exit();
            }
        }
        tauri::RunEvent::Exit => {
            // Before the process exits, stop the threads the state left running (a
            // scan is cancelled as if Stop was pressed) and wait for them, bounded, so
            // none still uses the encrypted database while the process tears down.
            if let Some(state) = app_handle.try_state::<AppState>() {
                // AI apps' acts are refused at once from here on: no "still open" signal
                // outlives this process.
                #[cfg(feature = "agent_automation")]
                let _ = hangar_api::ai_client_surface::desktop_heartbeat_window_closed(
                    state.inner(),
                    true,
                );
                state.shutdown_background_work(BACKGROUND_SHUTDOWN_WAIT);
            }
        }
        _ => {}
    });
}

/// The longest Code Hangar waits, when it exits, for the threads it left running.
const BACKGROUND_SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(test)]
mod restart_order_tests {
    #[test]
    fn restart_stops_background_work_before_starting_the_new_instance() {
        // The new instance starts over as soon as this one is gone; nothing of this
        // process may still be running against the data file when it is spawned.
        let source = include_str!("main.rs");
        let start = source
            .find("async fn restart_app(")
            .expect("restart_app is defined");
        let body = &source[start..];
        let end = body.find("\n}\n").expect("restart_app ends");
        let body = &body[..end];
        let shutdown = body
            .find("shutdown_background_work(")
            .expect("restart_app stops background work");
        let spawn = body
            .find(".spawn()")
            .expect("restart_app spawns the new instance");
        let exit = body
            .find("std::process::exit(0)")
            .expect("restart_app exits");
        assert!(
            shutdown < spawn,
            "background work must stop before the new instance is spawned"
        );
        assert!(spawn < exit);
        assert!(body.contains("shell_open::RESTART_AFTER_PID_ENV"));
    }

    #[test]
    fn the_restart_hand_off_is_taken_before_any_thread_starts() {
        // remove_var is only sound while one thread exists: it is the first thing main does.
        let source = include_str!("main.rs");
        let start = source.find("\nfn main() {").expect("main is defined");
        let body = &source[start..];
        let take = body
            .find("shell_open::take_restart_after_pid()")
            .expect("main takes the restart hand-off");
        let crypto = body
            .find("hangar_api::init_crypto()")
            .expect("main initialises crypto");
        assert!(take < crypto);
        assert!(!source.contains(&format!("var_os({}", "shell_open::RESTART_AFTER_PID_ENV")));
    }

    #[test]
    fn authorize_restart_handles_shrink_and_blocks_confused_deputy_start_over() {
        use std::cell::Cell;
        let grants = super::native_action_grants::NativeActionGrants::default();
        let no_start_over = hangar_api::StartOverStatus {
            waiting: false,
            keep_recovery: None,
        };
        let waiting_start_over = hangar_api::StartOverStatus {
            waiting: true,
            keep_recovery: Some(true),
        };

        // 1) Neither Start over nor Shrink waiting -> refused without asking Windows.
        let err = super::authorize_restart_with(
            &grants,
            || Ok((no_start_over.clone(), false)),
            |_| panic!("must not ask start over"),
            || panic!("must not ask shrink"),
        )
        .unwrap_err();
        assert!(
            err.contains("no confirmed Start over or data-file shrink waiting"),
            "{err}"
        );

        // 2) Shrink waiting -> asks shrink confirmation and succeeds.
        let reason = super::authorize_restart_with(
            &grants,
            || Ok((no_start_over.clone(), true)),
            |_| panic!("must not ask start over"),
            || Ok(true),
        )
        .unwrap();
        assert_eq!(reason, "shrinking its data file");

        // 3) Confused-deputy guard: Start over becomes waiting during Shrink confirmation -> refused.
        let calls = Cell::new(0usize);
        let err = super::authorize_restart_with(
            &grants,
            || {
                let n = calls.get();
                calls.set(n + 1);
                if n == 0 {
                    Ok((no_start_over.clone(), true))
                } else {
                    Ok((waiting_start_over.clone(), true))
                }
            },
            |_| panic!("must not ask start over"),
            || Ok(true),
        )
        .unwrap_err();
        assert!(!err.is_empty());

        // 4) Shrink withdrawn during Shrink confirmation -> refused.
        let calls = Cell::new(0usize);
        let err = super::authorize_restart_with(
            &grants,
            || {
                let n = calls.get();
                calls.set(n + 1);
                Ok((no_start_over.clone(), n == 0))
            },
            |_| panic!("must not ask start over"),
            || Ok(true),
        )
        .unwrap_err();
        assert!(!err.is_empty());

        // 5) Start over takes precedence over Shrink when both are waiting.
        let reason = super::authorize_restart_with(
            &grants,
            || Ok((waiting_start_over.clone(), true)),
            |keep| {
                assert_eq!(keep, Some(true));
                Ok(true)
            },
            || panic!("start over must take precedence over shrink"),
        )
        .unwrap();
        assert_eq!(reason, "starting over");
    }
}

#[cfg(test)]
mod native_window_tests {
    /// A conversation can be shown whole whatever the size of the file it is in: one database
    /// can hold every conversation of an app. The person's yes is about what was there when
    /// Windows asked: the text is read before the question, and nothing is read after it.
    #[test]
    fn showing_a_conversation_never_reads_its_whole_file_before_asking() {
        let source = include_str!("main.rs");
        let body = source
            .split("\nasync fn session_preview(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("session_preview is defined");
        assert!(!body.contains("blake3"), "{body}");
        let (asked, answered) = body
            .split_once("confirm_session_content_reveal(")
            .expect("session_preview asks the person");
        let (_, read) = asked
            .split_once("let preview = hangar_api::session_preview_window(path, reveal, max_bytes, load_full)?;")
            .expect("what is shown is read before the question");
        assert!(read.contains("guard.verify()?;"), "{body}");
        assert!(!answered.contains("session_preview_window("), "{body}");
        assert!(answered.contains("Ok(preview)"), "{body}");
    }

    /// Every Windows question and window of the desktop opens through
    /// `hangar_api::native_question` (owner + test refusal) or `key_prompt` (which uses its
    /// owner and refusal); a new direct call would skip both.
    #[test]
    fn every_desktop_windows_question_goes_through_the_one_helper() {
        let files: [(&str, &str); 7] = [
            ("main.rs", include_str!("main.rs")),
            ("shell_open.rs", include_str!("shell_open.rs")),
            (
                "standalone_commands.rs",
                include_str!("standalone_commands.rs"),
            ),
            (
                "native_destructive_confirmation.rs",
                include_str!("native_destructive_confirmation.rs"),
            ),
            ("resident.rs", include_str!("resident.rs")),
            ("windows_shell.rs", include_str!("windows_shell.rs")),
            ("key_commands.rs", include_str!("key_commands.rs")),
        ];
        for (name, text) in files {
            for needle in [
                concat!("Message", "BoxW("),
                concat!("CredUI", "Prompt"),
                concat!("Task", "Dialog"),
            ] {
                assert!(!text.contains(needle), "{name} calls {needle} directly");
            }
        }
        let key = include_str!("key_prompt.rs");
        assert!(key.contains("native_question::questions_forbidden()"));
        // The credentials window is modal, so its owner is made on its own thread.
        assert!(key.contains("hangar_api::native_question::question_owner()"));
        assert!(key.contains("hwndParent: owner.window()"));
    }

    /// A Windows window opened for the main window from a worker thread never
    /// lets Windows show its own error box (it would be owned across threads, the
    /// credentials-window pattern): every ShellExecute call asks for no UI and Code Hangar
    /// says what failed.
    #[test]
    fn shell_windows_opened_for_the_main_window_show_no_windows_error_box() {
        let shell = include_str!("windows_shell.rs");
        let production = shell.split("#[cfg(test)]").next().unwrap();
        assert!(!production.contains(concat!("ShellExecute", "W(")));
        let calls = production
            .matches(concat!("ShellExecute", "ExW(&mut info)"))
            .count();
        assert_eq!(calls, 2);
        assert_eq!(
            production
                .matches("info.fMask = SEE_MASK_FLAG_NO_UI;")
                .count()
                + production
                    .matches("info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;")
                    .count(),
            calls
        );
    }

    /// No command that runs on the window's own thread (a Tauri command that
    /// isn't `async`) can raise a Windows question: one would hold the window while
    /// it waits, and a second click could wait on the first forever.
    #[test]
    fn no_command_on_the_window_thread_asks_a_windows_question() {
        let source = include_str!("main.rs");
        let mut offenders = Vec::new();
        let mut rest = source;
        while let Some(at) = rest.find(concat!("#[tauri::", "command]")) {
            let after = &rest[at..];
            let signature = after.find("fn ").map(|fn_at| &after[..fn_at]).unwrap_or("");
            let body_end = after
                .find(
                    "
}
",
                )
                .unwrap_or(after.len());
            let body = &after[..body_end];
            let is_async = signature.contains("async ");
            if !is_async
                && [
                    "confirm_",
                    "windows_yes_no",
                    "run_after_yes",
                    "prompt_and_save_key",
                    "prompt_key(",
                ]
                .iter()
                .any(|needle| body.contains(needle))
            {
                offenders.push(body.lines().take(3).collect::<Vec<_>>().join(" "));
            }
            rest = &after[body_end.min(after.len())..];
        }
        // `confirm_duplicate_group_*` are a background job's names, not questions.
        offenders.retain(|head| !head.contains("confirm_duplicate_group"));
        assert!(offenders.is_empty(), "{offenders:#?}");
        assert!(source.contains(
            ".try_lock()
            .map_err(|_| WSL_SCAN_CHANGE_BUSY.to_string())?;"
        ));
        // The Recovery list may wait on another process's lock: never on this thread.
        assert!(source.contains("async fn app_removals_list("));
        // The app probe reads the disk and the registry at start.
        assert!(source.contains("async fn detect_installed_apps("));
        // These two ask through a helper (`*_change` calls `run_after_yes`), which the
        // body scan above can't see.
        assert!(source.contains("async fn shell_integration_set("));
        assert!(source.contains("async fn background_startup_set("));
    }

    /// Windows' credentials window refuses in a test run before anything is drawn.
    #[cfg(all(windows, feature = "agent_automation"))]
    #[test]
    fn a_test_never_opens_the_key_window() {
        let refused = crate::key_prompt::prompt_key("Code Hangar: test", "Never shown.")
            .expect_err("refused");
        assert!(refused.contains("A test reached a real Windows question"));
    }

    /// The key window never stacks on another Windows question: with the shared slot
    /// taken, it refuses without opening.
    #[cfg(feature = "agent_automation")]
    #[test]
    fn the_key_window_waits_for_another_windows_question() {
        let state = crate::AppState::memory().unwrap();
        let item = hangar_api::ai_client_surface::AiKeyEntryItem {
            request_id: 1,
            app_name: "Test app".to_string(),
            entry: "jev".to_string(),
            host: None,
            address: None,
        };
        // Another test may hold the shared slot for a moment.
        let held = (0..200)
            .find_map(|_| {
                hangar_core::NativeQuestionSlot::acquire().ok().or_else(|| {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    None
                })
            })
            .expect("slot free");
        let refused = crate::prompt_and_save_key_with(&state, &item, |_, _| {
            panic!("the key window must not open while another question is up")
        })
        .unwrap_err();
        assert!(refused.contains("Another Windows question is open"));
        drop(held);
        // Free again: the window opens (here, one the person closes).
        let closed = (0..200)
            .find_map(
                |_| match crate::prompt_and_save_key_with(&state, &item, |_, _| Ok(None)) {
                    Err(busy) if busy.contains("Another Windows question") => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        None
                    }
                    other => Some(other),
                },
            )
            .expect("the slot frees");
        assert_eq!(closed, Ok(None));
    }
}

#[cfg(all(test, feature = "mutation"))]
mod editing_session_tests {
    use super::*;

    #[test]
    fn only_the_persons_own_saves_in_the_unlocked_project_skip_the_question() {
        let state = AppState::memory().unwrap();
        let session = EditingSession::default();
        // Editing off: every save asks Windows.
        assert!(!editing_session_covers(&state, &session, 7, "manual"));
        session.set(Some(1));
        // An AI app's change, or an AI suggestion, still asks even while editing is on.
        for origin in ["ai_app", "ai_suggestion", "ai_session", "other"] {
            assert!(
                !editing_session_covers(&state, &session, 7, origin),
                "{origin}"
            );
        }
        // The person's own save of a file in the unlocked project: covered (the example
        // catalog's file 7 is in project 1).
        assert!(editing_session_covers(&state, &session, 7, "manual"));
        assert!(editing_session_covers(&state, &session, 7, "value"));
        // A file that isn't in the unlocked project, or another project unlocked: asks.
        assert!(!editing_session_covers(&state, &session, 987_654, "manual"));
        session.set(Some(987_654));
        assert!(!editing_session_covers(&state, &session, 7, "manual"));
        session.set(None);
        assert_eq!(session.project(), None);
    }

    #[test]
    fn the_editing_question_names_the_project_and_what_it_covers() {
        let message = native_destructive_confirmation::editing_session_message(
            "demo-project",
            r"C:\walk\demo-project",
        );
        assert!(message.contains("Project: demo-project"), "{message}");
        assert!(message.contains("without asking again"), "{message}");
        assert!(message.contains("Changes AI apps ask for still wait for your own approval"));
        // Both save commands use the editing Yes only when it covers the save.
        let source = include_str!("main.rs");
        assert_eq!(
            source
                .matches(concat!("let token = if ", "covered {"))
                .count(),
            2
        );
    }
}
