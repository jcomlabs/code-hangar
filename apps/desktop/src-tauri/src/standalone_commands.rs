//! Tauri commands for the Viewer: files and folders opened from outside your
//! projects. None of them writes to Code Hangar's list; see
//! `hangar_api::standalone_doc`.

use hangar_api::AppState;
#[cfg(feature = "mutation")]
use hangar_api::{StandaloneRemovalFacts, StandaloneRemovalRequest};
use hangar_core::PreviewMode;
use tauri::State;

fn authorize_view_path(
    authority: &crate::native_path_authority::NativePathAuthorizations,
    path: &str,
) -> Result<crate::native_path_authority::AuthorizedLocalPath, String> {
    authority.authorize_exact_or_prompt(
        path,
        crate::native_path_authority::PathCapability::ViewExact,
        |facts, capability| {
            crate::native_destructive_confirmation::confirm_local_path_access(
                facts,
                asked_label(capability),
            )
        },
    )
}

/// What the person is asked to allow. When an AI app asked (through its own path permissions,
/// never the person's), the question says the app gets to read the file.
fn asked_label(capability: crate::native_path_authority::PathCapability) -> &'static str {
    use crate::native_path_authority::PathCapability;
    if !hangar_core::ai_caused_questions() {
        return capability.label();
    }
    match capability {
        PathCapability::BrowseTree => {
            "let the AI app that asked browse and read supported files in this folder"
        }
        _ => "let the AI app that asked read and work on this local file",
    }
}

/// How long after an AI app shows a file the Viewer's first question about its folder still
/// counts as caused by that app.
const AI_SHOWN_FOLDER_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);

/// Folders of files AI apps just showed in the person's Viewer, with the app's name. The
/// Viewer then browses that folder in the person's window, and Windows asks the person; the
/// question must say the app caused it, never "you just asked for this".
static AI_SHOWN_FOLDERS: std::sync::Mutex<Vec<(String, String, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());

