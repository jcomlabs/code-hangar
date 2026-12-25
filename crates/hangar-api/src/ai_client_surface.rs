//! AI tools as clients of Code Hangar (docs/ai-apps-reference.md): every action the
//! window can call, with the rule an AI tool follows for it. The table is closed: an
//! action that isn't here can't be called by an AI tool, and the desktop's test fails
//! when a new window command is added without being classified here.

/// What an AI tool may do with one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiRule {
    /// Reversible: the AI tool may call it like the person does.
    Free,
    /// Runs a program: Windows asks. A project check asks every time; a command-line tool the
    /// first time for each tool and project, and again when the program changes.
    Run,
    /// Shows what's inside a private file: asked like the person's own reveal.
    Private,
    /// Irreversible (moves without a copy, deletes, deleting Code Hangar's own data):
    /// the person authorises it in the app.
    Authorise,
    /// The AI tool's own permissions, and answering requests: only the person.
    Never,
    /// Window plumbing with no meaning for an AI tool.
    WindowOnly,
}

/// Every desktop command of the AI Connector build, sorted by name.
pub const AI_CLIENT_SURFACE: &[(&str, AiRule)] = &[
    ("adapters_list", AiRule::Free),
    ("agent_request_resolve", AiRule::Never),
    ("agent_requests_pending", AiRule::Free),
    ("ai_annotation_add", AiRule::Free),
    ("ai_annotation_delete", AiRule::Authorise),
    ("ai_annotations_for_node", AiRule::Free),
    // The person's running-tasks list and Stop for AI apps' actions, and the window's
    // pick-up of what an app showed: theirs alone.
    ("ai_app_action_stop", AiRule::Never),
    ("ai_app_actions_running", AiRule::WindowOnly),
    ("ai_app_show_take", AiRule::WindowOnly),
    ("ai_change_set_preview", AiRule::Free),
    ("ai_codex_cancel", AiRule::Free),
    ("ai_edit_sessions_for_node", AiRule::Free),
    ("ai_explain_change", AiRule::Free),
    ("ai_explain_file", AiRule::Free),
    ("ai_explain_preview", AiRule::Free),
    ("ai_explain_text", AiRule::Free),
    ("ai_follow_up", AiRule::Free),
    ("ai_follow_up_preview", AiRule::Free),
    // Which AI Code Hangar uses, and where it sends what the person asks about, is always
    // the person's choice: an app could otherwise point it at a
    // listener of its own and receive files of projects it was never given.
    ("ai_general_option_use", AiRule::Never),
    ("ai_general_options_get", AiRule::Free),
    ("ai_glossary_record", AiRule::Free),
    ("ai_glossary_state", AiRule::Free),
    // The person's notices about AI apps' acts while Code Hangar is hidden: an app can't
    // silence them, nor learn whether it is being watched.
    ("ai_hidden_notices_enabled", AiRule::Never),
    // Keys never pass through an AI app: it asks the person to enter one instead
    // (request_key_entry).
    ("ai_key_clear", AiRule::Never),
    ("ai_key_entry_prompt", AiRule::Never),
    ("ai_key_entry_queue", AiRule::Never),
    ("ai_key_set", AiRule::Never),
    ("ai_key_status", AiRule::Free),
    // Sends the saved key to another address: the person's alone.
    ("ai_key_use_for_online", AiRule::Never),
    ("ai_local_discover", AiRule::Free),
    ("ai_narrate_session_changes", AiRule::Free),
    ("ai_private_grant_stop", AiRule::Never),
    ("ai_private_grants", AiRule::Never),
    ("ai_provider_get", AiRule::Free),
    ("ai_provider_models", AiRule::Free),
    // The send destination: the person's alone (see ai_general_option_use).
    ("ai_provider_set", AiRule::Never),
    // Sends to an address the app picks, with the key saved for it, without the person's
    // question: the person's alone.
    ("ai_provider_test", AiRule::Never),
    ("ai_purge_delete_backups", AiRule::Never),
    ("ai_purge_queue", AiRule::Never),
    ("ai_purge_settle", AiRule::Never),
    ("ai_purge_without_asking", AiRule::Never),
    ("ai_read_stream", AiRule::WindowOnly),
    ("ai_request_settings", AiRule::Free),
    ("ai_review_change_set", AiRule::Free),
    ("ai_review_file", AiRule::Free),
    ("ai_review_text", AiRule::Free),
    ("ai_rewrite_text", AiRule::Free),
    ("ai_send_disclosure", AiRule::WindowOnly),
    ("ai_summarize_project", AiRule::Free),
    ("ai_summarize_project_disclosure", AiRule::WindowOnly),
    ("ai_summarize_project_preview", AiRule::Free),
    // Resetting the spend counter is the person's alone.
    ("ai_usage_reset", AiRule::Never),
    ("ai_usage_set_soft_cap", AiRule::Free),
    ("ai_usage_status", AiRule::Free),
    ("ai_walkthrough_file", AiRule::Free),
    ("ai_walkthrough_preview", AiRule::Free),
    ("app_removal_restore", AiRule::Free),
    ("app_removals_list", AiRule::Free),
    ("apply_ai_suggestion", AiRule::Free),
    ("apply_value_edit", AiRule::Free),
    ("automation_activity", AiRule::Free),
    ("automation_activity_for_app", AiRule::Never),
    ("automation_agents", AiRule::Free),
    ("automation_cli_pair", AiRule::Never),
    ("automation_forget_revoked", AiRule::Never),
    ("automation_grant_read", AiRule::Never),
    ("automation_register", AiRule::Never),
    ("automation_revoke", AiRule::Never),
    ("automation_status", AiRule::Free),
    ("background_refresh_now", AiRule::Free),
    ("background_startup_set", AiRule::Free),
    ("cache_discovery_snapshot", AiRule::WindowOnly),
    // Start over removes every app's access, this one's too: withdrawing it is the person's.
    ("cancel_start_over", AiRule::Never),
    ("cli_ask_when_tool_updates", AiRule::Free),
    ("cli_shortcut_state", AiRule::Free),
    ("cli_tool_add", AiRule::Run),
    ("cli_tool_remove", AiRule::Free),
    ("comment_add", AiRule::Free),
    ("comment_delete", AiRule::Authorise),
    ("comment_edit", AiRule::Free),
    ("comment_write_enabled", AiRule::Free),
    ("comments_count_for_node", AiRule::Free),
    ("comments_for_node", AiRule::Free),
    ("compact_database", AiRule::Free),
    ("confirm_duplicate_group", AiRule::Free),
    ("confirm_duplicate_group_cancel", AiRule::Free),
    ("confirm_duplicate_group_start", AiRule::Free),
    ("confirm_duplicate_group_status", AiRule::Free),
    ("dashboard_summary", AiRule::Free),
    // The suggestion to shrink Code Hangar's data file is the person's card: an app
    // neither reads it for them nor answers "Not now", and it
    // neither sees nor takes back a shrink the person asked for ("Don't shrink").
    ("data_file_shrink_pending", AiRule::WindowOnly),
    ("data_file_shrink_suggestion", AiRule::WindowOnly),
    ("data_file_shrink_suggestion_dismiss", AiRule::WindowOnly),
    ("data_file_shrink_withdraw", AiRule::WindowOnly),
    ("decision_assessment", AiRule::Free),
    ("decision_cancel", AiRule::Free),
    ("decision_provider_cancel", AiRule::Free),
    ("decision_provider_get", AiRule::Free),
    ("decision_provider_key_clear", AiRule::Never),
    ("decision_provider_key_set", AiRule::Never),
    ("decision_provider_key_status", AiRule::Free),
    ("decision_provider_preview", AiRule::Free),
    ("decision_provider_send", AiRule::Free),
    // Where the second opinion is sent: the person's alone (see ai_general_option_use).
    ("decision_provider_set", AiRule::Never),
    ("decision_start", AiRule::Free),
    ("decision_status", AiRule::Free),
    ("deep_search_cancel", AiRule::WindowOnly),
    ("deep_search_reveal", AiRule::WindowOnly),
    ("deep_search_start", AiRule::WindowOnly),
    ("deep_search_status", AiRule::WindowOnly),
    ("detect_installed_apps", AiRule::Free),
    ("diagnostics_export", AiRule::Free),
    ("discard_investigation", AiRule::Authorise),
    ("duplicate_candidates", AiRule::Free),
    ("edit_snapshot_compare", AiRule::Free),
    ("edit_snapshot_delete_unlinked", AiRule::Authorise),
    ("edit_snapshot_restore", AiRule::Free),
    ("edit_snapshots_for_node", AiRule::Free),
    ("edit_snapshots_unlinked", AiRule::Free),
    ("editable_values", AiRule::Free),
    ("editing_session_end", AiRule::WindowOnly),
    ("editing_session_start", AiRule::WindowOnly),
    // Explorer: the drives and measuring are reads; a
    // folder's contents only after the person's Windows question, as in the Viewer.
    ("explorer_drives", AiRule::Free),
    ("explorer_list", AiRule::Free),
    ("explorer_measure_auto", AiRule::WindowOnly),
    ("explorer_measure_drive", AiRule::WindowOnly),
    ("explorer_measure_folder", AiRule::WindowOnly),
    ("explorer_measure_status", AiRule::Free),
    ("explorer_measure_stop", AiRule::WindowOnly),
    ("explorer_reveal", AiRule::WindowOnly),
    ("file_edit_preview", AiRule::Free),
    ("file_preview", AiRule::Free),
    ("file_reveal", AiRule::Private),
    ("folder_explanation", AiRule::Free),
    ("graph_orphans", AiRule::Free),
    ("inspect_open_target", AiRule::WindowOnly),
    ("internet_use_allowed", AiRule::Free),
    ("internet_use_revoke", AiRule::Free),
    ("investigate_folder", AiRule::Free),
    ("investigation_report", AiRule::Free),
    ("kept_note_delete", AiRule::Authorise),
    ("kept_notes_delete_folder", AiRule::Authorise),
    ("kept_notes_waiting", AiRule::Free),
    ("key_import_accept", AiRule::Never),
    ("key_import_discard", AiRule::Never),
    ("key_import_found", AiRule::Free),
    ("lost_project_candidates", AiRule::Free),
    ("mark_project_reviewed", AiRule::Free),
    ("mcp_appconfig_register", AiRule::Never),
    ("mcp_appconfig_remove", AiRule::Never),
    ("mcp_appconfig_status", AiRule::Free),
    ("mcp_full_control_enabled", AiRule::Free),
    ("mcp_read_only_mode", AiRule::Free),
    ("model_pack_activate", AiRule::Free),
    ("model_pack_import", AiRule::Free),
    ("model_pack_list", AiRule::Free),
    ("mutation_activity_log", AiRule::Free),
    ("mutation_backup_folder_check", AiRule::Free),
    ("mutation_backup_folder_reveal", AiRule::Free),
    ("mutation_backup_start", AiRule::Free),
    ("mutation_cancel_current", AiRule::Free),
    ("mutation_delete_backup_check", AiRule::Authorise),
    // Stops Code Hangar protecting a folder of files: the person's alone.
    ("mutation_delete_backup_forget", AiRule::Never),
    ("mutation_delete_backup_start", AiRule::Authorise),
    ("mutation_delete_check", AiRule::Authorise),
    ("mutation_delete_confirm", AiRule::Authorise),
    ("mutation_delete_start", AiRule::Authorise),
    ("mutation_final_remove_batch_start", AiRule::Authorise),
    ("mutation_final_remove_batch_status", AiRule::Free),
    ("mutation_final_remove_batch_stop", AiRule::Free),
    ("mutation_final_remove_confirm", AiRule::Authorise),
    ("mutation_final_remove_enabled", AiRule::Free),
    ("mutation_final_remove_preview", AiRule::Authorise),
    ("mutation_final_remove_start", AiRule::Authorise),
    ("mutation_lock_inspect_path", AiRule::Free),
    ("mutation_mode_status", AiRule::Free),
    ("mutation_move_start", AiRule::Authorise),
    ("mutation_preview_protected", AiRule::Free),
    ("mutation_progress_status", AiRule::Free),
    ("mutation_recovery_dashboard", AiRule::Free),
    ("mutation_recovery_folder_check", AiRule::Free),
    ("mutation_recycle_bin_open", AiRule::Free),
    ("mutation_recycle_status", AiRule::Free),
    ("mutation_restorable_entries", AiRule::Free),
    ("mutation_restore_batch_approve", AiRule::WindowOnly),
    ("mutation_restore_folder_check", AiRule::Free),
    ("mutation_restore_start", AiRule::Free),
    ("mutation_restore_to_folder_start", AiRule::Free),
    ("mutation_set_final_remove_enabled", AiRule::Never),
    ("mutation_token_issue", AiRule::WindowOnly),
    ("node_full_path", AiRule::Free),
    ("node_orphan_status", AiRule::Free),
    ("node_recoverable_summary", AiRule::Free),
    ("node_relationships", AiRule::Free),
    ("open_local_file_preview", AiRule::Free),
    ("open_local_file_preview_full", AiRule::Private),
    ("open_node_external", AiRule::Run),
    ("open_project_cli", AiRule::Run),
    ("open_target_preview", AiRule::WindowOnly),
    ("operation_plan_build", AiRule::Free),
    ("operation_plan_cancel", AiRule::Free),
    ("operation_plan_start", AiRule::Free),
    ("operation_plan_status", AiRule::Free),
    ("orphan_asset_candidates", AiRule::Free),
    ("orphan_asset_search_cancel", AiRule::WindowOnly),
    ("orphan_asset_search_prepare", AiRule::WindowOnly),
    ("performance_set_mode", AiRule::Free),
    ("pin_item", AiRule::Free),
    ("pinned_items_list", AiRule::Free),
    ("prepare_open_target", AiRule::WindowOnly),
    ("preview_value_edit", AiRule::Free),
    ("process_resource_usage", AiRule::Free),
    ("project_check_approve", AiRule::Run),
    ("project_check_revoke", AiRule::Free),
    ("project_check_run", AiRule::Run),
    ("project_checks_detect", AiRule::Free),
    ("project_context_files", AiRule::Free),
    ("project_context_summary", AiRule::Free),
    ("project_discovery_cancel", AiRule::Free),
    ("project_discovery_deep_scan", AiRule::Free),
    ("project_discovery_forget_found", AiRule::Free),
    ("project_discovery_report", AiRule::Free),
    ("project_discovery_step", AiRule::Free),
    ("project_follow_move", AiRule::WindowOnly),
    ("project_get", AiRule::Free),
    ("project_git_change_set", AiRule::Free),
    ("project_git_status", AiRule::Free),
    ("project_graph_map", AiRule::Free),
    ("project_locate_suggestions", AiRule::WindowOnly),
    ("project_location_check", AiRule::Free),
    ("project_nav_children", AiRule::Free),
    ("project_nav_path", AiRule::Free),
    ("project_nav_tree", AiRule::Free),
    ("project_recap", AiRule::Free),
    ("project_recoverable_summary", AiRule::Free),
    ("project_relocate_to", AiRule::WindowOnly),
    ("project_removal_summary", AiRule::Free),
    ("project_review_checkpoint", AiRule::Free),
    ("project_review_checkpoints", AiRule::Free),
    ("project_review_ledger", AiRule::Free),
    ("project_review_receipt_export", AiRule::Free),
    ("project_session_change_set", AiRule::Free),
    ("project_versions_delete", AiRule::Authorise),
    ("project_versions_summary", AiRule::Free),
    ("projects_cached_snapshot", AiRule::WindowOnly),
    ("projects_list", AiRule::Free),
    ("projects_list_lite", AiRule::Free),
    ("projects_location_check", AiRule::Free),
    ("projects_unregister", AiRule::Authorise),
    ("quick_open", AiRule::Free),
    ("read_discovery_snapshot", AiRule::WindowOnly),
    ("read_lost_project_presets", AiRule::Free),
    ("read_remembered_folders", AiRule::WindowOnly),
    ("recent_file_changes", AiRule::Free),
    ("recent_items_list", AiRule::Free),
    ("recovery_pending", AiRule::Free),
    ("recovery_resolve", AiRule::Authorise),
    ("recycle_bin_open_properties", AiRule::WindowOnly),
    ("remove_project_from_apps", AiRule::Authorise),
    ("reset_all_projects", AiRule::Authorise),
    ("resident_close_ready", AiRule::WindowOnly),
    ("resident_close_respond", AiRule::WindowOnly),
    ("resident_started_hidden", AiRule::WindowOnly),
    ("resident_window_visible", AiRule::WindowOnly),
    ("resolve_local_link", AiRule::Free),
    ("resolve_open_target", AiRule::WindowOnly),
    ("restart_app", AiRule::WindowOnly),
    ("reveal_node_external", AiRule::Free),
    ("reveal_project_external", AiRule::Free),
    ("reveal_session_external", AiRule::Free),
    ("risk_report_build", AiRule::Free),
    ("risk_report_build_for_target", AiRule::Free),
    ("risk_report_export", AiRule::Free),
    ("roots_add", AiRule::Free),
    ("roots_list", AiRule::Free),
    ("roots_set_enabled", AiRule::Free),
    ("roots_unregister", AiRule::Authorise),
    ("save_lost_project_presets", AiRule::Free),
    ("save_remembered_folders", AiRule::WindowOnly),
    ("scan_cancel", AiRule::Free),
    ("scan_resume_subtree", AiRule::Free),
    ("scan_start", AiRule::Free),
    ("scan_status", AiRule::Free),
    ("search_code", AiRule::WindowOnly),
    ("search_code_cancel", AiRule::WindowOnly),
    ("search_documents", AiRule::Free),
    ("security_status", AiRule::Free),
    ("session_change_set", AiRule::Free),
    ("session_preview", AiRule::Free),
    // What the conversation list shows decides what AI apps see: the person's alone.
    ("session_view_options_set", AiRule::Never),
    ("set_ai_glossary_enabled", AiRule::Free),
    ("set_ai_hidden_notices_enabled", AiRule::Never),
    ("set_ai_move_delete_in_list", AiRule::Free),
    ("set_ai_purge_without_asking", AiRule::Never),
    ("set_ai_request_folder", AiRule::Free),
    ("set_cli_ask_when_tool_updates", AiRule::Free),
    ("set_comment_write_enabled", AiRule::Never),
    ("set_mcp_full_control_enabled", AiRule::Never),
    ("set_mcp_read_only_mode", AiRule::Never),
    ("set_wsl_scan_enabled", AiRule::Free),
    ("shell_default_guide_dismiss", AiRule::WindowOnly),
    ("shell_integration_set", AiRule::Free),
    ("shell_integration_status", AiRule::Free),
    ("shell_open_default_apps", AiRule::Free),
    ("shell_open_take_pending", AiRule::WindowOnly),
    ("standalone_draft_continue_older", AiRule::Free),
    ("standalone_draft_delete_older", AiRule::Authorise),
    ("standalone_draft_discard", AiRule::Authorise),
    ("standalone_draft_read", AiRule::Free),
    ("standalone_draft_save", AiRule::Free),
    ("standalone_interrupted_keep", AiRule::Free),
    ("standalone_list_folder", AiRule::Free),
    ("standalone_old_copies", AiRule::Free),
    ("standalone_old_copies_folder_open", AiRule::Free),
    ("standalone_old_copy_compare", AiRule::Free),
    ("standalone_old_copy_restore", AiRule::Free),
    ("standalone_open", AiRule::WindowOnly),
    ("standalone_project_suggestion", AiRule::Free),
    ("standalone_resolve_link", AiRule::Free),
    ("standalone_review", AiRule::Free),
    ("standalone_save", AiRule::Free),
    ("standalone_set_keep_old_copy_next_to_file", AiRule::Free),
    ("standalone_version_compare", AiRule::Free),
    ("standalone_version_delete", AiRule::Authorise),
    ("standalone_version_restore", AiRule::Free),
    ("standalone_versions", AiRule::Free),
    ("standalone_versions_erase_all", AiRule::Authorise),
    ("standalone_versions_summary", AiRule::Free),
    ("standalone_viewer_settings", AiRule::Free),
    ("start_open_target_scan", AiRule::WindowOnly),
    ("start_over_status", AiRule::Free),
    ("startup_status", AiRule::WindowOnly),
    ("static_correction_check", AiRule::Free),
    ("system_resource_profile", AiRule::Free),
    ("undo_ai_edit_session", AiRule::Free),
    ("unpin_item", AiRule::Free),
    ("watcher_status", AiRule::Free),
    ("write_file_content", AiRule::Free),
    ("wsl_scan_enabled", AiRule::Free),
    ("zones_list", AiRule::Free),
];

/// The rule for one window command, or `None` when it isn't in the table.
pub fn ai_rule(command: &str) -> Option<AiRule> {
    AI_CLIENT_SURFACE
        .binary_search_by(|(name, _)| (*name).cmp(command))
        .ok()
        .map(|at| AI_CLIENT_SURFACE[at].1)
        .or_else(|| {
            AI_ONLY_ACTIONS
                .iter()
                .find(|(name, _)| *name == command)
                .map(|(_, rule)| *rule)
        })
}

/// Actions only an AI tool has, with no window command of their own.
pub const AI_ONLY_ACTIONS: &[(&str, AiRule)] = &[
    // The person's "Show allowed files automatically", for one app and one project,
    // until Code Hangar closes.
    ("allow_private_reads", AiRule::Private),
    // The secure way to an AI key: the app asks; the person types the key
    // into Code Hangar; the app never sees it.
    ("request_key_entry", AiRule::Authorise),
    // The conversations the person's list shows now: an app sees every
    // conversation the person sees, under the same conditions.
    ("sessions_visible", AiRule::Free),
    // A file outside the projects, read as the Viewer reads it (never a private one), and
    // shown to the person in the Viewer window, as "Open with Code Hangar" does.
    ("standalone_read", AiRule::Free),
    ("standalone_show", AiRule::Free),
    // Showing something to the person in Code Hangar's window: the window
    // comes to the front, says which app showed it, and the app gets only "shown".
    ("show_conversation", AiRule::Free),
    ("show_file", AiRule::Free),
    ("show_loose_file", AiRule::Free),
    ("show_old_copies", AiRule::Free),
    ("show_project", AiRule::Free),
    ("show_recovery", AiRule::Free),
    ("show_what_changed", AiRule::Free),
];

/// Withdraw every private-file permission (the desktop calls this as it starts).
pub fn clear_private_grants(state: &AppState) -> Result<usize, String> {
    state.db()?.ai_private_grants_clear().map_err(to_message)
}

/// One private-file permission in force, as Settings lists it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateGrant {
    pub id: i64,
    pub app: String,
    pub path: Option<String>,
    /// "file" (one read) or "project" (until Code Hangar closes).
    pub kind: String,
    pub expires_at_ms: i64,
}

/// The private-file permissions in force now.
pub fn private_grants(state: &AppState) -> Result<Vec<PrivateGrant>, String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    Ok(state
        .db()?
        .ai_private_grants_live(now_ms)
        .map_err(to_message)?
        .into_iter()
        .map(|(id, app, path, kind, expires_at_ms)| PrivateGrant {
            id,
            app,
            path: path.map(|path| crate::display_path_for_path(&path)),
            kind,
            expires_at_ms,
        })
        .collect())
}

/// The person stops one private-file permission.
pub fn stop_private_grant(state: &AppState, grant_id: i64) -> Result<bool, String> {
    state
        .db()?
        .ai_private_grant_revoke(grant_id)
        .map_err(to_message)
}

/// A private-file permission counts only while Code Hangar is open: the desktop says so
/// every few seconds, and a silence longer than this ends every permission.
pub const DESKTOP_OPEN_WITHIN_MS: i64 = 15_000;

/// The desktop's "still running" signal, written by its AI request worker every few seconds,
/// with its window open, minimized or closed to the clock alike: Code Hangar lives near the
/// clock, and AI apps' acts work with it there.
pub fn desktop_heartbeat(state: &AppState) -> Result<(), String> {
    let db = state.db()?;
    // Held against a quit or restart: one that already cleared the signal isn't undone by a
    // beat that was on its way.
    state
        .with_main_window_signal(|_window_open| {
            db.desktop_heartbeat(chrono::Utc::now().timestamp_millis())
                .map_err(to_message)
        })
        .unwrap_or(Ok(()))
}

/// The window closed (Code Hangar stays near the clock: acts keep working, private-file
/// permissions end) or Code Hangar is quitting or restarting (`quit`): then acts are refused at
/// once and the "still running" signal ends, instead of when it ages, and is never written
/// again by this process.
pub fn desktop_heartbeat_window_closed(state: &AppState, quit: bool) -> Result<(), String> {
    state.main_window_closed(quit, || {
        if quit {
            state.db()?.desktop_heartbeat_clear().map_err(to_message)
        } else {
            Ok(())
        }
    })
}

/// The highest request id when this desktop session began. A queued act at or below it (filed
/// while an earlier session was closing, or before a restart) is refused, never carried out.
/// An id, not a time: a clock set back or forward changes nothing.
static DESKTOP_SESSION_LAST_EARLIER_ID: std::sync::OnceLock<i64> = std::sync::OnceLock::new();

/// How long a queued act waits for the desktop to pick it up before it expires.
pub(crate) const QUEUED_ACT_EXPIRES_MS: i64 = 2 * 60 * 1000;

/// In the desktop: acts run while Code Hangar runs (its window open, minimized or closed to the
/// clock), never once it is quitting or restarting.
pub(crate) fn desktop_must_be_running(state: &AppState) -> Result<(), String> {
    if state.desktop_stopping() {
        Err(OPEN_CODE_HANGAR_FIRST.to_string())
    } else {
        Ok(())
    }
}

/// The desktop program starts its session (once, when its database is open and before its AI
/// request worker carries anything out): queued acts filed before now are refused from here
/// on. Records the highest request id so far; later calls keep the first.
pub fn desktop_session_begin(state: &AppState) -> Result<(), String> {
    if DESKTOP_SESSION_LAST_EARLIER_ID.get().is_some() {
        return Ok(());
    }
    let last = state.db()?.agent_request_max_id().map_err(to_message)?;
    DESKTOP_SESSION_LAST_EARLIER_ID.get_or_init(|| last);
    Ok(())
}

/// Whether this desktop session has started (`desktop_session_begin`): the "still running"
/// signal is written only from then on, so an act filed before can't pass for a new one.
pub fn desktop_session_started() -> bool {
    DESKTOP_SESSION_LAST_EARLIER_ID.get().is_some()
}

/// A queued act filed before this desktop session started: never carried out now.
pub(crate) fn filed_before_this_session(request: &AgentActionRequest) -> bool {
    filed_before(request, DESKTOP_SESSION_LAST_EARLIER_ID.get().copied())
}

/// A request filed after this desktop session started (false before it starts).
pub(crate) fn filed_in_this_session(request: &AgentActionRequest) -> bool {
    DESKTOP_SESSION_LAST_EARLIER_ID
        .get()
        .is_some_and(|last| request.id > *last)
}

/// Whether `request` was filed at or before the last request id of an earlier session.
pub(crate) fn filed_before(request: &AgentActionRequest, last_earlier_id: Option<i64>) -> bool {
    last_earlier_id.is_some_and(|last| request.id <= last)
}

/// Said to an AI app whose queued act was filed before Code Hangar was last opened.
pub(crate) const FILED_BEFORE_THIS_SESSION: &str = "This request was made before Code Hangar was last opened, so it wasn't carried out. Nothing was done; ask again.";

/// How long a one-file private permission waits to be used.
const PRIVATE_FILE_GRANT_MS: i64 = 2 * 60 * 1000;

/// Why an app can't add a tool Code Hangar doesn't know to a project.
const APP_CLI_TOOL_UNKNOWN: &str = "An AI app can add only the command-line tools Code Hangar knows (such as claude, codex or opencode). Ask the person to add any other tool in the project's tool list. Nothing was added.";

/// An app adds only a tool Code Hangar knows: a bare name of its choosing
/// (`powershell`, a look-alike program on PATH) is the person's to add.
fn ensure_known_cli_tool(tool_id: &str) -> Result<(), String> {
    if crate::cli_shortcut::CLI_TOOLS
        .iter()
        .any(|(id, _)| id.eq_ignore_ascii_case(tool_id.trim()))
    {
        Ok(())
    } else {
        Err(APP_CLI_TOOL_UNKNOWN.to_string())
    }
}
/// The longest a project's private permission lasts, even if Code Hangar never closes
/// cleanly (it is withdrawn whenever the desktop starts).
const PRIVATE_PROJECT_GRANT_MS: i64 = 8 * 60 * 60 * 1000;

// ---------------------------------------------------------------------------------
// The bridge: an AI tool calls one action from the table with typed arguments.
// Every argument that names a project, node or folder is checked against the app's
// projects before the action runs, and lists are filtered to them afterwards.
// An action that changes something needs "Let AI apps make changes" on and
// "Pause all AI changes" off, and runs in the desktop: the MCP server queues it there.
// ---------------------------------------------------------------------------------

use hangar_core::{AgentActionRequest, AutomationAgentSummary, PreviewMode};
use hangar_db::{Db, NewAgentRequest};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    ensure_automation_node, ensure_automation_project, ensure_automation_project_node,
    ensure_automation_scope, parse_automation_params, require_total_control, to_message, AppState,
};

/// One action an AI tool can call in this version.
pub struct AiAction {
    pub name: &'static str,
    /// The permission (scope) the app needs for it.
    pub scope: &'static str,
    /// It changes something: needs bigger changes on, Pause off, and runs in the desktop.
    pub changes: bool,
    pub help: &'static str,
}

const fn read(name: &'static str, scope: &'static str, help: &'static str) -> AiAction {
    AiAction {
        name,
        scope,
        changes: false,
        help,
    }
}

const fn change(name: &'static str, scope: &'static str, help: &'static str) -> AiAction {
    AiAction {
        name,
        scope,
        changes: true,
        help,
    }
}

