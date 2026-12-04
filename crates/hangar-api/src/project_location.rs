//! Refresh: where each project's folder is now (owner decisions, 20 Nov 2026).
//!
//! - At its path: nothing to do.
//! - Moved or renamed on the same drive: followed by the folder's Windows identity,
//!   and every note, comment, pin and history row stays with it (only paths change).
//! - Not found, or its drive is not connected: the project stays in the list, marked,
//!   with Remove / Check again / Locate… offered. Nothing is ever removed here.
//!
//! Everything here reads metadata only. A relocation rewrites Code Hangar's own list,
//! never a file on disk.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{display_path_for_path, to_message, AppState};

/// Where one project's folder is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLocation {
    pub project_id: i64,
    pub path: String,
    /// `here`, `moved`, `missing`, `driveOff` or `unknown` (couldn't be proved
    /// either way: never marked).
    pub status: String,
    /// Where a moved folder is now.
    pub new_path: Option<String>,
}

/// Check every project in the list. Read-only.
pub fn projects_location_check(state: &AppState) -> Result<Vec<ProjectLocation>, String> {
    let db = state.db()?;
    let projects = db.projects_list().map_err(to_message)?;
    Ok(projects
        .into_iter()
        .filter(|project| local_drive_root(&project.path).is_some())
        .map(|project| {
            let (status, new_path) = locate(state, project.id, &project.path);
            ProjectLocation {
                project_id: project.id,
                path: display_path_for_path(&project.path),
                status: status.to_string(),
                new_path: new_path.map(|path| display_path_for_path(&path.to_string_lossy())),
            }
        })
        .collect())
}

/// Check one project (Check again).
pub fn project_location_check(
    state: &AppState,
    project_id: i64,
) -> Result<ProjectLocation, String> {
    projects_location_check(state)?
        .into_iter()
        .find(|location| location.project_id == project_id)
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())
}

/// Follow a project moved on the same drive. The new path is the one Windows gives
/// for the folder's recorded identity, never one passed in.
#[cfg(feature = "mutation")]
pub fn project_follow_move(state: &AppState, project_id: i64) -> Result<ProjectLocation, String> {
    let location = project_location_check(state, project_id)?;
    let Some(new_path) = location
        .new_path
        .clone()
        .filter(|_| location.status == "moved")
    else {
        return Err(
            "Code Hangar couldn't find where this project's folder went. Nothing changed.".into(),
        );
    };
    if crate::discovered_folder_needs_question(state, &new_path) {
        return Err("The folder moved into a place Code Hangar doesn't follow on its own. Use Locate… to choose it. Nothing changed.".into());
    }
    refuse_overlap(state, project_id, &new_path)?;
    state
        .db()?
        .relocate_project(project_id, &new_path)
        .map_err(to_message)?;
    state.invalidate_project_caches();
    Ok(ProjectLocation {
        project_id,
        path: new_path,
        status: "here".into(),
        new_path: None,
    })
}

/// Point a project whose folder is gone at a folder the person chose (Locate…).
/// The desktop layer asks Windows first, as for adding a folder picked by hand.
#[cfg(feature = "mutation")]
pub fn project_relocate_to(
    state: &AppState,
    project_id: i64,
    new_path: String,
) -> Result<ProjectLocation, String> {
    let location = project_location_check(state, project_id)?;
    if location.status == "here" || location.status == "moved" {
        return Err(
            "This project's folder is still where Code Hangar can find it. Nothing changed.".into(),
        );
    }
    let normalized = crate::normalize_root_path(new_path)?;
    if !Path::new(&normalized).is_dir() {
        return Err("Choose a folder. Nothing changed.".into());
    }
    refuse_overlap(state, project_id, &normalized)?;
    state
        .db()?
        .relocate_project(project_id, &normalized)
        .map_err(to_message)?;
    state.invalidate_project_caches();
    Ok(ProjectLocation {
        project_id,
        path: display_path_for_path(&normalized),
        status: "here".into(),
        new_path: None,
    })
}