fn folder_key(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Remember that `app` showed `file` in the Viewer (its folder's next question names the app;
/// an empty name reads "An AI app connected to Code Hangar").
#[cfg_attr(not(feature = "agent_automation"), allow(dead_code))]
pub(crate) fn note_ai_shown_file(file: &str, app: &str) {
    let Some(folder) = std::path::Path::new(&file.replace('/', "\\"))
        .parent()
        .map(|parent| parent.to_string_lossy().to_string())
    else {
        return;
    };
    if let Ok(mut shown) = AI_SHOWN_FOLDERS.lock() {
        shown.retain(|(_, _, at)| at.elapsed() < AI_SHOWN_FOLDER_WINDOW);
        shown.truncate(31);
        shown.insert(
            0,
            (
                folder_key(&folder),
                app.to_string(),
                std::time::Instant::now(),
            ),
        );
    }
}

/// The app that just showed a file in `folder`, taken once: only the question that follows
/// the show is attributed to it.
fn take_ai_that_showed(folder: &str) -> Option<String> {
    let key = folder_key(folder);
    let mut shown = AI_SHOWN_FOLDERS.lock().ok()?;
    shown.retain(|(_, _, at)| at.elapsed() < AI_SHOWN_FOLDER_WINDOW);
    let index = shown
        .iter()
        .position(|(candidate, _, _)| *candidate == key)?;
    Some(shown.remove(index).1)
}

fn authorize_browse_root(
    authority: &crate::native_path_authority::NativePathAuthorizations,
    path: &str,
) -> Result<crate::native_path_authority::AuthorizedLocalPath, String> {
    authority.authorize_folder_or_prompt(
        path,
        crate::native_path_authority::PathCapability::BrowseTree,
        |facts, capability| {
            // The person's own window browsing the folder of a file an AI app just showed:
            // the grant is still the person's, but the question says the app caused it.
            let label = asked_label(capability);
            let app = if hangar_core::ai_caused_questions() {
                None
            } else {
                take_ai_that_showed(path).or_else(|| take_ai_that_showed(&facts.path))
            };
            let _caused = app
                .as_deref()
                .map(hangar_core::AiCausedQuestions::begin_for_app);
            crate::native_destructive_confirmation::confirm_local_path_access(facts, label)
        },
    )
}

#[cfg(feature = "mutation")]
fn native_safe_text(value: &str) -> Result<String, String> {
    use std::fmt::Write;

    if value.chars().count() > 1_000 {
        return Err(
            "A Viewer path is too long to show safely in Windows. Nothing was deleted.".into(),
        );
    }
    let mut safe = String::new();
    for character in value.chars() {
        if character.is_control()
            || matches!(character, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{206F}')
        {
            let _ = write!(safe, "\\u{{{:X}}}", character as u32);
        } else {
            safe.push(character);
        }
    }
    Ok(safe)
}

#[cfg(feature = "mutation")]
fn removal_message(facts: &StandaloneRemovalFacts) -> Result<String, String> {
    use std::fmt::Write;

    let (question, consequence) = match facts.request {
        StandaloneRemovalRequest::Version { version_id: Some(_), .. } => (
            "Delete this previous version?",
            "Its text will no longer be available in Viewer.",
        ),
        StandaloneRemovalRequest::Version { version_id: None, .. } => (
            "Delete this file's previous versions?",
            "Their text will no longer be available in Viewer. A copy that an unfinished save still needs is kept.",
        ),
        StandaloneRemovalRequest::AllVersions => (
            "Delete all previous versions kept by Viewer?",
            "Their text will no longer be available in Viewer. Copies that unfinished saves still need are kept.",
        ),
        StandaloneRemovalRequest::Draft { .. } => (
            "Delete this draft?",
            "The unsaved text in this draft will be lost. The file itself doesn't change.",
        ),
        StandaloneRemovalRequest::OlderDraft { .. } => (
            "Delete this older draft?",
            "It may belong to another drive that used the same letter. Its unsaved text will be lost. The file itself doesn't change.",
        ),
    };
    let drafts = matches!(
        facts.request,
        StandaloneRemovalRequest::Draft { .. } | StandaloneRemovalRequest::OlderDraft { .. }
    );
    let mut message = format!("{question}\n");
    if let Some(path) = &facts.display_path {
        let _ = write!(message, "\nFile: {}", native_safe_text(path)?);
    }
    let _ = write!(
        message,
        "\nFiles: {}\n{}: {}\nSize: {}",
        facts.files,
        if drafts {
            "Drafts"
        } else {
            "Previous versions"
        },
        facts.items,
        crate::native_destructive_confirmation::size_text(facts.bytes),
    );
    if facts.includes_older_copy {
        message.push_str(
            "\nA matching draft kept before Code Hangar told drives apart is deleted too.",
        );
    }
    if facts.sample_paths.len() > 1 {
        let _ = write!(
            message,
            "\n\nFiles (first {} of {}):",
            facts.sample_paths.len(),
            facts.files
        );
        for path in &facts.sample_paths {
            let _ = write!(message, "\n- {}", native_safe_text(path)?);
        }
    }
    let _ = write!(
        message,
        "\n\n{consequence}\n\nChoose Yes only if you just asked for this in Code Hangar. No leaves them as they are."
    );
    Ok(message)
}

/// The Windows title for one Viewer delete, naming what goes.
#[cfg(all(feature = "mutation", windows))]
fn removal_title(facts: &StandaloneRemovalFacts) -> &'static str {
    match facts.request {
        StandaloneRemovalRequest::Version {
            version_id: Some(_),
            ..
        } => "Code Hangar: delete this previous version?",
        StandaloneRemovalRequest::Version {
            version_id: None, ..
        }
        | StandaloneRemovalRequest::AllVersions => "Code Hangar: delete previous versions?",
        StandaloneRemovalRequest::Draft { .. } | StandaloneRemovalRequest::OlderDraft { .. } => {
            "Code Hangar: delete draft?"
        }
    }
}

#[cfg(all(feature = "mutation", windows))]
fn confirm_removal(facts: &StandaloneRemovalFacts) -> Result<bool, String> {
    // One process-wide slot, shared with every other native question in the program, so a Viewer
    // question and a destructive question can never be on screen at the same time.
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Viewer confirmation is already open. Nothing was deleted.".to_string()
    })?;
    let message = removal_message(facts)?;
    // Owned by the main window, and refused in a test run.
    hangar_api::native_question::ask_yes_no(removal_title(facts), &message)?.ok_or_else(|| {
        "Windows could not show the Viewer confirmation. Nothing was deleted.".to_string()
    })
}

