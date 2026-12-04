//! Backend-owned facts for a connected app request's independent Windows approval.
//! The renderer supplies only a durable request id; paths and plan identity come from live
//! inventory and the same plan builder used by the mutation executor.

use super::*;

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRequestNativeFacts {
    pub request: hangar_core::AgentActionRequest,
    pub project_path: Option<String>,
    pub project_identity: Option<String>,
    /// Paths visible in the plan. For compact directory plans these represent a subtree; the
    /// exact count and fingerprint below identify the full mutation scope.
    pub target_paths: Vec<String>,
    pub target_paths_complete: bool,
    pub target_count: usize,
    pub target_digest: String,
    pub plan_identity: Option<String>,
}

fn verified_path_identity(path: &Path, directory: bool) -> Result<String, String> {
    validate_external_local_drive(path)?;
    if directory {
        hangar_fs::validate_local_scan_root(path).map_err(|_| {
            "The request's project folder is no longer a verifiable local folder.".to_string()
        })?;
    } else {
        hangar_fs::validate_local_content_path(path).map_err(|_| {
            "The request's target is no longer a verifiable local file.".to_string()
        })?;
    }
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| "The request's target no longer exists.".to_string())?;
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err("The request's target changed type. Nothing was approved.".into());
    }
    let identity = hangar_fs::inspect_path_identity(path);
    if !hangar_fs::identity_allows_local_content(&identity) {
        return Err("The request's target is inaccessible or redirected.".into());
    }
    let volume = identity
        .volume_id
        .ok_or_else(|| "The request's target volume cannot be verified.".to_string())?;
    let file = identity
        .inode_key
        .ok_or_else(|| "The request's target identity cannot be verified.".to_string())?;
    Ok(format!("{volume}/{file}"))
}

fn node_path_in_project(db: &Db, node_id: i64, project_id: i64) -> Result<String, String> {
    if node_id == project_id {
        return db
            .project_get(project_id)
            .map_err(to_message)?
            .map(|project| project.path)
            .ok_or_else(|| "The requested project root no longer exists.".to_string());
    }
    if !db
        .node_project_ids(node_id)
        .map_err(to_message)?
        .contains(&project_id)
    {
        return Err("The requested file is no longer in that project.".into());
    }
    db.node_path(node_id)
        .map_err(to_message)?
        .map(|path| display_path_for_path(&path))
        .filter(|path| !path.is_empty())
        .ok_or_else(|| "The requested file no longer has a path.".to_string())
}

fn path_digest(path: &str, identity: &str) -> Result<String, String> {
    let current = hangar_fs::inspect_path_identity(Path::new(path));
    if !hangar_fs::identity_allows_local_content(&current) {
        return Err("The requested file changed while its facts were checked.".into());
    }
    if format!(
        "{}/{}",
        current.volume_id.as_deref().unwrap_or_default(),
        current.inode_key.as_deref().unwrap_or_default()
    ) != identity
    {
        return Err("The requested file identity changed while its facts were checked.".into());
    }
    let stamp = serde_json::to_string(&current).map_err(to_message)?;
    Ok(native_confirmation_text_digest(&format!("{path}\n{stamp}")))
}