/// The actions an AI tool can call in this version. Everything else in the table answers
/// "not available to AI tools yet".
pub const AI_CLIENT_ACTIONS: &[AiAction] = &[
    read("projects_list", "read_structure", "The projects this app may see."),
    read("projects_list_lite", "read_structure", "The projects this app may see, names and folders only (quicker)."),
    read("project_get", "read_structure", "One project's details. Args: projectId."),
    read("project_context_summary", "read_structure", "What a project is: README, run commands, manifests. The README's text and run commands read from manifests need read_body. Args: projectId."),
    read("project_context_files", "read_structure", "A project's context files (AGENTS.md, CLAUDE.md and similar), the main ones first, at most 80; contextCount counts them all. Args: projectId."),
    read("project_nav_tree", "read_structure", "A project's whole folder tree, up to 2,000 files and folders (for more, use project_nav_children). Args: projectId."),
    read("project_nav_children", "read_structure", "One folder's contents, page by page. Args: projectId, parentNavId?, limit?, offset?."),
    read("project_nav_path", "read_structure", "The folders from a project's root to an item, each with its id (for parentNavId) and nodeId: gives you the ids of a path. Args: projectId, and nodeId or path (from the project's folder, such as docs/guide.md)."),
    read("project_git_status", "read_structure", "A project's Git state. Args: projectId."),
    read("projects_location_check", "read_structure", "Where each of this app's projects is now, as Refresh sees it: here, moved (with the new path), missing, or driveOff (its drive isn't connected). Reads only; nothing is followed or removed."),
    read("project_location_check", "read_structure", "Where one project is now, as Check again sees it. Reads only. Args: projectId."),
    read("folder_explanation", "read_structure", "What a folder holds and what depends on it. Args: navId."),
    read("node_full_path", "read_structure", "An item's full path on this PC. Args: nodeId."),
    read("node_relationships", "read_graph", "What an item links to and what links to it. The evidence text quoted from the linking file needs read_body. Args: projectId, nodeId."),
    read("file_preview", "read_body", "What's inside a file. Private files stay hidden (they are asked about separately). Args: nodeId, projectId?, mode? (source|rendered)."),
    read("search_documents", "read_structure", "Search one project's indexed files. Without read_body only paths and file names are searched, with no snippets. Args: projectId, query, indexedKind?, pathFilter?, nameFilter?, limit?."),
    change("roots_add", "read_structure", "Add a folder on this PC to the projects and scan it; you can then see it. Not a folder already in Code Hangar, inside or around one, or one too broad to be a project. Args: path."),
    change("scan_start", "read_structure", "Scan a project again so Code Hangar sees its latest files. It runs in Code Hangar; read the project again a little later to see the result. Args: projectId."),
    change("mutation_backup_start", "execute_plan", "Copy a project's or folder's files into the person's backup folder for AI requests. The files stay where they are; private files are never copied. Args: nodeId."),
    change("pin_item", "read_structure", "Pin an item for the person. Args: nodeId, itemKind, projectId?."),
    change("unpin_item", "read_structure", "Unpin an item. Args: nodeId, itemKind, projectId?."),
    // Code Hangar's own state and settings (no project data).
    read("security_status", "read_structure", "Code Hangar's security state on this PC."),
    read("zones_list", "read_structure", "The protection rules: which files count as private or protected."),
    read("mutation_mode_status", "read_structure", "Whether this edition can change files."),
    read("start_over_status", "read_structure", "Whether a Start over is waiting."),
    read("wsl_scan_enabled", "read_structure", "Whether Code Hangar also looks inside WSL."),
    read("system_resource_profile", "read_structure", "This PC's processor and memory, as Code Hangar sizes its work."),
    read("process_resource_usage", "read_structure", "How much processor and memory Code Hangar is using."),
    read("detect_installed_apps", "read_structure", "Which AI apps are installed on this PC."),
    read("adapters_list", "read_structure", "The AI apps and tools Code Hangar knows how to read."),
    read("ai_key_status", "read_structure", "Whether an online AI key is saved (never the key)."),
    read("ai_usage_status", "read_structure", "How much of the person's AI allowance is used. Args: projectedInputTokens?, projectedOutputTokens?."),
    read("ai_glossary_state", "read_structure", "Whether AI word explanations are on."),
    read("cli_ask_when_tool_updates", "read_structure", "Whether opening a tool asks again after its program changes."),
    read("internet_use_allowed", "read_structure", "Whether the person has allowed Code Hangar to use the internet."),
    read("mcp_full_control_enabled", "read_structure", "Whether \"Let AI apps make changes\" is on."),
    read("mcp_read_only_mode", "read_structure", "Whether \"Pause all AI changes\" is on."),
    read("comment_write_enabled", "read_structure", "Whether AI apps may write comments."),
    read("ai_request_settings", "read_structure", "The backup and recovery folders for AI requests, and how moves and deletes are confirmed."),
    read("pinned_items_list", "read_structure", "The person's pinned items in this app's projects."),
    read("recent_items_list", "read_structure", "Recently opened items in this app's projects. Args: limit?."),
    read("roots_list", "read_structure", "The folders Code Hangar scans that hold this app's projects."),
    change("performance_set_mode", "read_structure", "How hard Code Hangar works in the background. Args: mode? (for example balanced)."),
    change("set_wsl_scan_enabled", "read_structure", "Turn looking inside WSL on or off. Args: enabled."),
    change("set_ai_glossary_enabled", "read_structure", "Turn AI word explanations on or off. Args: enabled."),
    change("set_cli_ask_when_tool_updates", "read_structure", "Turn on asking again when a tool's program changes (only the person can turn it off). Args: enabled (true)."),
    change("internet_use_revoke", "read_structure", "Take back Code Hangar's permission to use the internet; it asks again next time."),
    change("ai_usage_set_soft_cap", "read_structure", "Make the AI allowance warning stricter (lower, or set one); only the person can raise or remove it. Args: softCapTokens."),
    change("background_refresh_now", "read_structure", "Check the projects for changes now."),
    change("roots_set_enabled", "read_structure", "Pause or resume scanning one of this app's project folders. Args: rootId, enabled."),
    change("set_ai_move_delete_in_list", "read_structure", "How the person confirms AI moves and deletes: in the request list (true) or a Windows question (false). Args: inList."),
    read("project_checks_detect", "read_structure", "The project checks (tests, build) Code Hangar found in a project, whether each is approved, its command and its risks. Without read_body they are found from manifest file names alone (package.json offers npm test and npm build; a script it lacks fails when run), and the fingerprint is built from the manifest's size and date. Args: projectId."),
    read("cli_shortcut_state", "read_structure", "The command-line tools set up for a project. Args: projectId."),
    change("project_check_approve", "execute_plan", "Ask the person to approve a project check so it can run: Windows shows the command and its risks the first time. Args: projectId, checkId, fingerprint."),
    change("project_check_run", "execute_plan", "Run an approved project check and get its result. It runs with the person's permissions and Code Hangar can't watch or undo what it does. Args: projectId, nodeId, checkId, fingerprint."),
    change("project_check_revoke", "read_structure", "Withdraw a project check's approval. Args: projectId, checkId."),
    change("cli_tool_add", "read_structure", "Add a command-line tool Code Hangar knows (claude, codex, opencode and the like) to a project's shortcuts. Args: projectId, toolId."),
    change("cli_tool_remove", "read_structure", "Remove a command-line tool from a project's shortcuts. Args: projectId, toolId."),
    change("open_project_cli", "execute_plan", "Open a command-line tool in a project's folder on the person's screen. Windows asks the person the first time for each tool and project, and again when the program changes. Args: projectId, toolId?."),
    change("mutation_move_start", "execute_plan", "Move a project's or folder's files to the person's recovery folder for AI requests, after a backup. Irreversible without Recovery, so the person confirms it (a Windows question or Code Hangar's request list, as they chose). Args: nodeId."),
    change("mutation_delete_start", "execute_plan", "Delete a project's or folder's files: way is backup_then_delete, recycle_bin or delete_permanently. The person confirms it twice in Windows (the second time with the exact list) or in the request list. Files with secrets, files other projects use and open files always stay. Args: nodeId, way."),
    // Graph, unused files and duplicates: the same filtered answers as the dedicated tools.
    read("project_graph_map", "read_graph", "A project's map of files and links, filtered to your projects. Args: projectId, limit?."),
    read("orphan_asset_candidates", "read_graph", "Files nothing seems to use in a project. Args: projectId, minSizeBytes?, assetKind?, minConfidence?, includePartial?, limit?."),
    read("node_orphan_status", "read_graph", "Whether one item seems unused, and why. Args: projectId, nodeId."),
    read("duplicate_candidates", "read_graph", "Files that look like duplicates in a project. Args: projectId, minSizeBytes?, fileKind?, limit?."),
    read("confirm_duplicate_group", "read_graph", "Check by content whether a file's look-alikes are real duplicates. Args: nodeId."),
    read("comments_for_node", "comments_read", "The comments on one item. Args: projectId, nodeId."),
    // Cleanup checks: what removing something would mean. They change nothing.
    read("operation_plan_build", "build_plan", "The cleanup check for one item: what it holds, what's shared or private and what removing it would free. Changes nothing. Args: nodeId, actionLabel."),
    read("risk_report_build_for_target", "build_plan", "The risk report for removing one item. Changes nothing. Args: nodeId, actionLabel."),
    read("mutation_preview_protected", "build_plan", "Which private or protected files a cleanup of one item would keep. Args: nodeId, actionLabel."),
    read("node_recoverable_summary", "read_structure", "The space removing one item could free (its own files only), and how many of its files are shared, private or protected. Changes nothing. Args: nodeId."),
    read("project_recoverable_summary", "read_structure", "The space removing a project could free (its own files only), and how many of its files are shared, private or protected. Changes nothing. Args: projectId."),
    // Comments: the dedicated tools, with the person's "AI apps may write comments" switch.
    read("comment_add", "comments_write", "Add a comment of your own to an item (needs the person's comment-writing switch). Args: projectId, nodeId, body."),
    read("comment_edit", "comments_write", "Edit a comment you wrote (needs the person's comment-writing switch). Args: commentId, body."),
    // Editing files: an old copy is always kept, so the person can put it back.
    read("file_edit_preview", "read_body", "What saving new text into a file would change, line by line. Changes nothing. Args: nodeId, content, expectedContent?."),
    read("editable_values", "read_body", "The values Code Hangar recognises in a settings file. Args: nodeId."),
    read("edit_snapshots_for_node", "read_structure", "The old copies Code Hangar kept of a file. Args: nodeId, limit?, beforeId?."),
    change("write_file_content", "execute_plan", "Save new text into a file. Code Hangar keeps the old text as a previous version the person can put back. Private files and files that can't be shown can't be edited. expectedContent must be the file's current text, so nothing changed meanwhile is overwritten. Args: nodeId, content, expectedContent."),
    read("edit_snapshot_compare", "read_body", "Compare an old copy Code Hangar kept with the file now. Args: snapshotId."),
    change("edit_snapshot_restore", "execute_plan", "Put an old copy of a file back. What it replaces is kept as another old copy first, byte for byte; if a write was cut off mid-character, those bytes are kept but may not come back as text. Args: snapshotId."),
    change("undo_ai_edit_session", "execute_plan", "Undo the changes one of the person's AI Assist sessions made to a file in Code Hangar (ai_edit_sessions_for_node lists them; your own edits are undone with edit_snapshot_restore). The text it replaces is kept as an old copy first. Args: nodeId, sessionId."),
    read("preview_value_edit", "read_body", "What changing one recognised value in a settings file would change. Changes nothing. Args: nodeId, valueId, expectedSourceHash, expectedRawValue, newValue."),
    change("apply_value_edit", "execute_plan", "Change one recognised value in a settings file. The old text is kept as an old copy first. Args: nodeId, valueId, expectedSourceHash, expectedRawValue, newValue."),
    change("reveal_node_external", "read_structure", "Show an item of your projects in Windows File Explorer, for the person. Opens nothing else. Args: nodeId."),
    change("reveal_project_external", "read_structure", "Show one of your projects in Windows File Explorer, for the person. Args: projectId."),
    // Recovery: putting files back is reversible, so it needs no confirmation.
    read("mutation_restorable_entries", "read_structure", "The files of a project still in a recovery folder, which Code Hangar can put back. Args: projectId."),
    change("mutation_restore_start", "execute_plan", "Put one file from a recovery folder back where it was. Only files that came from your projects. Args: entryId."),
    // Deleting Code Hangar's own data: always the person's Windows question.
    change("project_versions_delete", "execute_plan", "Delete the previous versions Code Hangar kept of a project's files. Windows asks the person first; the files themselves stay. Args: projectId, olderThanDays?."),
    change("projects_unregister", "read_structure", "Remove a project from Code Hangar's list (its files on disk stay; notes on its files are kept for when it's added again; every AI app, yours included, loses access to it). Windows asks the person first. Args: projectId."),
    change("mutation_final_remove_start", "execute_plan", "Ask to delete permanently one item in a recovery folder that came from your projects. It waits in the person's list of permanent deletes, which they delete at once in Code Hangar (if they let AI apps delete permanently, Windows asks them at once instead). Args: entryId."),
    change("mutation_delete_backup_start", "execute_plan", "Ask to delete permanently one backup of your projects' files. It waits in the same list. Args: backupId."),
    change("ai_annotation_delete", "execute_plan", "Delete an AI note on a file. Windows asks the person first. Args: nodeId, annotationId."),
    read("file_reveal", "read_body", "What's inside a private file (.env, keys and similar). The first time, Windows asks the person, showing your app's name, the file and that its contents go to you; after Yes, call it again. Files in .ssh folders are never shown. Args: nodeId, projectId?, mode? (source|rendered)."),
    read("allow_private_reads", "read_body", "Ask the person to let you read every private file of one project until they close Code Hangar's window (one Windows question). Args: projectId."),
    change("request_key_entry", "read_structure", "Ask the person to type an AI key into Code Hangar. It appears in Code Hangar for them; you never see the key, and nothing is shared with you. Args: entry (general_ai: for the online address saved now | jev | jev_openrouter)."),
    change("set_ai_request_folder", "read_structure", "Ask the person to set the backup or recovery folder for AI requests (Windows asks them): an existing folder outside every project, apart from the other. Args: setting (backup_folder|recovery_folder), folder."),
    // Finding things and what changed lately, in the app's projects only.
    read("quick_open", "read_structure", "Find files and folders by name across your projects. Args: query, limit? (at most 100)."),
    read("recent_file_changes", "read_structure", "The files Code Hangar saw change lately in one project. Args: projectId, limit? (at most 200)."),
    read("comments_count_for_node", "comments_read", "How many comments an item has. Args: nodeId."),
    read("project_review_checkpoints", "read_structure", "When each of your projects was last marked as reviewed."),
    // The app's own AI (the person's chosen provider and allowance). Files must be in your
    // projects and shown normally: private and protected files are never sent. These run
    // in Code Hangar, which must be running (near the clock is enough), with the person's chosen model; level is
    // beginner (default) or engineer. Sending to an online AI asks the person in Windows.
    read("ai_explain_preview", "read_body", "What explaining a file would send and roughly cost. Sends nothing. Args: nodeId."),
    read("ai_explain_file", "read_body", "Code Hangar's AI explains a file in plain words. Args: nodeId, level?."),
    read("ai_explain_text", "read_body", "Code Hangar's AI explains a piece of a file. Args: nodeId, snippet, level?."),
    read("ai_review_file", "read_body", "Code Hangar's AI says what to double-check in a file. Advice only; nothing changes. Args: nodeId, level?."),
    read("ai_review_text", "read_body", "Code Hangar's AI says what to double-check in a piece of a file. Args: nodeId, snippet, level?."),
    read("ai_rewrite_text", "read_body", "Code Hangar's AI proposes a rewrite of a piece of a file. Nothing is saved: write_file_content saves it. Args: nodeId, snippet, instruction, level?."),
    read("ai_walkthrough_preview", "read_body", "A file's sections, for a step-by-step walkthrough. Sends nothing. Args: nodeId."),
    read("ai_walkthrough_file", "read_body", "Code Hangar's AI walks through chosen sections of a file. Args: nodeId, sectionIds, level?."),
    read("ai_follow_up_preview", "read_body", "What asking a follow-up question about a section would send. Sends nothing. Args: nodeId, sectionId, conversationId?, question."),
    read("ai_follow_up", "read_body", "Ask Code Hangar's AI a follow-up question about a section of a file. Args: nodeId, sectionId, conversationId?, question, level?."),
    read("ai_annotations_for_node", "read_body", "The AI notes kept on a file. Args: nodeId."),
    change("ai_annotation_add", "read_body", "Keep an AI note on a piece of a file, for the person to see. Args: nodeId, snippet, note."),
    read("ai_summarize_project_preview", "read_body", "What summarising a project would send and roughly cost. Sends nothing. Args: projectId, level?."),
    read("ai_summarize_project", "read_body", "Code Hangar's AI summarises a project. Not for a project with another project inside it that you weren't given. Args: projectId, level?."),
    read("ai_edit_sessions_for_node", "read_structure", "The AI edit sessions Code Hangar recorded for a file. Args: nodeId, limit?."),
    read("ai_provider_get", "read_structure", "Which AI the person chose for Code Hangar (never a key)."),
    read("ai_general_options_get", "read_structure", "The AI options the person set up for Code Hangar (never a key)."),
    change("open_node_external", "execute_plan", "Open a file of your projects with its default app in Windows, for the person to see. Windows asks the person each time and says an AI app asked; once it's open, Code Hangar can't watch or undo what that app does. Args: nodeId."),
    change("ai_glossary_record", "read_structure", "Save up to 12 terms to the person's glossary (when saving glossary terms is on). Args: terms."),
    // Finding projects that aren't in Code Hangar yet. They run in Code Hangar, which must be
    // open; the answer holds only folders not in Code Hangar that an AI app could add with
    // roots_add, and the AI conversations of your own projects.
    read("project_discovery_report", "read_structure", "Find all projects: look through the AI apps' lists on this PC for project folders not in Code Hangar yet. Can take a while; project_discovery_cancel stops it (then the answer is null). Add one with roots_add. Args: limit? (at most 200), includeTechnicalCandidates?."),
    read("project_discovery_deep_scan", "read_structure", "Search one folder for project folders not in Code Hangar yet. The folder must be one roots_add would accept (not a drive, the user folder, Code Hangar's own data, a backup or a folder already in Code Hangar). Args: rootPath, limit? (at most 200), includeTechnicalCandidates?."),
    read("project_discovery_step", "read_structure", "What a running folder search is doing now, in plain words (no file names), or null."),
    read("project_discovery_cancel", "read_structure", "Stop the Find all projects runs you started (never the person's). Stopping loses nothing: it only reads. Returns whether one of yours was running."),
    read("lost_project_candidates", "read_structure", "Folders in one of your projects that look forgotten (old, large, unused). Args: projectId, minSizeBytes?, stalePreset?, signals?, keyword?, includePartial?, limit? (at most 200)."),
    read("read_lost_project_presets", "read_structure", "The person's saved filters for forgotten folders (a JSON text)."),
    change("save_lost_project_presets", "read_structure", "Save the person's filters for forgotten folders (a JSON text, as read_lost_project_presets gives it). Args: presetsJson."),
    change("investigate_folder", "read_structure", "Look at a folder on this PC without adding it to the projects: Code Hangar scans it on its own. Same folder rules as roots_add. Returns its investigationId and the scan's jobId; then investigation_report. Args: path."),
    read("investigation_report", "read_structure", "What a folder you asked Code Hangar to look at (investigate_folder) holds: files, size, Git. Args: investigationId (from investigate_folder)."),
    // What changed in your projects, and review marks.
    read("project_git_change_set", "read_body", "The project's current Git changes, line by line. Private, protected and heavy files are left out. Not for a project with another project inside it that you weren't given. A long answer is shortened, and its note says so. Args: projectId, filePath? (one file, whole, or one folder)."),
    read("project_session_change_set", "read_body", "The changes one AI conversation recorded in a project, compared with the files now. Only a conversation of your projects alone (see project_discovery_report's sessions). A long answer is shortened, and its note says so. Args: projectId, path, filePath? (one file, whole, or one folder)."),
    read("project_recap", "read_body", "What changed in a project: current Git changes plus the AI conversations you name (your projects' alone). A long answer is shortened, and its note says so. Args: projectId, sessionPaths, filePath? (one file, whole, or one folder)."),
    read("project_review_checkpoint", "read_structure", "When one of your projects was last marked as reviewed. Args: projectId."),
    read("project_review_ledger", "read_body", "The changes saved from earlier reviews of a project (Git and its own AI conversations only), newest first. A long answer is shortened, and each review's note says so. Args: projectId, limit? (20 if you don't say, at most 200; a larger one gives a longer answer), entryId? (one review), filePath? (one file or folder; with entryId, one file whole)."),
    change("mark_project_reviewed", "read_structure", "Ask the person to mark a project as reviewed now. Windows asks them, showing what the mark covers. Args: projectId."),
    change("project_review_receipt_export", "read_body", "Save a review summary of a project (counts only, no names or code) as a new file. Windows asks the person, showing where; an existing file is never replaced. Args: projectId, sessionPaths, scope (since|all), path (a new .html file, not in a Startup, Git, key or Windows folder)."),
    read("project_versions_summary", "read_structure", "The previous versions Code Hangar kept of your projects' files: counts and sizes."),
    read("project_removal_summary", "read_structure", "What removing a project from Code Hangar's list would erase (notes, comments, review history). Changes nothing. Args: projectId."),
    // Checks, scans and cleanup checks of your projects.
    read("graph_orphans", "read_graph", "Files nothing seems to use, across your projects. Args: limit? (at most 500)."),
    read("static_correction_check", "read_body", "A quick local check of a text file: does it still parse, and do its links point to files that exist? Runs nothing. Args: nodeId."),
    read("watcher_status", "read_structure", "Which of your project folders changed since their last scan. Args: focusedProjectId?, currentNodeId?."),
    change("scan_cancel", "read_structure", "Stop a scan of one of your projects (a scanJob from scan_start, roots_add or investigate_folder). Args: jobId."),
    change("scan_resume_subtree", "read_structure", "Scan one folder of your projects again, for example one a scan skipped. Args: navId."),
    change("operation_plan_start", "build_plan", "Start the cleanup check for one item in the background (as operation_plan_build, which answers at once). Changes nothing. Then operation_plan_status. Args: nodeId, actionLabel."),
    read("operation_plan_status", "build_plan", "A background cleanup check's progress and, when done, its plan and risk report. Args: jobId."),
    change("operation_plan_cancel", "build_plan", "Stop a background cleanup check. Args: jobId."),
    change("risk_report_export", "build_plan", "Save the risk report for removing one item as a new file. Windows asks the person, showing where; an existing file is never replaced. Args: nodeId, actionLabel, path (a new .json file, not in a Startup, Git, key or Windows folder)."),
    // The app's own AI on what changed, and Jev (the second opinion).
    read("ai_change_set_preview", "read_body", "What explaining what changed in a project would send and roughly cost. Sends nothing. sourceMode is git, session (one conversation) or combined. Args: projectId, sessionPaths, sourceMode, filePath?, editIndex?."),
    read("ai_narrate_session_changes", "read_body", "Code Hangar's AI tells the story of what changed in a project. Args: projectId, sessionPaths, sourceMode, level?."),
    read("ai_explain_change", "read_body", "Code Hangar's AI explains one recorded edit. Args: projectId, sessionPaths, sourceMode, filePath, editIndex, level?."),
    read("ai_review_change_set", "read_body", "Code Hangar's AI says what to double-check in what changed. Advice only. Args: projectId, sessionPaths, sourceMode, level?."),
    change("apply_ai_suggestion", "execute_plan", "Save a rewrite Code Hangar's AI proposed to you (your own ai_rewrite_text) into its file. The old text is kept as an old copy first. Args: proposalId."),
    read("ai_codex_cancel", "read_structure", "Stop the Codex answer Code Hangar's AI is waiting for, when you asked for it. Returns whether one of yours was running."),
    change("ai_provider_models", "read_structure", "The models an AI address offers. Windows asks the person before the address is contacted. Args: mode, baseUrl, model, format."),
    change("ai_local_discover", "read_structure", "Look for AI programs running on this PC (local addresses only). Windows asks the person first."),
    read("decision_provider_get", "read_structure", "The second opinion settings: Jev or General AI, and where Jev runs (never a key)."),
    read("decision_provider_key_status", "read_structure", "Whether a key is saved for Jev (never the key). Args: slot? (jev|jev_openrouter|jev_compatible), address? (only the address Jev is set to now)."),
    read("decision_provider_preview", "build_plan", "What asking a second opinion on a cleanup check of yours would send. Sends nothing. It can quote links from files, so it also needs read_body. Args: planJobId, ask?."),
    read("decision_provider_send", "build_plan", "Ask the second opinion on a cleanup check of yours, sending what decision_provider_preview showed (approved). Windows asks the person for this send, naming you. Args: planJobId, approved, sendId?."),
    read("decision_provider_cancel", "build_plan", "Stop a second opinion on its way. Args: planJobId, sendId?."),
    read("decision_start", "build_plan", "Start Jev's local assessment of a finished cleanup check of yours (nothing leaves this PC). Args: planJobId."),
    read("decision_status", "build_plan", "A local assessment you started: running or its answer. Args: jobId."),
    read("decision_cancel", "build_plan", "Stop a local assessment you started. Args: jobId."),
    read("decision_assessment", "build_plan", "Jev's local assessment of a finished cleanup check of yours, at once. Args: planJobId."),
    // Recovery: reading it, and putting things back.
    read("mutation_restore_folder_check", "read_structure", "Whether a file from a recovery folder could be put back into another folder of your projects. Changes nothing. Args: entryId, destinationRoot."),
    change("mutation_restore_to_folder_start", "execute_plan", "Put one file from a recovery folder back into another folder of your projects. Not a private or protected one (by its name, or from .git or .ssh): those are the person's to restore. Args: entryId, destinationRoot."),
    change("mutation_backup_folder_reveal", "read_structure", "Show one backup of your projects' files in Windows File Explorer, for the person. Args: backupId."),
    change("mutation_recycle_bin_open", "read_structure", "Open the Windows Recycle Bin on the person's screen."),
    read("recovery_pending", "read_structure", "Whether an earlier file action didn't finish (then Code Hangar changes no more files until the person decides), with your projects' unfinished actions."),
    read("mutation_recovery_dashboard", "read_structure", "Whether a permanent delete is running or was interrupted."),
    read("mutation_progress_status", "read_structure", "How far the running backup or move is (counts only), or null."),
    read("mutation_final_remove_enabled", "read_structure", "Whether permanent deletes from Recovery are possible in this copy."),
    read("mutation_final_remove_batch_status", "read_structure", "How far a running permanent delete is (counts only), when it was started for your request. Args: jobId."),
    change("mutation_final_remove_batch_stop", "read_structure", "Stop a running permanent delete at the next file (what is already deleted stays deleted), when it was started for your request. Args: jobId."),
    read("mutation_lock_inspect_path", "read_structure", "Whether a file of your projects is open in another program. Args: path."),
    // Settings the person lets AI apps change.
    change("background_startup_set", "read_structure", "Turn Start with Windows on or off. Windows asks the person. Args: enabled."),
    read("shell_integration_status", "read_structure", "Whether Code Hangar opens Markdown files and is in File Explorer's menu."),
    change("shell_integration_set", "read_structure", "Change Code Hangar's File Explorer integration. Windows asks the person. Args: markdownRegistered, contextMenuRegistered."),
    change("shell_open_default_apps", "read_structure", "Open Windows' Default apps settings on the person's screen."),
    // Links between your projects' files.
    read("resolve_local_link", "read_structure", "The item a link in one of your project's files points to, or null. Args: projectId, fromNodeId, target."),
    // Every AI conversation the person sees in Code Hangar, under the same conditions: what
    // their conversation list shows now (ones without a project and agents' chats only when
    // they turned those on), with secrets and keys masked as Code Hangar masks them for them.
    read("sessions_visible", "read_structure", "The AI conversations the person's conversation list in Code Hangar shows now (their titles need read_body), newest first. Args: projectId? (only the ones linked to that project), limit? (at most 500)."),
    read("session_preview", "read_body", "The text of one AI conversation the person's list shows (sessions_visible), as Code Hangar shows it to them: the newest part, with passwords, keys and tokens it recognises masked. Args: path."),
    read("session_change_set", "read_body", "The file changes one AI conversation the person's list shows recorded, with secrets masked. A long answer is shortened, and its note says so. Args: path, filePath? (one file, whole, or one folder)."),
    change("reveal_session_external", "read_structure", "Show one AI conversation's file (sessions_visible) in Windows File Explorer, for the person. Args: path."),
    // Files outside the projects (the Viewer): what the person can do there, with their rules.
    // Never a file in or around a folder in Code Hangar (use the project actions), Code
    // Hangar's own data, its backups, recovery folders or kept notes, a key folder or Windows'
    // own folders. Private and protected files are never read, compared or changed. Windows
    // asks the person, naming you, the first time you read a file or a folder (a folder stays
    // allowed while Code Hangar is open, as for them), and before every save or put-back. These run in Code Hangar, which must be
    // open, with "Let AI apps make changes" on and Pause off.
    change("standalone_show", "read_structure", "Open a file outside your projects in Code Hangar's Viewer window, for the person to see (as Open with Code Hangar does). Private files stay hidden there. Args: path."),
    read("standalone_read", "read_body", "What a file outside your projects shows in Code Hangar's Viewer: its text (never a private file's), whether it can be edited and its contentHash. Args: path, mode? (source|rendered)."),
    read("open_local_file_preview", "read_body", "A preview of a file outside your projects, as Code Hangar shows it (never a private file's text). Args: path, mode? (source|rendered)."),
    read("explorer_drives", "read_structure", "This PC's drives as Explorer shows them: letter, label, internal or external, used and free space, and when each was last measured."),
    read("explorer_measure_status", "read_structure", "Explorer's drive measuring in progress, if any."),
    read("explorer_list", "read_structure", "One folder on this PC as Explorer lists it: its folders and files, biggest first, with sizes and which ones are projects. Code Hangar must be running; Windows asks the person about each folder first, naming this app. Private and protected items are left out. Args: path."),
    read("standalone_list_folder", "read_structure", "One level of a folder outside your projects, as the Viewer lists it (names of Markdown, text and AI context files; private ones hidden). Args: root, relativePath?."),
    read("standalone_resolve_link", "read_structure", "Where a link in a Viewer file leads, inside the folder it was opened from. Args: root, fromPath, target."),
    read("standalone_project_suggestion", "read_structure", "Whether a file outside your projects seems to belong to a project folder. Args: path."),
    read("standalone_review", "read_body", "What saving new text into a file outside your projects would change, line by line. Changes nothing. Args: path, content, expectedHash (its contentHash)."),
    change("standalone_save", "execute_plan", "Save new text into a file outside your projects. Windows asks the person first, naming you; the text from before is kept as an old copy. Args: path, content, expectedHash, reviewedAfterHash (afterHash from standalone_review), draftSavedAt?."),
    read("standalone_versions", "read_structure", "The previous versions Code Hangar kept of a file outside your projects. Args: path."),
    read("standalone_version_compare", "read_body", "Compare a previous version with the file now. Args: path, versionId."),
    change("standalone_version_restore", "execute_plan", "Put a previous version back. Windows asks the person first, naming you; the text it replaces is kept. Args: path, versionId, expectedHash."),
    read("standalone_versions_summary", "read_structure", "How many previous versions the Viewer keeps, and unfinished saves of files outside your projects."),
    read("standalone_old_copies", "read_structure", "The old copies kept of a file outside your projects. Args: path."),
    read("standalone_old_copy_compare", "read_body", "Compare an old copy with the file now. Args: path, depth, oldHash, location?."),
    change("standalone_old_copy_restore", "execute_plan", "Put an old copy back. Windows asks the person first, naming you; the text it replaces is kept. Args: path, depth, oldHash, expectedHash, location?."),
    read("standalone_draft_read", "read_body", "The unsaved draft Code Hangar keeps for a file outside your projects, if any. Args: path."),
    change("standalone_draft_save", "execute_plan", "Keep a draft of new text for a file outside your projects (the file doesn't change). Args: path, baseHash, text."),
    change("standalone_draft_continue_older", "execute_plan", "Continue a draft an earlier Code Hangar kept under the drive letter (the file doesn't change). Args: path."),
    change("standalone_interrupted_keep", "execute_plan", "Keep a file outside your projects as it is after an unfinished save. Args: path."),
    read("standalone_viewer_settings", "read_structure", "The Viewer's settings (where old copies are kept)."),
    change("standalone_set_keep_old_copy_next_to_file", "read_structure", "Keep old copies next to the file (true) or in Code Hangar's own folder (false). Args: on."),
    // Showing the person something in Code Hangar's window. Code Hangar must be running; the
    // window comes to the front and says which app showed it. You get back only "shown":
    // never what the window shows (a private file stays hidden there until the person reveals
    // it themselves).
    read("show_project", "read_structure", "Show the person one of your projects in Code Hangar's window. Args: projectId."),
    read("show_conversation", "read_structure", "Show the person an AI conversation their list shows (sessions_visible) in Code Hangar's window. Args: path."),
    read("show_file", "read_structure", "Show the person a file of your projects in Code Hangar's window, as they would open it there. Args: nodeId, projectId?."),
    read("show_loose_file", "read_structure", "Show the person a file outside your projects in Code Hangar's Viewer window (as standalone_show). Args: path."),
    read("show_old_copies", "read_structure", "Show the person the old copies Code Hangar kept of a file of your projects. Args: nodeId, projectId?."),
    read("show_recovery", "read_structure", "Show the person Code Hangar's Recovery screen."),
    read("show_what_changed", "read_structure", "Show the person What changed in one of your projects. Args: projectId."),
];

/// Showing the person something in the window: they need Code Hangar open (the desktop does
/// it, and the window says which app asked). They change nothing, but bring the window to the
/// front, so like standalone_show they follow "Let AI apps make changes" and Pause.
pub const SHOW_ACTIONS: &[&str] = &[
    "show_project",
    "show_conversation",
    "show_file",
    "show_loose_file",
    "show_old_copies",
    "show_recovery",
    "show_what_changed",
];

/// The shortest time between two things one app shows the person: the window comes to the
/// front each time, so an app can't keep pulling it there.
const SHOW_EVERY_MS: u128 = 5_000;

/// When each app last showed the person something, by app and by where it was counted (the
/// AI app's server as it hands it over, the desktop as it shows it).
static LAST_SHOWN: std::sync::Mutex<Vec<((i64, bool), std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());

/// At most one show per app every 5 s; the excess is answered "shown too recently".
fn show_not_too_soon(agent_id: i64, in_desktop: bool) -> Result<(), String> {
    let mut last = LAST_SHOWN
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
    let key = (agent_id, in_desktop);
    if let Some((_, at)) = last.iter_mut().find(|(seen, _)| *seen == key) {
        if at.elapsed().as_millis() < SHOW_EVERY_MS {
            return Err("This app showed the person something too recently: at most one show every 5 seconds. Nothing was shown.".to_string());
        }
        *at = std::time::Instant::now();
    } else {
        last.push((key, std::time::Instant::now()));
    }
    Ok(())
}

/// Comment writes: their own switch ("AI apps may write comments"), not "Let AI apps make
/// changes". They need Code Hangar running and, like every act, are carried out by the
/// desktop program, listed while they run and recorded in the app's history; the dedicated
/// comment tools are handed over the same way.
const COMMENT_WRITES: &[&str] = &["comment_add", "comment_edit"];

/// Listed as reads, but they run something, send to an online AI, spend the person's
/// allowance or stop work: like every change, only with Code Hangar open, carried out there.
const ACTS_THOUGH_LISTED_AS_READ: &[&str] = &[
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
    "ai_codex_cancel",
    "decision_provider_send",
    "decision_provider_cancel",
    "decision_start",
    "decision_cancel",
    "decision_assessment",
    "project_discovery_report",
    "project_discovery_deep_scan",
    "project_discovery_cancel",
];

/// Anything that changes something, runs a program, sends online
/// or spends happens only while Code Hangar is open, carried out by the desktop program (never
/// in the AI app's own server), where the person sees it.
pub fn acts(action: &AiAction) -> bool {
    action.changes
        || ACTS_THOUGH_LISTED_AS_READ.contains(&action.name)
        || COMMENT_WRITES.contains(&action.name)
        || SHOW_ACTIONS.contains(&action.name)
}

/// Said to an AI app when it asks for something only the running Code Hangar does.
pub const OPEN_CODE_HANGAR_FIRST: &str = "Code Hangar isn't running on this PC. Open Code Hangar first: it carries out everything that changes something, runs a program, sends online or spends, and records it in this app's history where the person can see it (it may stay near the clock). Nothing was done.";

/// The AI app's server (not the desktop) refuses at once when Code Hangar isn't running (its
/// window may be closed to the clock), so nothing waits unseen to be done later.
fn desktop_must_be_open(db: &Db) -> Result<(), String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if db
        .desktop_open(now_ms, DESKTOP_OPEN_WITHIN_MS)
        .map_err(to_message)?
    {
        Ok(())
    } else {
        Err(OPEN_CODE_HANGAR_FIRST.to_string())
    }
}

/// The person's "Let AI apps write comments" switch, checked before a comment write is
/// handed to the desktop (which checks it again as it writes).
fn comment_writes_on(db: &Db) -> Result<(), String> {
    if db.comment_write_enabled_value().map_err(to_message)? {
        Ok(())
    } else {
        Err("AI apps can't write comments right now. To allow it, turn on \"Let AI apps write comments\" in Code Hangar › Settings › AI assistance.".to_string())
    }
}

/// An AI app's dedicated comment tool (outside the action table) in the AI app's server:
/// handed to the open desktop like every act, never written here.
pub(crate) fn comment_write_via_desktop(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    let action = offered(action)?;
    if !COMMENT_WRITES.contains(&action.name) {
        return Err(format!("{:?} isn't a comment write.", action.name));
    }
    ensure_automation_scope(agent, action.scope)?;
    // The person's comment switch first: the clearest answer when it is off.
    comment_writes_on(db)?;
    desktop_must_be_open(db)?;
    not_paused(db)?;
    check_change(state, db, agent, action.name, &args)?;
    queue_change(db, agent, expected_authority_epoch, action.name, args)
}

/// "Pause all AI changes" keeps every acting action quiet, the ones without the "make
/// changes" switch (comments, showing) included.
fn not_paused(db: &Db) -> Result<(), String> {
    if db.mcp_read_only_mode_value().map_err(to_message)? {
        Err("\"Pause all AI changes\" is on in Code Hangar, so nothing was done.".to_string())
    } else {
        Ok(())
    }
}

/// Actions that need the window's online AI. The AI app's server is built without it (it
/// has no network), so there they go to the running window, which carries them out and
/// returns the result. Sending text to an online AI keeps the person's own Windows
/// question, which then says an AI app asked.
const ONLINE_ACTIONS: &[&str] = &[
    "ai_key_status",
    "ai_usage_status",
    "ai_glossary_state",
    "internet_use_allowed",
    "ai_explain_preview",
    "ai_explain_file",
    "ai_explain_text",
    "ai_review_file",
    "ai_review_text",
    "ai_rewrite_text",
    "ai_walkthrough_preview",
    "ai_walkthrough_file",
    "ai_follow_up_preview",
    "ai_follow_up",
    "ai_annotations_for_node",
    "ai_summarize_project_preview",
    "ai_summarize_project",
    "ai_provider_get",
    "ai_general_options_get",
    "ai_change_set_preview",
    "ai_narrate_session_changes",
    "ai_explain_change",
    "ai_review_change_set",
    "ai_codex_cancel",
    "decision_provider_get",
    "decision_provider_key_status",
    "decision_provider_preview",
    "decision_provider_send",
    "decision_provider_cancel",
    "decision_start",
    "decision_status",
    "decision_cancel",
    "decision_assessment",
];

/// Reads only the running desktop can answer: they use what it holds in memory (its running
/// searches, cleanup checks, file actions) or run long there (Find all projects). Like the
/// window's online AI they need Pause off and "Let AI apps make changes" on.
const DESKTOP_READS: &[&str] = &[
    "project_discovery_report",
    "project_discovery_deep_scan",
    "project_discovery_step",
    "project_discovery_cancel",
    "investigation_report",
    "operation_plan_status",
    "mutation_recovery_dashboard",
    "mutation_progress_status",
    "mutation_final_remove_batch_status",
    "shell_integration_status",
    // Files outside the projects: the person's Windows question about a file or folder lives
    // in the desktop program.
    "standalone_read",
    "open_local_file_preview",
    "standalone_list_folder",
    "explorer_list",
    "standalone_resolve_link",
    "standalone_project_suggestion",
    "standalone_review",
    "standalone_versions",
    "standalone_version_compare",
    "standalone_old_copies",
    "standalone_old_copy_compare",
    "standalone_draft_read",
];

/// Online actions that only read a setting or a status: nothing is sent, nothing is spent.
/// They work like other reads, also while "Let AI apps make changes" is off or AI changes
/// are paused.
pub(crate) const STATUS_READS: &[&str] = &[
    "ai_key_status",
    "ai_usage_status",
    "ai_glossary_state",
    "internet_use_allowed",
    "ai_provider_get",
    "ai_general_options_get",
];

/// A queued read of a status only (see [`STATUS_READS`]).
pub(crate) fn is_status_read(request: &AgentActionRequest) -> bool {
    request.kind == "ai_action"
        && queued_call(request)
            .ok()
            .is_some_and(|call| STATUS_READS.contains(&call.action.as_str()))
}

/// A read this process can't do itself: the window does it.
fn read_in_window(state: &AppState, name: &str) -> bool {
    (cfg!(not(feature = "online_ai")) && ONLINE_ACTIONS.contains(&name))
        || (!state.ai_actions_here() && DESKTOP_READS.contains(&name))
}

/// Actions only the desktop program itself can carry out (Windows settings and the person's
/// own Windows questions it owns). It hands them a hook when its AI request worker starts.
pub const DESKTOP_HOOK_ACTIONS: &[&str] = &[
    "background_startup_set",
    "shell_integration_set",
    "shell_integration_status",
    "shell_open_default_apps",
    "mark_project_reviewed",
    "ai_provider_models",
    "ai_local_discover",
    // The person's per-send Windows question lives in the desktop program.
    "decision_provider_send",
    // Files outside the projects (the Viewer), with the person's Windows questions.
    "standalone_show",
    "standalone_read",
    "open_local_file_preview",
    "standalone_list_folder",
    "explorer_list",
    "standalone_resolve_link",
    "standalone_project_suggestion",
    "standalone_review",
    "standalone_save",
    "standalone_versions",
    "standalone_version_compare",
    "standalone_version_restore",
    "standalone_old_copies",
    "standalone_old_copy_compare",
    "standalone_old_copy_restore",
    "standalone_draft_read",
    "standalone_draft_save",
    "standalone_draft_continue_older",
    "standalone_interrupted_keep",
    // Showing the person something in the window.
    "show_project",
    "show_conversation",
    "show_file",
    "show_old_copies",
    "show_recovery",
    "show_what_changed",
];

/// The desktop's hook: an action name and its checked arguments.
pub type DesktopActionHook = dyn Fn(&str, Value) -> Result<Value, String> + Send + Sync;

static DESKTOP_HOOK: std::sync::OnceLock<Box<DesktopActionHook>> = std::sync::OnceLock::new();

/// Called once by the desktop as its AI request worker starts.
pub fn set_desktop_action_hook(hook: Box<DesktopActionHook>) -> bool {
    DESKTOP_HOOK.set(hook).is_ok()
}

fn run_in_desktop(
    agent: &AutomationAgentSummary,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    if !DESKTOP_HOOK_ACTIONS.contains(&action) {
        return Err(format!(
            "Code Hangar's program doesn't carry out {action:?} for AI apps."
        ));
    }
    let hook = DESKTOP_HOOK.get().ok_or_else(|| {
        "Only Code Hangar's own program can do this, and it isn't running here. Open Code Hangar first."
            .to_string()
    })?;
    run_hook_for(hook.as_ref(), agent, action, args)
}

/// Every Windows question the program shows for this was caused by this app: it names the
/// app, and a quick Yes is asked again (whichever way the request came in).
fn run_hook_for(
    hook: &DesktopActionHook,
    agent: &AutomationAgentSummary,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    let _ai_caused = hangar_core::AiCausedQuestions::begin_for_app(&agent.name);
    hook(action, args)
}

/// What an AI app started, by app: only it sees or stops it. Kept by the process that runs
/// it (the desktop). Each app's oldest are forgotten after [`MOST_REMEMBERED`] of its own:
/// one busy app never pushes out what another app started.
type OwnedList<T> = std::sync::Mutex<Vec<(i64, T)>>;