#[cfg(all(feature = "mutation", not(windows)))]
fn confirm_removal(_facts: &StandaloneRemovalFacts) -> Result<bool, String> {
    Err("Native Viewer confirmation requires Windows. Nothing was deleted.".into())
}

#[cfg(feature = "mutation")]
fn remove_after_native_yes(
    state: &AppState,
    request: StandaloneRemovalRequest,
) -> Result<u64, String> {
    let facts = hangar_api::standalone_removal_facts(state, request.clone())?;
    if facts.items == 0 {
        return Ok(0);
    }
    if !confirm_removal(&facts)? {
        return Err("Viewer deletion cancelled in Windows. Nothing was deleted.".into());
    }
    // The person answered a question about the facts read before it. Read them again and refuse if
    // the selection moved, exactly as every other destructive command does, so the guarantee sits
    // at the point of consent instead of one layer down. The digest names the exact selected
    // records; the counts catch anything the digest could not describe. The backend's own snapshot
    // check still runs underneath.
    let current = hangar_api::standalone_removal_facts(state, request)?;
    if current.digest != facts.digest
        || current.items != facts.items
        || current.files != facts.files
    {
        return Err(
            "This changed while the Windows question was open, so nothing was deleted. Review the list and confirm again."
                .to_string(),
        );
    }
    hangar_api::standalone_removal_apply(state, facts)
}

#[tauri::command]
pub async fn standalone_open(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
    mode: PreviewMode,
    first_frame: Option<bool>,
) -> Result<hangar_api::StandaloneDocument, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_open(&app_state, path, mode, first_frame.unwrap_or(false))
    })
    .await
}

#[tauri::command]
pub async fn standalone_list_folder(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    root: String,
    relative_path: Option<String>,
) -> Result<hangar_api::StandaloneFolderListing, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_browse_root(&path_authority, &root)?;
        guard.verify()?;
        hangar_api::standalone_list_folder_in(&app_state, root, relative_path)
    })
    .await
}

#[tauri::command]
pub async fn standalone_resolve_link(
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    root: String,
    from_path: String,
    target: String,
) -> Result<hangar_api::StandaloneLinkTarget, String> {
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_browse_root(&path_authority, &root)?;
        guard.verify()?;
        hangar_api::standalone_resolve_link(root, from_path, target)
    })
    .await
}

#[tauri::command]
pub async fn standalone_project_suggestion(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<hangar_api::StandaloneProjectSuggestion, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_project_suggestion(&app_state, path)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_review(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
    content: String,
    expected_hash: String,
) -> Result<hangar_core::FileEditPreview, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_review(&app_state, path, content, expected_hash)
    })
    .await
}

