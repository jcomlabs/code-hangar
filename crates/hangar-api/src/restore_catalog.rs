//! Re-register a restored project folder in the catalog.
//!
//! Moving a project to holding can unregister its scan root. Restore puts files
//! back on disk; without this step the sidebar stays empty until a manual
//! Add Projects / Deep Scan.
//!
//! Only a folder that WAS a project when it was moved goes back on the list:
//! the move's plan says so with its target kind `project`. A subfolder of a
//! project (target kind `directory`) or a single file is put back as plain
//! files of the project around it and never becomes a project of its own
//! (live walk of 2026-10-20: restoring `sample-walk\moved-folder` added a nested
//! project "moved-folder").

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{roots_add, to_message, AppState};
use hangar_db::DbError;

#[derive(Debug, Deserialize)]
struct PlanTargetPath {
    target: Option<PlanTarget>,
}

#[derive(Debug, Deserialize)]
struct PlanTarget {
    path: Option<String>,
    kind: Option<String>,
}

/// The project folder a move's plan names, only when its target was a whole
/// project. `None` for a folder inside a project, a single file, or a plan
/// that can't be read.
fn moved_project_root(plan_json: &str) -> Option<String> {
    let target = serde_json::from_str::<PlanTargetPath>(plan_json)
        .ok()?
        .target?;
    if target.kind.as_deref() != Some("project") {
        return None;
    }
    target.path.filter(|path| !path.is_empty())
}

/// The project folder a restore put back on the list: its path and scan-root id,
/// so the screen can start the normal scan for it.
pub(crate) struct Reregistered {
    pub(crate) path: String,
    pub(crate) root_id: i64,
}

pub(crate) fn reregister_restored_project(
    state: &AppState,
    entry_id: i64,
    restored_path: Option<&str>,
) -> Result<Option<Reregistered>, String> {
    let Some(restored_path) = restored_path.filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    let original_root = original_project_root(state, entry_id)?;
    let Some(original_root) = original_root else {
        return Ok(None);
    };
    if !path_belongs_to_root(restored_path, &original_root) {
        return Ok(None);
    }
    let root = PathBuf::from(&original_root);
    if !root.is_dir() {
        return Ok(None);
    }
    // A temporary look was never one of the projects: its files go back, the
    // list stays as it was (owner decision, 20 Nov 2026).
    if state
        .db()?
        .was_temporary_look(&original_root)
        .map_err(to_message)?
    {
        return Ok(None);
    }
    if state
        .db()?
        .project_id_for_root_path(&original_root)
        .map_err(to_message)?
        .is_some()
    {
        return Ok(None);
    }
    let registered = roots_add(state, original_root)?;
    Ok(Some(Reregistered {
        path: registered.path,
        root_id: registered.id,
    }))
}

fn original_project_root(state: &AppState, entry_id: i64) -> Result<Option<String>, String> {
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            let plan_json = hangar_mutation::restore_entry_origin_plan_json(conn, entry_id)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            Ok(plan_json.as_deref().and_then(moved_project_root))
        })
        .map_err(to_message)
}

fn path_belongs_to_root(path: &str, root: &str) -> bool {
    let normalize = |value: &Path| {
        hangar_core::normalize_path(&value.to_string_lossy())
            .trim_end_matches(['/', '\\'])
            .to_ascii_lowercase()
    };
    let path = Path::new(path);
    let root_key = normalize(Path::new(root));
    path.ancestors()
        .any(|ancestor| normalize(ancestor) == root_key)
}

#[cfg(test)]
mod tests {
    use super::moved_project_root;

    /// Only a move whose target was a whole project puts a folder back on the
    /// list. A subfolder (live walk of 2026-10-20: `sample-walk\moved-folder`) or a
    /// single file is put back as files of the project around it.
    #[test]
    fn only_a_moved_project_goes_back_on_the_list() {
        let plan = |kind: &str| {
            serde_json::json!({
                "target": { "nodeId": 7, "projectId": 1, "kind": kind,
                            "path": "C:\\example-tests\\sample-walk\\moved-folder",
                            "displayName": "moved-folder" }
            })
            .to_string()
        };
        assert_eq!(
            moved_project_root(&plan("project")).as_deref(),
            Some("C:\\example-tests\\sample-walk\\moved-folder")
        );
        for kind in ["directory", "file", "recursive_dir", ""] {
            assert_eq!(moved_project_root(&plan(kind)), None, "{kind}");
        }
        assert_eq!(
            moved_project_root(r#"{"target":{"path":"C:\\p"}}"#),
            None,
            "a plan that doesn't say it moved a project"
        );
        assert_eq!(moved_project_root("not json"), None);
        assert_eq!(
            moved_project_root(r#"{"target":{"kind":"project","path":""}}"#),
            None
        );
    }
}
