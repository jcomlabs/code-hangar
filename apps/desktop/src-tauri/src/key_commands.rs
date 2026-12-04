//! Keys found in Windows Credential Manager (AI Connector only). This module is
//! compiled and registered only in the `agent_automation` build: Code Hangar (Local) has none of
//! these commands. No command here ever returns a key.
use hangar_api::key_requests::{self, KeyImportOffer};
use hangar_api::AppState;
use tauri::State;

use crate::{
    native_action_binding, native_action_grants::NativeActionGrants,
    native_destructive_confirmation,
};

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|err| {
            format!("Code Hangar hit an internal problem and stopped this task ({err}). Try again.")
        })?
}

/// Way A: the entries with a key waiting in Windows Credential Manager under an agreed name.
#[tauri::command]
pub async fn key_import_found(state: State<'_, AppState>) -> Result<Vec<KeyImportOffer>, String> {
    let state = state.inner().clone();
    blocking(move || key_requests::key_import_found(&state)).await
}

/// Way A, "Use this key": copy it into the entry's own slot. The externally
/// owned waiting copy is retained for manual removal because Windows has no
/// atomic cross-process delete-if-version operation.
/// Replacing a saved key needs `replace_confirmed`; General AI needs the `destination` shown.
#[tauri::command]
pub async fn key_import_accept(
    state: State<'_, AppState>,
    grants: State<'_, NativeActionGrants>,
    entry: String,
    _replace_confirmed: Option<bool>,
    _destination: Option<String>,
) -> Result<String, String> {
    let state = state.inner().clone();
    let grants = grants.inner().clone();
    blocking(move || {
        let before = key_requests::key_import_accept_facts(&state, &entry)?;
        let binding = native_action_binding("key_import_accept", &before)?;
        let token = native_destructive_confirmation::run_after_yes(
            || native_destructive_confirmation::confirm_waiting_key_accept(&before),
            || grants.issue(binding.clone()),
            "Cancelled in Windows. The waiting and saved keys were kept.",
        )?;
        let current = key_requests::key_import_accept_facts(&state, &entry)?;
        let current_binding = native_action_binding("key_import_accept", &current)?;
        grants.consume(&token, &current_binding)?;
        key_requests::key_import_accept_confirmed(&state, &current)
    })
    .await
}

/// Way A, decline the waiting copy and explain safe manual removal. Code Hangar
/// never deletes this externally-owned slot after a non-atomic fingerprint
/// check, because the source process may have replaced it concurrently.
#[tauri::command]
pub async fn key_import_discard(
    state: State<'_, AppState>,
    entry: String,
) -> Result<String, String> {
    let state = state.inner().clone();
    blocking(move || {
        let facts = key_requests::key_import_discard_facts(&entry)?;
        key_requests::key_import_discard_confirmed(&state, &facts)
    })
    .await
}

#[cfg(test)]
mod tests {
    /// The desktop app's tests link hangar-ai without its own cfg(test): the running test
    /// program must be recognised, so no test here reaches the real Windows Credential Manager.
    #[test]
    fn key_tests_here_never_reach_windows_credential_manager() {
        use hangar_api::key_requests::key_vault;
        assert!(key_vault::uses_fake_vault());
        let exe = std::env::current_exe().unwrap();
        assert!(key_vault::is_cargo_test_binary(&exe), "{}", exe.display());
    }
}
