//! Read-only, server-owned facts for Windows confirmations around connected
//! apps. The webview can choose ids and drafts, but not the paths or identities
//! shown in the native question.

use std::collections::HashMap;
use std::path::Path;

use hangar_core::ProjectSummary;

use crate::{
    build_ai_provider_config, ensure_automation_node, general_online_host,
    native_confirmation_text_digest, normalize_automation_scopes, to_message,
    validate_external_local_drive, AppState, McpProjectNativeFact,
};

fn verified_project(project: &ProjectSummary) -> Result<McpProjectNativeFact, String> {
    let path = Path::new(&project.path);
    validate_external_local_drive(path)?;
    if hangar_fs::validate_local_scan_root(path).is_err() {
        return Err(
            "A selected project no longer has a local folder. Nothing was granted.".to_string(),
        );
    }
    let identity = hangar_fs::inspect_path_identity(path);
    if identity.inaccessible || identity.is_symlink || identity.is_reparse {
        return Err(
            "A selected project folder is unavailable or redirects elsewhere. Nothing was granted."
                .to_string(),
        );
    }
    let (Some(volume_id), Some(inode_key)) = (identity.volume_id, identity.inode_key) else {
        return Err(
            "A selected project folder has no verifiable local identity. Nothing was granted."
                .to_string(),
        );
    };
    Ok(McpProjectNativeFact {
        id: project.id,
        name: project.name.clone(),
        path: project.path.clone(),
        volume_id,
        inode_key,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRegistrationNativeFacts {
    pub name: String,
    pub scopes: Vec<String>,
    pub project_ids: Vec<i64>,
    pub projects: Vec<McpProjectNativeFact>,
    pub project_ids_digest: String,
}

pub fn automation_registration_native_facts(
    state: &AppState,
    name: &str,
    scopes: &[String],
    project_ids: &[i64],
) -> Result<AutomationRegistrationNativeFacts, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 80 || name.eq_ignore_ascii_case("user") {
        return Err("Choose a valid tool name before creating an access key.".to_string());
    }
    let scopes = normalize_automation_scopes(scopes.to_vec())?;
    if project_ids.is_empty() {
        return Err("Choose at least one project this tool may see.".to_string());
    }
    let db = state.db()?;
    if db
        .automation_agents()
        .map_err(to_message)?
        .iter()
        .any(|existing| existing.enabled && existing.name.eq_ignore_ascii_case(name))
    {
        return Err("A tool with this name already has access.".to_string());
    }
    let known = db
        .projects_list_lite()
        .map_err(to_message)?
        .into_iter()
        .map(|project| (project.id, project))
        .collect::<HashMap<_, _>>();
    let mut ids = project_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let projects = ids
        .iter()
        .map(|id| {
            let project = known
                .get(id)
                .ok_or_else(|| "One or more selected projects no longer exist.".to_string())?;
            verified_project(project)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let id_text = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    Ok(AutomationRegistrationNativeFacts {
        name: name.to_string(),
        scopes,
        project_ids: ids,
        projects,
        project_ids_digest: native_confirmation_text_digest(&id_text),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationReadNativeFacts {
    pub agent_id: i64,
    pub agent_name: String,
    pub granted_scopes: Vec<String>,
    pub agent_project_ids: Vec<i64>,
    pub project: McpProjectNativeFact,
    pub node_id: i64,
    pub node_path: String,
    pub node_volume_id: String,
    pub node_inode_key: String,
    pub minutes: u64,
}

pub fn automation_read_native_facts(
    state: &AppState,
    agent_id: i64,
    node_id: i64,
    minutes: Option<u64>,
) -> Result<AutomationReadNativeFacts, String> {
    let db = state.db()?;
    let agent = db
        .automation_agents()
        .map_err(to_message)?
        .into_iter()
        .find(|agent| agent.id == agent_id && agent.enabled)
        .ok_or_else(|| "That tool no longer has access.".to_string())?;
    let project_id = ensure_automation_node(&agent, &db, node_id)?;
    let project = db
        .projects_list_lite()
        .map_err(to_message)?
        .into_iter()
        .find(|project| project.id == project_id)
        .ok_or_else(|| "The file's project no longer exists.".to_string())?;
    let project = verified_project(&project)?;
    let node_path = db
        .node_path(node_id)
        .map_err(to_message)?
        .ok_or_else(|| "The file no longer exists in Code Hangar.".to_string())?;
    let path = Path::new(&node_path);
    validate_external_local_drive(path)?;
    if !std::fs::symlink_metadata(path)
        .map(|metadata| metadata.is_file())
        .unwrap_or(false)
    {
        return Err("The selected file is no longer available. Nothing was granted.".to_string());
    }
    let identity = hangar_fs::validate_local_content_path(path).map_err(|_| {
        "The selected file is unavailable or redirects elsewhere. Nothing was granted.".to_string()
    })?;
    if identity.inaccessible || identity.is_symlink || identity.is_reparse {
        return Err(
            "The selected file is unavailable or redirects elsewhere. Nothing was granted."
                .to_string(),
        );
    }
    let (Some(node_volume_id), Some(node_inode_key)) = (identity.volume_id, identity.inode_key)
    else {
        return Err(
            "The selected file has no verifiable local identity. Nothing was granted.".to_string(),
        );
    };
    Ok(AutomationReadNativeFacts {
        agent_id,
        agent_name: agent.name,
        granted_scopes: agent.scopes,
        agent_project_ids: agent.project_ids,
        project,
        node_id,
        node_path,
        node_volume_id,
        node_inode_key,
        minutes: minutes.unwrap_or(10).clamp(1, 60),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiKeyRebindNativeFacts {
    pub previous_fingerprints: Vec<Option<String>>,
    pub previous_binding: String,
    pub new_origin: String,
    pub new_host: String,
    pub saved_address: String,
}

pub fn ai_key_rebind_native_facts(
    state: &AppState,
    shown_host: &str,
) -> Result<AiKeyRebindNativeFacts, String> {
    // The ordinary settings accessor performs a one-time legacy migration that may bind an
    // unbound key. A confirmation preview must remain read-only, including when Windows says No.
    let settings = state.db()?.general_ai_settings().map_err(to_message)?;
    let new_host = general_online_host(&settings).ok_or_else(|| {
        "General AI has no valid online address. Nothing was changed.".to_string()
    })?;
    if new_host != shown_host.trim() {
        return Err(
            "The online service changed since it was shown. Nothing was changed.".to_string(),
        );
    }
    let new_origin = hangar_ai::endpoint_origin(&settings.online.base_url).ok_or_else(|| {
        "The online service has no valid origin. Nothing was changed.".to_string()
    })?;
    let (previous_fingerprints, source) = hangar_ai::key_binding_snapshot()?;
    let previous_binding = match source {
        hangar_ai::GeneralKeyBinding::None => {
            return Err("No General AI key is saved. Nothing was changed.".to_string())
        }
        hangar_ai::GeneralKeyBinding::Unbound => "unbound key from an earlier version".to_string(),
        hangar_ai::GeneralKeyBinding::For { origin, .. } => origin,
    };
    Ok(AiKeyRebindNativeFacts {
        previous_fingerprints,
        previous_binding,
        new_origin,
        new_host,
        saved_address: settings.online.base_url,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiModelsNativeFacts {
    pub mode: String,
    pub base_url: String,
    pub request_url: String,
    pub request_url_digest: String,
    pub destination_origin: String,
    pub format: String,
    pub local: bool,
    pub will_probe: bool,
    pub credential_attached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiLocalDiscoveryNativeFacts {
    pub targets: Vec<String>,
    pub targets_digest: String,
}

pub fn ai_local_discovery_native_facts() -> Result<AiLocalDiscoveryNativeFacts, String> {
    let targets = hangar_ai::local_provider_probe_targets();
    if targets.is_empty()
        || targets.iter().any(|target| {
            hangar_ai::validate_local_endpoint(target).is_err()
                || !target.starts_with("http://127.0.0.1:")
        })
    {
        return Err(
            "Code Hangar could not verify its fixed local AI discovery targets. Nothing was contacted."
                .to_string(),
        );
    }
    let targets_digest = native_confirmation_text_digest(&targets.join("\n"));
    Ok(AiLocalDiscoveryNativeFacts {
        targets,
        targets_digest,
    })
}

pub fn ai_models_native_facts(
    mode: &str,
    base_url: &str,
    model: &str,
    format: &str,
) -> Result<AiModelsNativeFacts, String> {
    let config = build_ai_provider_config(mode, base_url, model, format)?;
    let destination_origin = if config.local
        || config.format == hangar_ai::ProviderFormat::ChatCompletions
    {
        hangar_ai::endpoint_origin(&config.base_url)
            .ok_or_else(|| "The AI service has no valid origin. Nothing was sent.".to_string())?
    } else {
        String::new()
    };
    let request_url = format!("{}/models", config.base_url.trim_end_matches('/'));
    Ok(AiModelsNativeFacts {
        mode: mode.trim().to_string(),
        base_url: config.base_url.clone(),
        request_url_digest: native_confirmation_text_digest(&request_url),
        request_url,
        destination_origin,
        format: config.format.as_tag().to_string(),
        local: config.local,
        will_probe: config.format == hangar_ai::ProviderFormat::ChatCompletions,
        credential_attached: !config.local && hangar_ai::key_status_for(&config.base_url),
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn project_confirmation_identity_changes_when_folder_is_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("project");
        std::fs::create_dir(&path).unwrap();
        let project = ProjectSummary {
            id: 7,
            name: "Project".into(),
            path: path.to_string_lossy().into_owned(),
            source: "test".into(),
            context_count: 0,
            pinned: false,
            protected_level: None,
            scan_state: "current".into(),
            scan_root_id: None,
            antigravity_name: None,
            is_current: false,
            app: None,
            apps: vec![],
        };
        let first = verified_project(&project).unwrap();
        assert_eq!(first.path, project.path);
        assert!(!first.volume_id.is_empty());
        assert!(!first.inode_key.is_empty());

        let moved = temp.path().join("old-project");
        std::fs::rename(&path, &moved).unwrap();
        std::fs::create_dir(&path).unwrap();
        let second = verified_project(&project).unwrap();
        assert_ne!(first.inode_key, second.inode_key);

        let mut unc = project;
        unc.path = r"\\server\share\project".into();
        let error = verified_project(&unc).unwrap_err();
        assert!(error.contains("absolute drive path"), "{error}");
    }

    #[test]
    fn key_rebind_facts_do_not_migrate_an_unbound_legacy_key() {
        assert!(hangar_ai::vault::uses_fake_vault());
        hangar_ai::vault::fake_vault_reset();
        let state = AppState::memory().unwrap();
        state
            .db()
            .unwrap()
            .set_ai_provider_config_as_earlier_build(&hangar_core::AiProviderConfig {
                mode: "api".into(),
                base_url: "https://old.example/v1".into(),
                model: "model".into(),
                format: "chat_completions".into(),
            })
            .unwrap();
        hangar_ai::vault::fake_vault_put("ai-provider-api-key", "sk-legacy-key-1234567890");
        assert_eq!(
            hangar_ai::key_binding(),
            hangar_ai::GeneralKeyBinding::Unbound
        );
        let facts = ai_key_rebind_native_facts(&state, "old.example").unwrap();
        assert_eq!(
            facts.previous_binding,
            "unbound key from an earlier version"
        );
        assert_eq!(facts.new_origin, "https://old.example:443");
        assert_eq!(
            hangar_ai::key_binding(),
            hangar_ai::GeneralKeyBinding::Unbound
        );
        assert!(!state.db().unwrap().general_ai_settings_saved().unwrap());
        hangar_ai::vault::fake_vault_reset();
    }
}