/// Recompute before and after the Windows prompt. A changed project, target, or plan changes
/// the returned value; main.rs must refuse approval when the two values differ.
pub fn agent_request_native_facts(
    state: &AppState,
    request_id: i64,
) -> Result<AgentRequestNativeFacts, String> {
    let request = agent_request_pending_confirmation_facts(state, request_id)?;
    if request.kind == "final_remove" {
        return Err(
            "Connected apps cannot request permanent removal. Nothing was approved.".into(),
        );
    }
    // AI total control v2 requests with no project yet (adding a folder, changing a
    // folder setting): the question shows the request itself, bound to its exact text.
    if matches!(request.kind.as_str(), "ai_add_folder" | "ai_setting") {
        let shown = request.detail.clone().unwrap_or_default();
        let digest = native_confirmation_text_digest(&format!(
            "{}\n{}",
            shown,
            request.payload_json.clone().unwrap_or_default()
        ));
        return Ok(AgentRequestNativeFacts {
            request,
            project_path: None,
            project_identity: None,
            target_paths: vec![shown],
            target_paths_complete: true,
            target_count: 1,
            target_digest: digest,
            plan_identity: None,
        });
    }
    let project_id = request
        .project_id
        .ok_or_else(|| "The request no longer identifies a project.".to_string())?;
    let db = state.db()?;
    let project = db
        .project_get(project_id)
        .map_err(to_message)?
        .ok_or_else(|| "The request's project no longer exists.".to_string())?;
    let project_identity = verified_path_identity(Path::new(&project.path), true)?;
    let project_path = project.path;

    let (target_paths, target_paths_complete, target_count, target_digest, plan_identity) =
        match request.kind.as_str() {
            "comment_edit" | "comment_delete" => {
                let comment_id = request
                    .target_comment_id
                    .ok_or_else(|| "The request has no target comment.".to_string())?;
                let comment = db
                    .comment_get(comment_id)
                    .map_err(to_message)?
                    .ok_or_else(|| "The target comment no longer exists.".to_string())?;
                if comment.project_id != Some(project_id) {
                    return Err("The target comment changed project.".into());
                }
                let path = node_path_in_project(&db, comment.node_id, project_id)?;
                let is_dir = std::fs::symlink_metadata(&path)
                    .map_err(|_| "The comment's item no longer exists.".to_string())?
                    .is_dir();
                let identity = verified_path_identity(Path::new(&path), is_dir)?;
                let digest = path_digest(&path, &identity)?;
                (vec![path], true, 1, digest, None)
            }
            // AI total control v2: the folder or project the request names; the executor
            // builds the plan fresh and a delete asks again with its exact list.
            "ai_backup" | "ai_move" | "ai_delete" => {
                let node_id = request
                    .target_id
                    .ok_or_else(|| "The request has no target folder.".to_string())?;
                let path = node_path_in_project(&db, node_id, project_id)?;
                let is_dir = std::fs::symlink_metadata(&path)
                    .map_err(|_| "The request's folder no longer exists.".to_string())?
                    .is_dir();
                let identity = verified_path_identity(Path::new(&path), is_dir)?;
                let digest = path_digest(&path, &identity)?;
                (vec![path], true, 1, digest, None)
            }
            "read_body" => {
                let node_id = request
                    .target_id
                    .ok_or_else(|| "The request has no target file.".to_string())?;
                let path = node_path_in_project(&db, node_id, project_id)?;
                let identity = verified_path_identity(Path::new(&path), false)?;
                let digest = path_digest(&path, &identity)?;
                (vec![path], true, 1, digest, None)
            }
            "backup_protected" | "move_to_holding" => {
                let (plan, _) = resolve_plan_payload(&request)?;
                if request.target_id != Some(plan.target.node_id)
                    || plan.target.project_id != project_id
                    || !plan.read_only_preview
                    || plan.plan_stale
                {
                    return Err("The requested cleanup plan no longer matches its target.".into());
                }
                let include_protected = if request.kind == "backup_protected" {
                    true
                } else {
                    request
                        .payload_json
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                        .and_then(|value| value.get("includeProtected").and_then(|v| v.as_bool()))
                        .unwrap_or(false)
                };
                // Use the executor's own fresh-plan and per-file proof. The inspect=true
                // path opens and hashes each file safely; inspect=false trusts inventory
                // stamps and would miss disk edits not yet scanned into the database.
                let _inventory_guard = mutation_exclusive_guard(state)?;
                let plan_items = db
                    .with_recovery_writer(|conn| {
                        concrete_items_for_plan_with(
                            conn,
                            &plan,
                            ProtectedPolicy::from_include(include_protected),
                            true,
                        )
                        .map_err(|refusal| refusal.error)
                    })
                    .map_err(to_message)?;
                let current = plan_items.current_plan;
                verified_path_identity(
                    Path::new(&current.target.path),
                    matches!(current.target.kind.as_str(), "project" | "directory"),
                )?;
                let mut items = plan_items.items;
                items.sort_by(|left, right| left.source.cmp(&right.source));
                if items.is_empty() {
                    return Err("The requested plan has no files to back up or move.".into());
                }
                let mut hasher = blake3::Hasher::new();
                hasher.update(current.target_fingerprint.as_bytes());
                for item in &items {
                    let path = item.source.to_string_lossy();
                    let stamp =
                        serde_json::to_vec(&item.expected_source_stamp).map_err(to_message)?;
                    hasher.update(&(path.len() as u64).to_le_bytes());
                    hasher.update(path.as_bytes());
                    hasher.update(&(stamp.len() as u64).to_le_bytes());
                    hasher.update(&stamp);
                }
                let digest = format!("blake3:{}", hasher.finalize().to_hex());
                const SHOWN_PATHS: usize = 20;
                let complete = items.len() <= SHOWN_PATHS;
                let mut paths = vec![current.target.path.clone()];
                for item in items.iter().take(SHOWN_PATHS) {
                    let path = item.source.to_string_lossy().to_string();
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                (
                    paths,
                    complete,
                    items.len(),
                    digest,
                    Some(current.target_fingerprint),
                )
            }
            _ => return Err("This connected-app request cannot be approved here.".into()),
        };

    Ok(AgentRequestNativeFacts {
        request,
        project_path: Some(project_path),
        project_identity: Some(project_identity),
        target_paths,
        target_paths_complete,
        target_count,
        target_digest,
        plan_identity,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn read_body_approval_facts_name_the_live_file_and_change_with_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("README.md");
        std::fs::write(&file, "# First\n").unwrap();
        let identity = hangar_fs::inspect_path_identity(&file);
        let state = AppState::memory().unwrap();
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                     VALUES(92000, 'project', ?1, 'native-facts-project', ?2, ?2, 1)",
                    rusqlite::params![root.to_string_lossy().as_ref(), "2026-01-01T00:00:00Z"],
                )?;
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, volume_id, inode_key, first_seen_at,
                                      last_seen_at, present)
                     VALUES(92001, 'file', ?1, 'README.md', ?2, ?3, ?4, ?4, 1)",
                    rusqlite::params![
                        file.to_string_lossy().as_ref(),
                        identity.volume_id.as_deref(),
                        identity.inode_key.as_deref(),
                        "2026-01-01T00:00:00Z"
                    ],
                )?;
                conn.execute(
                    "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                          display_name, item_kind, priority, sort_key, fully_scanned)
                     VALUES(92001, 92000, 92001, 'README.md', 'README.md', 'README.md',
                            'file', 0, 'README.md', 1)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let request = state
            .db()
            .unwrap()
            .agent_request_create(&hangar_db::NewAgentRequest {
                agent_name: "fixture-agent".into(),
                kind: "read_body".into(),
                target_kind: Some("node".into()),
                target_id: Some(92001),
                project_id: Some(92000),
                ..Default::default()
            })
            .unwrap();
        let first = agent_request_native_facts(&state, request.id).unwrap();
        assert_eq!(first.request.id, request.id);
        assert_eq!(first.project_path.as_deref(), Some(root.to_str().unwrap()));
        assert_eq!(first.target_paths, vec![file.to_string_lossy()]);
        assert_eq!(first.target_count, 1);
        assert!(first.target_paths_complete);
        assert!(first.project_identity.is_some());
        assert!(first.plan_identity.is_none());

        std::fs::write(&file, "# A different length\n").unwrap();
        let changed = agent_request_native_facts(&state, request.id).unwrap();
        assert_ne!(first.target_digest, changed.target_digest);

        std::fs::remove_file(&file).unwrap();
        assert!(agent_request_native_facts(&state, request.id).is_err());
    }

    #[test]
    fn read_body_facts_refuse_a_nonexistent_or_network_target() {
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("readme.md");
        std::fs::write(&local, "local").unwrap();
        assert!(verified_path_identity(&local, false).is_ok());
        assert!(verified_path_identity(Path::new(r"\\server\share\readme.md"), false).is_err());
    }

    #[test]
    fn backup_plan_facts_bind_a_fresh_project_and_refuse_changed_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("artifact.txt");
        std::fs::write(&file, "reviewed artifact").unwrap();
        let identity = hangar_fs::inspect_path_identity(&file);
        let (stamp, _) = hangar_mutation::inspect_local_mutation_file(&file).unwrap();
        let state = AppState::memory().unwrap();
        let registered = roots_add(&state, root.to_string_lossy().into_owned()).unwrap();
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                let now = "2026-01-01T00:00:00Z";
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                     VALUES(93000, 'project', ?1, 'native-plan-project', ?2, ?2, 1)",
                    rusqlite::params![root.to_string_lossy().as_ref(), now],
                )?;
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count,
                                      size_apparent, size_allocated, mtime, first_seen_at,
                                      last_seen_at, present)
                     VALUES(93001, 'file', ?1, 'artifact.txt', ?2, ?3, 1, ?4, ?4, ?5, ?6, ?6, 1)",
                    rusqlite::params![
                        file.to_string_lossy().as_ref(),
                        identity.volume_id.as_deref(),
                        identity.inode_key.as_deref(),
                        stamp.bytes as i64,
                        stamp.modified_unix_seconds.unwrap().to_string(),
                        now
                    ],
                )?;
                conn.execute(
                    "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                          display_name, item_kind, priority, sort_key, fully_scanned)
                     VALUES(93001, 93000, 93001, 'artifact.txt', 'artifact.txt', 'artifact.txt',
                            'file', 0, 'artifact.txt', 1)",
                    [],
                )?;
                conn.execute(
                    "UPDATE scan_root SET last_scanned_at = ?1 WHERE id = ?2",
                    rusqlite::params![now, registered.id],
                )?;
                for family in ["markdown", "workflow"] {
                    conn.execute(
                        "INSERT INTO relationship_index_state(project_id, family, schema_version,
                         state, built_at, error) VALUES(93000, ?1, 2, 'ready', ?2, NULL)",
                        rusqlite::params![family, now],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let plan = operation_plan_build(&state, 93000, "Backup project".into(), None).unwrap();
        let request = state
            .db()
            .unwrap()
            .agent_request_create(&hangar_db::NewAgentRequest {
                agent_name: "fixture-agent".into(),
                kind: "backup_protected".into(),
                target_kind: Some("node".into()),
                target_id: Some(93000),
                project_id: Some(93000),
                payload_json: Some(serde_json::json!({ "plan": plan }).to_string()),
                ..Default::default()
            })
            .unwrap();
        let facts = agent_request_native_facts(&state, request.id).unwrap();
        assert_eq!(facts.target_count, 1);
        assert!(facts.target_digest.starts_with("blake3:"));
        assert_eq!(facts.plan_identity, Some(plan.target_fingerprint));
        assert!(facts
            .target_paths
            .contains(&root.to_string_lossy().to_string()));
        assert!(facts
            .target_paths
            .contains(&file.to_string_lossy().to_string()));
        assert!(facts.target_paths_complete);

        std::fs::write(&file, "different bytes now").unwrap();
        assert!(agent_request_native_facts(&state, request.id).is_err());
    }
}