#[cfg(feature = "mutation")]
// Tauri maps these named parameters directly from the existing Viewer IPC
// contract; wrapping them would change the frontend command payload.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn standalone_save(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    grants: State<'_, crate::native_action_grants::NativeActionGrants>,
    path: String,
    content: String,
    expected_hash: String,
    reviewed_after_hash: String,
    // The stamp of the draft the Viewer read and continued (or last kept
    // itself). Only that draft is deleted by the save; absent keeps any draft.
    draft_saved_at: Option<String>,
) -> Result<hangar_api::StandaloneSaveResult, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    let grants = grants.inner().clone();
    crate::run_blocking(move || {
        save_now(
            &app_state,
            &path_authority,
            &grants,
            path,
            content,
            expected_hash,
            reviewed_after_hash,
            draft_saved_at,
        )
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_versions(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<Vec<hangar_api::StandaloneVersion>, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_versions(&app_state, path)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_version_compare(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
    version_id: i64,
) -> Result<hangar_core::EditSnapshotComparison, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_version_compare(&app_state, path, version_id)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_version_restore(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    grants: State<'_, crate::native_action_grants::NativeActionGrants>,
    path: String,
    version_id: i64,
    expected_hash: String,
) -> Result<hangar_api::StandaloneSaveResult, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    let grants = grants.inner().clone();
    crate::run_blocking(move || {
        version_restore_now(
            &app_state,
            &path_authority,
            &grants,
            path,
            version_id,
            expected_hash,
        )
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_version_delete(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
    version_id: Option<i64>,
) -> Result<u64, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        remove_after_native_yes(
            &app_state,
            StandaloneRemovalRequest::Version { path, version_id },
        )
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_interrupted_keep(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_interrupted_keep(&app_state, path)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_versions_summary(
    state: State<'_, AppState>,
) -> Result<hangar_api::StandaloneVersionsSummary, String> {
    let app_state = state.inner().clone();
    crate::run_blocking(move || hangar_api::standalone_versions_summary(&app_state)).await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_versions_erase_all(state: State<'_, AppState>) -> Result<u64, String> {
    let app_state = state.inner().clone();
    crate::run_blocking(move || {
        remove_after_native_yes(&app_state, StandaloneRemovalRequest::AllVersions)
    })
    .await
}

/// The old copies of a Viewer file (`notas.old.md`, …), newest first: in Code
/// Hangar's old copies folder, then next to the file.
#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_old_copies(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<Vec<hangar_api::StandaloneOldCopy>, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_old_copies(&app_state, path)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_old_copy_compare(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
    depth: u32,
    old_hash: String,
    location: Option<String>,
) -> Result<hangar_core::EditSnapshotComparison, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_old_copy_compare(&app_state, path, depth, old_hash, location)
    })
    .await
}

#[cfg(feature = "mutation")]
// Keep the established named Tauri payload: each field is independently
// rebound to the native confirmation before the restore.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn standalone_old_copy_restore(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    grants: State<'_, crate::native_action_grants::NativeActionGrants>,
    path: String,
    depth: u32,
    old_hash: String,
    expected_hash: String,
    location: Option<String>,
) -> Result<hangar_api::StandaloneSaveResult, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    let grants = grants.inner().clone();
    crate::run_blocking(move || {
        old_copy_restore_now(
            &app_state,
            &path_authority,
            &grants,
            path,
            depth,
            old_hash,
            expected_hash,
            location,
        )
    })
    .await
}

/// Open Code Hangar's old copies folder of one Viewer file in File Explorer.
/// The folder comes from the file's path in the backend.
#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_old_copies_folder_open(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<(), String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_old_copies_folder_open(&app_state, path)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_viewer_settings(
    state: State<'_, AppState>,
) -> Result<hangar_api::StandaloneViewerSettings, String> {
    let app_state = state.inner().clone();
    crate::run_blocking(move || hangar_api::standalone_viewer_settings(&app_state)).await
}

/// "Keep the old copy next to the file" (off by default).
#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_set_keep_old_copy_next_to_file(
    state: State<'_, AppState>,
    on: bool,
) -> Result<hangar_api::StandaloneViewerSettings, String> {
    let app_state = state.inner().clone();
    crate::run_blocking(move || {
        hangar_api::standalone_set_keep_old_copy_next_to_file(&app_state, on)
    })
    .await
}

/// Soft saves: the text being edited, kept in Code Hangar's data folder. The
/// file itself is never touched.
#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_draft_save(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
    base_hash: String,
    text: String,
) -> Result<String, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_draft_save(&app_state, path, base_hash, text)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_draft_read(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<Option<hangar_api::StandaloneDraft>, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_draft_read(&app_state, path)
    })
    .await
}

#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_draft_discard(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        remove_after_native_yes(&app_state, StandaloneRemovalRequest::Draft { path })
            .map(|deleted| deleted > 0)
    })
    .await
}

/// "Continue this draft anyway": a draft an earlier Code Hangar kept under
/// the drive letter moves under the file's drive (copied, checked, then the
/// older one removed). The file itself is never touched.
#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_draft_continue_older(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<hangar_api::StandaloneDraft, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        hangar_api::standalone_draft_continue_older(&app_state, path)
    })
    .await
}