/// Quick look for a project that is gone from its path (Locate…, owner decision:
/// quick search, then choose): the same path on another drive, as when a project is
/// copied from C: to D:. AI app records with the same folder name come from the
/// last Find all, which the window already holds.
pub fn project_locate_suggestions(
    state: &AppState,
    project_id: i64,
) -> Result<Vec<String>, String> {
    let location = project_location_check(state, project_id)?;
    let path = PathBuf::from(&location.path);
    let Some(own_drive) = local_drive_root(&location.path) else {
        return Ok(Vec::new());
    };
    let rest: PathBuf = path.components().skip(2).collect();
    if rest.as_os_str().is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for letter in 'C'..='Z' {
        let drive = format!("{letter}:\\");
        if drive.eq_ignore_ascii_case(&own_drive) {
            continue;
        }
        let candidate = PathBuf::from(&drive).join(&rest);
        if crate::reject_remote_windows_drive(&candidate).is_err() {
            continue;
        }
        if std::fs::symlink_metadata(&candidate).is_ok_and(|meta| meta.is_dir()) {
            found.push(candidate.to_string_lossy().to_string());
        }
    }
    Ok(found)
}

/// `X:\` for a path on a lettered drive.
fn local_drive_root(path: &str) -> Option<String> {
    let plain = display_path_for_path(path);
    let bytes = plain.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
    .then(|| format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()))
}

fn locate(state: &AppState, project_id: i64, path: &str) -> (&'static str, Option<PathBuf>) {
    let Some(drive) = local_drive_root(path) else {
        return ("unknown", None);
    };
    if std::fs::metadata(&drive).is_err() {
        return ("driveOff", None);
    }
    let folder = PathBuf::from(display_path_for_path(path));
    presence(state, project_id, &folder)
}

#[cfg(feature = "mutation")]
fn presence(state: &AppState, project_id: i64, folder: &Path) -> (&'static str, Option<PathBuf>) {
    use hangar_mutation::{DirectLocalPathPresence, RecordedFolderPlace};
    match hangar_mutation::direct_local_path_presence(folder) {
        DirectLocalPathPresence::Present {
            is_directory: true, ..
        } => ("here", None),
        DirectLocalPathPresence::Present { .. } => ("missing", None),
        DirectLocalPathPresence::Ambiguous(_) => ("unknown", None),
        DirectLocalPathPresence::Absent => {
            let identity = state
                .db()
                .ok()
                .and_then(|db| db.project_folder_identity(project_id).ok().flatten());
            let Some((volume, file_id)) = identity else {
                return ("missing", None);
            };
            match hangar_mutation::locate_recorded_folder(folder, &volume, &file_id) {
                RecordedFolderPlace::MovedTo(names) => names
                    .into_iter()
                    .find(|name| {
                        local_drive_root(&name.to_string_lossy()).is_some() && name.is_dir()
                    })
                    .map_or(("missing", None), |name| ("moved", Some(name))),
                // The probe saw the path missing a moment ago; a folder back at it is here.
                RecordedFolderPlace::AtOriginalPath => ("here", None),
                RecordedFolderPlace::Gone | RecordedFolderPlace::Unknown(_) => ("missing", None),
            }
        }
    }
}

#[cfg(not(feature = "mutation"))]
fn presence(_state: &AppState, _project_id: i64, folder: &Path) -> (&'static str, Option<PathBuf>) {
    match std::fs::symlink_metadata(folder) {
        Ok(meta) if meta.is_dir() => ("here", None),
        Ok(_) => ("missing", None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ("missing", None),
        Err(_) => ("unknown", None),
    }
}

/// A project can't be pointed at a folder that is, holds or sits inside another one.
#[cfg(feature = "mutation")]
fn refuse_overlap(state: &AppState, project_id: i64, new_path: &str) -> Result<(), String> {
    let key = |value: &str| {
        display_path_for_path(value)
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let target = key(new_path);
    for project in state.db()?.projects_list().map_err(to_message)? {
        if project.id == project_id {
            continue;
        }
        let other = key(&project.path);
        if other.is_empty() {
            continue;
        }
        if target == other
            || target.starts_with(&format!("{other}\\"))
            || other.starts_with(&format!("{target}\\"))
        {
            return Err(format!(
                "That folder overlaps {}, which is already in Code Hangar. Nothing changed.",
                project.name
            ));
        }
    }
    Ok(())
}