const MOST_REMEMBERED: usize = 200;

fn remember_owned<T>(list: &OwnedList<T>, agent_id: i64, item: T) -> Result<(), String> {
    let mut owned = list
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
    if owned.iter().filter(|(id, _)| *id == agent_id).count() >= MOST_REMEMBERED {
        if let Some(oldest) = owned.iter().position(|(id, _)| *id == agent_id) {
            owned.remove(oldest);
        }
    }
    owned.push((agent_id, item));
    Ok(())
}

fn owned_by<T: PartialEq<U>, U: ?Sized>(
    list: &OwnedList<T>,
    agent_id: i64,
    item: &U,
) -> Result<bool, String> {
    Ok(list
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?
        .iter()
        .any(|(id, owned)| *id == agent_id && owned == item))
}

/// One folder an AI app asked Code Hangar to look at (investigate_folder). Known by its own
/// id, never by the folder's root id alone: a root id can come back for another folder.
#[derive(Clone, PartialEq)]
struct Investigation {
    id: String,
    root_id: i64,
    job_id: String,
    path: String,
}

/// Folders an AI app asked Code Hangar to look at, by app: only it reads their report or
/// stops their scan.
static INVESTIGATIONS: OwnedList<Investigation> = std::sync::Mutex::new(Vec::new());
static NEXT_INVESTIGATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Local assessments an AI app started (decision_start), by app.
#[cfg_attr(not(feature = "local_intelligence"), allow(dead_code))]
static DECISION_JOBS: OwnedList<String> = std::sync::Mutex::new(Vec::new());

/// Rewrites Code Hangar's AI proposed for an AI app (ai_rewrite_text), by app: only it saves
/// one (apply_ai_suggestion).
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
static AI_PROPOSALS: OwnedList<String> = std::sync::Mutex::new(Vec::new());

/// Permanent deletes started for an AI app's request (mutation_final_remove_start), by app:
/// only it sees their progress or stops them.
static FINAL_REMOVE_JOBS: OwnedList<String> = std::sync::Mutex::new(Vec::new());

/// Find all runs an AI app started, by app, with their Stop: only it stops them (the person's
/// own Stop stops every run).
static DISCOVERY_RUNS: OwnedList<DiscoveryRun> = std::sync::Mutex::new(Vec::new());
static NEXT_DISCOVERY_RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct DiscoveryRun {
    run: u64,
    cancel: hangar_discovery::DiscoveryCancel,
}

/// One Find all run of an app's, listed while it runs.
struct AppDiscoveryRun(u64);

impl AppDiscoveryRun {
    fn begin(
        agent: &AutomationAgentSummary,
        cancel: &hangar_discovery::DiscoveryCancel,
    ) -> Result<Self, String> {
        let run = NEXT_DISCOVERY_RUN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // Never forgotten while it runs: removed only when it ends.
        DISCOVERY_RUNS
            .lock()
            .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?
            .push((
                agent.id,
                DiscoveryRun {
                    run,
                    cancel: cancel.clone(),
                },
            ));
        Ok(Self(run))
    }
}

impl Drop for AppDiscoveryRun {
    fn drop(&mut self) {
        if let Ok(mut runs) = DISCOVERY_RUNS.lock() {
            runs.retain(|(_, running)| running.run != self.0);
        }
    }
}

/// Stop this app's own Find all runs. Returns whether one was running.
fn stop_own_discovery(agent: &AutomationAgentSummary) -> Result<bool, String> {
    stop_discovery_of(agent.id)
}

/// Stop one app's Find all runs (the app's own Stop, or the person's from running tasks).
pub(crate) fn stop_discovery_of(agent_id: i64) -> Result<bool, String> {
    let runs = DISCOVERY_RUNS
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
    let mut stopped = false;
    for (_, running) in runs.iter().filter(|(id, _)| *id == agent_id) {
        running.cancel.cancel();
        stopped = true;
    }
    Ok(stopped)
}

/// The investigation with this id, when this app started it.
fn own_investigation(
    agent: &AutomationAgentSummary,
    investigation_id: &str,
) -> Result<Investigation, String> {
    INVESTIGATIONS
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?
        .iter()
        .find(|(id, owned)| *id == agent.id && owned.id == investigation_id)
        .map(|(_, owned)| owned.clone())
        .ok_or_else(|| "That isn't a folder this app asked Code Hangar to look at.".to_string())
}

/// The scan of an investigation this app started.
fn own_investigation_scan(
    agent: &AutomationAgentSummary,
    root_id: i64,
    job_id: &str,
) -> Result<bool, String> {
    Ok(INVESTIGATIONS
        .lock()
        .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?
        .iter()
        .any(|(id, owned)| *id == agent.id && owned.root_id == root_id && owned.job_id == job_id))
}

#[cfg_attr(not(feature = "local_intelligence"), allow(dead_code))]
fn own_decision_job(agent: &AutomationAgentSummary, job_id: &str) -> Result<(), String> {
    if owned_by(&DECISION_JOBS, agent.id, job_id)? {
        Ok(())
    } else {
        Err("That isn't an assessment this app started.".to_string())
    }
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
fn own_proposal(agent: &AutomationAgentSummary, proposal_id: &str) -> Result<(), String> {
    if owned_by(&AI_PROPOSALS, agent.id, proposal_id)? {
        Ok(())
    } else {
        Err("That isn't a rewrite Code Hangar's AI proposed to this app (ai_rewrite_text). Nothing was saved.".to_string())
    }
}

fn own_final_remove_job(agent: &AutomationAgentSummary, job_id: &str) -> Result<(), String> {
    if owned_by(&FINAL_REMOVE_JOBS, agent.id, job_id)? {
        Ok(())
    } else {
        Err("That isn't a permanent delete started for this app's request.".to_string())
    }
}

/// A queued read: the window carries it out without asking the person.
pub(crate) fn is_queued_read(request: &AgentActionRequest) -> bool {
    request.kind == "ai_action"
        && queued_call(request)
            .ok()
            .and_then(|call| ai_action(&call.action))
            .is_some_and(|action| !action.changes && ai_rule(action.name) != Some(AiRule::Private))
}

/// Carry out a queued read in the window, as the AI app would have in place: its access,
/// scope and projects are checked again now. Claimed first, so it runs once; it ends
/// approved or failed (if even that can't be written, the next start closes it).
pub(crate) fn run_queued_read(state: &AppState, request_id: i64) -> Result<(), String> {
    // Any Windows question this causes (sending text to an online AI) was caused by an AI
    // app: it says so, and a quick Yes is asked again.
    let _ai_caused = hangar_core::AiCausedQuestions::begin();
    let db = state.db()?;
    let Some(request) = db.agent_request_get(request_id).map_err(to_message)? else {
        return Ok(());
    };
    if request.status != "pending" || !is_queued_read(&request) {
        return Ok(());
    }
    if !db
        .agent_request_transition(request_id, "pending", "processing")
        .map_err(to_message)?
    {
        return Ok(());
    }
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let call = queued_call(&request)?;
        let action = offered(&call.action)?;
        // Only while Code Hangar runs (not quitting), and only what was asked in this session.
        desktop_must_be_running(state)?;
        if filed_before_this_session(&request) {
            return Err(FILED_BEFORE_THIS_SESSION.to_string());
        }
        // Comment writes keep their own switches (the app's comment scope and the person's
        // comment-writing switch, checked as the comment is written), not "make changes".
        let comment_write = COMMENT_WRITES.contains(&action.name);
        if comment_write && db.mcp_read_only_mode_value().map_err(to_message)? {
            return Err(
                "\"Pause all AI changes\" was turned on, so nothing was written.".to_string(),
            );
        }
        // Paused, or bigger changes off, since this read was started: it isn't sent. A status
        // read sends nothing, so it works either way (see [`STATUS_READS`]).
        if !comment_write
            && !STATUS_READS.contains(&action.name)
            && (db.mcp_read_only_mode_value().map_err(to_message)?
                || !db.mcp_full_control_enabled_value().map_err(to_message)?)
        {
            return Err(
                "\"Pause all AI changes\" was turned on, or \"Let AI apps make changes\" is off, so nothing was sent.".to_string(),
            );
        }
        let agent = db
            .automation_agent_by_id(
                request
                    .agent_id
                    .ok_or_else(|| "This request has no app.".to_string())?,
            )
            .map_err(to_message)?
            .filter(|agent| agent.enabled)
            .ok_or_else(|| "The app that asked for this has lost its access.".to_string())?;
        ensure_automation_scope(&agent, action.scope)?;
        let epoch = db
            .automation_authority_epoch(agent.id)
            .map_err(to_message)?
            .ok_or_else(|| "The app that asked for this has lost its access.".to_string())?;
        run_action(state, &db, &agent, epoch, action.name, call.args)
    }))
    .unwrap_or_else(|_| Err("Code Hangar hit an internal error doing this.".to_string()));
    let finished = match outcome {
        Ok(value) => db
            .agent_request_finalize_approved_with_audit(
                request_id,
                request.agent_id,
                &request.agent_name,
                &request.kind,
                Some(&value.to_string()),
            )
            .map(|_| ())
            .map_err(|error| match error {
                hangar_db::DbError::InvalidInput(_) => {
                    "The answer was too large to hand back. Ask about a smaller part.".to_string()
                }
                other => to_message(other),
            }),
        Err(error) => Err(error),
    };
    if let Err(error) = finished {
        // Closed with the reason straight from claimed (never retried, never run twice).
        db.agent_request_fail_claimed_with_audit(
            request_id,
            request.agent_id,
            &request.agent_name,
            &request.kind,
            &error,
        )
        .map_err(to_message)?;
    }
    Ok(())
}

/// After a restart nothing is still working on a read the window had started: close each
/// one as failed, so the AI app gets an answer and its request limit isn't used up. A
/// claimed change is left as it is (it may have done its work; it is never run again).
pub fn close_interrupted_reads(state: &AppState) -> Result<usize, String> {
    let db = state.db()?;
    let mut closed = 0;
    for request_id in db.ai_actions_claimed().map_err(to_message)? {
        let Some(request) = db.agent_request_get(request_id).map_err(to_message)? else {
            continue;
        };
        if !is_queued_read(&request) {
            continue;
        }
        if db
            .agent_request_fail_claimed_with_audit(
                request_id,
                request.agent_id,
                &request.agent_name,
                &request.kind,
                "Code Hangar closed before it finished this. Ask again.",
            )
            .map_err(to_message)?
            .is_some()
        {
            closed += 1;
        }
    }
    Ok(closed)
}