/// Delete the draft an earlier Code Hangar kept under the drive letter, on
/// the person's request. The file itself is never touched.
#[cfg(feature = "mutation")]
#[tauri::command]
pub async fn standalone_draft_delete_older(
    state: State<'_, AppState>,
    path_authority: State<'_, crate::native_path_authority::NativePathAuthorizations>,
    path: String,
) -> Result<bool, String> {
    let app_state = state.inner().clone();
    let path_authority = path_authority.inner().clone();
    crate::run_blocking(move || {
        let guard = authorize_view_path(&path_authority, &path)?;
        guard.verify()?;
        remove_after_native_yes(&app_state, StandaloneRemovalRequest::OlderDraft { path })
            .map(|deleted| deleted > 0)
    })
    .await
}

/// A Viewer save, with the person's Windows question first (naming the AI app when one asked).
#[cfg(feature = "mutation")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_now(
    app_state: &AppState,
    path_authority: &crate::native_path_authority::NativePathAuthorizations,
    grants: &crate::native_action_grants::NativeActionGrants,
    path: String,
    content: String,
    expected_hash: String,
    reviewed_after_hash: String,
    draft_saved_at: Option<String>,
) -> Result<hangar_api::StandaloneSaveResult, String> {
    let guard = authorize_view_path(path_authority, &path)?;
    let before = hangar_api::standalone_review(
        app_state,
        path.clone(),
        content.clone(),
        expected_hash.clone(),
    )?;
    if before.after_hash != reviewed_after_hash {
        return Err("The draft no longer matches the reviewed change. Nothing was saved.".into());
    }
    let facts = serde_json::json!({
        "path": guard.facts(),
        "review": before.clone(),
        "draftSavedAt": draft_saved_at.clone(),
    });
    let binding = crate::native_action_binding("standalone_save", &facts)?;
    let token = crate::native_destructive_confirmation::run_after_yes(
        || {
            crate::native_destructive_confirmation::confirm_exact_local_file_change(
                "Save your changes to this file",
                guard.facts(),
                &before.before_hash,
                &before.after_hash,
                before.added_lines,
                before.removed_lines,
            )
        },
        || grants.issue(binding.clone()),
        "Cancelled in Windows. The local file was not changed.",
    )?;
    guard.verify()?;
    let current = hangar_api::standalone_review(
        app_state,
        path.clone(),
        content.clone(),
        expected_hash.clone(),
    )?;
    let current_facts = serde_json::json!({
        "path": guard.facts(),
        "review": current,
        "draftSavedAt": draft_saved_at.clone(),
    });
    let current_binding = crate::native_action_binding("standalone_save", &current_facts)?;
    grants.consume(&token, &current_binding)?;
    let volume_id = guard.facts().volume_id.clone();
    let inode_key = guard.facts().inode_key.clone();
    drop(guard);
    hangar_api::standalone_save_exact(
        app_state,
        path,
        content,
        expected_hash,
        reviewed_after_hash,
        draft_saved_at,
        (&volume_id, &inode_key),
    )
}

/// Putting a previous Viewer version back, with the person's Windows question first.
#[cfg(feature = "mutation")]
pub(crate) fn version_restore_now(
    app_state: &AppState,
    path_authority: &crate::native_path_authority::NativePathAuthorizations,
    grants: &crate::native_action_grants::NativeActionGrants,
    path: String,
    version_id: i64,
    expected_hash: String,
) -> Result<hangar_api::StandaloneSaveResult, String> {
    let guard = authorize_view_path(path_authority, &path)?;
    let current_hash = guard.content_blake3(2 * 1024 * 1024)?;
    if current_hash != expected_hash {
        return Err("The local file changed before the restore confirmation. Compare the previous version again; nothing was changed.".into());
    }
    let version = hangar_api::standalone_versions(app_state, path.clone())?
        .into_iter()
        .find(|version| version.id == version_id)
        .ok_or_else(|| "That previous Viewer version is no longer available.".to_string())?;
    let comparison = hangar_api::standalone_version_compare(app_state, path.clone(), version_id)?;
    if comparison.already_current {
        return Err(
            "That previous version already matches the current file. Nothing was changed.".into(),
        );
    }
    let facts = serde_json::json!({
        "path": guard.facts(),
        "currentHash": current_hash,
        "version": version,
        "comparison": comparison,
    });
    let binding = crate::native_action_binding("standalone_version_restore", &facts)?;
    let token = crate::native_destructive_confirmation::run_after_yes(
        || {
            crate::native_destructive_confirmation::confirm_exact_local_file_change(
                "Put this earlier text back into the file",
                guard.facts(),
                &expected_hash,
                version.blake3.as_str(),
                comparison.added_lines,
                comparison.removed_lines,
            )
        },
        || grants.issue(binding.clone()),
        "Cancelled in Windows. The local file was not changed.",
    )?;
    guard.verify()?;
    let current_hash = guard.content_blake3(2 * 1024 * 1024)?;
    let current_version = hangar_api::standalone_versions(app_state, path.clone())?
        .into_iter()
        .find(|version| version.id == version_id)
        .ok_or_else(|| "That previous Viewer version changed during the Windows confirmation. Nothing was restored.".to_string())?;
    let current_comparison =
        hangar_api::standalone_version_compare(app_state, path.clone(), version_id)?;
    let current_facts = serde_json::json!({
        "path": guard.facts(),
        "currentHash": current_hash,
        "version": current_version,
        "comparison": current_comparison,
    });
    let current_binding =
        crate::native_action_binding("standalone_version_restore", &current_facts)?;
    grants.consume(&token, &current_binding)?;
    if current_facts != facts {
        return Err("The file or previous Viewer version changed during the Windows confirmation. Compare it again; nothing was restored.".to_string());
    }
    let volume_id = guard.facts().volume_id.clone();
    let inode_key = guard.facts().inode_key.clone();
    drop(guard);
    hangar_api::standalone_version_restore_exact(
        app_state,
        path,
        version_id,
        expected_hash,
        &volume_id,
        &inode_key,
    )
}

/// Putting an old Viewer copy back, with the person's Windows question first.
#[cfg(feature = "mutation")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn old_copy_restore_now(
    app_state: &AppState,
    path_authority: &crate::native_path_authority::NativePathAuthorizations,
    grants: &crate::native_action_grants::NativeActionGrants,
    path: String,
    depth: u32,
    old_hash: String,
    expected_hash: String,
    location: Option<String>,
) -> Result<hangar_api::StandaloneSaveResult, String> {
    let guard = authorize_view_path(path_authority, &path)?;
    let current_hash = guard.content_blake3(2 * 1024 * 1024)?;
    if current_hash != expected_hash {
        return Err("The local file changed before the restore confirmation. Compare the old copy again; nothing was changed.".into());
    }
    let copy = hangar_api::standalone_old_copies(app_state, path.clone())?
        .into_iter()
        .find(|copy| {
            copy.depth == depth
                && copy.blake3.as_deref() == Some(old_hash.as_str())
                && location
                    .as_deref()
                    .is_none_or(|requested| copy.location == requested)
        })
        .ok_or_else(|| "That exact old Viewer copy is no longer available.".to_string())?;
    let exact_location = Some(copy.location.clone());
    let comparison = hangar_api::standalone_old_copy_compare(
        app_state,
        path.clone(),
        depth,
        old_hash.clone(),
        exact_location.clone(),
    )?;
    if comparison.already_current {
        return Err("That old copy already matches the current file. Nothing was changed.".into());
    }
    let facts = serde_json::json!({
        "path": guard.facts(),
        "currentHash": current_hash,
        "copy": copy,
        "comparison": comparison,
    });
    let binding = crate::native_action_binding("standalone_old_copy_restore", &facts)?;
    let token = crate::native_destructive_confirmation::run_after_yes(
        || {
            crate::native_destructive_confirmation::confirm_exact_local_file_change(
                "Put this old copy back into the file",
                guard.facts(),
                &expected_hash,
                &old_hash,
                comparison.added_lines,
                comparison.removed_lines,
            )
        },
        || grants.issue(binding.clone()),
        "Cancelled in Windows. The local file was not changed.",
    )?;
    guard.verify()?;
    let current_hash = guard.content_blake3(2 * 1024 * 1024)?;
    let current_copy = hangar_api::standalone_old_copies(app_state, path.clone())?
        .into_iter()
        .find(|candidate| {
            candidate.depth == depth
                && candidate.blake3.as_deref() == Some(old_hash.as_str())
                && candidate.location == copy.location
        })
        .ok_or_else(|| {
            "That old Viewer copy changed during the Windows confirmation. Nothing was restored."
                .to_string()
        })?;
    let current_comparison = hangar_api::standalone_old_copy_compare(
        app_state,
        path.clone(),
        depth,
        old_hash.clone(),
        exact_location.clone(),
    )?;
    let current_facts = serde_json::json!({
        "path": guard.facts(),
        "currentHash": current_hash,
        "copy": current_copy,
        "comparison": current_comparison,
    });
    let current_binding =
        crate::native_action_binding("standalone_old_copy_restore", &current_facts)?;
    grants.consume(&token, &current_binding)?;
    if current_facts != facts {
        return Err("The file or old Viewer copy changed during the Windows confirmation. Compare it again; nothing was restored.".to_string());
    }
    let volume_id = guard.facts().volume_id.clone();
    let inode_key = guard.facts().inode_key.clone();
    drop(guard);
    hangar_api::standalone_old_copy_restore_exact(
        app_state,
        path,
        depth,
        old_hash,
        expected_hash,
        exact_location,
        (&volume_id, &inode_key),
    )
}