/// The action with this name, when an AI tool can call it now.
pub fn ai_action(name: &str) -> Option<&'static AiAction> {
    AI_CLIENT_ACTIONS.iter().find(|action| action.name == name)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionCall {
    action: String,
    #[serde(default)]
    args: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectArgs {
    project_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectNodeArgs {
    project_id: i64,
    node_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NavPathArgs {
    project_id: i64,
    node_id: Option<i64>,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NodeArgs {
    node_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NavArgs {
    nav_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NavChildrenArgs {
    project_id: i64,
    parent_nav_id: Option<i64>,
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreviewArgs {
    node_id: i64,
    project_id: Option<i64>,
    #[serde(default = "source_mode")]
    mode: PreviewMode,
}

fn source_mode() -> PreviewMode {
    PreviewMode::Source
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchArgs {
    project_id: i64,
    query: String,
    indexed_kind: Option<String>,
    path_filter: Option<String>,
    name_filter: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JobArgs {
    job_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PathArgs {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EnabledArgs {
    enabled: bool,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UsageArgs {
    projected_input_tokens: Option<u64>,
    projected_output_tokens: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LimitArgs {
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModeArgs {
    mode: Option<String>,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SoftCapArgs {
    soft_cap_tokens: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RootEnabledArgs {
    root_id: i64,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InListArgs {
    in_list: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FolderSettingArgs {
    setting: String,
    folder: String,
}

/// The scan roots that hold this app's projects.
fn app_root_ids(db: &Db, agent: &AutomationAgentSummary) -> Result<Vec<i64>, String> {
    Ok(db
        .projects_list_lite()
        .map_err(to_message)?
        .into_iter()
        .filter(|project| agent.project_ids.contains(&project.id))
        .filter_map(|project| project.scan_root_id)
        .collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShowNodeArgs {
    node_id: i64,
    project_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CommentAddArgs {
    project_id: i64,
    node_id: i64,
    #[allow(dead_code)]
    body: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CommentEditArgs {
    comment_id: i64,
    #[allow(dead_code)]
    body: String,
}

/// A file an app may show the person: in its projects, and not in a project nested inside
/// them that it wasn't given. Returns the project to show it in.
fn shown_node(db: &Db, agent: &AutomationAgentSummary, args: &ShowNodeArgs) -> Result<i64, String> {
    let project_id = match args.project_id {
        Some(project_id) => {
            ensure_automation_project_node(agent, db, project_id, args.node_id)?;
            project_id
        }
        None => ensure_automation_node(agent, db, args.node_id)?,
    };
    not_shared_with_withheld(db, agent, args.node_id)?;
    Ok(project_id)
}

/// Ask the desktop to show the person something; the answer to the app is only "shown".
fn show_in_window(
    agent: &AutomationAgentSummary,
    action: &str,
    mut details: Value,
) -> Result<Value, String> {
    show_not_too_soon(agent.id, true)?;
    details["appName"] = json!(crate::ai_app_activity::app_display_name(&agent.name));
    // The desktop limits how often, and after the person put the window away, an app's
    // shows bring it up (it never takes the keyboard from the person).
    details["agentId"] = json!(agent.id);
    run_in_desktop(agent, action, details)?;
    Ok(json!({ "shown": true }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PinArgs {
    node_id: i64,
    item_kind: String,
    project_id: Option<i64>,
}

fn to_value<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// Which AI Code Hangar uses and where it sends: refused to every app.
const PERSONS_AI_CHOICE: &[&str] = &[
    "ai_provider_set",
    "ai_provider_test",
    "ai_general_option_use",
    "decision_provider_set",
];

/// The table's answer for this action name: the action, or why it can't be called.
fn offered(name: &str) -> Result<&'static AiAction, String> {
    match ai_rule(name) {
        None => Err(format!(
            "Code Hangar has no action called {name:?}. list_app_actions shows what you can use."
        )),
        Some(AiRule::Never) if PERSONS_AI_CHOICE.contains(&name) => Err("Only the person can do this in Code Hangar: which AI it uses, and where it sends what they ask about, is always their choice. Ask them to change it in Settings › AI assistance.".to_string()),
        Some(AiRule::Never) => Err("Only the person can do this in Code Hangar: it changes what AI tools may do, or answers a request.".to_string()),
        Some(AiRule::WindowOnly) => Err("That is part of Code Hangar's own window and has no meaning for an AI tool.".to_string()),
        Some(_) => ai_action(name).ok_or_else(|| {
            format!("{name:?} isn't available to AI tools yet in this version of Code Hangar.")
        }),
    }
}

/// Changes need "Let AI apps make changes" on and "Pause all AI changes" off.
fn changes_allowed(db: &Db) -> Result<(), String> {
    if db.mcp_read_only_mode_value().map_err(to_message)? {
        return Err(
            "\"Pause all AI changes\" is on in Code Hangar, so nothing was changed.".to_string(),
        );
    }
    require_total_control(db)
}

/// Run one action for an authenticated AI tool, as the person would from the window.
pub(crate) fn call(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    params: Value,
) -> Result<Value, String> {
    let call: ActionCall = parse_automation_params(params)?;
    let args = if call.args.is_null() {
        json!({})
    } else {
        call.args
    };
    let action = offered(&call.action)?;
    call_action(state, db, agent, expected_authority_epoch, action, args)
        .map_err(|error| with_the_arguments(action, error))
}

fn call_action(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    action: &'static AiAction,
    args: Value,
) -> Result<Value, String> {
    ensure_automation_scope(agent, action.scope)?;
    if ai_rule(action.name) == Some(AiRule::Private) {
        return call_private(
            state,
            db,
            agent,
            expected_authority_epoch,
            action.name,
            args,
        );
    }
    let acting = acts(action);
    let here = state.ai_actions_here();
    // What acts, and what only the desktop can
    // answer, happens only while Code Hangar runs (near the clock is enough). Refused at once
    // otherwise: nothing waits unseen.
    if !here && (acting || read_in_window(state, action.name)) {
        desktop_must_be_open(db)?;
    }
    // In the desktop itself: never once it is quitting or restarting.
    if here && acting {
        desktop_must_be_running(state)?;
    }
    // Sending project text to the person's AI (and spending their allowance) follows
    // Pause and bigger changes, whichever way the app came in. Reading a status that sends
    // nothing (is a key saved, which AI is chosen) is a read like any other.
    if (ONLINE_ACTIONS.contains(&action.name) || DESKTOP_READS.contains(&action.name))
        && !STATUS_READS.contains(&action.name)
    {
        changes_allowed(db)?;
    }
    if SHOW_ACTIONS.contains(&action.name) {
        changes_allowed(db)?;
        if !here {
            show_not_too_soon(agent.id, false)?;
        }
    } else if acting && !action.changes {
        not_paused(db)?;
    }
    // Never carried out in the AI app's own server: the desktop does it (comment writes
    // too, so they are visible and recorded like every act).
    let to_desktop = acting && !here;
    if !action.changes && (read_in_window(state, action.name) || to_desktop) {
        check_change(state, db, agent, action.name, &args)?;
        return queue_change(db, agent, expected_authority_epoch, action.name, args);
    }
    if !action.changes {
        return run_action(
            state,
            db,
            agent,
            expected_authority_epoch,
            action.name,
            args,
        );
    }
    changes_allowed(db)?;
    // Irreversible: the person authorises it, through the same request flow (and the
    // same Windows questions or request list) as an AI request to move or delete.
    match action.name {
        "mutation_move_start" => {
            return crate::ai_requests::file_request(
                state,
                db,
                agent,
                expected_authority_epoch,
                &hangar_agent::AgentMethod::RequestMoveToRecovery,
                args,
            )
        }
        "mutation_delete_start" => {
            return crate::ai_requests::file_request(
                state,
                db,
                agent,
                expected_authority_epoch,
                &hangar_agent::AgentMethod::RequestDeleteFiles,
                args,
            )
        }
        _ => {}
    }
    if waits_for_person(action.name) {
        check_change(state, db, agent, action.name, &args)?;
        let args = if action.name == "request_key_entry" {
            key_entry_record(db, args)?
        } else {
            args
        };
        return queue_change(db, agent, expected_authority_epoch, action.name, args);
    }
    if ASK_PERSON_FIRST.contains(&action.name) {
        // The person approves it in Windows: always through the desktop's worker.
        check_change(state, db, agent, action.name, &args)?;
        return queue_change(db, agent, expected_authority_epoch, action.name, args);
    }
    if state.ai_actions_here() {
        // Any Windows question this causes (opening a tool the first time) was caused
        // by an AI app: a quick Yes is asked again.
        let _ai_caused = hangar_core::AiCausedQuestions::begin();
        // The running desktop: carried out now, in step with the Pause switch.
        let _policy_guard = state
            .automation_policy_gate
            .lock()
            .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
        changes_allowed(db)?;
        // Revoked, or a project withdrawn, while this waited for the lock: the app's
        // access now decides, as for a queued change.
        let agent = &current_agent(db, agent.id, expected_authority_epoch)?;
        ensure_automation_scope(agent, action.scope)?;
        check_change(state, db, agent, action.name, &args)?;
        file_work_free(state, action.name)?;
        return run_action(
            state,
            db,
            agent,
            expected_authority_epoch,
            action.name,
            args,
        );
    }
    // The MCP server: checked here first, then queued for the running desktop, which
    // checks everything again before doing it.
    check_change(state, db, agent, action.name, &args)?;
    queue_change(db, agent, expected_authority_epoch, action.name, args)
}

/// Actions that wait in one of the person's lists (never asked one by one): permanent deletes
/// and keys to type.
pub(crate) fn waits_for_person(action: &str) -> bool {
    crate::ai_purge::PURGE_ACTIONS.contains(&action) || action == "request_key_entry"
}

/// A queued request for a key the person types into Code Hangar.
pub(crate) fn is_comment_write(request: &AgentActionRequest) -> bool {
    request.kind == "ai_action"
        && queued_call(request).is_ok_and(|call| COMMENT_WRITES.contains(&call.action.as_str()))
}

pub(crate) fn is_key_entry(request: &AgentActionRequest) -> bool {
    request.kind == "ai_action"
        && queued_call(request).is_ok_and(|call| call.action == "request_key_entry")
}

/// A key an AI app asked the person to type, waiting in Code Hangar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiKeyEntryItem {
    pub request_id: i64,
    pub app_name: String,
    /// `general_ai`, `jev` or `jev_openrouter`.
    pub entry: String,
    /// For General AI: the online service the key is for (the address saved now).
    pub host: Option<String>,
    /// For General AI: that address in full (the key is saved for it).
    pub address: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KeyEntryArgs {
    entry: String,
}

/// What a key request is for, recorded when the app asks: the entry and, for General AI, the
/// online address saved at that moment. The key the person types is saved for that address,
/// whatever the address is later.
#[cfg(feature = "online_ai")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredKeyEntry {
    entry: String,
    address: Option<String>,
}

fn key_entry_record(db: &Db, args: Value) -> Result<Value, String> {
    let args: KeyEntryArgs = parse_automation_params(args)?;
    let address = if args.entry == "general_ai" {
        let address = db
            .general_ai_settings()
            .map_err(to_message)?
            .online
            .base_url
            .trim()
            .to_string();
        if address.is_empty() {
            return Err(
                "General AI has no online service address yet. Ask the person to set it in Code Hangar's Settings › AI assistance, then ask for its key."
                    .to_string(),
            );
        }
        Some(address)
    } else {
        None
    };
    Ok(json!({ "entry": args.entry, "address": address }))
}

fn key_entry_known(entry: &str) -> Result<(), String> {
    if matches!(entry, "general_ai" | "jev" | "jev_openrouter") {
        Ok(())
    } else {
        Err("entry must be general_ai, jev or jev_openrouter.".to_string())
    }
}

/// The keys AI apps asked the person to type, oldest first; a request whose key is now saved
/// (for the address it was asked for) is closed first.
#[cfg(feature = "online_ai")]
pub fn ai_key_entry_queue(state: &AppState) -> Result<Vec<AiKeyEntryItem>, String> {
    let db = state.db()?;
    let mut items = Vec::new();
    for request in db.agent_requests_pending().map_err(to_message)? {
        if !is_key_entry(&request) {
            continue;
        }
        let Ok(stored) = queued_call(&request)
            .and_then(|call| parse_automation_params::<StoredKeyEntry>(call.args))
        else {
            continue;
        };
        let saved = match (stored.entry.as_str(), stored.address.as_deref()) {
            ("general_ai", Some(address)) => hangar_ai::key_status_for(address),
            ("general_ai", None) => false,
            (slot, _) => {
                crate::decision_provider::decision_provider_key_status(Some(slot.to_string()), None)
            }
        };
        if saved {
            // A key is saved for what was asked: the request is done (the app learns only that).
            if db
                .agent_request_transition(request.id, "pending", "processing")
                .map_err(to_message)?
            {
                db.agent_request_finalize_approved_with_audit(
                    request.id,
                    request.agent_id,
                    &request.agent_name,
                    &request.kind,
                    Some(&json!({ "keySaved": true }).to_string()),
                )
                .map_err(to_message)?;
            }
            continue;
        }
        items.push(AiKeyEntryItem {
            request_id: request.id,
            app_name: request.agent_name.clone(),
            host: stored.address.as_deref().and_then(hangar_ai::endpoint_host),
            address: stored.address,
            entry: stored.entry,
        });
    }
    Ok(items)
}

/// One waiting key request, as the person's Windows question shows it.
#[cfg(feature = "online_ai")]
pub fn ai_key_entry_facts(state: &AppState, request_id: i64) -> Result<AiKeyEntryItem, String> {
    ai_key_entry_queue(state)?
        .into_iter()
        .find(|item| item.request_id == request_id)
        .ok_or_else(|| "That key request is no longer waiting. Nothing was saved.".to_string())
}

/// Save the key the person typed for a waiting request, after their Windows question: for
/// General AI, for the address recorded when the app asked.
#[cfg(feature = "online_ai")]
pub fn ai_key_entry_save(
    state: &AppState,
    expected: &AiKeyEntryItem,
    key: &str,
) -> Result<String, String> {
    if ai_key_entry_facts(state, expected.request_id)? != *expected {
        return Err("That key request changed. Look at it again. Nothing was saved.".to_string());
    }
    let saved = match (expected.entry.as_str(), expected.address.as_deref()) {
        ("general_ai", Some(address)) => crate::ai_key_set(state, key, address, true)?,
        ("general_ai", None) => {
            return Err("This request has no address. Nothing was saved.".to_string())
        }
        (slot, _) => {
            crate::decision_provider::decision_provider_key_set(
                key.to_string(),
                Some(slot.to_string()),
                None,
            )?;
            "Saved.".to_string()
        }
    };
    // Closes the request.
    ai_key_entry_queue(state)?;
    Ok(saved)
}

/// The app as it is now: still enabled and with the same access generation it had when its
/// request was authenticated.
fn current_agent(
    db: &Db,
    agent_id: i64,
    expected_authority_epoch: i64,
) -> Result<AutomationAgentSummary, String> {
    let agent = db
        .automation_agent_by_id(agent_id)
        .map_err(to_message)?
        .filter(|agent| agent.enabled)
        .ok_or_else(|| "This app's access was removed. Nothing changed.".to_string())?;
    if db
        .automation_authority_epoch(agent_id)
        .map_err(to_message)?
        != Some(expected_authority_epoch)
    {
        return Err("This app's access changed. Nothing changed; ask again.".to_string());
    }
    Ok(agent)
}

/// Queue a change for the running desktop as an `ai_action` request.
pub(crate) fn queue_change(
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    let action = offered(action)?;
    let request = db
        .automation_agent_request_create(
            &NewAgentRequest {
                agent_id: Some(agent.id),
                agent_name: agent.name.clone(),
                kind: "ai_action".to_string(),
                payload_json: Some(json!({ "action": action.name, "args": args }).to_string()),
                detail: Some(format!("Code Hangar action: {}", action.name)),
                // The list of permanent deletes may hold many; other requests stay few.
                open_ai_request_limit: Some(
                    if crate::ai_purge::PURGE_ACTIONS.contains(&action.name) {
                        200
                    } else {
                        10
                    },
                ),
                // Picked up by the open desktop within a second or two: one nobody picked up
                // (Code Hangar closed meanwhile) expires instead of running later, unseen.
                // Entries the person works through in their own lists (permanent deletes,
                // keys to type) wait for them.
                expires_at_ms: (!crate::ai_purge::PURGE_ACTIONS.contains(&action.name)
                    && action.name != "request_key_entry")
                    .then(|| chrono::Utc::now().timestamp_millis() + QUEUED_ACT_EXPIRES_MS),
                status_read_only: STATUS_READS.contains(&action.name),
                comment_write: COMMENT_WRITES.contains(&action.name),
                ..Default::default()
            },
            expected_authority_epoch,
        )
        .map_err(to_message)?;
    Ok(json!({
        "status": "queued",
        "requestId": request.id,
        "kind": "ai_action",
        "waitsForPerson": waits_for_person(action.name),
        "summary": format!("Code Hangar action: {}", action.name),
        "message": if action.name == "request_key_entry" {
            "Code Hangar shows the person a place to type the key. You never see it; ai_general_options_get shows when a key is saved."
        } else if crate::ai_purge::PURGE_ACTIONS.contains(&action.name) {
            "Added to the person's list of permanent deletes. Nothing is deleted until they delete the list in Code Hangar (if they let AI apps delete permanently, Windows asks them at once instead)."
        } else {
            "Code Hangar is doing this now; it must be open on this PC."
        },
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VersionsDeleteArgs {
    project_id: i64,
    older_than_days: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnregisterArgs {
    project_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
struct AnnotationArgs {
    node_id: i64,
    annotation_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EntryArgs {
    entry_id: i64,
}

/// Every project in Code Hangar: (id, folder).
fn db_projects(state: &AppState) -> Result<Vec<(i64, String)>, String> {
    Ok(state
        .db()?
        .projects_list_lite()
        .map_err(to_message)?
        .into_iter()
        .map(|project| (project.id, project.path))
        .collect())
}

/// Where a project is now, as an AI app may know it. A folder that was moved into a project
/// the app wasn't given is still "moved", without the path, which would name that project.
fn location_for_app(
    state: &AppState,
    agent: &AutomationAgentSummary,
    mut location: crate::ProjectLocation,
) -> Result<crate::ProjectLocation, String> {
    if let Some(new_path) = location.new_path.as_deref() {
        let withheld = db_projects(state)?
            .iter()
            .filter(|(_, root)| crate::ai_requests::same_or_inside(new_path, root))
            .max_by_key(|(_, root)| crate::ai_requests::path_key(root).len())
            .is_some_and(|(id, _)| !agent.project_ids.contains(id));
        if withheld {
            location.new_path = None;
        }
    }
    Ok(location)
}

/// A recovery-folder item an AI app may put back: it came from one of its projects.
fn own_recovery_entry(
    state: &AppState,
    agent: &AutomationAgentSummary,
    entry_id: i64,
) -> Result<(), String> {
    let facts = crate::mutation_restore_native_facts(state, entry_id, None)?;
    own_path(state, agent, &facts.original_path)
}

/// A path that came from one of the app's projects: the deepest project holding it decides,
/// so a project nested inside one of the app's projects, that it wasn't given, keeps its
/// files to itself.
pub(crate) fn own_path(
    state: &AppState,
    agent: &AutomationAgentSummary,
    path: &str,
) -> Result<(), String> {
    let mut owner: Option<(usize, i64)> = None;
    for project in db_projects(state)? {
        if crate::ai_requests::same_or_inside(path, &project.1) {
            let depth = crate::ai_requests::path_key(&project.1).len();
            if owner.is_none_or(|(deepest, _)| depth > deepest) {
                owner = Some((depth, project.0));
            }
        }
    }
    match owner {
        Some((_, project_id)) if agent.project_ids.contains(&project_id) => Ok(()),
        _ => Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditPreviewArgs {
    node_id: i64,
    content: String,
    expected_content: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriteArgs {
    node_id: i64,
    content: String,
    expected_content: String,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderArgs {
    mode: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    format: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BackupIdArgs {
    backup_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SnapshotArgs {
    snapshot_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UndoSessionArgs {
    node_id: i64,
    session_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ValueEditArgs {
    node_id: i64,
    value_id: String,
    expected_source_hash: String,
    expected_raw_value: String,
    new_value: String,
}

impl ValueEditArgs {
    fn request(self) -> (i64, hangar_core::ValueEditRequest) {
        (
            self.node_id,
            hangar_core::ValueEditRequest {
                value_id: self.value_id,
                expected_source_hash: self.expected_source_hash,
                expected_raw_value: self.expected_raw_value,
                new_value: self.new_value,
            },
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SnapshotListArgs {
    node_id: i64,
    limit: Option<usize>,
    before_id: Option<i64>,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiFileArgs {
    node_id: i64,
    #[serde(default)]
    level: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiTextArgs {
    node_id: i64,
    snippet: String,
    #[serde(default)]
    level: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiRewriteArgs {
    node_id: i64,
    snippet: String,
    instruction: String,
    #[serde(default)]
    level: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiWalkthroughArgs {
    node_id: i64,
    section_ids: Vec<String>,
    #[serde(default)]
    level: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiFollowUpArgs {
    node_id: i64,
    section_id: String,
    conversation_id: Option<String>,
    question: String,
    #[serde(default)]
    level: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiFollowUpPreviewArgs {
    node_id: i64,
    section_id: String,
    conversation_id: Option<String>,
    question: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiAnnotationAddArgs {
    node_id: i64,
    snippet: String,
    note: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiSummaryArgs {
    project_id: i64,
    #[serde(default)]
    level: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AiSessionsArgs {
    node_id: i64,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QuickOpenArgs {
    query: String,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecentChangesArgs {
    project_id: i64,
    limit: Option<usize>,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GlossaryArgs {
    terms: Vec<String>,
}

/// A project an AI app may have summarised whole: one of its projects, holding no project
/// it wasn't given (that one's files would be sent too).
fn whole_project(
    state: &AppState,
    agent: &AutomationAgentSummary,
    project_id: i64,
) -> Result<(), String> {
    ensure_automation_project(agent, project_id)?;
    let project = crate::project_get(state, project_id)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    if db_projects(state)?.into_iter().any(|(id, path)| {
        !agent.project_ids.contains(&id)
            && path != project.path
            && crate::ai_requests::same_or_inside(&path, &project.path)
    }) {
        return Err(
            "That project holds another project this app wasn't given, so it can't be summarised whole. Ask about its files one by one."
                .to_string(),
        );
    }
    Ok(())
}

/// An item only the app's projects hold (not also a project it wasn't given, such as one
/// nested inside its own). Returns the app's project holding it.
fn own_item(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    node_id: i64,
) -> Result<i64, String> {
    let project_id = crate::resolve_agent_target_project(state, agent, db, node_id)?;
    not_shared_with_withheld(db, agent, node_id)?;
    Ok(project_id)
}

/// An item also held by a project the app wasn't given (one nested inside its own) keeps
/// its contents to that project. Shared with the CLI's `AgentReadBody`.
pub(crate) fn not_shared_with_withheld(
    db: &Db,
    agent: &AutomationAgentSummary,
    node_id: i64,
) -> Result<(), String> {
    if db
        .node_project_ids(node_id)
        .map_err(to_message)?
        .iter()
        .any(|id| !agent.project_ids.contains(id))
    {
        return Err(
            "That file also belongs to a project this app wasn't given, so it can't use it."
                .to_string(),
        );
    }
    Ok(())
}

/// A file an AI app may edit: in its projects only (not also in a project it wasn't
/// given, such as one nested inside its own), and shown normally (never a private,
/// protected or unreadable file).
fn editable_file(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    node_id: i64,
) -> Result<(), String> {
    let project_id = own_item(state, db, agent, node_id)?;
    // A file with other names (hard links) may also be a file of a project this app wasn't
    // given: neither its text nor a change to it goes through the app.
    refuse_other_names(Some(&crate::node_full_path(state, node_id)?))?;
    let preview = crate::file_preview(
        state,
        node_id,
        Some(project_id),
        PreviewMode::Source,
        Some(false),
        None,
    )?;
    if preview.state != hangar_core::PreviewState::Ready {
        return Err(
            "That file can't be edited by an AI app: it's private, protected or can't be shown as text."
                .to_string(),
        );
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanArgs {
    node_id: i64,
    action_label: String,
}

/// The dedicated AI tool behind an action, whose filtering an action reuses as it is.
fn dedicated_method(action: &str) -> Option<hangar_agent::AgentMethod> {
    Some(match action {
        "project_graph_map" => hangar_agent::AgentMethod::GetProjectGraph,
        "orphan_asset_candidates" => hangar_agent::AgentMethod::ListOrphanAssets,
        "node_orphan_status" => hangar_agent::AgentMethod::NodeOrphanStatus,
        "duplicate_candidates" => hangar_agent::AgentMethod::ListDuplicateCandidates,
        "confirm_duplicate_group" => hangar_agent::AgentMethod::ConfirmDuplicateGroup,
        "comments_for_node" => hangar_agent::AgentMethod::CommentsList,
        "comment_add" => hangar_agent::AgentMethod::CommentsAdd,
        "comment_edit" => hangar_agent::AgentMethod::CommentsEdit,
        _ => return None,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckArgs {
    project_id: i64,
    check_id: String,
    fingerprint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckRunArgs {
    project_id: i64,
    node_id: i64,
    check_id: String,
    fingerprint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckIdArgs {
    project_id: i64,
    check_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ToolArgs {
    project_id: i64,
    tool_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenToolArgs {
    project_id: i64,
    tool_id: Option<String>,
}

/// Actions whose first use the person approves in a Windows question, always asked in
/// the desktop (the program runs only after that).
const ASK_PERSON_FIRST: &[&str] = &[
    "set_ai_request_folder",
    "project_check_approve",
    "project_versions_delete",
    "projects_unregister",
    "ai_annotation_delete",
    // Their own Windows question (a new file, or one the desktop program shows).
    "project_review_receipt_export",
    "risk_report_export",
    "mark_project_reviewed",
    "background_startup_set",
    "shell_integration_set",
    "shell_open_default_apps",
    "ai_provider_models",
    "ai_local_discover",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RevealArgs {
    node_id: i64,
    project_id: Option<i64>,
    #[serde(default = "source_mode")]
    mode: PreviewMode,
}

/// Private files: read straight away when the person already allowed it, otherwise
/// queue the question for the desktop. The contents are only ever returned here, to
/// the app that asked; never queued, stored or audited.
fn call_private(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    // Private files are read only while Code Hangar is open on this PC: a permission
    // "until Code Hangar closes" ends when it closes, not hours later.
    if !db
        .desktop_open(now_ms, DESKTOP_OPEN_WITHIN_MS)
        .map_err(to_message)?
    {
        return Err("Code Hangar must be open on this PC to read private files.".to_string());
    }
    match action {
        "file_reveal" => {
            let reveal: RevealArgs = parse_automation_params(args.clone())?;
            let project_id = match reveal.project_id {
                Some(project_id) => {
                    ensure_automation_project_node(agent, db, project_id, reveal.node_id)?;
                    project_id
                }
                None => ensure_automation_node(agent, db, reveal.node_id)?,
            };
            // A project nested inside the app's that it wasn't given keeps its files, the
            // private ones included, even under "read every private file of <project>".
            not_shared_with_withheld(db, agent, reveal.node_id)?;
            // Nor does a file that has other names (hard links), one of which may be there:
            // asked before the file is read, and again before its text is handed over.
            let path = crate::node_full_path(state, reveal.node_id)?;
            refuse_other_names(Some(&path))?;
            // Not a private file: the ordinary preview is the answer.
            let preview = crate::file_preview(
                state,
                reveal.node_id,
                Some(project_id),
                reveal.mode.clone(),
                Some(false),
                None,
            )?;
            if preview.state == hangar_core::PreviewState::Ready {
                refuse_other_names(Some(&path))?;
                return to_value(preview);
            }
            // Would the person's own reveal show it? Read in memory only and thrown away:
            // if even a Yes could show nothing (too large, unsupported, a protected file the
            // person's reveal keeps hidden), say so without asking anyone.
            let probe = reveal_for_ai(
                state,
                reveal.node_id,
                Some(project_id),
                reveal.mode.clone(),
                Some(hangar_core::PreviewPolicy {
                    allow_sensitive_reveal: true,
                    relax_non_strong_protected_preview: false,
                }),
            )?;
            if probe.state != hangar_core::PreviewState::Ready {
                drop(probe);
                return to_value(preview);
            }
            drop(probe);
            let memberships: Vec<i64> = db
                .node_project_ids(reveal.node_id)
                .map_err(to_message)?
                .into_iter()
                .filter(|id| agent.project_ids.contains(id))
                .collect();
            if db
                .ai_private_grant_take(agent.id, reveal.node_id, &memberships, now_ms)
                .map_err(to_message)?
            {
                let revealed = reveal_for_ai(
                    state,
                    reveal.node_id,
                    Some(project_id),
                    reveal.mode,
                    Some(hangar_core::PreviewPolicy {
                        allow_sensitive_reveal: true,
                        relax_non_strong_protected_preview: false,
                    }),
                )?;
                refuse_other_names(Some(&path))?;
                return to_value(revealed);
            }
        }
        "allow_private_reads" => {
            let project: ProjectArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, project.project_id)?;
            if db
                .ai_private_project_allowed(agent.id, project.project_id, now_ms)
                .map_err(to_message)?
            {
                return Ok(json!({ "allowed": true }));
            }
        }
        other => {
            return Err(format!(
                "{other:?} isn't available to AI tools yet in this version of Code Hangar."
            ))
        }
    }
    // The person decides, in a Windows question the desktop shows.
    changes_allowed(db)?;
    let request = db
        .automation_agent_request_create(
            &NewAgentRequest {
                agent_id: Some(agent.id),
                agent_name: agent.name.clone(),
                kind: "ai_action".to_string(),
                payload_json: Some(json!({ "action": action, "args": args }).to_string()),
                detail: Some(format!("Read private files ({action})")),
                open_ai_request_limit: Some(10),
                expires_at_ms: Some(chrono::Utc::now().timestamp_millis() + QUEUED_ACT_EXPIRES_MS),
                ..Default::default()
            },
            expected_authority_epoch,
        )
        .map_err(to_message)?;
    Ok(json!({
        "status": "queued",
        "requestId": request.id,
        "kind": "ai_action",
        "summary": format!("Read private files ({action})"),
        "retry": { "action": action, "args": args },
        "message": "Code Hangar asks the person in Windows. After they say yes, call this again.",
    }))
}

/// The person's own reveal, for an AI app: never added to the person's recent items.
fn reveal_for_ai(
    state: &AppState,
    node_id: i64,
    project_id: Option<i64>,
    mode: PreviewMode,
    policy: Option<hangar_core::PreviewPolicy>,
) -> Result<hangar_core::FilePreview, String> {
    state
        .db()?
        .file_reveal_without_recent(node_id, project_id, mode, policy.unwrap_or_default())
        .map_err(to_message)
}

/// The Windows question for a private read the desktop is about to show, or `None` for
/// any other queued action.
pub(crate) fn private_question(
    state: &AppState,
    db: &Db,
    request: &AgentActionRequest,
) -> Result<Option<(String, String)>, String> {
    let call = queued_call(request)?;
    let app = crate::ai_requests::question_text(&request.agent_name);
    let text = crate::ai_requests::question_text;
    match call.action.as_str() {
        "mutation_final_remove_start" => {
            let args: EntryArgs = parse_automation_params(call.args.clone())?;
            let (path, together) = crate::ai_purge::entry_delete_summary(state, args.entry_id)?;
            let with = if together > 0 {
                format!("\n\nTogether with {together} more item(s) Code Hangar must delete with it (copies of the same file).")
            } else {
                String::new()
            };
            return Ok(Some((
                "Code Hangar: delete permanently what an AI app asked for?".to_string(),
                format!(
                    "{app} asks to delete this permanently from the recovery folder:\n\n{}{with}\n\nThis can't be undone. Yes deletes it for good. No keeps it.",
                    text(&path)
                ),
            )));
        }
        "mutation_delete_backup_start" => {
            let args: BackupIdArgs = parse_automation_params(call.args.clone())?;
            let facts = crate::mutation_delete_backup_check(state, args.backup_id)?;
            let warning = crate::backup_loss_warning(&facts);
            let only_copy = if warning.is_empty() {
                warning
            } else {
                format!("\n\n{warning}")
            };
            return Ok(Some((
                "Code Hangar: delete a backup an AI app asked for?".to_string(),
                format!(
                    "{app} asks to delete this backup permanently:\n\n{}\n{} files, {}{only_copy}\n\nThis can't be undone. Yes deletes it. No keeps it.",
                    text(&facts.folder),
                    facts.files,
                    crate::format_bytes_for_message(facts.bytes)
                ),
            )));
        }
        "set_ai_request_folder" => {
            let args: FolderSettingArgs = parse_automation_params(call.args.clone())?;
            let (title, message) =
                crate::ai_requests::ai_request_folder_question(state, &args.setting, &args.folder)?;
            return Ok(Some((
                title,
                format!(
                    "{app} asks for this. Files AI apps back up or move go to this folder.\n\n{message}"
                ),
            )));
        }
        "project_versions_delete" => {
            let args: VersionsDeleteArgs = parse_automation_params(call.args.clone())?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            return Ok(Some((
                "Code Hangar: delete previous versions an AI app asked for?".to_string(),
                format!(
                    "{app} asks to delete the previous versions Code Hangar kept of files in this project:\n\n{}\n\nYou can't put those versions back afterwards. The files themselves stay.\n\nYes deletes the previous versions. No keeps them.",
                    text(&project.path)
                ),
            )));
        }
        "projects_unregister" => {
            let args: UnregisterArgs = parse_automation_params(call.args.clone())?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            let notes = "Notes and comments kept on files in this folder come back if the folder is added again; its review history is removed. Every AI app, this one included, loses access to it.";
            return Ok(Some((
                "Code Hangar: remove a project an AI app asked about?".to_string(),
                format!(
                    "{app} asks to remove this project from Code Hangar's list:\n\n{}\n\nThe files on disk stay. {notes}\n\nYes removes it from the list. No keeps it.",
                    text(&project.path)
                ),
            )));
        }
        "ai_annotation_delete" => {
            let args: AnnotationArgs = parse_automation_params(call.args.clone())?;
            let path = crate::node_full_path(state, args.node_id)?;
            return Ok(Some((
                "Code Hangar: delete an AI note an AI app asked about?".to_string(),
                format!(
                    "{app} asks to delete an AI note on this file:\n\n{}\n\nYou can't get the note back afterwards. The file stays.\n\nYes deletes the note. No keeps it.",
                    text(&path)
                ),
            )));
        }
        _ => {}
    }
    if call.action == "project_check_approve" {
        let args: CheckArgs = parse_automation_params(call.args)?;
        let project = crate::project_get(state, args.project_id)?
            .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
        // The check as the asking app was shown it, so its fingerprint matches.
        let agent = db
            .automation_agent_by_id(
                request
                    .agent_id
                    .ok_or_else(|| "This request has no app.".to_string())?,
            )
            .map_err(to_message)?
            .ok_or_else(|| "The app that asked for this has lost its access.".to_string())?;
        let check = crate::project_checks_detect_for_agent(state, &agent, args.project_id)?
            .into_iter()
            .find(|check| check.id == args.check_id && check.fingerprint == args.fingerprint)
            .ok_or_else(|| {
                "That project check changed or is gone. Nothing was approved.".to_string()
            })?;
        let text = crate::ai_requests::question_text;
        return Ok(Some((
            "Code Hangar: let an AI app run a project check?".to_string(),
            format!(
                "{app} asks to approve this project check so it can run it:\n\nProject: {}\nCheck: {}\nCommand: {}\n\n{}\n\nThe command runs with your own permissions. It can read or change files and may use the internet. Code Hangar doesn't watch or undo what it does.\n\nYes approves it for this project until its manifest changes. No approves nothing.",
                text(&project.path),
                text(&check.label),
                text(&check.command_label),
                text(&check.risk_disclosure),
            ),
        )));
    }
    if ai_rule(&call.action) != Some(AiRule::Private) {
        return Ok(None);
    }
    // A permission lasts "until you close Code Hangar's window": with no window open,
    // nothing would end it, so it isn't asked for.
    if !state.main_window_open() {
        return Err(
            "Open Code Hangar's window to allow reading private files. Nothing was allowed."
                .to_string(),
        );
    }
    match call.action.as_str() {
        "file_reveal" => {
            let args: RevealArgs = parse_automation_params(call.args)?;
            let path =
                crate::ai_requests::question_text(&crate::node_full_path(state, args.node_id)?);
            Ok(Some((
                "Code Hangar: let an AI app read a private file?".to_string(),
                format!("{app} asks to read what's inside this private file:\n\n{path}\n\nIts contents, passwords included, go to {app} and may be sent to its online service. Code Hangar keeps no copy.\n\nYes lets {app} read it once, in the next 2 minutes. No shows nothing."),
            )))
        }
        "allow_private_reads" => {
            let args: ProjectArgs = parse_automation_params(call.args)?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            let _ = db;
            let path = crate::ai_requests::question_text(&project.path);
            Ok(Some((
                "Code Hangar: let an AI app read private files until you close its window?".to_string(),
                format!("{app} asks to read what's inside the private files of this project, until you close Code Hangar's window:\n\n{path}\n\nTheir contents, passwords included, go to {app} and may be sent to its online service. Files in .ssh folders stay hidden.\n\nYes allows it until you close Code Hangar's window. No shows nothing."),
            )))
        }
        _ => Ok(None),
    }
}

/// Actions that wait for a running scan before they touch files.
const FILE_WORK: &[&str] = &[
    "mutation_backup_start",
    "mutation_restore_start",
    "write_file_content",
    "mutation_final_remove_start",
    "mutation_delete_backup_start",
    "edit_snapshot_restore",
    "undo_ai_edit_session",
    "apply_value_edit",
    "project_versions_delete",
    "projects_unregister",
    "mutation_restore_to_folder_start",
    "apply_ai_suggestion",
];

/// A file action an AI app asked for doesn't wait behind a running scan while holding
/// the policy lock (that would hold up Pause): it is refused, and the app tries again.
fn file_work_free(state: &AppState, action: &str) -> Result<(), String> {
    if FILE_WORK.contains(&action) && state.inventory_mutation_gate.try_write().is_err() {
        return Err(
            "Code Hangar is scanning or changing files right now. Try again in a moment. Nothing changed."
                .to_string(),
        );
    }
    Ok(())
}

/// The scope a queued action needs, checked again when the desktop carries it out.
pub(crate) fn queued_scope(request: &AgentActionRequest) -> Result<&'static str, String> {
    let call = queued_call(request)?;
    Ok(offered(&call.action)?.scope)
}

fn queued_call(request: &AgentActionRequest) -> Result<ActionCall, String> {
    let payload = request
        .payload_json
        .as_deref()
        .ok_or_else(|| "This request has no action.".to_string())?;
    serde_json::from_str(payload).map_err(|_| "This request's action can't be read.".to_string())
}

/// Carry out a queued action in the running desktop, for the app that asked, with every
/// check repeated against its access now.
pub(crate) fn execute_queued(
    state: &AppState,
    db: &Db,
    request: &AgentActionRequest,
) -> Result<Option<String>, String> {
    // Carried out only while Code Hangar runs (near
    // the clock is enough), never once it is quitting, and never from an earlier session
    // (entries the person keeps in their own lists aside).
    desktop_must_be_running(state)?;
    if !crate::ai_purge::is_purge(request)
        && !is_key_entry(request)
        && filed_before_this_session(request)
    {
        return Err(FILED_BEFORE_THIS_SESSION.to_string());
    }
    let call = queued_call(request)?;
    let action = offered(&call.action)?;
    let agent_id = request
        .agent_id
        .ok_or_else(|| "This request has no app.".to_string())?;
    let agent = db
        .automation_agent_by_id(agent_id)
        .map_err(to_message)?
        .filter(|agent| agent.enabled)
        .ok_or_else(|| "The app that asked for this has lost its access.".to_string())?;
    ensure_automation_scope(&agent, action.scope)?;
    file_work_free(state, action.name)?;
    if ai_rule(action.name) == Some(AiRule::Private) {
        let now_ms = chrono::Utc::now().timestamp_millis();
        match action.name {
            "file_reveal" => {
                let args: RevealArgs = parse_automation_params(call.args)?;
                crate::resolve_agent_target_project(state, &agent, db, args.node_id)?;
                db.ai_private_grant_add(
                    agent.id,
                    Some(args.node_id),
                    None,
                    now_ms + PRIVATE_FILE_GRANT_MS,
                )
                .map_err(to_message)?;
            }
            "allow_private_reads" => {
                let args: ProjectArgs = parse_automation_params(call.args)?;
                ensure_automation_project(&agent, args.project_id)?;
                db.ai_private_grant_add(
                    agent.id,
                    None,
                    Some(args.project_id),
                    now_ms + PRIVATE_PROJECT_GRANT_MS,
                )
                .map_err(to_message)?;
            }
            other => return Err(format!("{other:?} can't be allowed this way.")),
        }
        // Only the decision is recorded here, never a file's contents.
        return Ok(Some(json!({ "allowed": true }).to_string()));
    }
    let epoch = db
        .automation_authority_epoch(agent.id)
        .map_err(to_message)?
        .ok_or_else(|| "The app that asked for this has lost its access.".to_string())?;
    let outcome = run_action(state, db, &agent, epoch, action.name, call.args)?;
    Ok(Some(outcome.to_string()))
}

// ---- Arguments of the other app actions.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DiscoveryArgs {
    limit: Option<usize>,
    include_technical_candidates: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeepScanArgs {
    root_path: String,
    limit: Option<usize>,
    include_technical_candidates: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LostArgs {
    project_id: i64,
    min_size_bytes: Option<u64>,
    stale_preset: Option<String>,
    signals: Option<Vec<String>>,
    keyword: Option<String>,
    include_partial: Option<bool>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PresetsArgs {
    presets_json: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InvestigationArgs {
    investigation_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GitChangesArgs {
    project_id: i64,
    file_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LedgerArgs {
    project_id: i64,
    limit: Option<usize>,
    entry_id: Option<i64>,
    file_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VisibleSessionsArgs {
    project_id: Option<i64>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionChangeArgs {
    project_id: i64,
    path: String,
    file_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VisibleSessionChangesArgs {
    path: String,
    file_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecapArgs {
    project_id: i64,
    #[serde(default)]
    session_paths: Vec<String>,
    file_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReceiptArgs {
    project_id: i64,
    #[serde(default)]
    session_paths: Vec<String>,
    scope: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WatcherArgs {
    focused_project_id: Option<i64>,
    current_node_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanExportArgs {
    node_id: i64,
    action_label: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestoreFolderArgs {
    entry_id: i64,
    destination_root: String,
}

// Without online AI (the AI app's server) the arguments are only checked; the window reads them.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeSetArgs {
    project_id: i64,
    #[serde(default)]
    session_paths: Vec<String>,
    source_mode: String,
    #[serde(default)]
    level: String,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeSetPreviewArgs {
    project_id: i64,
    #[serde(default)]
    session_paths: Vec<String>,
    source_mode: String,
    file_path: Option<String>,
    edit_index: Option<usize>,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExplainChangeArgs {
    project_id: i64,
    #[serde(default)]
    session_paths: Vec<String>,
    source_mode: String,
    file_path: String,
    edit_index: usize,
    #[serde(default)]
    level: String,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KeyStatusArgs {
    slot: Option<String>,
    address: Option<String>,
}

// Read only by Jev's local assessment (online AI with local intelligence).
#[cfg_attr(
    not(all(feature = "online_ai", feature = "local_intelligence")),
    allow(dead_code)
)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanJobArgs {
    plan_job_id: String,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionPreviewArgs {
    plan_job_id: String,
    ask: Option<String>,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionSendArgs {
    plan_job_id: String,
    approved: Value,
    send_id: Option<String>,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionCancelArgs {
    plan_job_id: String,
    send_id: Option<String>,
}

#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProposalArgs {
    proposal_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShellArgs {
    markdown_registered: bool,
    context_menu_registered: bool,
}

// ---- Arguments of files outside the projects and conversations.

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseReadArgs {
    path: String,
    #[serde(default = "source_mode")]
    mode: PreviewMode,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseFolderArgs {
    root: String,
    relative_path: Option<String>,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseLinkArgs {
    root: String,
    from_path: String,
    target: String,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseReviewArgs {
    path: String,
    content: String,
    expected_hash: String,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseSaveArgs {
    path: String,
    content: String,
    expected_hash: String,
    reviewed_after_hash: String,
    draft_saved_at: Option<String>,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseVersionArgs {
    path: String,
    version_id: i64,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseVersionRestoreArgs {
    path: String,
    version_id: i64,
    expected_hash: String,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseOldCopyArgs {
    path: String,
    depth: u32,
    old_hash: String,
    location: Option<String>,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseOldCopyRestoreArgs {
    path: String,
    depth: u32,
    old_hash: String,
    expected_hash: String,
    location: Option<String>,
}

// Checked for its shape here; the desktop program reads the values.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LooseDraftSaveArgs {
    path: String,
    base_hash: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OnArgs {
    on: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalLinkArgs {
    project_id: i64,
    from_node_id: i64,
    target: String,
}

/// The file a loose-file action names: one an AI app may use ([`crate::ai_requests::check_loose_path`]),
/// and never a private or protected one (by its name or its place).
fn loose_file(state: &AppState, db: &Db, path: &str) -> Result<(), String> {
    let real = crate::ai_requests::check_loose_path(state, db, path)?;
    if restore_would_reveal(&real) || restore_would_reveal(path) {
        return Err(
            "That file is private or protected, so Code Hangar never hands its contents to an AI app or changes it for one. Nothing was read or changed."
                .to_string(),
        );
    }
    Ok(())
}

/// A folder of the Viewer: the folder opened, and the folder inside it the app asks about.
fn loose_folder(
    state: &AppState,
    db: &Db,
    root: &str,
    relative: Option<&str>,
) -> Result<(), String> {
    loose_file(state, db, root)?;
    if let Some(relative) = relative.map(str::trim).filter(|value| !value.is_empty()) {
        // No drive, no leading separator and no `..` (or a name Windows reads as one).
        let climbs = relative
            .split(['/', '\\'])
            .any(|part| !part.is_empty() && part.trim_end_matches(['.', ' ']).is_empty());
        if relative.contains(':') || relative.starts_with(['/', '\\']) || climbs {
            return Err("relativePath must stay inside the folder. Nothing was read.".to_string());
        }
        loose_file(
            state,
            db,
            &format!("{}\\{relative}", root.trim_end_matches(['\\', '/'])),
        )?;
    }
    Ok(())
}

/// The checks of an action on files outside the projects, before it is queued and again
/// before the desktop carries it out. `Ok(None)` when `action` isn't one of them.
fn check_loose(
    state: &AppState,
    db: &Db,
    action: &str,
    args: &Value,
) -> Result<Option<()>, String> {
    let args = args.clone();
    match action {
        "standalone_show"
        | "standalone_project_suggestion"
        | "standalone_versions"
        | "standalone_old_copies"
        | "standalone_draft_read"
        | "standalone_draft_continue_older"
        | "standalone_interrupted_keep" => {
            let args: PathArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_read" | "open_local_file_preview" => {
            let args: LooseReadArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_list_folder" => {
            let args: LooseFolderArgs = parse_automation_params(args)?;
            loose_folder(state, db, &args.root, args.relative_path.as_deref())?;
        }
        "explorer_list" => {
            let args: PathArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_resolve_link" => {
            let args: LooseLinkArgs = parse_automation_params(args)?;
            loose_folder(state, db, &args.root, None)?;
            loose_file(state, db, &args.from_path)?;
        }
        "standalone_review" => {
            let args: LooseReviewArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_save" => {
            let args: LooseSaveArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_version_compare" => {
            let args: LooseVersionArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_version_restore" => {
            let args: LooseVersionRestoreArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_old_copy_compare" => {
            let args: LooseOldCopyArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_old_copy_restore" => {
            let args: LooseOldCopyRestoreArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        "standalone_draft_save" => {
            let args: LooseDraftSaveArgs = parse_automation_params(args)?;
            loose_file(state, db, &args.path)?;
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

/// Carry out a loose-file action in the desktop program, for this app, after its checks. The
/// answer is checked again here: a file the Viewer reached under another name (a hard link)
/// isn't handed over, and a link's target must be a file the app may use.
fn run_loose(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    check_loose(state, db, action, &args)?
        .ok_or_else(|| format!("{action:?} isn't a Viewer action."))?;
    // Every action that hands back a file's text (or text kept for it) refuses a file with
    // other names (hard links): one may be in a project this app wasn't given. Checked
    // before and again after, so a name added meanwhile still keeps the text back.
    let gives_text = LOOSE_TEXT_ACTIONS.contains(&action);
    let text_path = args["path"].as_str().map(str::to_string);
    if gives_text {
        refuse_other_names(text_path.as_deref())?;
    }
    let mut forwarded = args;
    forwarded["agentId"] = json!(agent.id);
    // The window says which app showed a file (standalone_show).
    forwarded["appName"] = json!(crate::ai_app_activity::app_display_name(&agent.name));
    let answer = run_in_desktop(agent, action, forwarded)?;
    match action {
        "standalone_read" => {
            if answer["facts"]["otherNames"].as_u64().unwrap_or(0) > 0 {
                return Err(
                    "This file has other names (hard links), which may be in a project this app wasn't given, so Code Hangar doesn't hand it over. Nothing was read."
                        .to_string(),
                );
            }
        }
        "standalone_resolve_link" => {
            if let Some(path) = answer["path"].as_str() {
                loose_file(state, db, path)?;
            }
        }
        "explorer_list" => {
            let mut answer = answer;
            explorer_listing_for_app(&mut answer, agent);
            return Ok(answer);
        }
        _ => {}
    }
    if gives_text {
        refuse_other_names(text_path.as_deref())?;
    }
    Ok(answer)
}

/// What an AI app gets of an Explorer listing: no private or protected item, and
/// project ids only for its own projects (another app's project is just a folder).
fn explorer_listing_for_app(answer: &mut Value, agent: &AutomationAgentSummary) {
    let own = |value: &Value| {
        value
            .as_i64()
            .is_some_and(|id| agent.project_ids.contains(&id))
    };
    if !own(&answer["projectId"]) {
        answer["projectId"] = Value::Null;
    }
    if let Some(entries) = answer["entries"].as_array_mut() {
        entries.retain(|entry| {
            entry["path"]
                .as_str()
                .is_some_and(|path| !restore_would_reveal(path))
        });
        for entry in entries.iter_mut() {
            if !own(&entry["projectId"]) {
                entry["projectId"] = Value::Null;
            }
        }
    }
}

/// The Viewer actions whose answer holds a file's text, or text kept for it (old copies,
/// versions, a draft).
const LOOSE_TEXT_ACTIONS: &[&str] = &[
    "standalone_read",
    "open_local_file_preview",
    "standalone_review",
    "standalone_version_compare",
    "standalone_old_copy_compare",
    "standalone_draft_read",
];

const OTHER_NAMES_REFUSAL: &str = "This file has other names (hard links), which may be in a project this app wasn't given, so Code Hangar doesn't hand it over. Nothing was read.";
const HAD_OTHER_NAMES: &str = "This file had other names (hard links) when these changes were saved, and one may be in a project this app wasn't given, so Code Hangar doesn't hand the changes over.";
const UNKNOWN_NAMES_REFUSAL: &str = "Code Hangar couldn't check whether this file has other names (hard links), so it doesn't hand it over to an app. Nothing was read.";

/// A file reachable under other names (hard links) isn't handed to an AI app.
pub(crate) fn refuse_other_names(path: Option<&str>) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    // An example file isn't on the disk: its text comes with the program.
    if path.starts_with("fixture://") {
        return Ok(());
    }
    let path = std::path::Path::new(path);
    // A missing file has no contents to hand over; the read itself says it's missing.
    if matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    refuse_other_names_of(&hangar_fs::inspect_path_identity(path))
}

fn refuse_other_names_of(identity: &hangar_core::FileIdentity) -> Result<(), String> {
    match identity.link_count {
        Some(0 | 1) => Ok(()),
        Some(_) => Err(OTHER_NAMES_REFUSAL.to_string()),
        // An online-only file is never read, so none of its contents can go out.
        None if identity.reparse_kind.as_deref() == Some("cloud_placeholder") => Ok(()),
        // Unknown isn't "none": another name could be in a project this app wasn't given.
        None => Err(UNKNOWN_NAMES_REFUSAL.to_string()),
    }
}

/// The AI conversations on this PC, with or without the ones of no project and the agents'
/// own. Finding them can take a long time.
#[cfg(not(test))]
fn conversations_on_this_pc(
    state: &AppState,
    loose: bool,
    agents: bool,
) -> Result<Vec<hangar_core::SessionDiscoveryCandidate>, String> {
    Ok(crate::project_session_inventory(
        state,
        // Only the conversations are used, so no other found folder is measured.
        Some(1),
        Some(5_000),
        Some(loose),
        Some(agents),
        Some(false),
    )?
    .sessions)
}

/// A test runs on somebody's PC: it sees only the conversations it made up.
#[cfg(test)]
fn conversations_on_this_pc(
    _state: &AppState,
    _loose: bool,
    _agents: bool,
) -> Result<Vec<hangar_core::SessionDiscoveryCandidate>, String> {
    Ok(made_up_conversations::read())
}

#[cfg(test)]
pub(crate) mod made_up_conversations {
    use std::cell::{Cell, RefCell};

    thread_local! {
        static LIST: RefCell<Vec<hangar_core::SessionDiscoveryCandidate>> =
            const { RefCell::new(Vec::new()) };
        static TIMES_READ: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn set(list: Vec<hangar_core::SessionDiscoveryCandidate>) {
        LIST.set(list);
    }

    pub(crate) fn times_read() -> usize {
        TIMES_READ.get()
    }

    pub(super) fn read() -> Vec<hangar_core::SessionDiscoveryCandidate> {
        TIMES_READ.set(TIMES_READ.get() + 1);
        LIST.with_borrow(Clone::clone)
    }
}

/// The AI conversations the person's conversation list shows now: the same inventory, with
/// the options the person turned on (ones without a project, agents' chats) and no others.
fn visible_sessions(
    state: &AppState,
) -> Result<Vec<hangar_core::SessionDiscoveryCandidate>, String> {
    let (loose, agents) = crate::session_view_options(state)?;
    conversations_on_this_pc(state, loose, agents)
}

/// A conversation the person's list shows now.
fn visible_session(state: &AppState, path: &str) -> Result<(), String> {
    if visible_sessions(state)?
        .iter()
        .any(|session| session.path.eq_ignore_ascii_case(path.trim()))
    {
        Ok(())
    } else {
        Err("That isn't a conversation Code Hangar's conversation list shows now (sessions_visible lists them). Nothing was read.".to_string())
    }
}

/// The projects a conversation the person's list shows now links to.
fn visible_session_links(state: &AppState, path: &str) -> Result<Vec<i64>, String> {
    visible_sessions(state)?
        .into_iter()
        .find(|session| session.path.eq_ignore_ascii_case(path.trim()))
        .map(|session| session.linked_registered_project_ids)
        .ok_or_else(|| "That isn't a conversation Code Hangar's conversation list shows now (sessions_visible lists them). Nothing was read.".to_string())
}

/// A conversation's recorded changes as an AI app may see them: only files inside its own
/// projects (the deepest project holding a file decides, as for every path), and never a
/// private or protected one, by the same rules as the project review's ledger. A path the
/// conversation recorded relative to its folder is read against the linked projects the app
/// has; one that can't be placed is left out. What is left out is counted, never named.
pub(crate) fn app_safe_change_set(
    state: &AppState,
    agent: &AutomationAgentSummary,
    links: &[i64],
    change_set: hangar_core::SessionChangeSet,
) -> Result<hangar_core::SessionChangeSet, String> {
    let projects = db_projects(state)?;
    let linked_roots: Vec<&str> = projects
        .iter()
        .filter(|(id, _)| links.contains(id) && agent.project_ids.contains(id))
        .map(|(_, path)| path.as_str())
        .collect();
    // The deepest project holding `path`: its id and folder.
    let owner = |path: &str| -> Option<(i64, &str)> {
        projects
            .iter()
            .filter(|(_, root)| crate::ai_requests::same_or_inside(path, root))
            .max_by_key(|(_, root)| crate::ai_requests::path_key(root).len())
            .map(|(id, root)| (*id, root.as_str()))
    };
    let allowed = |recorded: &str| -> bool {
        let candidates: Vec<String> = if std::path::Path::new(recorded).is_absolute() {
            vec![recorded.to_string()]
        } else if recorded.starts_with(['/', '\\', '~']) || recorded.contains(':') {
            // Rooted elsewhere (`/home/...` from WSL, `\x`, `~/x`, `C:x`): never read as if
            // it were inside one of the app's projects.
            Vec::new()
        } else {
            linked_roots
                .iter()
                .map(|root| format!("{}\\{recorded}", root.trim_end_matches(['\\', '/'])))
                .collect()
        };
        candidates.iter().any(|candidate| {
            let Some((project_id, root)) = owner(candidate) else {
                return false;
            };
            if !agent.project_ids.contains(&project_id) {
                return false;
            }
            let key = crate::ai_requests::path_key(candidate);
            let root_key = crate::ai_requests::path_key(root);
            let relative = key
                .get(root_key.len()..)
                .unwrap_or_default()
                .trim_start_matches('\\')
                .replace('\\', "/");
            !hangar_protect::is_sensitive_path(&relative)
                && hangar_protect::protected_level_for_path(&relative).is_none()
                && !hangar_protect::is_heavy_or_protected_container_path(&relative)
                && !hangar_protect::is_sensitive_path(candidate)
                && !restore_would_reveal(candidate)
        })
    };
    let mut safe = change_set;
    let mut left_out = 0u64;
    safe.files.retain(|file| {
        let keep = allowed(&file.path);
        if !keep {
            left_out += file.edits.len() as u64;
        }
        keep
    });
    safe.omitted_records = safe.omitted_records.saturating_add(left_out);
    withhold_text_with_other_names(&mut safe, |path| {
        if std::path::Path::new(path).is_absolute() {
            return vec![std::path::PathBuf::from(path)];
        }
        linked_roots
            .iter()
            .map(|root| std::path::Path::new(root).join(path))
            .collect()
    });
    Ok(safe)
}

/// Said in place of the changes of a file whose text an app isn't handed.
const CHANGES_WITHHELD_LABEL: &str = "Changes not shown to this app";

/// A change list as an AI app may see it: a file with other names (hard links) is listed, but
/// none of its text is, since one of its names may be in a project the app wasn't given. Asked
/// after the files were read, so a name added meanwhile counts too. `on_disk` gives the files a
/// recorded path can name. The changes of one that is gone are what the project's own Git history
/// or conversation holds, unless they were saved while it had other names.
fn withhold_text_with_other_names(
    change_set: &mut hangar_core::SessionChangeSet,
    on_disk: impl Fn(&str) -> Vec<std::path::PathBuf>,
) {
    let mut left_out = 0u64;
    for file in &mut change_set.files {
        let had_other_names = std::mem::take(&mut file.had_other_names);
        let Some(refusal) = on_disk(&file.path)
            .iter()
            .find_map(|path| refuse_other_names(Some(&path.to_string_lossy())).err())
            .or_else(|| had_other_names.then(|| HAD_OTHER_NAMES.to_string()))
        else {
            continue;
        };
        left_out += file.edits.len() as u64;
        file.edits.clear();
        file.added_lines = 0;
        file.removed_lines = 0;
        file.reality = Some(hangar_core::SessionFileReality {
            status: "unverified".to_string(),
            label: CHANGES_WITHHELD_LABEL.to_string(),
            note: refusal,
            observed_ms: None,
        });
    }
    change_set.edit_count = change_set
        .files
        .iter()
        .map(|file| file.edits.len() as u64)
        .sum();
    change_set.added_lines = change_set.files.iter().map(|file| file.added_lines).sum();
    change_set.removed_lines = change_set.files.iter().map(|file| file.removed_lines).sum();
    change_set.omitted_records = change_set.omitted_records.saturating_add(left_out);
}

/// [`withhold_text_with_other_names`], for changes of one project.
pub(crate) fn withhold_text_from_app(
    change_set: &mut hangar_core::SessionChangeSet,
    project_root: &std::path::Path,
) {
    withhold_text_with_other_names(change_set, |path| {
        crate::project_review::authorized_change_path(project_root, path)
            .into_iter()
            .collect()
    });
}

/// Most found folders or conversations handed back at once.
const MOST_FOUND: usize = 200;

/// The AI conversations of one of the app's projects that it may read: every project each one
/// links to is the app's (a conversation is one unit, as for history search), and it links to
/// this project.
fn readable_sessions(
    state: &AppState,
    agent: &AutomationAgentSummary,
    project_id: i64,
) -> Result<Vec<hangar_core::SessionDiscoveryCandidate>, String> {
    let sessions = conversations_on_this_pc(state, false, true)?;
    let roots = crate::registered_roots_for_state(state)?;
    // Asked again for every conversation, from the disk as it is now: each folder is proved once
    // for this one pass, and nothing is kept for the next question.
    Ok(hangar_discovery::with_identities_kept(|| {
        sessions
            .into_iter()
            .filter(|session| {
                crate::automation_history_session_is_authorized(agent, project_id, session, &roots)
            })
            .collect()
    }))
}

/// Every conversation named is one the app may read for this project.
fn own_sessions(
    state: &AppState,
    agent: &AutomationAgentSummary,
    project_id: i64,
    paths: &[String],
) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    if paths.len() > 30 {
        return Err("Name at most 30 AI conversations.".to_string());
    }
    let readable = readable_sessions(state, agent, project_id)?;
    for path in paths {
        if !readable
            .iter()
            .any(|session| session.path.eq_ignore_ascii_case(path.trim()))
        {
            return Err(
                "That AI conversation isn't one of this project's alone (it may also be about a project this app wasn't given), so this app can't use it."
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// What changed in a project, as an AI app may see it: one of its projects, holding no project
/// it wasn't given, with conversations of its projects alone.
fn own_change_set(
    state: &AppState,
    agent: &AutomationAgentSummary,
    project_id: i64,
    session_paths: &[String],
    source_mode: &str,
) -> Result<(), String> {
    whole_project(state, agent, project_id)?;
    match source_mode {
        "git" if !session_paths.is_empty() => {
            Err("Git changes take no AI conversations.".to_string())
        }
        "git" | "combined" => own_sessions(state, agent, project_id, session_paths),
        "session" if session_paths.len() == 1 => {
            own_sessions(state, agent, project_id, session_paths)
        }
        "session" => Err("Name exactly one AI conversation.".to_string()),
        _ => Err("sourceMode must be git, session or combined.".to_string()),
    }
}

/// A folder discovery found, as an AI app may see it: not in Code Hangar, not inside or around
/// a folder that is, and one roots_add would accept without the person (no question needed).
fn found_folder_for_app(
    state: &AppState,
    db: &Db,
    candidate: &hangar_core::ProjectDiscoveryCandidate,
) -> bool {
    !candidate.already_registered
        && candidate.existing_project_id.is_none()
        && candidate.overlap_kind == "none"
        && candidate.nested_under_registered.is_none()
        && candidate.contains_registered_roots.is_empty()
        && !crate::discovered_folder_needs_question(state, &candidate.path)
        && crate::ai_requests::check_folder_to_add(state, db, &candidate.path).is_ok()
}

/// A discovery report cut down to what an AI app may see: only folders it could add, and only
/// conversations of its own projects (their titles, taken from the conversation, need read_body).
fn discovery_for_app(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    report: hangar_core::ProjectDiscoveryReport,
) -> Result<Value, String> {
    let candidates: Vec<Value> = report
        .candidates
        .iter()
        .filter(|candidate| found_folder_for_app(state, db, candidate))
        .take(MOST_FOUND)
        .map(|candidate| {
            json!({
                "path": candidate.path,
                "displayName": candidate.display_name,
                "projectKind": candidate.project_kind,
                "confidence": candidate.confidence,
                "score": candidate.score,
                "sourceKinds": candidate.source_kinds,
                "signals": candidate.signals.iter().map(|signal| json!({
                    "kind": signal.kind,
                    "label": signal.label,
                    "confidence": signal.confidence,
                })).collect::<Vec<_>>(),
                "estimatedFiles": candidate.estimated_files,
                "estimatedBytes": candidate.estimated_bytes,
                "estimatePartial": candidate.estimate_partial,
            })
        })
        .collect();
    let roots = crate::registered_roots_for_state(state)?;
    let titles = crate::automation_may_read_contents(agent);
    let own_projects_only = |session: &&hangar_core::SessionDiscoveryCandidate| {
        session
            .linked_registered_project_ids
            .first()
            .is_some_and(|project_id| {
                crate::automation_history_session_is_authorized(agent, *project_id, session, &roots)
            })
    };
    let readable: Vec<_> = hangar_discovery::with_identities_kept(|| {
        let sessions = report.sessions.iter().filter(own_projects_only);
        sessions.take(MOST_FOUND).collect()
    });
    let sessions: Vec<Value> = readable
        .iter()
        .map(|session| {
            json!({
                "path": session.path,
                "displayName": titles.then_some(&session.display_name),
                "sourceKind": session.source_kind,
                "sourceLabel": session.source_label,
                "sessionKind": session.session_kind,
                "linkedRegisteredProjectIds": session.linked_registered_project_ids,
                "modifiedMs": session.modified_ms,
            })
        })
        .collect();
    Ok(json!({
        "foundFolders": candidates.len(),
        "candidates": candidates,
        "sessions": sessions,
        "durationMs": report.duration_ms,
    }))
}

/// Keep the first `limit` found folders of a cut-down discovery report. `foundFolders` goes on
/// saying how many there were.
fn keep_first(found: &mut Value, key: &str, limit: usize) {
    if let Some(list) = found.get_mut(key).and_then(Value::as_array_mut) {
        list.truncate(limit);
    }
}

/// Which AI's models an app may ask about: an address, or an AI on this PC. The Codex choice
/// names a program or a folder instead, which only the person sets.
fn provider_models_allowed(args: &ProviderArgs) -> Result<(), String> {
    let address = args.base_url.trim();
    if args.mode.trim().eq_ignore_ascii_case("codex")
        || address.starts_with('\\')
        || address.starts_with("//")
    {
        return Err(
            "Only the person can check that one, in Code Hangar › Settings › AI assistance. Nothing was contacted."
                .to_string(),
        );
    }
    Ok(())
}

/// What a second opinion would send can quote links from the project's files.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
fn second_opinion_text_allowed(agent: &AutomationAgentSummary) -> Result<(), String> {
    if crate::automation_may_read_contents(agent) {
        Ok(())
    } else {
        Err("What the second opinion would send can quote links from the project's files, so it needs \"Read file contents\" (Code Hangar › Settings › AI assistance).".to_string())
    }
}

/// What the app says the preview gave it. The desktop program checks it again, against the
/// request it builds itself, before it asks the person.
#[cfg(feature = "online_ai")]
fn approved_disclosure(approved: &Value) -> Result<crate::DecisionDisclosure, String> {
    serde_json::from_value(approved.clone()).map_err(|_| {
        "approved must be what decision_provider_preview gave. Nothing was sent.".to_string()
    })
}

#[cfg(not(feature = "online_ai"))]
fn approved_disclosure(_approved: &Value) -> Result<(), String> {
    Ok(())
}

fn own_plan_job(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    job_id: &str,
) -> Result<hangar_core::PlanPreviewStatus, String> {
    let status = crate::operation_plan_status(state, job_id.to_string())?;
    crate::resolve_agent_target_project(state, agent, db, status.target_node_id)?;
    Ok(status)
}

/// A scan of the app's projects, or of a folder it asked Code Hangar to look at.
fn own_scan_job(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    job_id: &str,
) -> Result<(), String> {
    let status = crate::scan_status(state, job_id.to_string())?;
    let mine = app_root_ids(db, agent)?;
    if status.root_ids.is_empty() {
        return Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string());
    }
    for root in &status.root_ids {
        // One of its projects, or the very scan an investigation of its own started.
        if !mine.contains(root) && !own_investigation_scan(agent, *root, job_id)? {
            return Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string());
        }
    }
    Ok(())
}

/// A folder of the app's projects to restore into, and a recovery item of its own.
fn own_restore_folder(
    state: &AppState,
    agent: &AutomationAgentSummary,
    entry_id: i64,
    destination: &str,
) -> Result<(), String> {
    own_recovery_entry(state, agent, entry_id)?;
    own_path(state, agent, destination)?;
    // A private or protected file (by its name, or by where it was: .git, .ssh) would land
    // where its name or place no longer hides it: only the person restores those.
    // (Its name goes with it; its place is what it would lose.)
    let facts = crate::mutation_restore_native_facts(state, entry_id, None)?;
    if restore_would_reveal(&facts.original_path) {
        return Err(
            "That item is private or protected (by its name or where it was), so only the person can restore it, in Code Hangar. Nothing was restored."
                .to_string(),
        );
    }
    crate::mutation_restore_folder_check(state, entry_id, destination.to_string())
}

/// An address an AI app may ask about a saved Jev key for: none (the slot's own), or the
/// address the second opinion is set to now.
#[cfg_attr(not(feature = "online_ai"), allow(dead_code))]
fn key_status_address_allowed(
    config: &hangar_core::SecondOpinionConfig,
    address: Option<&str>,
) -> Result<(), String> {
    let Some(address) = address.map(str::trim) else {
        return Ok(());
    };
    let configured = config
        .jev
        .as_ref()
        .map(|jev| jev.address.trim())
        .filter(|configured| !configured.is_empty());
    if configured.is_some_and(|configured| configured.eq_ignore_ascii_case(address)) {
        Ok(())
    } else {
        Err("Ask only about the address the second opinion is set to now (decision_provider_get), or leave address out.".to_string())
    }
}

/// Where an AI app may have Code Hangar save a summary or report: a plain full path ending in
/// the window's own kind of file (`extension`), never in a Startup folder (Windows would run
/// what lands there), a Git or key folder, or Windows' own folders. Windows still asks the
/// person, naming the app; an existing file is never replaced.
fn ai_export_path(path: &str, extension: &str) -> Result<(), String> {
    let refused = |why: &str| Err(format!("{why} Nothing was saved."));
    let Some(real) = crate::ai_requests::real_path(path) else {
        return refused("Use a full path on a drive of this PC, with full folder names.");
    };
    let key = real.to_lowercase();
    let parts: Vec<&str> = key.split('\\').collect();
    let file_extension = parts
        .last()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension);
    if file_extension != Some(extension) || parts.len() < 3 {
        return refused(&format!(
            "Save it as a .{extension} file inside a folder, as Code Hangar's window does."
        ));
    }
    export_place_allowed(&key).or_else(|why| refused(&why))?;
    // The folder it would land in as Windows resolves it: a plain-looking folder may be a
    // junction or link into a Startup folder, AppData or a key folder.
    let resolved = crate::ai_requests::resolved_path(&real)
        .map_err(|why| format!("{why} Nothing was saved."))?;
    export_place_allowed(&resolved.to_lowercase()).or_else(|why| refused(&why))
}

/// Why an export may not land at `key` (a lower-case full path), by the folders on its way.
fn export_place_allowed(key: &str) -> Result<(), String> {
    let parts: Vec<&str> = key.split('\\').collect();
    let folders = &parts[..parts.len().saturating_sub(1)];
    if folders
        .windows(3)
        .any(|three| three == ["start menu", "programs", "startup"])
    {
        return Err("Not into a Startup folder: Windows would open what lands there.".to_string());
    }
    if folders
        .iter()
        .any(|name| *name == ".git" || hangar_protect::is_credential_folder_name(name))
    {
        return Err("Not into a Git folder or a folder of sign-in keys.".to_string());
    }
    if crate::ai_requests::is_system_folder(key) {
        return Err(
            "Not into Windows' own folders (Windows, Program Files, ProgramData, AppData)."
                .to_string(),
        );
    }
    Ok(())
}

/// A path Code Hangar keeps private or protected: by its name (keys, tokens, `.env`) or its
/// place (`.git`, `.ssh`, AI apps' connection settings).
fn restore_would_reveal(path: &str) -> bool {
    hangar_protect::protected_level_for_path(path).is_some()
        || hangar_protect::is_strong_protected_path(path)
        || hangar_protect::is_ai_client_secret_config_path(path)
}

/// The checks a change's arguments get before it is queued: the same project, node and
/// folder checks the desktop repeats when it carries it out.
fn check_change(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    action: &str,
    args: &Value,
) -> Result<(), String> {
    if check_loose(state, db, action, args)?.is_some() {
        return Ok(());
    }
    match action {
        "reveal_session_external" | "show_conversation" => {
            let args: PathArgs = parse_automation_params(args.clone())?;
            visible_session(state, &args.path)
        }
        "show_project" | "show_what_changed" => {
            let args: ProjectArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "show_file" | "show_old_copies" => {
            let args: ShowNodeArgs = parse_automation_params(args.clone())?;
            shown_node(db, agent, &args).map(|_| ())
        }
        "show_recovery" => parse_automation_params::<NoArgs>(args.clone()).map(|_| ()),
        "show_loose_file" => {
            let args: PathArgs = parse_automation_params(args.clone())?;
            loose_file(state, db, &args.path)
        }
        "comment_add" => {
            let args: CommentAddArgs = parse_automation_params(args.clone())?;
            comment_writes_on(db)?;
            ensure_automation_project_node(agent, db, args.project_id, args.node_id)
        }
        "comment_edit" => {
            let args: CommentEditArgs = parse_automation_params(args.clone())?;
            comment_writes_on(db)?;
            let project_id = db
                .comment_project_id(args.comment_id)
                .map_err(to_message)?
                .ok_or_else(|| "Comment was not found.".to_string())?;
            ensure_automation_project(agent, project_id)
        }
        "standalone_set_keep_old_copy_next_to_file" => {
            parse_automation_params::<OnArgs>(args.clone()).map(|_| ())
        }
        "roots_add" => {
            let args: PathArgs = parse_automation_params(args.clone())?;
            crate::ai_requests::check_folder_to_add(state, db, &args.path)
        }
        "scan_start" => {
            let args: ProjectArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "mutation_backup_start" => {
            let args: NodeArgs = parse_automation_params(args.clone())?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id).map(|_| ())
        }
        "pin_item" | "unpin_item" => {
            let args: PinArgs = parse_automation_params(args.clone())?;
            match args.project_id {
                Some(project_id) => {
                    ensure_automation_project_node(agent, db, project_id, args.node_id)
                }
                None => {
                    crate::resolve_agent_target_project(state, agent, db, args.node_id).map(|_| ())
                }
            }
        }
        "roots_set_enabled" => {
            let args: RootEnabledArgs = parse_automation_params(args.clone())?;
            if app_root_ids(db, agent)?.contains(&args.root_id) {
                Ok(())
            } else {
                Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string())
            }
        }
        "set_ai_request_folder" => {
            let args: FolderSettingArgs = parse_automation_params(args.clone())?;
            crate::ai_requests::ai_request_folder_question(state, &args.setting, &args.folder)
                .map(|_| ())
        }
        "project_check_approve" => {
            let args: CheckArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "project_check_run" => {
            let args: CheckRunArgs = parse_automation_params(args.clone())?;
            ensure_automation_project_node(agent, db, args.project_id, args.node_id)
        }
        "project_check_revoke" => {
            let args: CheckIdArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "cli_tool_add" => {
            let args: ToolArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)?;
            ensure_known_cli_tool(&args.tool_id)
        }
        "cli_tool_remove" => {
            let args: ToolArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "open_project_cli" => {
            let args: OpenToolArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "edit_snapshot_restore" => {
            let args: SnapshotArgs = parse_automation_params(args.clone())?;
            let node_id = crate::edit_snapshot::snapshot_node_id(state, args.snapshot_id)?;
            editable_file(state, db, agent, node_id)
        }
        "undo_ai_edit_session" => {
            let args: UndoSessionArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "apply_value_edit" => {
            let args: ValueEditArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "reveal_node_external" => {
            let args: NodeArgs = parse_automation_params(args.clone())?;
            own_item(state, db, agent, args.node_id).map(|_| ())
        }
        "reveal_project_external" => {
            let args: ProjectArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "write_file_content" => {
            let args: WriteArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "mutation_restore_start" => {
            let args: EntryArgs = parse_automation_params(args.clone())?;
            own_recovery_entry(state, agent, args.entry_id)
        }
        "project_versions_delete" => {
            let args: VersionsDeleteArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "projects_unregister" => {
            let args: UnregisterArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "ai_annotation_delete" => {
            let args: AnnotationArgs = parse_automation_params(args.clone())?;
            own_item(state, db, agent, args.node_id).map(|_| ())
        }
        "mutation_final_remove_start" => {
            let entry: EntryArgs = parse_automation_params(args.clone())?;
            crate::ai_purge::entry_still_held(db, entry.entry_id)?;
            own_recovery_entry(state, agent, entry.entry_id)?;
            crate::ai_purge::not_asked_already(db, action, args)
        }
        "request_key_entry" => {
            let args: KeyEntryArgs = parse_automation_params(args.clone())?;
            key_entry_known(&args.entry)
        }
        "mutation_delete_backup_start" => {
            let backup: BackupIdArgs = parse_automation_params(args.clone())?;
            crate::ai_purge::own_backup(state, db, agent, backup.backup_id)?;
            crate::ai_purge::not_asked_already(db, action, args)
        }
        "ai_key_status"
        | "ai_glossary_state"
        | "internet_use_allowed"
        | "ai_provider_get"
        | "ai_general_options_get" => parse_automation_params::<NoArgs>(args.clone()).map(|_| ()),
        "ai_usage_status" => parse_automation_params::<UsageArgs>(args.clone()).map(|_| ()),
        "ai_explain_preview" | "ai_walkthrough_preview" | "ai_annotations_for_node" => {
            let args: NodeArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_explain_file" | "ai_review_file" => {
            let args: AiFileArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_explain_text" | "ai_review_text" => {
            let args: AiTextArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_rewrite_text" => {
            let args: AiRewriteArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_walkthrough_file" => {
            let args: AiWalkthroughArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_follow_up_preview" => {
            let args: AiFollowUpPreviewArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_follow_up" => {
            let args: AiFollowUpArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_annotation_add" => {
            let args: AiAnnotationAddArgs = parse_automation_params(args.clone())?;
            editable_file(state, db, agent, args.node_id)
        }
        "ai_summarize_project_preview" | "ai_summarize_project" => {
            let args: AiSummaryArgs = parse_automation_params(args.clone())?;
            whole_project(state, agent, args.project_id)
        }
        "ai_glossary_record" => parse_automation_params::<GlossaryArgs>(args.clone()).map(|_| ()),
        "open_node_external" => {
            let args: NodeArgs = parse_automation_params(args.clone())?;
            own_item(state, db, agent, args.node_id).map(|_| ())
        }
        "performance_set_mode" => parse_automation_params::<ModeArgs>(args.clone()).map(|_| ()),
        "set_wsl_scan_enabled" | "set_ai_glossary_enabled" => {
            parse_automation_params::<EnabledArgs>(args.clone()).map(|_| ())
        }
        "set_cli_ask_when_tool_updates" => {
            let args: EnabledArgs = parse_automation_params(args.clone())?;
            if !args.enabled {
                return Err(
                    "An AI app can turn this protection on, not off. The person can turn it off in Settings."
                        .to_string(),
                );
            }
            Ok(())
        }
        "ai_usage_set_soft_cap" => parse_automation_params::<SoftCapArgs>(args.clone()).map(|_| ()),
        "set_ai_move_delete_in_list" => {
            parse_automation_params::<InListArgs>(args.clone()).map(|_| ())
        }
        "internet_use_revoke" | "background_refresh_now" => {
            parse_automation_params::<NoArgs>(args.clone()).map(|_| ())
        }
        // ---- What only the desktop holds is checked again there.
        "project_discovery_report" => {
            parse_automation_params::<DiscoveryArgs>(args.clone()).map(|_| ())
        }
        "project_discovery_deep_scan" => {
            let args: DeepScanArgs = parse_automation_params(args.clone())?;
            crate::ai_requests::check_folder_to_add(state, db, &args.root_path)
        }
        "project_discovery_step"
        | "project_discovery_cancel"
        | "mutation_recovery_dashboard"
        | "mutation_progress_status"
        | "shell_integration_status"
        | "ai_codex_cancel"
        | "decision_provider_get"
        | "mutation_recycle_bin_open"
        | "shell_open_default_apps"
        | "ai_local_discover" => parse_automation_params::<NoArgs>(args.clone()).map(|_| ()),
        "investigate_folder" => {
            let args: PathArgs = parse_automation_params(args.clone())?;
            crate::ai_requests::check_folder_to_add(state, db, &args.path)
        }
        "investigation_report" => {
            parse_automation_params::<InvestigationArgs>(args.clone()).map(|_| ())
        }
        "save_lost_project_presets" => {
            parse_automation_params::<PresetsArgs>(args.clone()).map(|_| ())
        }
        "mark_project_reviewed" => {
            let args: ProjectArgs = parse_automation_params(args.clone())?;
            ensure_automation_project(agent, args.project_id)
        }
        "project_review_receipt_export" => {
            let args: ReceiptArgs = parse_automation_params(args.clone())?;
            ai_export_path(&args.path, "html")?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                "combined",
            )
        }
        "scan_cancel" | "operation_plan_status" | "operation_plan_cancel" => {
            parse_automation_params::<JobArgs>(args.clone()).map(|_| ())
        }
        "mutation_final_remove_batch_status" | "mutation_final_remove_batch_stop" => {
            parse_automation_params::<JobArgs>(args.clone()).map(|_| ())
        }
        "scan_resume_subtree" => {
            let args: NavArgs = parse_automation_params(args.clone())?;
            let target = db.subtree_scan_target(args.nav_id).map_err(to_message)?;
            ensure_automation_project(agent, target.project_id)?;
            if app_root_ids(db, agent)?.contains(&target.root_id) {
                Ok(())
            } else {
                Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string())
            }
        }
        "operation_plan_start" => {
            let args: PlanArgs = parse_automation_params(args.clone())?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            crate::validate_automation_action_label(&args.action_label).map(|_| ())
        }
        "risk_report_export" => {
            let args: PlanExportArgs = parse_automation_params(args.clone())?;
            ai_export_path(&args.path, "json")?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            crate::validate_automation_action_label(&args.action_label).map(|_| ())
        }
        "ai_change_set_preview" => {
            let args: ChangeSetPreviewArgs = parse_automation_params(args.clone())?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                &args.source_mode,
            )
        }
        "ai_narrate_session_changes" | "ai_review_change_set" => {
            let args: ChangeSetArgs = parse_automation_params(args.clone())?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                &args.source_mode,
            )
        }
        "ai_explain_change" => {
            let args: ExplainChangeArgs = parse_automation_params(args.clone())?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                &args.source_mode,
            )
        }
        "apply_ai_suggestion" => parse_automation_params::<ProposalArgs>(args.clone()).map(|_| ()),
        "ai_provider_models" => {
            let args: ProviderArgs = parse_automation_params(args.clone())?;
            provider_models_allowed(&args)
        }
        "decision_provider_key_status" => {
            parse_automation_params::<KeyStatusArgs>(args.clone()).map(|_| ())
        }
        "decision_provider_preview" => {
            parse_automation_params::<DecisionPreviewArgs>(args.clone())?;
            second_opinion_text_allowed(agent)
        }
        "decision_provider_send" => {
            let args: DecisionSendArgs = parse_automation_params(args.clone())?;
            approved_disclosure(&args.approved).map(|_| ())
        }
        "decision_provider_cancel" => {
            parse_automation_params::<DecisionCancelArgs>(args.clone()).map(|_| ())
        }
        "decision_start" | "decision_assessment" => {
            parse_automation_params::<PlanJobArgs>(args.clone()).map(|_| ())
        }
        "decision_status" | "decision_cancel" => {
            parse_automation_params::<JobArgs>(args.clone()).map(|_| ())
        }
        "mutation_restore_to_folder_start" => {
            let args: RestoreFolderArgs = parse_automation_params(args.clone())?;
            own_restore_folder(state, agent, args.entry_id, &args.destination_root)
        }
        "mutation_backup_folder_reveal" => {
            let args: BackupIdArgs = parse_automation_params(args.clone())?;
            crate::ai_purge::own_backup(state, db, agent, args.backup_id)
        }
        "background_startup_set" => {
            parse_automation_params::<EnabledArgs>(args.clone()).map(|_| ())
        }
        "shell_integration_set" => parse_automation_params::<ShellArgs>(args.clone()).map(|_| ()),
        other => Err(format!(
            "{other:?} isn't available to AI tools yet in this version of Code Hangar."
        )),
    }
}

/// Carry out one action. In the desktop, an action that acts is listed in the person's
/// running tasks while it runs ("<app>: <what>") and recorded in the app's history after.
fn run_action(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    let visible = state.ai_actions_here() && ai_action(action).is_some_and(acts);
    if !visible {
        return run_action_now(state, db, agent, expected_authority_epoch, action, args);
    }
    // Acts happen while Code Hangar runs, near the
    // clock included, never once it is quitting or restarting. Refused, and recorded as such.
    if let Err(error) = desktop_must_be_running(state) {
        let refused = Err(error);
        crate::ai_app_activity::record(db, agent, action, &refused);
        return refused;
    }
    // A significant act started while the window is hidden or minimized: a Windows notice
    // says so (names only), unless the person turned that off.
    // An act its checks refuse gets none: nothing will happen.
    crate::ai_app_activity::notice_started(state, db, agent, action, &args, || {
        check_change(state, db, agent, action, &args).is_ok()
    });
    let running = crate::ai_app_activity::Running::begin(agent, action);
    let outcome = run_action_now(state, db, agent, expected_authority_epoch, action, args);
    drop(running);
    crate::ai_app_activity::record(db, agent, action, &outcome);
    outcome
}

fn run_action_now(
    state: &AppState,
    db: &Db,
    agent: &AutomationAgentSummary,
    expected_authority_epoch: i64,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    // Every Windows question this causes was caused by this app: it names the app, and a
    // quick Yes is asked again (exports, opening a tool, sending text to an online AI).
    let _ai_caused = hangar_core::AiCausedQuestions::begin_for_app(&agent.name);
    // A Codex answer this starts is this app's: only it (or the person) can stop it.
    #[cfg(feature = "online_ai")]
    let _codex_owner = hangar_ai::codex_oauth::RequestOwner::begin(agent.id);
    match action {
        "projects_list" => {
            let _: NoArgs = parse_automation_params(args)?;
            let projects: Vec<_> = db
                .projects_list_lite()
                .map_err(to_message)?
                .into_iter()
                .filter(|project| agent.project_ids.contains(&project.id))
                .collect();
            to_value(projects)
        }
        "projects_list_lite" => {
            let _: NoArgs = parse_automation_params(args)?;
            let projects: Vec<_> = crate::projects_list_lite_current(state)?
                .into_iter()
                .filter(|project| agent.project_ids.contains(&project.id))
                .collect();
            to_value(projects)
        }
        "project_get" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::project_get(state, args.project_id)?)
        }
        "project_context_summary" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            // The README's title and excerpt and the run commands read from manifests are
            // file contents: only with read_body. Otherwise the card is built from file
            // names alone.
            if crate::automation_may_read_contents(agent) {
                to_value(crate::project_context_summary(&project.path))
            } else {
                to_value(crate::project_summary::project_context_summary_from_names(
                    &project.path,
                ))
            }
        }
        "project_context_files" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            // The main ones this app may see: a withheld project's docs never take their place.
            let files: Vec<_> = crate::project_context_files(state, args.project_id)?
                .into_iter()
                .filter(|file| not_shared_with_withheld(db, agent, file.node_id).is_ok())
                .take(crate::CONTEXT_FILES_FOR_APPS)
                .collect();
            Ok(json!({ "contextFiles": files, "contextCount": project.context_count }))
        }
        "project_nav_tree" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let items = db.project_item_count(args.project_id).map_err(to_message)?;
            if items > WHOLE_TREE_ITEMS {
                return Err(format!("This project has {items} files and folders, too many for one answer. Go folder by folder with project_nav_children (parentNavId), or straight to one with project_nav_path (path). Nothing was read."));
            }
            to_value(crate::project_nav_tree(state, args.project_id)?)
        }
        "project_nav_children" => {
            let args: NavChildrenArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::project_nav_children(
                state,
                args.project_id,
                args.parent_nav_id,
                args.limit.map(|limit| limit.min(500)),
                args.offset,
            )?)
        }
        "project_nav_path" => {
            let args: NavPathArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let node_id = match (args.node_id, args.path.as_deref()) {
                (Some(node_id), None) => node_id,
                (None, Some(path)) => node_at_path(db, args.project_id, path)?,
                _ => return Err("Give nodeId or path: one of the two.".to_string()),
            };
            ensure_automation_project_node(agent, db, args.project_id, node_id)?;
            to_value(crate::project_nav_path(state, args.project_id, node_id)?)
        }
        "project_git_status" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::project_git_status(state, args.project_id)?)
        }
        "projects_location_check" => {
            let _: NoArgs = parse_automation_params(args)?;
            // Only this app's projects are looked at, never the others'.
            let mut ids = agent.project_ids.to_vec();
            ids.sort_unstable();
            // A project removed meanwhile is simply left out.
            let locations: Vec<_> = ids
                .into_iter()
                .filter_map(|id| crate::project_location_check(state, id).ok())
                .map(|location| location_for_app(state, agent, location))
                .collect::<Result<_, _>>()?;
            to_value(locations)
        }
        "project_location_check" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let location = crate::project_location_check(state, args.project_id)?;
            to_value(location_for_app(state, agent, location)?)
        }
        "folder_explanation" => {
            let args: NavArgs = parse_automation_params(args)?;
            // Looked up by nav id with no project check of its own: check the
            // explanation's project before returning anything.
            let explanation = crate::folder_explanation(state, args.nav_id)?
                .ok_or_else(|| "Code Hangar has no explanation for that folder.".to_string())?;
            ensure_automation_project(agent, explanation.project_id)?;
            to_value(explanation)
        }
        "node_full_path" => {
            let args: NodeArgs = parse_automation_params(args)?;
            ensure_automation_node(agent, db, args.node_id)?;
            to_value(crate::node_full_path(state, args.node_id)?)
        }
        "node_relationships" => {
            let args: ProjectNodeArgs = parse_automation_params(args)?;
            ensure_automation_project_node(agent, db, args.project_id, args.node_id)?;
            // The dedicated tool's answer: edges and issues in the app's projects only, and
            // evidence text only with read_body.
            to_value(crate::node_relationships_for_agent(
                state,
                agent,
                args.project_id,
                args.node_id,
            )?)
        }
        "file_preview" => {
            let args: PreviewArgs = parse_automation_params(args)?;
            let project_id = match args.project_id {
                Some(project_id) => {
                    ensure_automation_project_node(agent, db, project_id, args.node_id)?;
                    project_id
                }
                None => ensure_automation_node(agent, db, args.node_id)?,
            };
            not_shared_with_withheld(db, agent, args.node_id)?;
            // A file with other names (hard links) may also be a file of a project this app
            // wasn't given: its text isn't handed over, checked before and after the read.
            let path = crate::node_full_path(state, args.node_id)?;
            refuse_other_names(Some(&path))?;
            // No reveal policy: private and protected files stay hidden here, and the
            // read isn't added to the person's recent items.
            let preview = crate::file_preview(
                state,
                args.node_id,
                Some(project_id),
                args.mode,
                Some(false),
                None,
            )?;
            refuse_other_names(Some(&path))?;
            to_value(preview)
        }
        "search_documents" => {
            let args: SearchArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let request = crate::DocumentSearchRequest {
                query: args.query,
                project_id: Some(args.project_id),
                indexed_kind: args.indexed_kind,
                path_filter: args.path_filter,
                name_filter: args.name_filter,
                limit: args.limit.map(|limit| limit.min(200)),
                include_fixture_projects: false,
                performance_mode: None,
            };
            // Matching a file's text, its title or headings, and returning a snippet, all
            // read file contents: only with read_body. Otherwise only paths and file names
            // are searched, with no snippet.
            let mut found = if crate::automation_may_read_contents(agent) {
                crate::search_documents(state, request)?
            } else {
                crate::search_documents_by_name(state, request)?
            };
            // Snippets are file text: none from a project nested inside this one that the
            // app wasn't given.
            // Nor from a file with other names (hard links), one of which may be there.
            // The snippet is what the scan kept, so what the file was then counts too.
            let gives_text = crate::automation_may_read_contents(agent);
            let mut copied_text_may_go = crate::copied_text_gate(db);
            found.hits.retain(|hit| {
                not_shared_with_withheld(db, agent, hit.node_id).is_ok()
                    && (!gives_text || copied_text_may_go(hit.node_id))
            });
            to_value(found)
        }
        "scan_status" => {
            let args: JobArgs = parse_automation_params(args)?;
            to_value(crate::scan_status(state, args.job_id)?)
        }
        "roots_add" => {
            let args: PathArgs = parse_automation_params(args)?;
            crate::ai_requests::add_folder_now(state, db, Some(agent.id), &args.path)
        }
        "scan_start" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let root_id = db
                .projects_list_lite()
                .map_err(to_message)?
                .into_iter()
                .find(|project| project.id == args.project_id)
                .and_then(|project| project.scan_root_id)
                .ok_or_else(|| "Code Hangar can't scan that project right now.".to_string())?;
            let job = crate::scan_start(state, Some(vec![root_id]), None)?;
            Ok(json!({ "scanJob": job }))
        }
        "mutation_backup_start" => {
            let args: NodeArgs = parse_automation_params(args)?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            crate::ai_requests::backup_now(state, db, args.node_id)
        }
        "pin_item" | "unpin_item" => {
            let args: PinArgs = parse_automation_params(args)?;
            match args.project_id {
                Some(project_id) => {
                    ensure_automation_project_node(agent, db, project_id, args.node_id)?
                }
                None => {
                    crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
                }
            }
            if action == "pin_item" {
                crate::pin_item(state, args.node_id, args.item_kind, args.project_id)?;
            } else {
                crate::unpin_item(state, args.node_id, args.item_kind, args.project_id)?;
            }
            Ok(json!({ "done": true }))
        }
        // ---- Graph, unused files, duplicates, comments: the dedicated tools' own answers.
        name if dedicated_method(name).is_some() => {
            let method = dedicated_method(name).expect("checked above");
            // The comment writes check the app's authority generation, like the
            // dedicated tools do.
            crate::run_automation_method(state, db, agent, expected_authority_epoch, method, args)
        }
        // ---- Cleanup checks (they change nothing)
        "operation_plan_build" | "risk_report_build_for_target" | "mutation_preview_protected" => {
            let args: PlanArgs = parse_automation_params(args)?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            let label = crate::validate_automation_action_label(&args.action_label)?;
            match action {
                "operation_plan_build" => {
                    let mut plan = crate::operation_plan_build(state, args.node_id, label, None)?;
                    crate::redact_plan_to_grant(&mut plan, agent, &mut crate::copied_text_gate(db));
                    to_value(plan)
                }
                "risk_report_build_for_target" => {
                    let mut report =
                        crate::risk_report_build_for_target(state, args.node_id, label, None)?;
                    crate::redact_risk_report_to_grant(
                        &mut report,
                        agent,
                        &mut crate::copied_text_gate(db),
                    );
                    to_value(report)
                }
                _ => {
                    let plan = crate::operation_plan_build(state, args.node_id, label, None)?;
                    to_value(crate::mutation_preview_protected(state, plan)?)
                }
            }
        }
        "node_recoverable_summary" => {
            let args: NodeArgs = parse_automation_params(args)?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            to_value(
                db.target_only_recoverable_summary(args.node_id)
                    .map_err(to_message)?,
            )
        }
        // ---- Deleting Code Hangar's own data (only after the person's Windows Yes)
        "project_versions_delete" => {
            let args: VersionsDeleteArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let facts = crate::project_versions_delete_facts(
                state,
                Some(args.project_id),
                args.older_than_days,
            )?;
            let current = crate::project_versions_delete_revalidate(state, &facts)?;
            to_value(crate::project_versions_delete_confirmed(state, &current)?)
        }
        "projects_unregister" => {
            let args: UnregisterArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            // An AI app's request always keeps the notes: deleting them stays the person's.
            crate::projects_remove_from_list(state, args.project_id, true)?;
            Ok(json!({ "done": true }))
        }
        #[cfg(feature = "online_ai")]
        "ai_annotation_delete" => {
            let args: AnnotationArgs = parse_automation_params(args)?;
            own_item(state, db, agent, args.node_id)?;
            let facts = crate::ai_annotation_delete_facts(state, args.node_id, args.annotation_id)?;
            to_value(crate::ai_annotation_delete_confirmed(state, &facts)?)
        }
        // ---- Finding things
        "quick_open" => {
            let args: QuickOpenArgs = parse_automation_params(args)?;
            let wanted = args.limit.unwrap_or(20).clamp(1, 100);
            // Searched across every project, then kept to the app's: ask for more so the
            // app's own results aren't crowded out.
            let found: Vec<_> = crate::quick_open(state, args.query, Some(2000))?
                .into_iter()
                .filter(|item| agent.project_ids.contains(&item.project_id))
                .take(wanted)
                .collect();
            to_value(found)
        }
        "recent_file_changes" => {
            let args: RecentChangesArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let found: Vec<_> = crate::recent_file_changes(
                state,
                Some(args.project_id),
                Some(args.limit.unwrap_or(50).clamp(1, 200)),
            )?
            .into_iter()
            .filter(|change| change.project_id == args.project_id)
            .collect();
            to_value(found)
        }
        "comments_count_for_node" => {
            let args: NodeArgs = parse_automation_params(args)?;
            own_item(state, db, agent, args.node_id)?;
            to_value(crate::comments_count_for_node(state, args.node_id)?)
        }
        "project_review_checkpoints" => {
            let _: NoArgs = parse_automation_params(args)?;
            let may_read_contents = crate::automation_may_read_contents(agent);
            let found: Vec<_> = crate::project_review_checkpoints(state)?
                .into_iter()
                .filter(|checkpoint| agent.project_ids.contains(&checkpoint.project_id))
                .map(|mut checkpoint| {
                    // The Git fingerprint hashes the changed lines' text at review time:
                    // only with read_body. The date, the cut-off and the commit stay.
                    if !may_read_contents {
                        checkpoint.git_fingerprint = None;
                    }
                    checkpoint
                })
                .collect();
            to_value(found)
        }
        // ---- The app's own AI
        #[cfg(feature = "online_ai")]
        "ai_explain_preview" => {
            let args: NodeArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_explain_preview(state, args.node_id)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_explain_file" | "ai_review_file" => {
            let args: AiFileArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            let text = if action == "ai_explain_file" {
                crate::ai_explain_file(state, args.node_id, &args.level, "")?
            } else {
                crate::ai_review_file(state, args.node_id, &args.level, "")?
            };
            to_value(text)
        }
        #[cfg(feature = "online_ai")]
        "ai_explain_text" | "ai_review_text" => {
            let args: AiTextArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            let text = if action == "ai_explain_text" {
                crate::ai_explain_text(state, args.node_id, &args.snippet, &args.level, "")?
            } else {
                crate::ai_review_text(state, args.node_id, &args.snippet, &args.level, "")?
            };
            to_value(text)
        }
        #[cfg(feature = "online_ai")]
        "ai_rewrite_text" => {
            let args: AiRewriteArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            let proposal = crate::ai_rewrite_text(
                state,
                args.node_id,
                &args.snippet,
                &args.instruction,
                &args.level,
                // The person's chosen model: an AI app doesn't pick what is billed.
                "",
            )?;
            // Only this app may save it (apply_ai_suggestion).
            remember_owned(&AI_PROPOSALS, agent.id, proposal.proposal_id.clone())?;
            to_value(proposal)
        }
        #[cfg(feature = "online_ai")]
        "ai_walkthrough_preview" => {
            let args: NodeArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_walkthrough_preview(state, args.node_id)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_walkthrough_file" => {
            let args: AiWalkthroughArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_walkthrough_file(
                state,
                args.node_id,
                args.section_ids,
                &args.level,
                // The person's chosen model: an AI app doesn't pick what is billed.
                "",
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_follow_up_preview" => {
            let args: AiFollowUpPreviewArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_follow_up_preview(
                state,
                args.node_id,
                &args.section_id,
                args.conversation_id.as_deref(),
                &args.question,
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_follow_up" => {
            let args: AiFollowUpArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_follow_up(
                state,
                args.node_id,
                &args.section_id,
                args.conversation_id.as_deref(),
                &args.question,
                &args.level,
                // The person's chosen model: an AI app doesn't pick what is billed.
                "",
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_annotations_for_node" => {
            let args: NodeArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_annotations_for_node(state, args.node_id)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_annotation_add" => {
            let args: AiAnnotationAddArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_annotation_add(
                state,
                args.node_id,
                &args.snippet,
                &args.note,
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_summarize_project_preview" => {
            let args: AiSummaryArgs = parse_automation_params(args)?;
            whole_project(state, agent, args.project_id)?;
            to_value(crate::ai_summarize_project_preview(
                state,
                args.project_id,
                &args.level,
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_summarize_project" => {
            let args: AiSummaryArgs = parse_automation_params(args)?;
            whole_project(state, agent, args.project_id)?;
            to_value(crate::ai_summarize_project(
                state,
                args.project_id,
                &args.level,
                // The person's chosen model: an AI app doesn't pick what is billed.
                "",
            )?)
        }
        "ai_edit_sessions_for_node" => {
            let args: AiSessionsArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::ai_edit_sessions_for_node(
                state,
                args.node_id,
                args.limit.unwrap_or(20).min(100),
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_provider_get" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::ai_provider_get(state)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_general_options_get" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::ai_general_options_get(state)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_glossary_record" => {
            let args: GlossaryArgs = parse_automation_params(args)?;
            to_value(crate::ai_glossary_record(state, args.terms)?)
        }
        "open_node_external" => {
            let args: NodeArgs = parse_automation_params(args)?;
            own_item(state, db, agent, args.node_id)?;
            crate::open_node_external(state, args.node_id)?;
            Ok(json!({ "opened": true }))
        }
        "mutation_final_remove_start" => {
            let args: EntryArgs = parse_automation_params(args)?;
            crate::ai_purge::without_asking_on(db)?;
            crate::ai_purge::entry_still_held(db, args.entry_id)?;
            own_recovery_entry(state, agent, args.entry_id)?;
            let started = crate::ai_purge::delete_entry_now(state, args.entry_id, &|entry_id| {
                own_recovery_entry(state, agent, entry_id)
            })?;
            // Only this app sees its progress or stops it.
            if let Some(job_id) = started.get("jobId").and_then(Value::as_str) {
                remember_owned(&FINAL_REMOVE_JOBS, agent.id, job_id.to_string())?;
            }
            Ok(started)
        }
        "mutation_delete_backup_start" => {
            let args: BackupIdArgs = parse_automation_params(args)?;
            crate::ai_purge::without_asking_on(db)?;
            crate::ai_purge::own_backup(state, db, agent, args.backup_id)?;
            crate::ai_purge::delete_backup_now(state, args.backup_id)
        }
        // ---- Recovery
        "mutation_restorable_entries" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            // Projects nested inside this one that the app wasn't given keep their files.
            let nested: Vec<String> = db_projects(state)?
                .into_iter()
                .filter(|(id, path)| {
                    !agent.project_ids.contains(id)
                        && path != &project.path
                        && crate::ai_requests::same_or_inside(path, &project.path)
                })
                .map(|(_, path)| path)
                .collect();
            to_value(crate::mutation_restorable_entries(
                state,
                crate::RestorableEntriesScope::Folder {
                    root: project.path,
                    exclude_roots: nested,
                },
            )?)
        }
        "mutation_restore_start" => {
            let args: EntryArgs = parse_automation_params(args)?;
            own_recovery_entry(state, agent, args.entry_id)?;
            let token =
                crate::mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
            to_value(crate::mutation_restore_start(state, args.entry_id, token)?)
        }
        // ---- Editing files
        "file_edit_preview" => {
            let args: EditPreviewArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::file_edit_preview(
                state,
                args.node_id,
                &args.content,
                args.expected_content.as_deref(),
            )?)
        }
        "editable_values" => {
            let args: NodeArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::editable_values(state, args.node_id)?)
        }
        "edit_snapshots_for_node" => {
            let args: SnapshotListArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            let mut snapshots = to_value(crate::edit_snapshots_for_node_page(
                state,
                args.node_id,
                args.limit.unwrap_or(20).min(100),
                args.before_id,
            )?)?;
            // A content hash lets an app confirm a guess of the file's text: without
            // read_body each old copy keeps its dates, size and status, not its hashes.
            // Nothing an app sends back needs them (a restore names the snapshot id).
            if !crate::automation_may_read_contents(agent) {
                crate::withhold_json_field(&mut snapshots, &[], "blake3Before");
                crate::withhold_json_field(&mut snapshots, &[], "blake3After");
            }
            Ok(snapshots)
        }
        "edit_snapshot_compare" => {
            let args: SnapshotArgs = parse_automation_params(args)?;
            let node_id = crate::edit_snapshot::snapshot_node_id(state, args.snapshot_id)?;
            editable_file(state, db, agent, node_id)?;
            to_value(crate::edit_snapshot_compare(state, args.snapshot_id)?)
        }
        "edit_snapshot_restore" => {
            let args: SnapshotArgs = parse_automation_params(args)?;
            let node_id = crate::edit_snapshot::snapshot_node_id(state, args.snapshot_id)?;
            editable_file(state, db, agent, node_id)?;
            to_value(crate::edit_snapshot_restore(state, args.snapshot_id)?)
        }
        "undo_ai_edit_session" => {
            let args: UndoSessionArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::undo_ai_edit_session(
                state,
                args.node_id,
                &args.session_id,
            )?)
        }
        "preview_value_edit" => {
            let (node_id, request) = parse_automation_params::<ValueEditArgs>(args)?.request();
            editable_file(state, db, agent, node_id)?;
            to_value(crate::preview_value_edit(state, node_id, &request)?)
        }
        "apply_value_edit" => {
            let (node_id, request) = parse_automation_params::<ValueEditArgs>(args)?.request();
            editable_file(state, db, agent, node_id)?;
            to_value(crate::apply_value_edit(state, node_id, &request)?)
        }
        "reveal_node_external" => {
            let args: NodeArgs = parse_automation_params(args)?;
            own_item(state, db, agent, args.node_id)?;
            crate::reveal_node_external(state, args.node_id)?;
            Ok(json!({ "shown": true }))
        }
        "reveal_project_external" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            crate::reveal_project_external(state, args.project_id)?;
            Ok(json!({ "shown": true }))
        }
        "write_file_content" => {
            let args: WriteArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            // The same verified write the person's edits use: the old text is kept as a
            // previous version first, and nothing changed since expectedContent is overwritten.
            to_value(crate::write_file_content_with_origin(
                state,
                args.node_id,
                &args.content,
                "ai_app",
                None,
                Some(&args.expected_content),
            )?)
        }
        "project_recoverable_summary" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(
                db.target_only_recoverable_summary(args.project_id)
                    .map_err(to_message)?,
            )
        }
        // ---- Programs: project checks and command-line tools
        "project_checks_detect" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            // Without read_body, checks come from manifest file names and the fingerprint
            // hashes no manifest bytes (see project_checks_detect_for_agent).
            to_value(crate::project_checks_detect_for_agent(
                state,
                agent,
                args.project_id,
            )?)
        }
        "cli_shortcut_state" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::cli_shortcut_state(state, args.project_id)?)
        }
        "project_check_approve" => {
            let args: CheckArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::project_check_approve_for_agent(
                state,
                agent,
                args.project_id,
                &args.check_id,
                &args.fingerprint,
            )?)
        }
        "project_check_run" => {
            let args: CheckRunArgs = parse_automation_params(args)?;
            ensure_automation_project_node(agent, db, args.project_id, args.node_id)?;
            to_value(crate::project_check_run_for_agent(
                state,
                agent,
                args.project_id,
                args.node_id,
                &args.check_id,
                &args.fingerprint,
            )?)
        }
        "project_check_revoke" => {
            let args: CheckIdArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::project_check_revoke(
                state,
                args.project_id,
                &args.check_id,
            )?)
        }
        "cli_tool_add" => {
            let args: ToolArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            ensure_known_cli_tool(&args.tool_id)?;
            to_value(crate::cli_tool_add(state, args.project_id, args.tool_id)?)
        }
        "cli_tool_remove" => {
            let args: ToolArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::cli_tool_remove(
                state,
                args.project_id,
                args.tool_id,
            )?)
        }
        "open_project_cli" => {
            let args: OpenToolArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::open_project_cli_session(
                state,
                args.project_id,
                args.tool_id,
            )?)
        }
        // ---- Code Hangar's own state and settings
        "security_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::security_status()?)
        }
        "zones_list" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::zones_list(state)?)
        }
        "mutation_mode_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::mutation_mode_status()?)
        }
        "start_over_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::start_over_status(state))
        }
        "wsl_scan_enabled" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::wsl_scan_enabled(state))
        }
        "system_resource_profile" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::system_resource_profile())
        }
        "process_resource_usage" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::process_resource_usage())
        }
        "detect_installed_apps" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::detect_installed_apps())
        }
        "adapters_list" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::adapters_list(state)?)
        }
        "explorer_drives" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::explorer_drives(state)?)
        }
        "explorer_measure_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::explorer_measure_status(state))
        }
        #[cfg(feature = "online_ai")]
        "ai_key_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::ai_key_status(state)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_usage_status" => {
            let args: UsageArgs = parse_automation_params(args)?;
            to_value(crate::ai_usage_status(
                args.projected_input_tokens,
                args.projected_output_tokens,
            ))
        }
        #[cfg(feature = "online_ai")]
        "ai_glossary_state" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::ai_glossary_state(state)?)
        }
        "cli_ask_when_tool_updates" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::cli_ask_when_tool_updates(state)?)
        }
        #[cfg(feature = "online_ai")]
        "internet_use_allowed" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::internet_use_allowed(state)?)
        }
        "mcp_full_control_enabled" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::mcp_full_control_enabled(state)?)
        }
        "mcp_read_only_mode" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::mcp_read_only_mode(state)?)
        }
        "comment_write_enabled" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::comment_write_enabled(state)?)
        }
        "ai_request_settings" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::ai_request_settings(state)?)
        }
        "pinned_items_list" => {
            let _: NoArgs = parse_automation_params(args)?;
            let items: Vec<_> = crate::pinned_items_list(state)?
                .into_iter()
                .filter(|item| {
                    item.project_id
                        .is_some_and(|id| agent.project_ids.contains(&id))
                })
                .collect();
            to_value(items)
        }
        "recent_items_list" => {
            let args: LimitArgs = parse_automation_params(args)?;
            let items: Vec<_> =
                crate::recent_items_list(state, args.limit.map(|limit| limit.min(200)))?
                    .into_iter()
                    .filter(|item| {
                        item.project_id
                            .is_some_and(|id| agent.project_ids.contains(&id))
                    })
                    .collect();
            to_value(items)
        }
        "roots_list" => {
            let _: NoArgs = parse_automation_params(args)?;
            let mine = app_root_ids(db, agent)?;
            let roots: Vec<_> = crate::roots_list(state)?
                .into_iter()
                .filter(|root| mine.contains(&root.id))
                .collect();
            to_value(roots)
        }
        "performance_set_mode" => {
            let args: ModeArgs = parse_automation_params(args)?;
            crate::performance_set_mode(args.mode)?;
            Ok(json!({ "done": true }))
        }
        "set_wsl_scan_enabled" => {
            let args: EnabledArgs = parse_automation_params(args)?;
            crate::set_wsl_scan_enabled(state, args.enabled)?;
            Ok(json!({ "done": true }))
        }
        #[cfg(feature = "online_ai")]
        "set_ai_glossary_enabled" => {
            let args: EnabledArgs = parse_automation_params(args)?;
            to_value(crate::set_ai_glossary_enabled(state, args.enabled)?)
        }
        "set_cli_ask_when_tool_updates" => {
            let args: EnabledArgs = parse_automation_params(args)?;
            if !args.enabled {
                return Err(
                    "An AI app can turn this protection on, not off. The person can turn it off in Settings."
                        .to_string(),
                );
            }
            to_value(crate::set_cli_ask_when_tool_updates(state, true)?)
        }
        #[cfg(feature = "online_ai")]
        "internet_use_revoke" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::internet_use_revoke(state)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_usage_set_soft_cap" => {
            let args: SoftCapArgs = parse_automation_params(args)?;
            // Only stricter: a lower warning, never a higher one or none.
            let now = crate::ai_usage_status(None, None).soft_cap_tokens;
            match (args.soft_cap_tokens, now) {
                (Some(new), Some(now)) if new <= now => {}
                (Some(_), None) => {}
                _ => {
                    return Err(
                        "An AI app can only make the AI-use warning stricter. The person can raise or remove it in Settings."
                            .to_string(),
                    )
                }
            }
            to_value(crate::ai_usage_set_soft_cap(args.soft_cap_tokens)?)
        }
        "background_refresh_now" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::background_refresh_once(state, true)?)
        }
        "roots_set_enabled" => {
            let args: RootEnabledArgs = parse_automation_params(args)?;
            if !app_root_ids(db, agent)?.contains(&args.root_id) {
                return Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string());
            }
            to_value(crate::roots_set_enabled(state, args.root_id, args.enabled)?)
        }
        "set_ai_move_delete_in_list" => {
            let args: InListArgs = parse_automation_params(args)?;
            // run_action always runs under automation_policy_gate.
            to_value(
                crate::ai_requests::set_ai_move_delete_in_list_holding_policy_lock(
                    state,
                    args.in_list,
                )?,
            )
        }
        "set_ai_request_folder" => {
            let args: FolderSettingArgs = parse_automation_params(args)?;
            // run_action always runs under automation_policy_gate.
            to_value(
                crate::ai_requests::set_ai_request_folder_holding_policy_lock(
                    state,
                    &args.setting,
                    &args.folder,
                )?,
            )
        }
        // ---- Finding projects not in Code Hangar yet (in the desktop)
        "project_discovery_report" => {
            let args: DiscoveryArgs = parse_automation_params(args)?;
            let limit = args.limit.unwrap_or(100).clamp(1, MOST_FOUND);
            // Its own Stop (project_discovery_cancel stops only this app's runs).
            let cancel = hangar_discovery::DiscoveryCancel::new();
            let _run = AppDiscoveryRun::begin(agent, &cancel)?;
            match crate::project_discovery_report_stopped_by(
                state,
                // Asked for generously: folders already in Code Hangar are left out after.
                Some(500),
                Some(5_000),
                Some(false),
                Some(true),
                args.include_technical_candidates,
                &cancel,
            )? {
                Some(report) => {
                    let mut found = discovery_for_app(state, db, agent, report)?;
                    keep_first(&mut found, "candidates", limit);
                    Ok(found)
                }
                None => Ok(Value::Null),
            }
        }
        "project_discovery_deep_scan" => {
            let args: DeepScanArgs = parse_automation_params(args)?;
            crate::ai_requests::check_folder_to_add(state, db, &args.root_path)?;
            let limit = args.limit.unwrap_or(100).clamp(1, MOST_FOUND);
            let report = crate::project_discovery_deep_scan(
                state,
                args.root_path,
                Some(1_000),
                Some(5_000),
                Some(false),
                Some(true),
                args.include_technical_candidates,
            )?;
            let mut found = discovery_for_app(state, db, agent, report)?;
            keep_first(&mut found, "candidates", limit);
            Ok(found)
        }
        "project_discovery_step" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::project_discovery_step())
        }
        "project_discovery_cancel" => {
            let _: NoArgs = parse_automation_params(args)?;
            // Only this app's own runs: never the person's Find all or another app's.
            to_value(stop_own_discovery(agent)?)
        }
        "lost_project_candidates" => {
            let args: LostArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let mut found = crate::lost_project_candidates(
                state,
                crate::LostProjectRequest {
                    min_size_bytes: args.min_size_bytes,
                    project_id: Some(args.project_id),
                    stale_preset: args.stale_preset,
                    signals: args.signals.unwrap_or_default(),
                    keyword: args.keyword,
                    include_partial: args.include_partial.unwrap_or(false),
                    // All of them: the total must count only the ones this app may see.
                    limit: usize::MAX,
                    include_fixture_projects: false,
                    performance_mode: None,
                },
            )?;
            found.candidates.retain(|candidate| {
                candidate.project_id == args.project_id
                    && candidate
                        .node_id
                        .is_none_or(|node| not_shared_with_withheld(db, agent, node).is_ok())
            });
            found.total = found.candidates.len() as i64;
            found
                .candidates
                .truncate(args.limit.unwrap_or(50).clamp(1, 200));
            to_value(found)
        }
        "read_lost_project_presets" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::read_lost_project_presets(state)?)
        }
        "save_lost_project_presets" => {
            let args: PresetsArgs = parse_automation_params(args)?;
            crate::save_lost_project_presets(state, args.presets_json)?;
            Ok(json!({ "done": true }))
        }
        "investigate_folder" => {
            let args: PathArgs = parse_automation_params(args)?;
            crate::ai_requests::check_folder_to_add(state, db, &args.path)?;
            let handle = crate::investigate_folder(state, args.path, None)?;
            let id = format!(
                "investigation-{}",
                NEXT_INVESTIGATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            );
            remember_owned(
                &INVESTIGATIONS,
                agent.id,
                Investigation {
                    id: id.clone(),
                    root_id: handle.root_id,
                    job_id: handle.job_id.clone(),
                    path: handle.path.clone(),
                },
            )?;
            Ok(json!({
                "investigationId": id,
                "jobId": handle.job_id,
                "path": handle.path,
            }))
        }
        "investigation_report" => {
            let args: InvestigationArgs = parse_automation_params(args)?;
            let investigation = own_investigation(agent, &args.investigation_id)?;
            if !db
                .root_is_adhoc(investigation.root_id)
                .map_err(to_message)?
            {
                return Err("That folder is no longer one Code Hangar is looking at.".to_string());
            }
            let mut report = crate::investigation_report(state, investigation.root_id)?;
            // The same folder it asked about: a root id that came back for another folder
            // never answers.
            if !crate::same_local_path(&report.path, &investigation.path) {
                return Err("That folder is no longer one Code Hangar is looking at.".to_string());
            }
            // Projects added since, around or inside it: none the app wasn't given is named.
            crate::ai_requests::check_folder_to_add(state, db, &report.path)?;
            let mine: Vec<String> = db_projects(state)?
                .into_iter()
                .filter(|(id, _)| agent.project_ids.contains(id))
                .map(|(_, path)| crate::display_path_for_path(&path))
                .collect();
            report.owners.retain(|owner| mine.contains(&owner.path));
            to_value(report)
        }
        // ---- What changed and review marks
        "project_git_change_set" => {
            let args: GitChangesArgs = parse_automation_params(args)?;
            own_change_set(state, agent, args.project_id, &[], "git")?;
            let (change_set, _) = crate::project_review::project_recap_for_ai(
                state,
                args.project_id,
                Vec::new(),
                "git",
            )?;
            changes_answer(change_set, args.file_path.as_deref())
        }
        "project_session_change_set" => {
            let args: SessionChangeArgs = parse_automation_params(args)?;
            let paths = vec![args.path];
            own_change_set(state, agent, args.project_id, &paths, "session")?;
            let (change_set, _) = crate::project_review::project_recap_for_ai(
                state,
                args.project_id,
                paths,
                "session",
            )?;
            changes_answer(change_set, args.file_path.as_deref())
        }
        "project_recap" => {
            let args: RecapArgs = parse_automation_params(args)?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                "combined",
            )?;
            let (change_set, _) = crate::project_review::project_recap_for_ai(
                state,
                args.project_id,
                args.session_paths,
                "combined",
            )?;
            changes_answer(change_set, args.file_path.as_deref())
        }
        "project_review_checkpoint" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let checkpoint =
                crate::project_review_checkpoint(state, args.project_id)?.map(|mut checkpoint| {
                    // As project_review_checkpoints: the Git fingerprint only with read_body.
                    if !crate::automation_may_read_contents(agent) {
                        checkpoint.git_fingerprint = None;
                    }
                    checkpoint
                });
            to_value(checkpoint)
        }
        "project_review_ledger" => {
            let args: LedgerArgs = parse_automation_params(args)?;
            whole_project(state, agent, args.project_id)?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            let root = std::path::Path::new(&project.path);
            let git_ref = format!("git:{}", project.path);
            let mut entries = crate::project_review_ledger(
                state,
                args.project_id,
                Some(match args.entry_id {
                    Some(_) => 500,
                    None => args.limit.unwrap_or(20).clamp(1, 200),
                }),
            )?;
            entries.retain(|entry| {
                entry.project_id == args.project_id
                    && args.entry_id.is_none_or(|entry_id| entry.id == entry_id)
            });
            let from_git = |entry: &hangar_core::ReviewLedgerEntry| {
                entry.source_ref.eq_ignore_ascii_case(&git_ref)
            };
            // Listing this PC's conversations can take a long time, so only when one is needed.
            let readable = if entries.iter().all(from_git) {
                Vec::new()
            } else {
                readable_sessions(state, agent, args.project_id)?
            };
            // Git, or a conversation of the app's projects alone; never a mixed conversation.
            entries.retain(|entry| {
                from_git(entry)
                    || readable
                        .iter()
                        .any(|session| session.path.eq_ignore_ascii_case(&entry.source_ref))
            });
            for entry in &mut entries {
                withhold_text_from_app(&mut entry.change_set, root);
                if let Some(path) = &args.file_path {
                    keep_only(&mut entry.change_set, path);
                }
            }
            if args.file_path.is_some() {
                entries.retain(|entry| !entry.change_set.files.is_empty());
            }
            let mut lists: Vec<_> = entries
                .iter_mut()
                .map(|entry| &mut entry.change_set)
                .collect();
            shorten_changes(
                &mut lists,
                args.file_path.is_some(),
                "with entryId (one review) or filePath (one file or one folder)",
            );
            to_value(entries)
        }
        "mark_project_reviewed" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            run_in_desktop(agent, action, json!({ "projectId": args.project_id }))
        }
        "project_review_receipt_export" => {
            let args: ReceiptArgs = parse_automation_params(args)?;
            ai_export_path(&args.path, "html")?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                "combined",
            )?;
            to_value(crate::project_review_receipt_export(
                state,
                args.project_id,
                args.session_paths,
                args.scope,
                args.path,
            )?)
        }
        "project_versions_summary" => {
            let _: NoArgs = parse_automation_params(args)?;
            let mut summary = crate::project_versions_summary(state)?;
            summary
                .projects
                .retain(|entry| agent.project_ids.contains(&entry.project_id));
            summary.files = summary.projects.iter().map(|entry| entry.files).sum();
            summary.versions = summary.projects.iter().map(|entry| entry.versions).sum();
            summary.bytes = summary.projects.iter().map(|entry| entry.bytes).sum();
            summary.files_over_hint = summary
                .projects
                .iter()
                .map(|entry| entry.files_over_hint)
                .sum();
            to_value(summary)
        }
        "project_removal_summary" => {
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            to_value(crate::project_removal_summary(state, args.project_id)?)
        }
        // ---- Checks, scans and cleanup checks
        "graph_orphans" => {
            let args: LimitArgs = parse_automation_params(args)?;
            let wanted = args.limit.unwrap_or(100).clamp(1, 500);
            // Across every project, then kept to the app's: ask for more so its own aren't
            // crowded out.
            let mut found = crate::graph_orphans(state, Some(5_000))?;
            found.candidates.retain(|candidate| {
                agent.project_ids.contains(&candidate.project_id)
                    && not_shared_with_withheld(db, agent, candidate.node_id).is_ok()
            });
            found.total = found.candidates.len() as i64;
            found.candidates.truncate(wanted);
            // Counted over the app's own projects only: the number for every project would
            // tell it how many projects it isn't shown.
            found.projects_not_checked = db
                .projects_with_links_not_worked_out(&agent.project_ids)
                .map_err(|error| error.to_string())?;
            to_value(found)
        }
        "static_correction_check" => {
            let args: NodeArgs = parse_automation_params(args)?;
            editable_file(state, db, agent, args.node_id)?;
            to_value(crate::static_correction_check(state, args.node_id)?)
        }
        "watcher_status" => {
            let args: WatcherArgs = parse_automation_params(args)?;
            if let Some(project_id) = args.focused_project_id {
                match args.current_node_id {
                    Some(node_id) => {
                        ensure_automation_project_node(agent, db, project_id, node_id)?
                    }
                    None => ensure_automation_project(agent, project_id)?,
                }
            } else if args.current_node_id.is_some() {
                return Err("currentNodeId needs focusedProjectId.".to_string());
            }
            let mine = app_root_ids(db, agent)?;
            let mut status =
                crate::watcher_status(state, args.focused_project_id, args.current_node_id)?;
            status
                .projects
                .retain(|project| mine.contains(&project.scan_root_id));
            status.stale_projects = status
                .projects
                .iter()
                .filter(|project| {
                    matches!(project.state.as_str(), "stale" | "missing" | "needs_scan")
                })
                .count() as u64;
            status.changed_projects = status
                .projects
                .iter()
                .filter(|project| project.state == "stale")
                .count() as u64;
            status.message = match status.stale_projects {
                0 => "All your project folders are up to date.".to_string(),
                1 => "1 project folder is out of date or missing.".to_string(),
                stale => format!("{stale} project folders are out of date or missing."),
            };
            to_value(status)
        }
        "scan_cancel" => {
            let args: JobArgs = parse_automation_params(args)?;
            own_scan_job(state, db, agent, &args.job_id)?;
            crate::scan_cancel(state, args.job_id)?;
            Ok(json!({ "done": true }))
        }
        "scan_resume_subtree" => {
            let args: NavArgs = parse_automation_params(args)?;
            let target = db.subtree_scan_target(args.nav_id).map_err(to_message)?;
            ensure_automation_project(agent, target.project_id)?;
            if !app_root_ids(db, agent)?.contains(&target.root_id) {
                return Err(crate::APP_OUTSIDE_ITS_PROJECTS.to_string());
            }
            Ok(json!({ "scanJob": crate::scan_resume_subtree(state, args.nav_id, None)? }))
        }
        "operation_plan_start" => {
            let args: PlanArgs = parse_automation_params(args)?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            let label = crate::validate_automation_action_label(&args.action_label)?;
            Ok(json!({ "jobId": crate::operation_plan_start(state, args.node_id, label, None)? }))
        }
        "operation_plan_status" => {
            let args: JobArgs = parse_automation_params(args)?;
            let mut status = own_plan_job(state, db, agent, &args.job_id)?;
            if let Some(plan) = &mut status.plan {
                crate::redact_plan_to_grant(plan, agent, &mut crate::copied_text_gate(db));
            }
            if let Some(report) = &mut status.report {
                crate::redact_risk_report_to_grant(report, agent, &mut crate::copied_text_gate(db));
            }
            // The person may have started this check: what it says is then written for them.
            status.message = hangar_db::message_for_ai_app(&status.message).to_string();
            status.error = status
                .error
                .map(|error| hangar_db::message_for_ai_app(&error).to_string());
            to_value(status)
        }
        "operation_plan_cancel" => {
            let args: JobArgs = parse_automation_params(args)?;
            own_plan_job(state, db, agent, &args.job_id)?;
            crate::operation_plan_cancel(state, args.job_id)?;
            Ok(json!({ "done": true }))
        }
        "risk_report_export" => {
            let args: PlanExportArgs = parse_automation_params(args)?;
            ai_export_path(&args.path, "json")?;
            crate::resolve_agent_target_project(state, agent, db, args.node_id)?;
            let label = crate::validate_automation_action_label(&args.action_label)?;
            // Built here from the item, never from a report the app sends.
            let mut report = crate::risk_report_build_for_target(state, args.node_id, label, None)?;
            crate::redact_risk_report_to_grant(
                &mut report,
                agent,
                &mut crate::copied_text_gate(db),
            );
            to_value(crate::risk_report_export(report, args.path)?)
        }
        // ---- The app's own AI on what changed (in the window)
        #[cfg(feature = "online_ai")]
        "ai_change_set_preview" => {
            let args: ChangeSetPreviewArgs = parse_automation_params(args)?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                &args.source_mode,
            )?;
            to_value(crate::ai_change_set_preview(
                state,
                args.project_id,
                args.session_paths,
                &args.source_mode,
                args.file_path.as_deref(),
                args.edit_index,
            )?)
        }
        #[cfg(feature = "online_ai")]
        "ai_narrate_session_changes" | "ai_review_change_set" => {
            let args: ChangeSetArgs = parse_automation_params(args)?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                &args.source_mode,
            )?;
            // The person's chosen model: an AI app doesn't pick what is billed.
            let text = if action == "ai_narrate_session_changes" {
                crate::ai_narrate_session_changes(
                    state,
                    args.project_id,
                    args.session_paths,
                    &args.source_mode,
                    &args.level,
                    "",
                )?
            } else {
                crate::ai_review_change_set(
                    state,
                    args.project_id,
                    args.session_paths,
                    &args.source_mode,
                    &args.level,
                    "",
                )?
            };
            to_value(text)
        }
        #[cfg(feature = "online_ai")]
        "ai_explain_change" => {
            let args: ExplainChangeArgs = parse_automation_params(args)?;
            own_change_set(
                state,
                agent,
                args.project_id,
                &args.session_paths,
                &args.source_mode,
            )?;
            to_value(crate::ai_explain_change(
                state,
                args.project_id,
                args.session_paths,
                &args.source_mode,
                crate::AiRecordedEditSelector {
                    file_path: &args.file_path,
                    edit_index: args.edit_index,
                },
                &args.level,
                "",
            )?)
        }
        #[cfg(feature = "online_ai")]
        "apply_ai_suggestion" => {
            let args: ProposalArgs = parse_automation_params(args)?;
            // A rewrite this app asked for (ai_rewrite_text), never the person's or another
            // app's.
            own_proposal(agent, &args.proposal_id)?;
            let facts = crate::ai_suggestion_apply_facts(state, &args.proposal_id)?;
            editable_file(state, db, agent, facts.proposal.node_id)?;
            // As write_file_content: the old text is kept as an old copy first, and the file
            // must still be as the proposal saw it.
            to_value(crate::apply_ai_suggestion_confirmed(state, &facts)?)
        }
        #[cfg(feature = "online_ai")]
        "ai_codex_cancel" => {
            let _: NoArgs = parse_automation_params(args)?;
            // Only a Codex answer this app started: never the person's or another app's.
            to_value(hangar_ai::codex_oauth::cancel_owned_by(agent.id)?)
        }
        "ai_provider_models" => {
            let args: ProviderArgs = parse_automation_params(args)?;
            provider_models_allowed(&args)?;
            run_in_desktop(
                agent,
                action,
                json!({
                    "mode": args.mode,
                    "baseUrl": args.base_url,
                    "model": args.model,
                    "format": args.format,
                }),
            )
        }
        "ai_local_discover" => {
            let _: NoArgs = parse_automation_params(args)?;
            run_in_desktop(agent, action, json!({}))
        }
        // ---- The second opinion (Jev), only on the app's own cleanup checks
        #[cfg(feature = "online_ai")]
        "decision_provider_get" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::decision_provider_get(state)?)
        }
        #[cfg(feature = "online_ai")]
        "decision_provider_key_status" => {
            let args: KeyStatusArgs = parse_automation_params(args)?;
            // Only for the address Jev is set to now: never a probe of which addresses on
            // this PC have a key saved.
            let config = crate::decision_provider_get(state)?;
            key_status_address_allowed(&config, args.address.as_deref())?;
            to_value(crate::decision_provider_key_status(args.slot, args.address))
        }
        #[cfg(feature = "online_ai")]
        "decision_provider_preview" => {
            let args: DecisionPreviewArgs = parse_automation_params(args)?;
            second_opinion_text_allowed(agent)?;
            own_plan_job(state, db, agent, &args.plan_job_id)?;
            let context = crate::DecisionContext::CleanupCheck {
                plan_job_id: args.plan_job_id,
            };
            to_value(crate::decision_provider_preview_in(
                state, &context, args.ask,
            )?)
        }
        #[cfg(feature = "online_ai")]
        "decision_provider_send" => {
            let args: DecisionSendArgs = parse_automation_params(args)?;
            own_plan_job(state, db, agent, &args.plan_job_id)?;
            approved_disclosure(&args.approved)?;
            // Never sent from here: the desktop program checks the request again and asks the
            // person in Windows for this send, as for the window's own Send (naming the app).
            run_in_desktop(
                agent,
                action,
                json!({
                    "planJobId": args.plan_job_id,
                    "approved": args.approved,
                    "sendId": args.send_id,
                }),
            )
        }
        #[cfg(feature = "online_ai")]
        "decision_provider_cancel" => {
            let args: DecisionCancelArgs = parse_automation_params(args)?;
            own_plan_job(state, db, agent, &args.plan_job_id)?;
            let context = crate::DecisionContext::CleanupCheck {
                plan_job_id: args.plan_job_id,
            };
            to_value(crate::decision_provider_cancel_send(
                state,
                &context,
                args.send_id.as_deref(),
            ))
        }
        #[cfg(all(feature = "online_ai", feature = "local_intelligence"))]
        "decision_start" => {
            let args: PlanJobArgs = parse_automation_params(args)?;
            own_plan_job(state, db, agent, &args.plan_job_id)?;
            let job_id = crate::decision_start(state, args.plan_job_id)?;
            remember_owned(&DECISION_JOBS, agent.id, job_id.clone())?;
            Ok(json!({ "jobId": job_id }))
        }
        #[cfg(all(feature = "online_ai", feature = "local_intelligence"))]
        "decision_status" => {
            let args: JobArgs = parse_automation_params(args)?;
            own_decision_job(agent, &args.job_id)?;
            to_value(crate::decision_status(state, args.job_id)?)
        }
        #[cfg(all(feature = "online_ai", feature = "local_intelligence"))]
        "decision_cancel" => {
            let args: JobArgs = parse_automation_params(args)?;
            own_decision_job(agent, &args.job_id)?;
            crate::decision_cancel(state, args.job_id)?;
            Ok(json!({ "done": true }))
        }
        #[cfg(all(feature = "online_ai", feature = "local_intelligence"))]
        "decision_assessment" => {
            let args: PlanJobArgs = parse_automation_params(args)?;
            own_plan_job(state, db, agent, &args.plan_job_id)?;
            to_value(crate::decision_assessment(state, args.plan_job_id)?)
        }
        // ---- Recovery
        "mutation_restore_folder_check" => {
            let args: RestoreFolderArgs = parse_automation_params(args)?;
            own_restore_folder(state, agent, args.entry_id, &args.destination_root)?;
            Ok(json!({ "usable": true }))
        }
        "mutation_restore_to_folder_start" => {
            let args: RestoreFolderArgs = parse_automation_params(args)?;
            own_restore_folder(state, agent, args.entry_id, &args.destination_root)?;
            let token =
                crate::mutation_token_issue(state, "enter_mutation_mode".to_string())?.token;
            to_value(crate::mutation_restore_to_folder_start(
                state,
                args.entry_id,
                args.destination_root,
                token,
            )?)
        }
        "mutation_backup_folder_reveal" => {
            let args: BackupIdArgs = parse_automation_params(args)?;
            crate::ai_purge::own_backup(state, db, agent, args.backup_id)?;
            crate::mutation_backup_folder_reveal(state, args.backup_id)?;
            Ok(json!({ "shown": true }))
        }
        "mutation_recycle_bin_open" => {
            let _: NoArgs = parse_automation_params(args)?;
            crate::mutation_recycle_bin_open()?;
            Ok(json!({ "opened": true }))
        }
        "recovery_pending" => {
            let _: NoArgs = parse_automation_params(args)?;
            let mut pending = crate::recovery_pending(state)?;
            // Whether any action is unfinished stays (it stops every file action, the app's
            // too); only the app's projects' actions are listed.
            pending.operations.retain(|operation| {
                operation.target_node_id.is_some_and(|node| {
                    crate::resolve_agent_target_project(state, agent, db, node).is_ok()
                })
            });
            to_value(pending)
        }
        "mutation_recovery_dashboard" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::mutation_recovery_dashboard(state)?)
        }
        "mutation_progress_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            // Counts only: the item it is on may be in a project the app wasn't given.
            to_value(crate::mutation_progress_status(state)?.map(|mut progress| {
                progress.current = String::new();
                progress
            }))
        }
        "mutation_final_remove_enabled" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::mutation_final_remove_enabled(state))
        }
        "mutation_final_remove_batch_status" => {
            let args: JobArgs = parse_automation_params(args)?;
            own_final_remove_job(agent, &args.job_id)?;
            let status = crate::mutation_final_remove_batch_status(state, args.job_id)?;
            // Counts only: the person's list may hold files of projects the app wasn't given.
            Ok(json!({
                "batchId": status.progress.batch_id,
                "phase": status.progress.phase,
                "total": status.progress.total,
                "completed": status.progress.completed,
                "finished": status.result.is_some(),
            }))
        }
        "mutation_final_remove_batch_stop" => {
            let args: JobArgs = parse_automation_params(args)?;
            own_final_remove_job(agent, &args.job_id)?;
            crate::mutation_final_remove_batch_stop(state, args.job_id)?;
            Ok(json!({ "done": true }))
        }
        "mutation_lock_inspect_path" => {
            let args: PathArgs = parse_automation_params(args)?;
            own_path(state, agent, &args.path)?;
            to_value(crate::mutation_lock_inspect_path(args.path)?)
        }
        // ---- Settings
        "background_startup_set" => {
            let args: EnabledArgs = parse_automation_params(args)?;
            run_in_desktop(agent, action, json!({ "enabled": args.enabled }))
        }
        "shell_integration_set" => {
            let args: ShellArgs = parse_automation_params(args)?;
            run_in_desktop(
                agent,
                action,
                json!({
                    "markdownRegistered": args.markdown_registered,
                    "contextMenuRegistered": args.context_menu_registered,
                }),
            )
        }
        "shell_integration_status" => {
            let _: NoArgs = parse_automation_params(args)?;
            run_in_desktop(agent, action, json!({}))
        }
        "shell_open_default_apps" => {
            let _: NoArgs = parse_automation_params(args)?;
            // No Windows question of its own (it only opens Windows' settings): only while the
            // person lets AI apps make changes and hasn't paused them, checked here again.
            changes_allowed(db)?;
            run_in_desktop(agent, action, json!({}))
        }
        // ---- Links between the app's project files
        "resolve_local_link" => {
            let args: LocalLinkArgs = parse_automation_params(args)?;
            ensure_automation_project_node(agent, db, args.project_id, args.from_node_id)?;
            let found =
                crate::resolve_local_link(state, args.project_id, args.from_node_id, args.target)?
                    .filter(|node_id| {
                        ensure_automation_project_node(agent, db, args.project_id, *node_id).is_ok()
                            && not_shared_with_withheld(db, agent, *node_id).is_ok()
                    });
            to_value(found)
        }
        // ---- AI conversations the person sees, as they see them
        "sessions_visible" => {
            let args: VisibleSessionsArgs = parse_automation_params(args)?;
            if let Some(project_id) = args.project_id {
                ensure_automation_project(agent, project_id)?;
            }
            let titles = crate::automation_may_read_contents(agent);
            let mut sessions = visible_sessions(state)?;
            if let Some(project_id) = args.project_id {
                sessions
                    .retain(|session| session.linked_registered_project_ids.contains(&project_id));
            }
            sessions.sort_by_key(|session| std::cmp::Reverse(session.modified_ms));
            let total = sessions.len();
            let listed: Vec<Value> = sessions
                .into_iter()
                .take(args.limit.unwrap_or(MOST_FOUND).clamp(1, 500))
                .map(|mut session| {
                    // A conversation can span projects: the app gets the numbers of its own only.
                    session
                        .linked_registered_project_ids
                        .retain(|id| agent.project_ids.contains(id));
                    json!({
                        "path": session.path,
                        "displayName": titles.then_some(session.display_name),
                        "sourceKind": session.source_kind,
                        "sourceLabel": session.source_label,
                        "sessionKind": session.session_kind,
                        "linkedRegisteredProjectIds": session.linked_registered_project_ids,
                        "modifiedMs": session.modified_ms,
                    })
                })
                .collect();
            Ok(json!({ "total": total, "sessions": listed }))
        }
        "session_preview" => {
            let args: PathArgs = parse_automation_params(args)?;
            visible_session(state, &args.path)?;
            // The person's ordinary preview: bounded and with secrets masked. Revealing the
            // masked text, or the whole conversation, is a Windows question that is theirs.
            to_value(crate::session_preview_window(
                args.path, false, None, false,
            )?)
        }
        "session_change_set" => {
            let args: VisibleSessionChangesArgs = parse_automation_params(args)?;
            let links = visible_session_links(state, &args.path)?;
            let change_set = crate::session_change_set(args.path)?;
            let change_set = app_safe_change_set(state, agent, &links, change_set)?;
            changes_answer(change_set, args.file_path.as_deref())
        }
        "reveal_session_external" => {
            let args: PathArgs = parse_automation_params(args)?;
            visible_session(state, &args.path)?;
            crate::reveal_session_external(args.path)?;
            Ok(json!({ "shown": true }))
        }
        // ---- Files outside the projects (the Viewer)
        "standalone_viewer_settings" => {
            let _: NoArgs = parse_automation_params(args)?;
            to_value(crate::standalone_viewer_settings(state)?)
        }
        "standalone_set_keep_old_copy_next_to_file" => {
            let args: OnArgs = parse_automation_params(args)?;
            to_value(crate::standalone_set_keep_old_copy_next_to_file(
                state, args.on,
            )?)
        }
        "standalone_versions_summary" => {
            let _: NoArgs = parse_automation_params(args)?;
            let mut summary = crate::standalone_versions_summary(state)?;
            // Unfinished saves name files: only ones the app may use.
            summary
                .interrupted
                .retain(|file| loose_file(state, db, &file.path).is_ok());
            to_value(summary)
        }
        "standalone_show"
        | "standalone_read"
        | "open_local_file_preview"
        | "standalone_list_folder"
        | "explorer_list"
        | "standalone_resolve_link"
        | "standalone_project_suggestion"
        | "standalone_review"
        | "standalone_save"
        | "standalone_versions"
        | "standalone_version_compare"
        | "standalone_version_restore"
        | "standalone_old_copies"
        | "standalone_old_copy_compare"
        | "standalone_old_copy_restore"
        | "standalone_draft_read"
        | "standalone_draft_save"
        | "standalone_draft_continue_older"
        | "standalone_interrupted_keep" => {
            if action == "standalone_show" {
                // No Windows question of its own (the person sees the window open): only while
                // they let AI apps make changes and haven't paused them, checked here again.
                changes_allowed(db)?;
            }
            run_loose(state, db, agent, action, args)
        }
        // ---- Showing the person something in the window (the window says which app).
        "show_loose_file" => {
            changes_allowed(db)?;
            show_not_too_soon(agent.id, true)?;
            run_loose(state, db, agent, "standalone_show", args)?;
            Ok(json!({ "shown": true }))
        }
        "show_project" | "show_what_changed" => {
            changes_allowed(db)?;
            let args: ProjectArgs = parse_automation_params(args)?;
            ensure_automation_project(agent, args.project_id)?;
            let project = crate::project_get(state, args.project_id)?
                .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
            show_in_window(
                agent,
                action,
                json!({ "projectId": project.id, "label": project.name }),
            )
        }
        "show_conversation" => {
            changes_allowed(db)?;
            let args: PathArgs = parse_automation_params(args)?;
            visible_session(state, &args.path)?;
            let label = std::path::Path::new(&args.path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            show_in_window(agent, action, json!({ "path": args.path, "label": label }))
        }
        "show_file" | "show_old_copies" => {
            changes_allowed(db)?;
            let args: ShowNodeArgs = parse_automation_params(args)?;
            let project_id = shown_node(db, agent, &args)?;
            let path = crate::node_full_path(state, args.node_id)?;
            let label = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(path.as_str())
                .to_string();
            show_in_window(
                agent,
                action,
                json!({ "nodeId": args.node_id, "projectId": project_id, "label": label }),
            )
        }
        "show_recovery" => {
            changes_allowed(db)?;
            let _: NoArgs = parse_automation_params(args)?;
            show_in_window(agent, action, json!({}))
        }
        other => Err(format!(
            "{other:?} isn't available to AI tools yet in this version of Code Hangar."
        )),
    }
}

/// The most files and folders `project_nav_tree` hands back at once.
const WHOLE_TREE_ITEMS: i64 = 2_000;

/// The item at a path given from the project's folder. Another letter case is accepted while it
/// can only mean one item: Windows can keep `README.md` and `readme.md` apart in one folder.
fn node_at_path(db: &Db, project_id: i64, path: &str) -> Result<i64, String> {
    let path = path.trim().replace('\\', "/");
    let path = path.trim_start_matches("./").trim_matches('/');
    if let Some(node_id) = db
        .nav_node_for_relative_path(project_id, path)
        .map_err(to_message)?
    {
        return Ok(node_id);
    }
    match db
        .nav_nodes_for_casefolded_relative_path(project_id, path)
        .map_err(to_message)?
        .as_slice()
    {
        [(node_id, _)] => Ok(*node_id),
        [] => Err("Nothing at that path in this project's list. Give it from the project's folder, such as docs/guide.md; list_project_nav shows what is there.".to_string()),
        _ => Err("Several items there differ only in upper and lower case. Give the path exactly as list_project_nav shows it.".to_string()),
    }
}

/// About how long an answer with changes may be: what an AI app still shows its model in one
/// answer. A longer one is put aside in a file, or drops the connection.
const CHANGES_BYTES: usize = 40 * 1024;
/// About what one list of changes takes besides its files.
const CHANGES_HEAD_BYTES: usize = 1024;

/// One list of changes as the answer to an AI app: only `file_path` (a file or a folder) when
/// it names one, and no longer than the app can show.
fn changes_answer(
    mut change_set: hangar_core::SessionChangeSet,
    file_path: Option<&str>,
) -> Result<Value, String> {
    if let Some(path) = file_path {
        keep_only(&mut change_set, path);
    }
    shorten_changes(
        &mut [&mut change_set],
        file_path.is_some(),
        "with filePath (one file or one folder)",
    );
    to_value(change_set)
}

/// Keeps the changes of one file, or of the files in one folder, named as the list names them.
fn keep_only(change_set: &mut hangar_core::SessionChangeSet, path: &str) {
    let key = |path: &str| {
        path.trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_lowercase()
    };
    let wanted = key(path);
    if wanted.is_empty() {
        return;
    }
    let folder = format!("{wanted}/");
    change_set.files.retain(|file| {
        let path = key(&file.path);
        path == wanted || path.starts_with(&folder)
    });
}

/// Cuts lists of changes to about [`CHANGES_BYTES`] in all. The names of a list's files come
/// first, since an app needs them to ask for more, and then their lines, for as long as they
/// fit. What was cut is said in the list's note, with `how` to get it. One file asked for by
/// name comes whole.
fn shorten_changes(
    lists: &mut [&mut hangar_core::SessionChangeSet],
    file_asked_for: bool,
    how: &str,
) {
    if file_asked_for && lists.iter().map(|list| list.files.len()).sum::<usize>() == 1 {
        return;
    }
    fn size(value: &impl Serialize) -> usize {
        serde_json::to_vec(value).map_or(usize::MAX, |json| json.len())
    }
    // However many lists there are, half of the room names files: the newest list's first.
    let mut left = CHANGES_BYTES
        .saturating_sub(lists.len() * CHANGES_HEAD_BYTES)
        .max(CHANGES_BYTES / 2);
    for list in lists {
        let files = list.files.len();
        let lines: Vec<_> = list
            .files
            .iter_mut()
            .map(|file| std::mem::take(&mut file.edits))
            .collect();
        let mut listed = 0;
        for file in &list.files {
            let needs = size(file);
            if needs > left {
                break;
            }
            left -= needs;
            listed += 1;
        }
        list.files.truncate(listed);
        let mut without_lines = 0;
        for (file, edits) in list.files.iter_mut().zip(lines) {
            let needs = size(&edits);
            if needs <= left {
                left -= needs;
                file.edits = edits;
            } else if !edits.is_empty() {
                without_lines += 1;
            }
        }
        if listed < files || without_lines > 0 {
            list.coverage.note = format!(
                "Shortened to fit one answer. Files changed: {files}; not listed here: {}; listed without their lines: {without_lines}. Ask for the rest {how}. {}",
                files - listed,
                list.coverage.note
            );
        }
    }
}

/// A refused argument also says what the action takes, from its own help.
fn with_the_arguments(action: &AiAction, error: String) -> String {
    match action.help.split_once("Args: ") {
        Some((_, takes)) if error.starts_with("Invalid request parameters") => {
            format!("{error}. {} takes: {takes}", action.name)
        }
        None if error.starts_with("Invalid request parameters") => {
            format!("{error}. {} takes no arguments.", action.name)
        }
        _ => error,
    }
}

/// An action answered here by reading alone: it changes nothing, asks nobody and isn't handed
/// to the running desktop. Such actions may be answered side by side.
pub fn only_reads(name: &str) -> bool {
    ai_rule(name) == Some(AiRule::Free)
        && ai_action(name).is_some_and(|action| !acts(action))
        && !ONLINE_ACTIONS.contains(&name)
        && !DESKTOP_READS.contains(&name)
}

/// The actions an AI tool can use now, with their rule and arguments.
pub(crate) fn list(agent: &AutomationAgentSummary) -> Value {
    let actions: Vec<Value> = AI_CLIENT_ACTIONS
        .iter()
        .map(|action| {
            json!({
                "action": action.name,
                "help": action.help,
                "changesSomething": action.changes,
                "available": agent.scopes.iter().any(|value| value == action.scope),
                "needsScope": action.scope,
            })
        })
        .collect();
    json!({
        "actions": actions,
        "rule": "Most reading works straight away; an action's help says when Windows asks the person first. Changes need the person's \"Let AI apps make changes\" on and run in Code Hangar, which must be open. Moving and deleting always wait for the person. Your own permissions can't be changed by any action.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_review_is_shortened_and_says_so() {
        let file = |name: &str, text: usize| hangar_core::SessionFileChange {
            path: name.to_string(),
            edits: vec![hangar_core::SessionChangeEdit {
                source: "test".to_string(),
                summary: "x".repeat(text),
                provenance: None,
                confidence: None,
                reality: None,
                request: None,
                hunks: Vec::new(),
                added_lines: 1,
                removed_lines: 0,
            }],
            added_lines: 1,
            removed_lines: 0,
            reality: None,
            had_other_names: false,
        };
        let review = |files| hangar_core::SessionChangeSet {
            path: "C:/chats/a.jsonl".to_string(),
            source_kind: "test".to_string(),
            coverage: hangar_core::SessionChangeCoverage {
                level: "full".to_string(),
                label: "All".to_string(),
                note: "As saved.".to_string(),
            },
            files,
            edit_count: 3,
            added_lines: 3,
            removed_lines: 0,
            redacted_count: 0,
            parsed_records: 3,
            omitted_records: 0,
        };
        let edits = |list: &hangar_core::SessionChangeSet| -> Vec<usize> {
            list.files.iter().map(|file| file.edits.len()).collect()
        };
        let short = review(vec![file("a", 100), file("b", 100)]);
        let mut seen = short.clone();
        super::shorten_changes(&mut [&mut seen], false, "here");
        assert_eq!(seen, short);

        // The large one keeps its name and counts; the small one after it still fits.
        let long = review(vec![
            file("docs/a.md", 100),
            file("docs/large.md", 2 * super::CHANGES_BYTES),
            file("b.md", 100),
        ]);
        let mut seen = long.clone();
        super::shorten_changes(&mut [&mut seen], false, "with filePath");
        assert_eq!(edits(&seen), [1, 0, 1]);
        assert_eq!((seen.edit_count, seen.files[1].added_lines), (3, 1));
        assert_eq!(
            seen.coverage.note,
            "Shortened to fit one answer. Files changed: 3; not listed here: 0; listed without their lines: 1. Ask for the rest with filePath. As saved."
        );

        // Asked for by name, in any spelling, that one file comes whole; a folder is shortened.
        for name in ["docs/large.md", ".\\DOCS\\large.md"] {
            let mut seen = long.clone();
            super::keep_only(&mut seen, name);
            super::shorten_changes(&mut [&mut seen], true, "with filePath");
            assert_eq!(seen.files, [long.files[1].clone()], "{name}");
            assert_eq!(seen.coverage.note, "As saved.", "{name}");
        }
        let mut seen = long.clone();
        super::keep_only(&mut seen, "docs/");
        super::shorten_changes(&mut [&mut seen], true, "with filePath");
        assert_eq!(edits(&seen), [1, 0]);
        super::keep_only(&mut seen, " ");
        assert_eq!(seen.files.len(), 2);
        super::keep_only(&mut seen, "doc");
        assert!(seen.files.is_empty());

        // More files than names fit, over two reviews: the newest first, and all are counted.
        let many = review(
            (0..400)
                .map(|n| file(&format!("docs/{n:0>60}"), 100))
                .collect(),
        );
        let (mut newest, mut older) = (many.clone(), many);
        super::shorten_changes(&mut [&mut newest, &mut older], false, "here");
        let listed = newest.files.len();
        assert!((100..400).contains(&listed), "{listed}");
        assert!(newest.coverage.note.contains(&format!(
            "Files changed: 400; not listed here: {}; listed without their lines: {listed}.",
            400 - listed
        )));
        assert!(older.files.is_empty());
        assert!(older.coverage.note.contains("not listed here: 400;"));
        let size = serde_json::to_string(&(newest, older)).unwrap().len();
        assert!(size <= super::CHANGES_BYTES, "{size}");

        // Asking for more reviews never tells less: the newest still name their files.
        let mut reviews = vec![review(vec![file("docs/a.md", 100), file("b.md", 100)]); 200];
        let mut lists: Vec<_> = reviews.iter_mut().collect();
        super::shorten_changes(&mut lists, false, "here");
        assert!(reviews[..40].iter().all(|review| review.files.len() == 2));
    }

    /// A large project's tree would be far too long an answer: it says how to go on instead.
    #[test]
    fn a_large_projects_tree_is_refused_and_says_what_to_use() {
        let state = crate::AppState::memory().unwrap();
        let db = state.db().unwrap();
        let load = |root: &str, files: i64| -> i64 {
            let files: Vec<_> = (0..files)
                .map(|number| hangar_core::ScannedFile {
                    absolute_path: format!("{root}/{number}.txt"),
                    relative_path: format!("{number}.txt"),
                    display_path: format!("{number}.txt"),
                    display_name: format!("{number}.txt"),
                    item_kind: "file".to_string(),
                    is_markdown: false,
                    is_context: false,
                    is_sensitive: false,
                    protected_level: None,
                    child_count: 0,
                    fully_scanned: true,
                    collapse_default: false,
                    scan_error: None,
                    identity: None,
                    body: None,
                    body_unchanged: false,
                })
                .collect();
            db.load_scanned_root(root, &files, None).unwrap();
            db.project_id_for_root_path(root).unwrap().unwrap()
        };
        let whole = load("Z:/made-up/small", WHOLE_TREE_ITEMS);
        let large = load("Z:/made-up/large", WHOLE_TREE_ITEMS + 1);
        let agent = db
            .automation_register(
                "Tree app",
                &crate::automation_token_hash("tree-app-token"),
                &["read_structure".to_string()],
                &[whole, large],
            )
            .unwrap();
        let tree = |project_id: i64| {
            run_action_now(
                &state,
                &db,
                &agent,
                0,
                "project_nav_tree",
                json!({ "projectId": project_id }),
            )
        };
        assert_eq!(
            tree(whole).unwrap().as_array().unwrap().len() as i64,
            WHOLE_TREE_ITEMS
        );
        let refused = tree(large).unwrap_err();
        assert!(
            refused.contains("2001 files and folders") && refused.contains("project_nav_children"),
            "{refused}"
        );
    }

    #[test]
    fn a_file_whose_other_names_cannot_be_counted_is_not_handed_over() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        std::fs::write(&file, "# Notes").unwrap();
        assert!(refuse_other_names(file.to_str()).is_ok());
        assert!(refuse_other_names(dir.path().join("gone.md").to_str()).is_ok());

        let mut identity = hangar_fs::inspect_path_identity(&file);
        identity.link_count = None;
        assert_eq!(
            refuse_other_names_of(&identity),
            Err(UNKNOWN_NAMES_REFUSAL.to_string())
        );
        identity.reparse_kind = Some("cloud_placeholder".to_string());
        assert!(refuse_other_names_of(&identity).is_ok());

        std::fs::hard_link(&file, dir.path().join("other.md")).unwrap();
        assert_eq!(
            refuse_other_names(file.to_str()),
            Err(OTHER_NAMES_REFUSAL.to_string())
        );
    }

    #[test]
    fn an_explorer_listing_hides_private_items_and_other_apps_projects() {
        let agent = AutomationAgentSummary {
            id: 7,
            name: "Test app".to_string(),
            scopes: vec!["read_structure".to_string()],
            project_ids: vec![1],
            enabled: true,
            created_at: String::new(),
            last_seen_at: None,
        };
        let mut answer = json!({
            "path": r"C:\Work",
            "projectId": 2,
            "entries": [
                { "path": r"C:\Work\mine", "projectId": 1 },
                { "path": r"C:\Work\theirs", "projectId": 2 },
                { "path": r"C:\Work\.env", "projectId": null },
                { "path": r"C:\Work\.ssh", "projectId": null },
                { "path": r"C:\Work\notes", "projectId": null },
            ],
        });
        explorer_listing_for_app(&mut answer, &agent);
        assert_eq!(answer["projectId"], Value::Null);
        let entries = answer["entries"].as_array().unwrap();
        let paths: Vec<&str> = entries
            .iter()
            .map(|entry| entry["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            vec![r"C:\Work\mine", r"C:\Work\theirs", r"C:\Work\notes"]
        );
        assert_eq!(entries[0]["projectId"], json!(1));
        assert_eq!(entries[1]["projectId"], Value::Null);
    }

    #[test]
    fn the_table_is_sorted_unique_and_keeps_own_permissions_away_from_ai_tools() {
        assert!(AI_CLIENT_SURFACE
            .windows(2)
            .all(|pair| pair[0].0 < pair[1].0));
        for command in [
            "automation_register",
            "automation_revoke",
            "set_mcp_full_control_enabled",
            "set_mcp_read_only_mode",
            "set_comment_write_enabled",
            "agent_request_resolve",
            "mcp_appconfig_register",
        ] {
            assert_eq!(ai_rule(command), Some(AiRule::Never), "{command}");
        }
        for command in [
            "mutation_move_start",
            "mutation_delete_start",
            "reset_all_projects",
        ] {
            assert_eq!(ai_rule(command), Some(AiRule::Authorise), "{command}");
        }
        assert_eq!(ai_rule("file_reveal"), Some(AiRule::Private));
        assert_eq!(ai_rule("project_check_run"), Some(AiRule::Run));
        assert_eq!(ai_rule("mutation_backup_start"), Some(AiRule::Free));
        assert_eq!(ai_rule("not_a_command"), None);
    }

    /// Every command the AI Connector window registers is classified, and nothing
    /// else is: a new window command fails here until someone decides its rule.
    #[test]
    fn every_window_command_is_classified() {
        let main = include_str!("../../../apps/desktop/src-tauri/src/main.rs");
        // The AI Connector's list is the last of the three edition lists.
        let connector = main
            .rfind("invoke_handler(tauri::generate_handler![")
            .expect("the AI Connector command list");
        assert!(
            main[..connector]
                .trim_end()
                .ends_with("#[cfg(feature = \"agent_automation\")]\n    let builder = builder.")
                || main[..connector].trim_end().ends_with(
                    "#[cfg(feature = \"agent_automation\")]\r\n    let builder = builder."
                )
        );
        let list = &main[connector..];
        let list = &list[list.find('[').unwrap() + 1..list.find("]);").unwrap()];
        let mut commands: Vec<&str> = list
            .split(',')
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
            .map(|item| item.rsplit("::").next().unwrap())
            .collect();
        commands.sort_unstable();
        let table: Vec<&str> = AI_CLIENT_SURFACE.iter().map(|(name, _)| *name).collect();
        assert_eq!(commands, table);
    }

    fn app_call(
        state: &crate::AppState,
        token: &str,
        method: hangar_agent::AgentMethod,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let response = crate::dispatch_agent_request(
            state,
            hangar_agent::AgentRequest {
                protocol: hangar_agent::PROTOCOL_VERSION.to_string(),
                request_id: "ai-v3-test".to_string(),
                token: Some(token.to_string()),
                method,
                params,
            },
        );
        if response.ok {
            Ok(response.result.unwrap_or(serde_json::Value::Null))
        } else {
            Err(response.error.unwrap_or_default())
        }
    }

    /// An AI tool sees only the projects it was given, through every action, and can
    /// never reach its own permissions through the table.
    #[test]
    fn app_actions_stay_inside_the_apps_projects() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        assert!(projects.len() >= 2, "the fixture has several projects");
        let mine = projects[0].id;
        let other = projects[1].id;
        let token = "ai-v3-bridge-token";
        state
            .db()
            .unwrap()
            .automation_register(
                "Bridge test app",
                &crate::automation_token_hash(token),
                &["read_structure", "read_graph", "read_body"]
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                &[mine],
            )
            .unwrap();
        let act = |action: &str, args: serde_json::Value| {
            app_call(
                &state,
                token,
                hangar_agent::AgentMethod::AppAction,
                serde_json::json!({ "action": action, "args": args }),
            )
        };

        // Lists are filtered to the app's projects.
        let listed = act("projects_list", serde_json::json!({})).unwrap();
        let ids: Vec<i64> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|project| project["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, vec![mine]);
        // Refresh's view of where projects are: only the app's own.
        let locations = act("projects_location_check", serde_json::json!({})).unwrap();
        assert!(locations
            .as_array()
            .unwrap()
            .iter()
            .all(|location| location["projectId"].as_i64() == Some(mine)));
        assert!(act(
            "project_location_check",
            serde_json::json!({ "projectId": other })
        )
        .is_err());

        // A project the app has works; another project is refused, for every action
        // that names one.
        assert!(act("project_get", serde_json::json!({ "projectId": mine })).is_ok());
        assert!(act("project_nav_tree", serde_json::json!({ "projectId": mine })).is_ok());
        for (action, args) in [
            ("project_get", serde_json::json!({ "projectId": other })),
            (
                "project_context_summary",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_context_files",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_nav_tree",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_nav_children",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_git_status",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "search_documents",
                serde_json::json!({ "projectId": other, "query": "readme" }),
            ),
        ] {
            let error = act(action, args).unwrap_err();
            assert!(!error.is_empty(), "{action}");
        }
        // A node of the other project is refused too.
        let other_files = crate::project_context_files(&state, other).unwrap();
        if let Some(file) = other_files.first() {
            assert!(act(
                "file_preview",
                serde_json::json!({ "nodeId": file.node_id })
            )
            .is_err());
            assert!(act(
                "node_full_path",
                serde_json::json!({ "nodeId": file.node_id })
            )
            .is_err());
        }

        // Its own permissions, answering requests and window plumbing: never.
        for action in [
            "automation_register",
            "set_mcp_full_control_enabled",
            "set_mcp_read_only_mode",
            // Start over removes this app's access too: only the person withdraws it.
            "cancel_start_over",
            "agent_request_resolve",
        ] {
            let error = act(action, serde_json::json!({})).unwrap_err();
            assert!(error.contains("Only the person"), "{action}: {error}");
        }
        assert!(act("restart_app", serde_json::json!({}))
            .unwrap_err()
            .contains("window"));
        assert!(act("no_such_action", serde_json::json!({}))
            .unwrap_err()
            .contains("no action"));
        // Not offered to AI tools (deleting Code Hangar's own data): refused, never run.
        assert!(act("reset_all_projects", serde_json::json!({}))
            .unwrap_err()
            .contains("isn't available"));
        // Withdrawn after review: unscoped scan status and the database compaction.
        for action in ["scan_status", "compact_database"] {
            assert!(act(action, serde_json::json!({}))
                .unwrap_err()
                .contains("isn't available"));
        }
        // Arguments are typed: an unknown field is refused.
        assert!(act(
            "project_get",
            serde_json::json!({ "projectId": mine, "includeSecrets": true })
        )
        .is_err());

        // The list tells the app what it can use.
        let listed = app_call(
            &state,
            token,
            hangar_agent::AgentMethod::ListAppActions,
            serde_json::json!({}),
        )
        .unwrap();
        assert!(listed["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action["action"] == "file_preview" && action["available"] == true));
    }

    /// Every action the bridge offers is in the table as an action an AI tool may use.
    #[test]
    fn offered_actions_are_in_the_table_and_not_window_only_or_own_permissions() {
        for AiAction {
            name, scope, help, ..
        } in AI_CLIENT_ACTIONS
        {
            assert!(
                matches!(
                    ai_rule(name),
                    Some(AiRule::Free | AiRule::Run | AiRule::Private | AiRule::Authorise)
                ),
                "{name}"
            );
            assert!(!scope.is_empty() && !help.is_empty(), "{name}");
        }
    }

    /// Which AI Code Hangar uses, and where it sends, is the person's choice alone.
    /// No app is offered a way to change it, and no help text tells an app to try.
    #[test]
    fn which_ai_code_hangar_uses_is_never_an_apps_to_change() {
        for name in PERSONS_AI_CHOICE {
            assert_eq!(ai_rule(name), Some(AiRule::Never), "{name}");
            assert!(ai_action(name).is_none(), "{name} is still offered");
        }
        // Reading the choice stays available.
        assert_eq!(ai_rule("ai_provider_get"), Some(AiRule::Free));
        assert!(ai_action("ai_provider_get").is_some());
        for action in AI_CLIENT_ACTIONS {
            for name in PERSONS_AI_CHOICE {
                assert!(
                    !action.help.contains(name),
                    "{} tells apps to call {name}",
                    action.name
                );
            }
        }
    }

    /// An app with every scope, changes on, calling any of them is refused before anything
    /// is saved: the General AI and second opinion settings stay as the person left them.
    #[test]
    fn an_app_changing_the_ai_is_refused_before_anything_changes() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        let mine = projects[0].id;
        let token = "ai-v3-provider-token";
        register(
            &state,
            token,
            &[
                "read_structure",
                "read_body",
                "read_graph",
                "build_plan",
                "execute_plan",
                "comments_write",
            ],
            &[mine],
        );
        let db = state.db().unwrap();
        db.set_mcp_full_control_enabled(true).unwrap();
        let general_before = db.general_ai_settings().unwrap();
        let second_before = db.second_opinion_config().unwrap();
        drop(db);
        let provider = serde_json::json!({
            "mode": "local",
            "baseUrl": "http://127.0.0.1:47123/v1",
            "model": "m",
            "format": "chat_completions",
        });
        for (action, args) in [
            ("ai_provider_set", provider.clone()),
            ("ai_provider_test", provider),
            (
                "ai_general_option_use",
                serde_json::json!({ "mode": "local" }),
            ),
            (
                "decision_provider_set",
                serde_json::json!({ "config": { "source": "jev", "jev": {
                    "runsAt": "compatible", "address": "http://127.0.0.1:47123/v1", "model": "m"
                } } }),
            ),
        ] {
            let error = app_act(&state, token, action, args).unwrap_err();
            assert!(
                error.contains("Settings › AI assistance"),
                "{action}: {error}"
            );
        }
        let db = state.db().unwrap();
        assert_eq!(db.general_ai_settings().unwrap(), general_before);
        assert_eq!(db.second_opinion_config().unwrap(), second_before);
        assert!(db.agent_requests_pending().unwrap_or_default().is_empty());
    }

    /// An app can add only a command-line tool Code Hangar knows to a
    /// project; any other name is refused and nothing is saved.
    #[test]
    fn an_app_adds_only_a_known_command_line_tool() {
        for name in ["powershell", "cmd", "claude-code-helper", "", "../claude"] {
            let refused = ensure_known_cli_tool(name).unwrap_err();
            assert!(
                refused.contains("tools Code Hangar knows"),
                "{name}: {refused}"
            );
        }
        assert!(ensure_known_cli_tool("Claude").is_ok());
        assert!(ensure_known_cli_tool(" codex ").is_ok());
        // Checked with the action's arguments, and again where it is carried out.
        let source = include_str!("ai_client_surface.rs");
        let call = concat!("ensure_known_cli_tool(", "&args.tool_id)");
        assert_eq!(source.matches(call).count(), 2);
    }

    /// Graph, unused files, duplicates, comments and cleanup checks keep the dedicated
    /// tools' filters: another project is refused, and so is a missing scope.
    #[test]
    fn graph_and_cleanup_check_actions_stay_inside_the_apps_projects() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        let mine = projects[0].id;
        let other = projects[1].id;
        let token = "ai-v3-graph-token";
        state
            .db()
            .unwrap()
            .automation_register(
                "Graph test app",
                &crate::automation_token_hash(token),
                &["read_structure", "read_graph", "build_plan"]
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                &[mine],
            )
            .unwrap();
        let act = |action: &str, args: serde_json::Value| {
            app_call(
                &state,
                token,
                hangar_agent::AgentMethod::AppAction,
                serde_json::json!({ "action": action, "args": args }),
            )
        };
        assert!(act(
            "project_graph_map",
            serde_json::json!({ "projectId": mine })
        )
        .is_ok());
        for (action, args) in [
            (
                "project_graph_map",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "orphan_asset_candidates",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "duplicate_candidates",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_recoverable_summary",
                serde_json::json!({ "projectId": other }),
            ),
        ] {
            assert!(act(action, args).is_err(), "{action}");
        }
        if let Some(file) = crate::project_context_files(&state, other).unwrap().first() {
            for action in ["operation_plan_build", "risk_report_build_for_target"] {
                assert!(act(
                    action,
                    serde_json::json!({ "nodeId": file.node_id, "actionLabel": "Check" })
                )
                .is_err());
            }
            assert!(act(
                "node_recoverable_summary",
                serde_json::json!({ "nodeId": file.node_id })
            )
            .is_err());
        }
        // comments_read wasn't given: refused with the scope's name.
        let refused = act(
            "comments_for_node",
            serde_json::json!({ "projectId": mine, "nodeId": mine }),
        )
        .unwrap_err();
        assert!(refused.contains("comments_read"), "{refused}");
    }

    fn register(state: &crate::AppState, token: &str, scopes: &[&str], projects: &[i64]) {
        state
            .db()
            .unwrap()
            .automation_register(
                "Wired test app",
                &crate::automation_token_hash(token),
                &scopes
                    .iter()
                    .map(|scope| scope.to_string())
                    .collect::<Vec<_>>(),
                projects,
            )
            .unwrap();
    }

    fn app_act(
        state: &crate::AppState,
        token: &str,
        action: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        app_call(
            state,
            token,
            hangar_agent::AgentMethod::AppAction,
            serde_json::json!({ "action": action, "args": args }),
        )
    }

    /// These app actions answer for the app's projects and refuse every
    /// other project, node, job and folder; lists are cut to the app's projects.
    #[test]
    fn wired_project_actions_stay_inside_the_apps_projects() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        let mine = projects[0].id;
        let other = projects[1].id;
        let token = "ai-v3-wired-token";
        register(
            &state,
            token,
            &[
                "read_structure",
                "read_graph",
                "read_body",
                "build_plan",
                "execute_plan",
            ],
            &[mine],
        );
        let act = |action: &str, args: serde_json::Value| app_act(&state, token, action, args);

        // Reads of the app's own project work.
        assert!(act(
            "project_review_checkpoint",
            serde_json::json!({ "projectId": mine })
        )
        .is_ok());
        assert!(act(
            "project_removal_summary",
            serde_json::json!({ "projectId": mine })
        )
        .is_ok());
        let lost = act(
            "lost_project_candidates",
            serde_json::json!({ "projectId": mine }),
        )
        .unwrap();
        assert!(lost["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|candidate| candidate["projectId"] == mine));
        assert!(act("read_lost_project_presets", serde_json::json!({})).is_ok());
        assert!(act("mutation_final_remove_enabled", serde_json::json!({})).is_ok());
        assert!(act("recovery_pending", serde_json::json!({})).is_ok());

        // Every other project, node or job is refused.
        let other_node = crate::project_context_files(&state, other)
            .unwrap()
            .first()
            .map(|file| file.node_id);
        let mut refused = vec![
            (
                "project_review_checkpoint",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_review_ledger",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_removal_summary",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "project_git_change_set",
                serde_json::json!({ "projectId": other }),
            ),
            ("project_recap", serde_json::json!({ "projectId": other })),
            (
                "lost_project_candidates",
                serde_json::json!({ "projectId": other }),
            ),
            (
                "watcher_status",
                serde_json::json!({ "focusedProjectId": other }),
            ),
            (
                "project_session_change_set",
                serde_json::json!({ "projectId": other, "path": "C:\\x.jsonl" }),
            ),
        ];
        if let Some(node) = other_node {
            refused.push((
                "static_correction_check",
                serde_json::json!({ "nodeId": node }),
            ));
        }
        for (action, args) in refused {
            assert!(act(action, args).is_err(), "{action}");
        }

        // Lists across every project are cut to the app's.
        let orphans = act("graph_orphans", serde_json::json!({})).unwrap();
        assert!(orphans["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|candidate| candidate["projectId"] == mine));
        // The count of projects the search couldn't look at is the app's own too: the number
        // for every project would tell it how many projects it isn't shown.
        {
            let db = state.db().unwrap();
            let own = db.projects_with_links_not_worked_out(&[mine]).unwrap();
            assert_eq!(
                orphans["projectsNotChecked"].as_i64(),
                Some(own),
                "{orphans}"
            );
        }
        let versions = act("project_versions_summary", serde_json::json!({})).unwrap();
        assert!(versions["projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["projectId"] == mine));
        let watched = act("watcher_status", serde_json::json!({})).unwrap();
        let db = state.db().unwrap();
        let mine_roots = app_root_ids(&db, &db.automation_agents().unwrap()[0]).unwrap();
        assert!(watched["projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|project| mine_roots.contains(&project["scanRootId"].as_i64().unwrap())));

        // A conversation that isn't one of the project's alone is refused, and Git changes
        // take none.
        let error = act(
            "project_session_change_set",
            serde_json::json!({ "projectId": mine, "path": "C:\\not-a-conversation.jsonl" }),
        )
        .unwrap_err();
        assert!(
            error.contains("isn't one of this project's alone"),
            "{error}"
        );
        let error = act(
            "ai_review_change_set",
            serde_json::json!({ "projectId": mine, "sessionPaths": ["C:\\a.jsonl"], "sourceMode": "git" }),
        )
        .unwrap_err();
        assert!(!error.is_empty());

        // Recovery: a path or folder outside the app's projects is refused.
        assert!(act(
            "mutation_lock_inspect_path",
            serde_json::json!({ "path": "C:\\Windows\\win.ini" })
        )
        .is_err());
        assert!(act(
            "mutation_restore_folder_check",
            serde_json::json!({ "entryId": 999_999, "destinationRoot": "C:\\Windows" })
        )
        .is_err());

        // Arguments stay typed.
        assert!(act(
            "project_review_checkpoint",
            serde_json::json!({ "projectId": mine, "extra": true })
        )
        .is_err());

        // Not wired (left to the person, or not safe as they are).
        for action in [
            "risk_report_build",
            "confirm_duplicate_group_start",
            "dashboard_summary",
            "mutation_activity_log",
            "mutation_backup_folder_check",
            "mutation_recycle_status",
            "app_removal_restore",
            "diagnostics_export",
        ] {
            assert!(act(action, serde_json::json!({}))
                .unwrap_err()
                .contains("isn't available"));
        }
    }

    /// Changes, desktop-only reads and the desktop program's own actions all need "Let AI
    /// apps make changes" on and Pause off; outside the desktop they are handed to it, after
    /// the same project and folder checks.
    #[test]
    fn wired_changes_and_desktop_reads_are_checked_then_handed_to_the_desktop() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        let mine = projects[0].id;
        let other = projects[1].id;
        let token = "ai-v3-wired-desktop-token";
        register(
            &state,
            token,
            &[
                "read_structure",
                "read_body",
                "build_plan",
                "execute_plan",
                "comments_write",
            ],
            &[mine],
        );
        let act = |action: &str, args: serde_json::Value| app_act(&state, token, action, args);

        // Code Hangar closed (no desktop signal): whatever acts is refused at once, in this
        // process, and nothing is queued. Reads still work.
        state
            .db()
            .unwrap()
            .set_mcp_full_control_enabled(true)
            .unwrap();
        for (action, args) in [
            ("project_discovery_report", serde_json::json!({})),
            (
                "mark_project_reviewed",
                serde_json::json!({ "projectId": mine }),
            ),
            (
                "pin_item",
                serde_json::json!({ "nodeId": mine, "itemKind": "project" }),
            ),
            ("scan_start", serde_json::json!({ "projectId": mine })),
            (
                "comment_add",
                serde_json::json!({ "projectId": mine, "nodeId": mine, "body": "x" }),
            ),
            ("ai_explain_file", serde_json::json!({ "nodeId": mine })),
            ("show_project", serde_json::json!({ "projectId": mine })),
            ("show_recovery", serde_json::json!({})),
        ] {
            let error = act(action, args).unwrap_err();
            assert!(
                error.contains("Open Code Hangar first"),
                "{action}: {error}"
            );
        }
        assert!(state
            .db()
            .unwrap()
            .agent_requests_pending()
            .unwrap()
            .is_empty());
        assert!(act("projects_list", serde_json::json!({})).is_ok());
        state
            .db()
            .unwrap()
            .set_mcp_full_control_enabled(false)
            .unwrap();
        state.set_main_window_open(true);
        desktop_heartbeat(&state).unwrap();

        // Bigger changes off: nothing is queued.
        for (action, args) in [
            ("project_discovery_report", serde_json::json!({})),
            (
                "mark_project_reviewed",
                serde_json::json!({ "projectId": mine }),
            ),
            ("shell_open_default_apps", serde_json::json!({})),
            (
                "background_startup_set",
                serde_json::json!({ "enabled": true }),
            ),
        ] {
            let error = act(action, args).unwrap_err();
            assert!(error.contains("make changes"), "{action}: {error}");
        }
        state
            .db()
            .unwrap()
            .set_mcp_full_control_enabled(true)
            .unwrap();

        // Queued for the desktop, after the checks.
        for (action, args) in [
            (
                "project_discovery_report",
                serde_json::json!({ "limit": 20 }),
            ),
            ("project_discovery_cancel", serde_json::json!({})),
            (
                "mark_project_reviewed",
                serde_json::json!({ "projectId": mine }),
            ),
            (
                "background_startup_set",
                serde_json::json!({ "enabled": false }),
            ),
            ("shell_integration_status", serde_json::json!({})),
        ] {
            let queued = act(action, args).unwrap();
            assert_eq!(queued["status"], "queued", "{action}");
        }
        for (action, args) in [
            (
                "mark_project_reviewed",
                serde_json::json!({ "projectId": other }),
            ),
            // A drive, and a folder that doesn't exist, are never searched or looked at.
            (
                "project_discovery_deep_scan",
                serde_json::json!({ "rootPath": "C:\\" }),
            ),
            ("investigate_folder", serde_json::json!({ "path": "C:\\" })),
            (
                "investigate_folder",
                serde_json::json!({ "path": "C:\\no-such-folder-for-code-hangar-tests" }),
            ),
            (
                "operation_plan_start",
                serde_json::json!({ "nodeId": -1, "actionLabel": "Check" }),
            ),
        ] {
            assert!(act(action, args).is_err(), "{action}");
        }

        // Showing: like standalone_show, only with "Let AI apps make changes" on; then handed
        // to the desktop for the app's own projects. Another project, or a conversation the
        // person's list doesn't show, is refused.
        desktop_heartbeat(&state).unwrap();
        state
            .db()
            .unwrap()
            .set_mcp_full_control_enabled(false)
            .unwrap();
        let error = act("show_recovery", serde_json::json!({})).unwrap_err();
        assert!(error.contains("make changes"), "{error}");
        state
            .db()
            .unwrap()
            .set_mcp_full_control_enabled(true)
            .unwrap();
        let queued = act("show_project", serde_json::json!({ "projectId": mine })).unwrap();
        assert_eq!(queued["status"], "queued");
        // At most one show per app every 5 seconds: the window isn't pulled to the front
        // again and again.
        for (action, args) in [
            (
                "show_what_changed",
                serde_json::json!({ "projectId": mine }),
            ),
            ("show_recovery", serde_json::json!({})),
        ] {
            let error = act(action, args).unwrap_err();
            assert!(error.contains("too recently"), "{action}: {error}");
        }
        for (action, args) in [
            ("show_project", serde_json::json!({ "projectId": other })),
            (
                "show_what_changed",
                serde_json::json!({ "projectId": other }),
            ),
            ("show_file", serde_json::json!({ "nodeId": other })),
            ("show_old_copies", serde_json::json!({ "nodeId": other })),
            (
                "show_conversation",
                serde_json::json!({ "path": "C:\\not-listed.jsonl" }),
            ),
            (
                "show_loose_file",
                serde_json::json!({ "path": "C:\\Windows\\win.ini" }),
            ),
            ("show_recovery", serde_json::json!({ "extra": true })),
        ] {
            assert!(act(action, args).is_err(), "{action}");
        }

        // Paused: nothing more is queued.
        desktop_heartbeat(&state).unwrap();
        state.db().unwrap().set_mcp_read_only_mode(true).unwrap();
        let error = act("project_discovery_step", serde_json::json!({})).unwrap_err();
        assert!(error.contains("Pause"), "{error}");
        let error = act("show_recovery", serde_json::json!({})).unwrap_err();
        assert!(error.contains("Pause"), "{error}");
        state.db().unwrap().set_mcp_read_only_mode(false).unwrap();

        // In the desktop itself: a report of a folder the app didn't ask about is refused,
        // and with no desktop program hook the program's own actions say so.
        state.run_ai_actions_here();
        let error = act(
            "investigation_report",
            serde_json::json!({ "investigationId": "investigation-999999" }),
        )
        .unwrap_err();
        assert!(error.contains("asked Code Hangar to look at"), "{error}");
        let db = state.db().unwrap();
        let agent = db.automation_agents().unwrap().remove(0);
        // An acting action carried out here is recorded in the app's own history (whatever
        // came of it), never with contents; a read isn't.
        let _ = act("show_recovery", serde_json::json!({}));
        let _ = act("projects_list", serde_json::json!({}));
        let history = db.automation_activity_for_agent(agent.id, 50).unwrap();
        let shown: Vec<_> = history
            .iter()
            .filter(|entry| entry.method == crate::ai_app_activity::APP_ACTION_METHOD)
            .collect();
        assert_eq!(shown.len(), 1, "{history:?}");
        assert!(shown[0]
            .detail
            .starts_with("Show the person Code Hangar's Recovery screen"));
        // The running list is process-wide and other tests' apps share small agent ids, so it
        // isn't checked here; ai_app_activity's own tests cover an act leaving it when done.
        let epoch = db.automation_authority_epoch(agent.id).unwrap().unwrap();
        if DESKTOP_HOOK.get().is_none() {
            let error = run_action(
                &state,
                &db,
                &agent,
                epoch,
                "shell_integration_status",
                serde_json::json!({}),
            )
            .unwrap_err();
            assert!(error.contains("Open Code Hangar"), "{error}");
        }
        // A cleanup check's status for a job the app can't see is refused.
        assert!(run_action(
            &state,
            &db,
            &agent,
            epoch,
            "operation_plan_status",
            serde_json::json!({ "jobId": "plan-999" }),
        )
        .is_err());
    }

    /// Discovery hands an AI app only folders it could add itself, and only the
    /// conversations of its own projects (their titles need read_body).
    #[test]
    fn discovery_shows_only_addable_folders_and_the_apps_own_conversations() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        let (mine, other) = (&projects[0], &projects[1]);
        let scratch = hangar_test_fixtures::scratch::ScratchDir::in_root(
            &std::env::temp_dir(),
            "ch-ai-discovery",
        )
        .unwrap();
        let addable = scratch.path().join("found-project");
        let keys = scratch.path().join(".ssh").join("keys-project");
        std::fs::create_dir_all(&addable).unwrap();
        std::fs::create_dir_all(&keys).unwrap();
        let candidate = |path: &std::path::Path, registered: Option<i64>, overlap: &str| {
            hangar_core::ProjectDiscoveryCandidate {
                path: path.to_string_lossy().into_owned(),
                display_name: "found".to_string(),
                project_kind: "project".to_string(),
                confidence: "high".to_string(),
                score: 10,
                source_kinds: vec!["claude".to_string()],
                signals: vec![hangar_core::DiscoverySignal {
                    kind: "app".to_string(),
                    label: "Claude Code".to_string(),
                    detail: Some("a conversation title".to_string()),
                    confidence: "high".to_string(),
                }],
                already_registered: registered.is_some(),
                existing_project_id: registered,
                overlap_kind: overlap.to_string(),
                nested_under_registered: None,
                contains_registered_roots: Vec::new(),
                estimated_files: Some(3),
                estimated_bytes: Some(30),
                estimate_partial: false,
            }
        };
        let session = |ids: Vec<i64>, paths: Vec<String>| hangar_core::SessionDiscoveryCandidate {
            path: format!("C:\\sessions\\{}.jsonl", ids.len()),
            display_name: "Secret plan for the other project".to_string(),
            source_kind: "claude".to_string(),
            source_label: "Claude Code".to_string(),
            session_kind: "chat".to_string(),
            confidence: "high".to_string(),
            linked_project_paths: paths,
            linked_registered_project_ids: ids,
            association: "cwd".to_string(),
            modified_ms: None,
        };
        let report = hangar_core::ProjectDiscoveryReport {
            candidates: vec![
                candidate(&addable, None, "none"),
                candidate(std::path::Path::new(&other.path), Some(other.id), "same"),
                candidate(&keys, None, "none"),
                candidate(std::path::Path::new("C:\\"), None, "none"),
                candidate(&scratch.path().join("missing"), None, "none"),
            ],
            sessions: vec![
                session(vec![mine.id], vec![mine.path.clone()]),
                session(
                    vec![mine.id, other.id],
                    vec![mine.path.clone(), other.path.clone()],
                ),
            ],
            searched_locations: Vec::new(),
            duration_ms: 5,
            total_candidates: 5,
            total_sessions: 2,
        };
        let db = state.db().unwrap();
        for (scopes, titles) in [
            (vec!["read_structure"], false),
            (vec!["read_structure", "read_body"], true),
        ] {
            let agent = AutomationAgentSummary {
                id: 1,
                name: "Discovery test app".to_string(),
                scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
                project_ids: vec![mine.id],
                enabled: true,
                created_at: String::new(),
                last_seen_at: None,
            };
            let found = discovery_for_app(&state, &db, &agent, report.clone()).unwrap();
            let paths: Vec<&str> = found["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|candidate| candidate["path"].as_str().unwrap())
                .collect();
            assert_eq!(paths, vec![addable.to_string_lossy().as_ref()]);
            assert_eq!(found["foundFolders"], 1);
            // A signal's detail can quote a conversation: never handed over.
            assert!(found["candidates"][0]["signals"][0].get("detail").is_none());
            // No count of what was left out (it would count the person's other projects).
            assert!(found.get("totalCandidates").is_none());
            // Cut to fewer, it goes on saying how many it could have.
            let mut cut = found.clone();
            keep_first(&mut cut, "candidates", 0);
            assert_eq!(cut["candidates"], serde_json::json!([]));
            assert_eq!(cut["foundFolders"], 1);
            let sessions = found["sessions"].as_array().unwrap();
            assert!(sessions.len() <= 1, "{sessions:?}");
            for session in sessions {
                assert_eq!(
                    session["linkedRegisteredProjectIds"],
                    serde_json::json!([mine.id])
                );
                assert_eq!(session["displayName"].is_string(), titles);
            }
        }
    }

    fn test_agent(id: i64, name: &str) -> AutomationAgentSummary {
        AutomationAgentSummary {
            id,
            name: name.to_string(),
            scopes: vec!["read_structure".to_string()],
            project_ids: Vec::new(),
            enabled: true,
            created_at: String::new(),
            last_seen_at: None,
        }
    }

    /// The desktop program's hook runs only its own listed actions, and every question it
    /// shows for them is marked as caused by the app, by name (so it is guarded and says so).
    #[test]
    fn the_desktop_hook_runs_only_its_actions_as_the_named_app() {
        let agent = test_agent(41, "Hook test app");
        assert!(DESKTOP_HOOK_ACTIONS.contains(&"decision_provider_send"));
        assert!(run_in_desktop(&agent, "cancel_start_over", json!({}))
            .unwrap_err()
            .contains("doesn't carry out"));
        let hook: Box<DesktopActionHook> = Box::new(|action, _| {
            Ok(json!({
                "action": action,
                "aiCaused": hangar_core::ai_caused_questions(),
                "app": hangar_core::ai_causing_app(),
            }))
        });
        let seen =
            run_hook_for(hook.as_ref(), &agent, "background_startup_set", json!({})).unwrap();
        assert_eq!(seen["aiCaused"], true);
        assert_eq!(seen["app"], "Hook test app");
        // Released afterwards.
        assert!(!hangar_core::ai_caused_questions());
        // The second opinion is never sent from hangar-api itself: the desktop asks first.
        let source = include_str!("ai_client_surface.rs");
        let arm = source
            .split("\"decision_provider_send\" => {\n            let args: DecisionSendArgs")
            // The first is the check of what the app asks; the second carries it out.
            .nth(2)
            .and_then(|rest| rest.split("\"decision_provider_cancel\" => {").next())
            .unwrap();
        assert!(arm.contains("run_in_desktop("), "{arm}");
        assert!(!arm.contains("decision_provider_send_as"), "{arm}");
    }

    /// What an app started is its own: another app can't see, stop or apply it, and an
    /// investigation is known by its own id, with its own scan.
    #[test]
    fn apps_see_and_stop_only_what_they_started() {
        let (mine, other) = (test_agent(51, "Mine"), test_agent(52, "Other"));
        // Rewrite proposals.
        assert!(own_proposal(&mine, "proposal-a").is_err());
        remember_owned(&AI_PROPOSALS, mine.id, "proposal-a".to_string()).unwrap();
        assert!(own_proposal(&mine, "proposal-a").is_ok());
        assert!(own_proposal(&other, "proposal-a").is_err());
        // Permanent deletes started for an app's request.
        remember_owned(&FINAL_REMOVE_JOBS, mine.id, "final-1".to_string()).unwrap();
        assert!(own_final_remove_job(&mine, "final-1").is_ok());
        assert!(own_final_remove_job(&other, "final-1").is_err());
        assert!(own_final_remove_job(&mine, "final-2").is_err());
        // Investigations: by their own id, and only their own scan.
        remember_owned(
            &INVESTIGATIONS,
            mine.id,
            Investigation {
                id: "investigation-test-1".to_string(),
                root_id: 77,
                job_id: "scan-77".to_string(),
                path: "C:\\look".to_string(),
            },
        )
        .unwrap();
        assert_eq!(
            own_investigation(&mine, "investigation-test-1")
                .unwrap()
                .root_id,
            77
        );
        assert!(own_investigation(&other, "investigation-test-1").is_err());
        assert!(own_investigation(&mine, "77").is_err());
        assert!(own_investigation_scan(&mine, 77, "scan-77").unwrap());
        assert!(!own_investigation_scan(&mine, 77, "scan-78").unwrap());
        assert!(!own_investigation_scan(&other, 77, "scan-77").unwrap());
        // Find all runs: an app's Stop reaches only its own.
        let (mine_stop, other_stop) = (
            hangar_discovery::DiscoveryCancel::new(),
            hangar_discovery::DiscoveryCancel::new(),
        );
        let mine_run = AppDiscoveryRun::begin(&mine, &mine_stop).unwrap();
        let _other_run = AppDiscoveryRun::begin(&other, &other_stop).unwrap();
        assert!(stop_own_discovery(&mine).unwrap());
        assert!(mine_stop.is_cancelled());
        assert!(!other_stop.is_cancelled());
        drop(mine_run);
        // Finished: nothing of its own left to stop.
        assert!(!stop_own_discovery(&mine).unwrap());
    }

    /// Exports an app asks for go only where the window's own would, as its kind of file.
    #[test]
    fn ai_exports_go_only_to_plain_places_as_the_windows_kind_of_file() {
        assert!(ai_export_path("D:\\Reports\\cleanup.json", "json").is_ok());
        assert!(ai_export_path("D:\\Reports\\summary.html", "html").is_ok());
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\me".to_string());
        for (path, extension) in [
            ("D:\\Reports\\cleanup.bat", "json"),
            ("D:\\Reports\\cleanup.json.cmd", "json"),
            ("D:\\Reports\\summary.json", "html"),
            ("D:\\cleanup.json:evil.cmd", "json"),
            ("D:\\Reports\\SECRET~1\\cleanup.json", "json"),
            ("\\\\server\\share\\cleanup.json", "json"),
            ("D:\\repo\\.git\\hooks\\cleanup.json", "json"),
            ("D:\\me\\.ssh\\cleanup.json", "json"),
            (
                "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\a.json",
                "json",
            ),
            ("C:\\Windows\\Temp\\a.json", "json"),
            ("C:\\Program Files\\Code Hangar\\a.json", "json"),
        ] {
            assert!(ai_export_path(path, extension).is_err(), "{path}");
        }
        let startup = format!(
            "{home}\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\a.json"
        );
        assert!(ai_export_path(&startup, "json").is_err());
    }

    /// Restoring to another folder never turns a private or protected item into a readable
    /// one: by name (keys, tokens, .env) or by place (.git, .ssh, AI apps' settings).
    #[test]
    fn a_private_or_protected_item_is_never_restored_by_an_app() {
        for path in [
            "C:\\work\\app\\.env",
            "C:\\work\\app\\api-token.txt",
            "C:\\work\\app\\.git\\config",
            "C:\\Users\\me\\.ssh\\notes.md",
            "C:\\work\\app\\deploy_key",
            "C:\\Users\\me\\.codex\\config.toml",
            "C:\\Users\\me\\.claude.json",
            // Loose files an app names are refused the same way.
            "C:\\Users\\me\\.codex\\auth.json",
            "C:\\Users\\me\\.kube\\config",
            "C:\\Users\\me\\.docker\\config.json",
            "C:\\Users\\me\\AppData\\Roaming\\GitHub CLI\\gh\\hosts.yml",
        ] {
            assert!(restore_would_reveal(path), "{path}");
        }
        assert!(!restore_would_reveal("C:\\work\\app\\docs\\readme.md"));
    }

    /// A key's status only for the address the second opinion is set to now.
    #[test]
    fn key_status_is_only_for_the_configured_address() {
        let config = hangar_core::SecondOpinionConfig {
            source: "jev".to_string(),
            jev: Some(hangar_core::JevEntryConfig {
                runs_at: "compatible".to_string(),
                address: "https://ai.example.test/v1".to_string(),
                model: String::new(),
            }),
        };
        assert!(key_status_address_allowed(&config, None).is_ok());
        assert!(key_status_address_allowed(&config, Some(" https://AI.example.test/v1 ")).is_ok());
        assert!(
            key_status_address_allowed(&config, Some("https://other.example.test/v1")).is_err()
        );
        let off = hangar_core::SecondOpinionConfig::default();
        assert!(key_status_address_allowed(&off, Some("https://ai.example.test/v1")).is_err());
    }
    /// What an app started is remembered per app: a busy app forgets only its own oldest,
    /// never what another app started.
    #[test]
    fn a_busy_app_never_pushes_out_what_another_app_started() {
        let list: OwnedList<String> = std::sync::Mutex::new(Vec::new());
        remember_owned(&list, 2, "quiet-app-job".to_string()).unwrap();
        for at in 0..(MOST_REMEMBERED + 50) {
            remember_owned(&list, 1, format!("busy-{at}")).unwrap();
        }
        assert!(owned_by(&list, 2, "quiet-app-job").unwrap());
        assert!(!owned_by(&list, 1, "busy-0").unwrap());
        assert!(owned_by(&list, 1, &format!("busy-{}", MOST_REMEMBERED + 49)).unwrap());
        let busy = list
            .lock()
            .unwrap()
            .iter()
            .filter(|(id, _)| *id == 1)
            .count();
        assert_eq!(busy, MOST_REMEMBERED);
    }

    /// An export's folder is checked again as Windows resolves it: a plain-looking folder that
    /// is a junction into a key folder is refused like that folder.
    #[cfg(windows)]
    #[test]
    fn an_export_through_a_junction_is_checked_where_it_really_lands() {
        let scratch = hangar_test_fixtures::scratch::ScratchDir::in_root(
            &std::env::temp_dir(),
            "ch-ai-export-junction",
        )
        .unwrap();
        let keys = scratch.path().join(".ssh");
        std::fs::create_dir_all(&keys).unwrap();
        let plain = scratch.path().join("reports");
        std::fs::create_dir_all(&plain).unwrap();
        let link = scratch.path().join("plain-looking");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&keys)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let written = |folder: &std::path::Path| {
            crate::ai_requests::real_path(&folder.join("summary.html").to_string_lossy()).unwrap()
        };
        assert!(ai_export_path(&written(&plain), "html").is_ok());
        let error = ai_export_path(&written(&link), "html").unwrap_err();
        assert!(error.contains("sign-in keys"), "{error}");
    }

    /// Which conversations an app may read is asked from the disk for every question: when a
    /// project's folder was replaced since the last one, the last answer counts for nothing.
    #[cfg(windows)]
    #[test]
    fn a_replaced_project_folder_changes_the_next_answer_about_conversations() {
        let scratch = hangar_test_fixtures::scratch::ScratchDir::in_root(
            &std::env::temp_dir(),
            "ch-ai-replaced-folder",
        )
        .unwrap();
        let at = |name: &str| scratch.path().join(name);
        for folder in [r"mine\src", r"theirs\src"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        let state = crate::AppState::memory().unwrap();
        let [mine, theirs] = ["mine", "theirs"].map(|name| {
            let root = crate::roots_add(&state, at(name).to_string_lossy().into_owned()).unwrap();
            let db = state.db().unwrap();
            db.project_id_for_root_path(&root.path).unwrap().unwrap()
        });
        let agent = AutomationAgentSummary {
            id: 1,
            name: "Test AI app".to_string(),
            scopes: Vec::new(),
            project_ids: vec![mine],
            enabled: true,
            created_at: String::new(),
            last_seen_at: None,
        };
        let conversation = |name: &str, folder: &str| hangar_core::SessionDiscoveryCandidate {
            path: name.to_string(),
            display_name: name.to_string(),
            source_kind: "test".to_string(),
            source_label: "Test".to_string(),
            session_kind: "chat".to_string(),
            confidence: "high".to_string(),
            linked_project_paths: vec![at(folder).to_string_lossy().into_owned()],
            linked_registered_project_ids: vec![mine],
            association: "registered_project".to_string(),
            modified_ms: None,
        };
        // One worked in the project's own folder, written in other letters; one in a folder
        // inside it.
        made_up_conversations::set(vec![
            conversation("whole", "MINE"),
            conversation("inside", r"mine\src"),
        ]);
        let readable = |project| {
            let sessions = readable_sessions(&state, &agent, project).unwrap();
            let names = sessions.into_iter().map(|session| session.path);
            names.collect::<Vec<_>>()
        };
        assert_eq!(readable(mine), ["whole", "inside"]);
        assert!(readable(theirs).is_empty());

        // The folder inside it now leads to a project this app wasn't given.
        std::fs::remove_dir(at(r"mine\src")).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(at(r"mine\src"))
            .arg(at(r"theirs\src"))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert_eq!(readable(mine), ["whole"]);

        // The project's folder is gone, so nothing says "MINE" is the same one any more.
        std::fs::rename(at("mine"), at("moved")).unwrap();
        assert_eq!(readable(mine), ["inside"], "by its text alone");
        std::fs::create_dir_all(at(r"mine\src")).unwrap();
        assert_eq!(readable(mine), ["whole", "inside"]);
        made_up_conversations::set(Vec::new());
    }

    /// A project moved into one the app wasn't given: the app learns that it moved, never where.
    #[test]
    fn a_project_moved_into_a_withheld_one_does_not_name_it() {
        let workspace = tempfile::tempdir().unwrap();
        let state = crate::AppState::memory().unwrap();
        let at = |name: &str| {
            let folder = workspace.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            folder.to_string_lossy().into_owned()
        };
        let [mine, theirs, inner] = ["mine", "theirs", r"theirs\inner"].map(|name| {
            let root = crate::roots_add(&state, at(name)).unwrap();
            let db = state.db().unwrap();
            db.project_id_for_root_path(&root.path).unwrap().unwrap()
        });
        let told = |projects: &[i64], now: &str| {
            let agent = AutomationAgentSummary {
                project_ids: projects.to_vec(),
                ..test_agent(1, "Test AI app")
            };
            let location = crate::ProjectLocation {
                project_id: mine,
                path: at("mine"),
                status: "moved".to_string(),
                new_path: Some(at(now)),
            };
            let location = location_for_app(&state, &agent, location).unwrap();
            assert_eq!(location.status, "moved");
            location.new_path
        };
        assert_eq!(
            told(&[mine], r"elsewhere\mine"),
            Some(at(r"elsewhere\mine"))
        );
        assert_eq!(told(&[mine], r"theirs\mine"), None);
        assert_eq!(
            told(&[mine, theirs], r"theirs\mine"),
            Some(at(r"theirs\mine"))
        );
        // The deepest project that holds the place decides.
        assert_eq!(told(&[mine, theirs], r"theirs\inner\mine"), None);
        assert!(told(&[mine, inner], r"theirs\inner\mine").is_some());
    }

    /// Conversations: an app sees exactly what the person's conversation list shows, and its
    /// text as the person's ordinary preview shows it (secrets masked, never the reveal).
    #[test]
    fn conversations_are_the_persons_list_with_secrets_masked() {
        let state = crate::AppState::memory().unwrap();
        assert_eq!(crate::session_view_options(&state).unwrap(), (false, false));
        crate::session_view_options_set(&state, true, false).unwrap();
        assert_eq!(crate::session_view_options(&state).unwrap(), (true, false));
        crate::session_view_options_set(&state, false, true).unwrap();
        assert_eq!(crate::session_view_options(&state).unwrap(), (false, true));
        // A conversation the list doesn't show is refused, whatever its name.
        let error = visible_session(&state, "C:\\nowhere\\not-a-conversation.jsonl").unwrap_err();
        assert!(error.contains("sessions_visible"), "{error}");
        // The list's options are the person's alone.
        assert_eq!(ai_rule("session_view_options_set"), Some(AiRule::Never));
        // The preview is the ordinary one: never revealed, never the whole conversation.
        let source = include_str!("ai_client_surface.rs");
        let arm = source
            .split("\"session_preview\" => {\n            let args: PathArgs")
            .nth(1)
            .and_then(|rest| rest.split("\"session_change_set\" => {").next())
            .unwrap();
        assert!(arm.contains("visible_session(state, &args.path)?"), "{arm}");
        let call: String = arm
            .split("session_preview_window(")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(call, "args.path,false,None,false,", "{arm}");
        // What the preview masks (the person's own redaction), on text a conversation holds.
        let raw =
            "use key=sk-ABCDEF1234567890ABCDEFGH and Authorization: Bearer abcdef123456ghijkl";
        let (masked, count) = crate::redact_secrets(raw);
        assert_eq!(count, 2, "{masked}");
        assert!(!masked.contains("sk-ABCDEF1234567890ABCDEFGH"), "{masked}");
        assert_eq!(
            crate::session_visible_text(raw, masked.clone(), false),
            masked
        );
    }

    /// Files outside the projects: every Viewer action is classified, routed through the
    /// desktop with the app named, and the answer is checked again.
    #[test]
    fn viewer_actions_run_in_the_desktop_with_the_persons_rules() {
        for action in [
            "standalone_show",
            "standalone_read",
            "open_local_file_preview",
            "standalone_list_folder",
            "standalone_resolve_link",
            "standalone_project_suggestion",
            "standalone_review",
            "standalone_save",
            "standalone_versions",
            "standalone_version_compare",
            "standalone_version_restore",
            "standalone_old_copies",
            "standalone_old_copy_compare",
            "standalone_old_copy_restore",
            "standalone_draft_read",
            "standalone_draft_save",
            "standalone_draft_continue_older",
            "standalone_interrupted_keep",
        ] {
            assert!(ai_action(action).is_some(), "{action}");
            assert!(DESKTOP_HOOK_ACTIONS.contains(&action), "{action}");
        }
        // Deleting the Viewer's own data stays the person's (Authorise, not offered).
        for action in [
            "standalone_version_delete",
            "standalone_versions_erase_all",
            "standalone_draft_discard",
            "standalone_draft_delete_older",
        ] {
            assert_eq!(ai_rule(action), Some(AiRule::Authorise), "{action}");
            assert!(ai_action(action).is_none(), "{action}");
        }
        assert_eq!(ai_rule("standalone_open"), Some(AiRule::WindowOnly));
        // Text needs read_body; saves and put-backs are changes.
        for action in [
            "standalone_read",
            "open_local_file_preview",
            "standalone_review",
            "standalone_version_compare",
            "standalone_old_copy_compare",
            "standalone_draft_read",
            "session_preview",
            "session_change_set",
        ] {
            assert_eq!(ai_action(action).unwrap().scope, "read_body", "{action}");
        }
        for action in [
            "standalone_save",
            "standalone_version_restore",
            "standalone_old_copy_restore",
            "standalone_draft_save",
            "standalone_show",
        ] {
            assert!(ai_action(action).unwrap().changes, "{action}");
        }
        // The hook names the app, and the answer of a read is checked again.
        let source = include_str!("ai_client_surface.rs");
        let run = source
            .split("fn run_loose(")
            .nth(1)
            .and_then(|rest| rest.split("\nfn visible_sessions(").next())
            .unwrap();
        assert!(
            run.contains("check_loose(state, db, action, &args)?"),
            "{run}"
        );
        assert!(
            run.contains("forwarded[\"agentId\"] = json!(agent.id)"),
            "{run}"
        );
        assert!(
            run.contains("run_in_desktop(agent, action, forwarded)"),
            "{run}"
        );
        assert!(run.contains("[\"otherNames\"]"), "{run}");
        let agent = test_agent(61, "Viewer test app");
        let hook: Box<DesktopActionHook> = Box::new(|action, args| {
            Ok(json!({
                "action": action,
                "app": hangar_core::ai_causing_app(),
                "agentId": args["agentId"],
            }))
        });
        let seen = run_hook_for(
            hook.as_ref(),
            &agent,
            "standalone_read",
            json!({ "agentId": agent.id }),
        )
        .unwrap();
        assert_eq!(seen["app"], "Viewer test app");
        assert_eq!(seen["agentId"], 61);
    }
}

#[cfg(test)]
mod notice_check_tests {
    use super::*;

    /// A notice is shown only when the act's own checks pass (`run_action`): every act with a
    /// notice description must be one those checks know, or its notice would never show.
    #[test]
    fn every_described_act_is_known_to_the_checks_that_gate_its_notice() {
        let state = crate::AppState::memory().unwrap();
        let projects = crate::projects_list(&state).unwrap();
        let db = state.db().unwrap();
        let agent = db
            .automation_register(
                "Notice check app",
                &crate::automation_token_hash("notice-check-token"),
                &[
                    "read_structure".to_string(),
                    "read_body".to_string(),
                    "build_plan".to_string(),
                    "execute_plan".to_string(),
                ],
                &[projects[0].id],
            )
            .unwrap();
        let args = json!({});
        for action in AI_CLIENT_ACTIONS.iter().filter(|action| acts(action)) {
            if crate::ai_app_activity::notice_description(&NoNames, action.name, &args).is_none() {
                continue;
            }
            if let Err(error) = check_change(&state, &db, &agent, action.name, &args) {
                assert!(
                    !error.contains("isn't available to AI tools yet"),
                    "{}: {error}",
                    action.name
                );
            }
        }
        // And the notice is gated on them, in the one place acts start.
        let source = include_str!("ai_client_surface.rs");
        let run = source
            .split("\nfn run_action(")
            .nth(1)
            .and_then(|rest| rest.split("\nfn run_action_now(").next())
            .unwrap();
        assert!(
            run.contains("check_change(state, db, agent, action, &args).is_ok()"),
            "{run}"
        );
        // What an app shows names it to the desktop, which decides whether the window comes up.
        let show = source
            .split("\nfn show_in_window(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(
            show.contains("details[\"agentId\"] = json!(agent.id)"),
            "{show}"
        );
    }

    struct NoNames;

    impl crate::ai_app_activity::NoticeNames for NoNames {
        fn node(&self, _node_id: i64) -> Option<String> {
            None
        }
        fn project(&self, _project_id: i64) -> Option<String> {
            None
        }
    }

    #[test]
    fn ai_annotation_delete_refuses_file_in_withheld_nested_project() {
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path().join("outer");
        let inner = outer.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        let file = inner.join("notes.md");
        std::fs::write(&file, "# Notes\n\nAnchored note target.\n").unwrap();

        let outer_root = hangar_fs::validate_local_scan_root(&outer)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let inner_root = hangar_fs::validate_local_scan_root(&inner)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let file_abs = std::path::Path::new(&inner_root)
            .join("notes.md")
            .to_string_lossy()
            .into_owned();

        let state = crate::AppState::memory().unwrap();
        let db = state.db().unwrap();
        db.roots_add(&outer_root).unwrap();
        db.roots_add(&inner_root).unwrap();
        let make_scanned = |relative_path: &str| hangar_core::ScannedFile {
            absolute_path: file_abs.clone(),
            relative_path: relative_path.to_string(),
            display_path: relative_path.to_string(),
            display_name: "notes.md".to_string(),
            item_kind: "file".to_string(),
            is_markdown: true,
            is_context: true,
            is_sensitive: false,
            protected_level: None,
            child_count: 0,
            fully_scanned: true,
            collapse_default: false,
            scan_error: None,
            identity: Some(hangar_fs::inspect_path_identity(&file)),
            body: Some("# Notes\n\nAnchored note target.\n".to_string()),
            body_unchanged: false,
        };
        db.load_scanned_root(&outer_root, &[make_scanned("inner/notes.md")], None)
            .unwrap();
        db.load_scanned_root(&inner_root, &[make_scanned("notes.md")], None)
            .unwrap();

        let outer_id = db.project_id_for_root_path(&outer_root).unwrap().unwrap();
        let inner_id = db.project_id_for_root_path(&inner_root).unwrap().unwrap();
        let node_id = db
            .nav_node_for_relative_path(outer_id, "inner/notes.md")
            .unwrap()
            .unwrap();
        let shared = db.node_project_ids(node_id).unwrap();
        assert!(shared.contains(&outer_id) && shared.contains(&inner_id));

        let scopes = vec![
            "read_structure".to_string(),
            "read_body".to_string(),
            "build_plan".to_string(),
            "execute_plan".to_string(),
        ];
        let outer_only_agent = db
            .automation_register(
                "Outer only app",
                &crate::automation_token_hash("outer-only-annotation-delete-token"),
                &scopes,
                &[outer_id],
            )
            .unwrap();
        let args = json!({ "nodeId": node_id, "annotationId": 1 });
        let err = check_change(
            &state,
            &db,
            &outer_only_agent,
            "ai_annotation_delete",
            &args,
        )
        .unwrap_err();
        assert!(
            err.contains("also belongs to a project this app wasn't given"),
            "{err}"
        );
        #[cfg(feature = "online_ai")]
        {
            let run_err = run_action_now(
                &state,
                &db,
                &outer_only_agent,
                0,
                "ai_annotation_delete",
                args.clone(),
            )
            .unwrap_err();
            assert!(
                run_err.contains("also belongs to a project this app wasn't given"),
                "{run_err}"
            );
        }

        let both_agent = db
            .automation_register(
                "Both projects app",
                &crate::automation_token_hash("both-projects-annotation-delete-token"),
                &scopes,
                &[outer_id, inner_id],
            )
            .unwrap();
        assert!(check_change(&state, &db, &both_agent, "ai_annotation_delete", &args).is_ok());
    }
}