/// An AI app's request for a Viewer action, as the person would make it in the Viewer: the
/// same Windows questions (naming the app, guarded against a quick Yes) and the same checks,
/// through the app's own path permissions (`authority`), never the person's. hangar-api has
/// already checked the app, its scope, the switches and every path.
#[cfg(feature = "agent_automation")]
pub(crate) fn run_for_ai(
    app_state: &AppState,
    authority: &crate::native_path_authority::NativePathAuthorizations,
    grants: &crate::native_action_grants::NativeActionGrants,
    action: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    fn value<T: serde::Serialize>(result: Result<T, String>) -> Result<serde_json::Value, String> {
        result.and_then(|value| serde_json::to_value(value).map_err(|error| error.to_string()))
    }
    let text = |name: &str| {
        args.get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("This request is missing {name}."))
    };
    let optional = |name: &str| {
        args.get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let number = |name: &str| {
        args.get(name)
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| format!("This request is missing {name}."))
    };
    let mode = || -> Result<PreviewMode, String> {
        match args.get("mode") {
            None | Some(serde_json::Value::Null) => Ok(PreviewMode::Source),
            Some(mode) => serde_json::from_value(mode.clone())
                .map_err(|_| "mode must be source or rendered.".to_string()),
        }
    };
    let viewed = |path: &str| -> Result<crate::native_path_authority::AuthorizedLocalPath, String> {
        let guard = authorize_view_path(authority, path)?;
        guard.verify()?;
        Ok(guard)
    };
    let browsed =
        |root: &str| -> Result<crate::native_path_authority::AuthorizedLocalPath, String> {
            let guard = authorize_browse_root(authority, root)?;
            guard.verify()?;
            Ok(guard)
        };
    match action {
        "standalone_read" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_open(app_state, path, mode()?, false))
        }
        "open_local_file_preview" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::open_local_file_preview_full(
                path,
                mode()?,
                None,
            ))
        }
        "standalone_list_folder" => {
            let root = text("root")?;
            let _guard = browsed(&root)?;
            value(hangar_api::standalone_list_folder_in(
                app_state,
                root,
                optional("relativePath"),
            ))
        }
        // Explorer's listing of one folder, after the same Windows question as the Viewer.
        "explorer_list" => {
            let path = text("path")?;
            let _guard = browsed(&path)?;
            value(hangar_api::explorer_list(app_state, path))
        }
        "standalone_resolve_link" => {
            let root = text("root")?;
            let _guard = browsed(&root)?;
            value(hangar_api::standalone_resolve_link(
                root,
                text("fromPath")?,
                text("target")?,
            ))
        }
        "standalone_project_suggestion" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_project_suggestion(app_state, path))
        }
        "standalone_review" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_review(
                app_state,
                path,
                text("content")?,
                text("expectedHash")?,
            ))
        }
        "standalone_save" => value(save_now(
            app_state,
            authority,
            grants,
            text("path")?,
            text("content")?,
            text("expectedHash")?,
            text("reviewedAfterHash")?,
            optional("draftSavedAt"),
        )),
        "standalone_versions" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_versions(app_state, path))
        }
        "standalone_version_compare" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_version_compare(
                app_state,
                path,
                number("versionId")?,
            ))
        }
        "standalone_version_restore" => value(version_restore_now(
            app_state,
            authority,
            grants,
            text("path")?,
            number("versionId")?,
            text("expectedHash")?,
        )),
        "standalone_old_copies" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_old_copies(app_state, path))
        }
        "standalone_old_copy_compare" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_old_copy_compare(
                app_state,
                path,
                old_copy_depth(args)?,
                text("oldHash")?,
                optional("location"),
            ))
        }
        "standalone_old_copy_restore" => value(old_copy_restore_now(
            app_state,
            authority,
            grants,
            text("path")?,
            old_copy_depth(args)?,
            text("oldHash")?,
            text("expectedHash")?,
            optional("location"),
        )),
        "standalone_draft_read" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_draft_read(app_state, path))
        }
        "standalone_draft_save" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_draft_save(
                app_state,
                path,
                text("baseHash")?,
                text("text")?,
            ))
        }
        "standalone_draft_continue_older" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_draft_continue_older(app_state, path))
        }
        "standalone_interrupted_keep" => {
            let path = text("path")?;
            let _guard = viewed(&path)?;
            value(hangar_api::standalone_interrupted_keep(app_state, path))
        }
        other => Err(format!(
            "Code Hangar's Viewer doesn't carry out {other:?} for AI apps."
        )),
    }
}

#[cfg(feature = "agent_automation")]
fn old_copy_depth(args: &serde_json::Value) -> Result<u32, String> {
    args.get("depth")
        .and_then(serde_json::Value::as_u64)
        .and_then(|depth| u32::try_from(depth).ok())
        .ok_or_else(|| "This request is missing depth.".to_string())
}

#[cfg(test)]
mod tests {
    /// An AI app's Windows question about a file says the app reads it; the person's own
    /// question is unchanged.
    #[test]
    fn a_path_question_an_ai_app_caused_says_the_app_reads_it() {
        use crate::native_path_authority::PathCapability;
        assert_eq!(
            super::asked_label(PathCapability::ViewExact),
            PathCapability::ViewExact.label()
        );
        let _ai = hangar_core::AiCausedQuestions::begin_for_app("Cursor");
        assert!(super::asked_label(PathCapability::ViewExact).contains("AI app that asked"));
        let browse = super::asked_label(PathCapability::BrowseTree);
        // The question's own wording for a folder grant keys on "browse".
        assert!(browse.contains("browse"), "{browse}");
        for label in [browse, super::asked_label(PathCapability::ViewExact)] {
            for forbidden in [" without ", " but ", " instead ", " not ", "?"] {
                assert!(!label.contains(forbidden), "{label}");
            }
        }
    }

    /// A file an AI app showed: the Viewer's next question about its folder (in the person's
    /// window) is attributed to that app once, whatever slash spelling either side used, and
    /// never to an unrelated folder.
    #[test]
    fn the_folder_of_a_file_an_ai_app_showed_names_that_app_once() {
        super::note_ai_shown_file("C:/ch-test-ai-shown/Sub/Notes.md", "Claude");
        assert_eq!(
            super::take_ai_that_showed(r"C:\ch-test-ai-shown\Other"),
            None
        );
        assert_eq!(
            super::take_ai_that_showed(r"c:\CH-TEST-AI-SHOWN\sub\"),
            Some("Claude".to_string())
        );
        assert_eq!(super::take_ai_that_showed(r"C:\ch-test-ai-shown\Sub"), None);
    }
}
