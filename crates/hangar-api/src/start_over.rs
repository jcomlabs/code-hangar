//! "Start over" (Settings › Project folders) for the desktop app.
//!
//! The database side lives in `hangar_db`'s `start_over` module: it saves the
//! request, copies what Recovery needs when the person keeps it, deletes the
//! data file at the next launch and brings Recovery back. This module adds what
//! only the app knows: which tables Recovery needs (the journal's own rules in
//! `hangar_mutation`), when starting over has to wait, and the message the
//! person sees after the restart.

use std::path::Path;
use std::sync::TryLockError;

use hangar_core::StartupNotice;
#[cfg(feature = "mutation")]
use hangar_db::DbError;
use hangar_db::{
    CarryImportOutcome, CarryTable, Db, PendingResetOutcome, PendingStartOver,
    StartOverCancelOutcome, StartOverMode,
};

use super::{to_message, AppState};

/// Code Hangar's folder of previous versions of edited files, next to its data
/// file. Only the erased Recovery records can use what is inside.
pub const EDIT_SNAPSHOTS_FOLDER: &str = "edit-snapshots";
/// Code Hangar's backups of AI app project lists it changed (`removals.json`
/// and the copies of the apps' files it lists), next to its data file.
pub const APP_REMOVAL_BACKUPS_FOLDER: &str = "app-removal-backups";
/// Code Hangar's previous versions of files edited in Viewer (files outside
/// your projects), next to its data file. Keyed by path, never by a catalog id.
pub const VIEWER_VERSIONS_FOLDER: &str = "viewer-versions";
/// What "Erase Recovery too" erases besides the data file. These folders hold
/// only Code Hangar's own files; project files are never inside them. "Keep
/// Recovery" leaves them alone. Drafts and old copies of files edited in
/// Viewer (`viewer-drafts`, `old-copies`) are never erased, not even by Erase
/// Recovery too: files outside projects don't belong to Code Hangar (owner
/// decision, 25 Sep 2026).
const ERASED_WITH_RECOVERY: [&str; 3] = [
    EDIT_SNAPSHOTS_FOLDER,
    APP_REMOVAL_BACKUPS_FOLDER,
    VIEWER_VERSIONS_FOLDER,
];

/// Launch step, before the data file opens: apply a waiting start over.
#[cfg(test)]
pub(crate) fn apply_pending_start_over(db_path: &Path) -> PendingResetOutcome {
    apply_pending_start_over_explained(db_path).0
}

/// [`apply_pending_start_over`], plus the exact cause when nothing was erased,
/// for the start-up notice's technical detail.
pub(crate) fn apply_pending_start_over_explained(
    db_path: &Path,
) -> (PendingResetOutcome, Option<String>) {
    hangar_db::apply_pending_reset_erasing_explained(db_path, &ERASED_WITH_RECOVERY)
}

/// The notice for this launch, with the launch step's own cause appended to
/// its technical detail when it has one.
pub(crate) fn startup_notice_explained(
    reset: &PendingResetOutcome,
    reason: Option<&str>,
    import: &CarryImportOutcome,
) -> Option<StartupNotice> {
    let mut notice = startup_notice(reset, import)?;
    if let Some(reason) = reason.filter(|reason| !reason.is_empty()) {
        notice.technical = Some(match notice.technical.take() {
            Some(existing) if !existing.is_empty() => format!("{existing} {reason}"),
            _ => reason.to_string(),
        });
    }
    Some(notice)
}

const SCAN_RUNNING: &str = "A scan is running. Stop it or wait for it to finish, then start over.";
const ACTION_RUNNING: &str = "Code Hangar didn't start over because it is busy with a scan, a cleanup check, a backup, a move, a restore or saving a file. Nothing changed. Wait for it to finish, then start over.";
const LOCK_POISONED: &str = "Code Hangar hit an internal problem and didn't start over. Nothing changed. Restart Code Hangar, then try again.";
#[cfg(feature = "mutation")]
const DELETE_RUNNING: &str =
    "A permanent delete is running. Wait for it to finish, then start over.";
#[cfg(feature = "mutation")]
const RECYCLE_SAFETY_OUTSTANDING: &str = "An earlier Recycle Bin action still has safety copies to check, so Code Hangar didn't erase Recovery. Nothing changed. Decide what to do with the unfinished action first, or choose Keep Recovery.";

/// True while any Recycle Bin safety name is still recorded as created. A
/// database without the journal table has none.
#[cfg(feature = "mutation")]
fn recycle_safety_names_outstanding(db: &hangar_db::Db) -> Result<bool, String> {
    db.with_recovery_writer(|conn| {
        let has_table: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'recycle_safety_link'",
            [],
            |row| row.get(0),
        )?;
        if has_table == 0 {
            return Ok(false);
        }
        let created: i64 = conn.query_row(
            "SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'",
            [],
            |row| row.get(0),
        )?;
        Ok(created > 0)
    })
    .map_err(|error| error.to_string())
}

const VIEWER_SAVE_UNFINISHED: &str = "A file edited in Viewer has a save that didn't finish, so Code Hangar didn't erase Recovery. Nothing changed. Open that file in Viewer to put back the text from before or keep it as it is, or choose Keep Recovery.";

/// Most folders the check below reads: the store keeps at most 200 files.
const VIEWER_FOLDERS_CHECKED: usize = 10_000;

/// True while a save of a file edited in Viewer didn't finish: its folder in
/// `viewer-versions` holds the only verified copy of the text from before.
/// Reads the manifests directly, so it works in every edition, including one
/// that can't edit (it must not erase what another edition left waiting).
fn viewer_save_unfinished(data_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(data_dir.join(VIEWER_VERSIONS_FOLDER)) else {
        return false;
    };
    for entry in entries.flatten().take(VIEWER_FOLDERS_CHECKED) {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let manifest = entry.path().join("manifest.json");
        let small_file = std::fs::symlink_metadata(&manifest)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 1024 * 1024);
        if !small_file {
            continue;
        }
        let Ok(bytes) = std::fs::read(&manifest) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if value
            .get("pending")
            .is_some_and(|pending| !pending.is_null())
        {
            return true;
        }
    }
    false
}

/// Refusal while a project file's save didn't finish: Erase Recovery too would
/// erase the only verified copy of its text from before (`edit-snapshots`).
fn project_file_save_unfinished_message(path: &str) -> String {
    // Keep Recovery is the way out that loses nothing (VF-7): putting the
    // text from before back replaces what the file holds now, which may be
    // newer work, and a file that is gone has no Previous versions to open.
    #[cfg(feature = "mutation")]
    let way_out = "To start over without losing anything, choose Keep Recovery: that copy stays in Previous versions. To put the text from before back in the file instead, open its Previous versions; that replaces what the file holds now.";
    #[cfg(not(feature = "mutation"))]
    let way_out = "To start over without losing anything, choose Keep Recovery in Code Hangar's edition that saved it.";
    format!(
        "A project file has a save that didn't finish ({}), and Recovery holds the only copy of its text from before, so Code Hangar didn't erase Recovery. Nothing changed. {way_out}",
        crate::display_path_for_path(path)
    )
}

/// Refusal while an AI app's settings file may hold a torn change Code Hangar
/// made: Erase Recovery too would erase its only complete copy from before
/// (`app-removal-backups`).
fn app_settings_write_unfinished_message(path: &str) -> String {
    #[cfg(feature = "mutation")]
    let way_out = "To start over without losing anything, choose Keep Recovery: that copy stays in Recovery. To put the file back as it was before the removal instead, restore that removal in Recovery; that replaces changes the app made since.";
    #[cfg(not(feature = "mutation"))]
    let way_out = "To start over without losing anything, choose Keep Recovery in Code Hangar's edition that made the change.";
    format!(
        "An AI app's settings file Code Hangar changed may be incomplete ({}), and Recovery holds its only complete copy from before, so Code Hangar didn't erase Recovery. Nothing changed. {way_out}",
        crate::display_path_for_path(path)
    )
}

/// BLAKE3 of a project file's bytes, read without following a link. `None`
/// when it can't be read as one plain file (missing, a link, unreadable):
/// never proof that its save finished.
fn plain_file_blake3(path: &Path) -> Option<String> {
    #[cfg(feature = "mutation")]
    {
        hangar_mutation::inspect_local_edit_file(path)
            .ok()
            .map(|(_, hash)| hash)
    }
    #[cfg(not(feature = "mutation"))]
    {
        let identity = hangar_fs::inspect_path_identity(path);
        if identity.is_reparse || identity.is_symlink || identity.volume_id.is_none() {
            return None;
        }
        let metadata = std::fs::symlink_metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        Some(blake3::hash(&bytes).to_hex().to_string())
    }
}

/// The first project file whose save didn't finish and whose file isn't
/// provably whole: its newest previous-version row is still `prepared`, and
/// the file on disk hashes neither to the text from before (the write never
/// started) nor to the text the save meant to write (it wrote everything).
/// A file that can't be read, or is gone, is not proof. Works in every
/// edition. `Err` when the rows can't be read (the caller refuses).
fn unfinished_project_file_save(db: &Db) -> Result<Option<String>, String> {
    let saves = db.unfinished_edit_saves().map_err(|error| {
        format!(
            "Code Hangar couldn't check its previous versions of edited files ({}), so it didn't erase Recovery. Nothing changed.",
            to_message(error)
        )
    })?;
    for save in saves {
        let whole = plain_file_blake3(Path::new(&save.path)).is_some_and(|hash| {
            hash == save.blake3_before || save.blake3_after.as_deref() == Some(hash.as_str())
        });
        if !whole {
            return Ok(Some(save.path));
        }
    }
    Ok(None)
}

/// One change Code Hangar made in place to an AI app's settings file (the
/// app-removal journal's `configWrite`), not restored yet, with what proves
/// the file whole again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingSettingsWrite {
    pub path: String,
    /// `json_key`, `json_array_item` or `toml_table`.
    pub kind: String,
    /// BLAKE3 of the whole file before the change (Recovery's copy).
    pub backup_blake3: Option<String>,
    /// BLAKE3 of the whole file the change meant to write.
    pub applied_blake3: String,
    pub target_volume_id: String,
    pub target_inode_key: String,
    /// Top-level keys of the version the change meant to write, when the
    /// journal recorded them (see `ConfigWriteRecovery::kept_top_level_keys`).
    pub kept_top_level_keys: Option<Vec<String>>,
    /// Recovery's complete copy from before (records without the keys derive
    /// them from it).
    pub backup_path: String,
    /// The top-level key the change itself removed, if it removed one.
    pub removed_top_level_key: Option<String>,
    /// How many entries the `projects` map of the version the change meant to
    /// write holds, when the journal recorded it (see
    /// `ConfigWriteRecovery::kept_projects_count`).
    pub kept_projects_count: Option<usize>,
}

/// BV-10: from this many entries a settings file's `projects` map counts as
/// many. A rewrite that empties a map that held many at once is not taken as
/// the file being whole again.
const PROJECTS_FLOOR_FROM: usize = 2;

/// How many entries the top-level `projects` map of a settings file holds
/// (Claude Code's `.claude.json` keeps each project's settings there, Codex's
/// `config.toml` its trusted folders). `None` when the file doesn't read as
/// settings of this kind or has no top-level `projects`; a `projects` that is
/// neither a map nor a list counts as empty.
pub(crate) fn settings_projects_count(kind: &str, bytes: &[u8]) -> Option<usize> {
    match kind {
        "json_key" | "json_array_item" => {
            let value = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
            Some(match value.as_object()?.get("projects")? {
                serde_json::Value::Object(map) => map.len(),
                serde_json::Value::Array(items) => items.len(),
                _ => 0,
            })
        }
        #[cfg(feature = "mutation")]
        "toml_table" => {
            let document = std::str::from_utf8(bytes)
                .ok()?
                .parse::<toml_edit::DocumentMut>()
                .ok()?;
            let projects = document.as_table().get("projects")?;
            Some(
                projects
                    .as_table_like()
                    .map(|table| table.len())
                    .or_else(|| projects.as_array_of_tables().map(|tables| tables.len()))
                    .or_else(|| projects.as_array().map(|items| items.len()))
                    .unwrap_or(0),
            )
        }
        _ => None,
    }
}

/// Most bytes of a settings file read for the check (the same bound Recovery
/// uses to repair one).
const SETTINGS_FILE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// The top-level keys of a settings file of this kind, or `None` when it
/// doesn't read as valid settings. A JSON document that isn't an object stands
/// for its type (`<array>`, `<value>`), so a rewrite must keep the type.
pub(crate) fn settings_top_level_keys(kind: &str, bytes: &[u8]) -> Option<Vec<String>> {
    match kind {
        "json_key" | "json_array_item" => {
            match serde_json::from_slice::<serde_json::Value>(bytes).ok()? {
                serde_json::Value::Object(map) => Some(map.keys().cloned().collect()),
                serde_json::Value::Array(_) => Some(vec!["<array>".to_string()]),
                _ => Some(vec!["<value>".to_string()]),
            }
        }
        #[cfg(feature = "mutation")]
        "toml_table" => {
            let document = std::str::from_utf8(bytes)
                .ok()?
                .parse::<toml_edit::DocumentMut>()
                .ok()?;
            Some(
                document
                    .as_table()
                    .iter()
                    .map(|(key, _)| key.to_string())
                    .collect(),
            )
        }
        _ => None,
    }
}

/// The top-level key a removal took out of the file itself: a `json_key`
/// record whose object is the document root. Every other change happens
/// below the top level and leaves its keys in place.
pub(crate) fn removed_top_level_key(
    kind: &str,
    json_pointer: Option<&str>,
    json_key: Option<&str>,
) -> Option<String> {
    (kind == "json_key" && json_pointer.unwrap_or("").is_empty())
        .then(|| json_key.map(str::to_string))
        .flatten()
}

/// What a rewritten settings file must still hold to count as whole: the
/// recorded top-level keys, or, for a record written before they were
/// recorded, those of Recovery's verified copy from before minus the key the
/// change removed. `None` when that can't be told (a missing or changed copy):
/// never proof.
fn settings_keys_required(write: &PendingSettingsWrite) -> Option<Vec<String>> {
    if let Some(keys) = &write.kept_top_level_keys {
        return Some(keys.clone());
    }
    let bytes = verified_backup_bytes(write)?;
    let mut keys = settings_top_level_keys(&write.kind, &bytes)?;
    if let Some(removed) = &write.removed_top_level_key {
        keys.retain(|key| key != removed);
    }
    Some(keys)
}

/// Recovery's complete copy from before, only when it is one plain file whose
/// bytes still hash to what the journal recorded. `None` otherwise.
fn verified_backup_bytes(write: &PendingSettingsWrite) -> Option<Vec<u8>> {
    let expected = write.backup_blake3.as_deref()?;
    let path = Path::new(&write.backup_path);
    if write.backup_path.is_empty() {
        return None;
    }
    let identity = hangar_fs::inspect_path_identity(path);
    if identity.is_reparse || identity.is_symlink || identity.volume_id.is_none() {
        return None;
    }
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > SETTINGS_FILE_MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if blake3::hash(&bytes).to_hex().as_str() != expected {
        return None;
    }
    Some(bytes)
}

/// BV-10: a rewritten file keeps every top-level key but its `projects` map,
/// which held many entries in the version the change meant to write, is now
/// empty (an app that reset its file can write `"projects": {}` back): that is
/// not the file being whole again. The expected count is the recorded one,
/// or, for a record written before it was recorded, the count in Recovery's
/// verified copy from before (at least as many, so it only ever waits more);
/// when neither can be told, or the change removed `projects` itself, this
/// check adds nothing.
fn projects_floor_holds(write: &PendingSettingsWrite, present: &[u8]) -> bool {
    let expected = match write.kept_projects_count {
        Some(count) => Some(count),
        None if write.removed_top_level_key.as_deref() == Some("projects") => None,
        None => verified_backup_bytes(write)
            .and_then(|bytes| settings_projects_count(&write.kind, &bytes)),
    };
    match expected {
        Some(expected) if expected >= PROJECTS_FLOOR_FROM => {
            settings_projects_count(&write.kind, present).is_some_and(|count| count > 0)
        }
        _ => true,
    }
}

/// The settings file is whole again, so Recovery's copy from before isn't its
/// only complete copy: it is exactly the file before or after the change; or
/// it reads as valid settings and still holds every top-level key the change
/// left untouched (a JSON file Code Hangar changed in place, or a new file
/// another program wrote). Reading as valid is never enough on its own: an app
/// that finds its file cut off may write a fresh default file, which parses
/// but has lost the person's other settings (VF-1). A TOML file Code Hangar
/// changed in place can read as valid even when cut off, so for that one only
/// an exact match counts. Keeping the keys is not enough either when the
/// `projects` map that held many entries comes back empty (BV-10, see
/// [`projects_floor_holds`]). Missing, unreadable, a link, or changing while
/// read: not whole.
fn settings_write_settled(write: &PendingSettingsWrite) -> bool {
    use std::io::Read as _;
    let path = Path::new(&write.path);
    let before = hangar_fs::inspect_path_identity(path);
    if before.is_reparse || before.is_symlink || before.volume_id.is_none() {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file
        .take(SETTINGS_FILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > SETTINGS_FILE_MAX_BYTES
    {
        return false;
    }
    let after = hangar_fs::inspect_path_identity(path);
    if after.volume_id != before.volume_id || after.inode_key != before.inode_key {
        return false;
    }
    let hash = blake3::hash(&bytes).to_hex().to_string();
    if hash == write.applied_blake3 || write.backup_blake3.as_deref() == Some(hash.as_str()) {
        return true;
    }
    let same_object = before.volume_id.as_deref() == Some(write.target_volume_id.as_str())
        && before.inode_key.as_deref() == Some(write.target_inode_key.as_str());
    if same_object && write.kind == "toml_table" {
        return false;
    }
    let Some(present) = settings_top_level_keys(&write.kind, &bytes) else {
        return false;
    };
    settings_keys_required(write)
        .is_some_and(|required| required.iter().all(|key| present.contains(key)))
        && projects_floor_holds(write, &bytes)
}

/// Every AI app settings change not restored yet, from the app-removal
/// journal in `backup_dir`. A folder that isn't there holds none.
#[cfg(feature = "mutation")]
fn pending_settings_writes(backup_dir: &Path) -> Result<Vec<PendingSettingsWrite>, String> {
    crate::app_removal::pending_settings_writes(backup_dir)
}

/// The edition without file actions reads the journal directly (it never
/// writes it). Anything it can't read as a finished journal counts as
/// waiting, so the erase is refused.
#[cfg(not(feature = "mutation"))]
fn pending_settings_writes(backup_dir: &Path) -> Result<Vec<PendingSettingsWrite>, String> {
    const UNREADABLE: &str = "Code Hangar couldn't read its list of AI app settings it changed, so it didn't erase Recovery. Nothing changed.";
    match std::fs::symlink_metadata(backup_dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(UNREADABLE.to_string()),
        Ok(_) => {}
    }
    for leftover in ["removals.pending.json", "removals.previous.json"] {
        match std::fs::symlink_metadata(backup_dir.join(leftover)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(UNREADABLE.to_string()),
        }
    }
    let bytes = match std::fs::read(backup_dir.join("removals.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(UNREADABLE.to_string()),
    };
    let entries: Vec<serde_json::Value> =
        serde_json::from_slice(&bytes).map_err(|_| UNREADABLE.to_string())?;
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let mut writes = Vec::new();
    for entry in &entries {
        let Some(records) = entry.get("records").and_then(serde_json::Value::as_array) else {
            return Err(UNREADABLE.to_string());
        };
        for record in records {
            let restored = record
                .get("restored")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let Some(write) = record.get("configWrite").filter(|write| !write.is_null()) else {
                continue;
            };
            if restored {
                continue;
            }
            writes.push(PendingSettingsWrite {
                path: text(record, "originalPath").ok_or_else(|| UNREADABLE.to_string())?,
                kind: text(record, "kind").unwrap_or_else(|| "file".to_string()),
                backup_blake3: text(record, "backupBlake3"),
                applied_blake3: text(write, "appliedBlake3")
                    .ok_or_else(|| UNREADABLE.to_string())?,
                target_volume_id: text(write, "targetVolumeId").unwrap_or_default(),
                target_inode_key: text(write, "targetInodeKey").unwrap_or_default(),
                kept_top_level_keys: write
                    .get("keptTopLevelKeys")
                    .filter(|keys| !keys.is_null())
                    .map(|keys| {
                        serde_json::from_value::<Vec<String>>(keys.clone())
                            .map_err(|_| UNREADABLE.to_string())
                    })
                    .transpose()?,
                backup_path: text(record, "backupPath").unwrap_or_default(),
                removed_top_level_key: removed_top_level_key(
                    text(record, "kind").as_deref().unwrap_or("file"),
                    text(record, "jsonPointer").as_deref(),
                    text(record, "jsonKey").as_deref(),
                ),
                kept_projects_count: write
                    .get("keptProjectsCount")
                    .filter(|count| !count.is_null())
                    .map(|count| {
                        count
                            .as_u64()
                            .and_then(|count| usize::try_from(count).ok())
                            .ok_or_else(|| UNREADABLE.to_string())
                    })
                    .transpose()?,
            });
        }
    }
    Ok(writes)
}

/// The first AI app settings file whose in-place change by Code Hangar isn't
/// provably whole again (see [`settings_write_settled`]). `Err` when the
/// journal can't be read (the caller refuses).
pub(crate) fn unfinished_app_settings_write(data_dir: &Path) -> Result<Option<String>, String> {
    let writes = pending_settings_writes(&data_dir.join(APP_REMOVAL_BACKUPS_FOLDER))?;
    Ok(writes
        .into_iter()
        .find(|write| !settings_write_settled(write))
        .map(|write| write.path))
}

#[cfg(not(feature = "mutation"))]
const NO_RECOVERY_IN_THIS_VERSION: &str = "This version of Code Hangar can't read Recovery, so it can't keep it. Choose Erase Recovery too, or start over in the edition that moved your files.";

/// Refusal given by every file-changing action while a start over waits for
/// the restart. Anything recorded now would miss the copy Recovery keeps.
#[cfg(feature = "mutation")]
pub(crate) const WAITING_FOR_RESTART: &str = "Code Hangar needs to restart to finish starting over. Nothing changed. Restart Code Hangar, or cancel the start over in Settings › Project folders.";

/// Start over: erase Code Hangar's list and settings at the next launch. With
/// `keep_recovery`, what Recovery needs is copied out first and brought back
/// after the restart. Returns how many real projects were in the list.
pub(crate) fn reset_all_projects(state: &AppState, keep_recovery: bool) -> Result<u64, String> {
    if state.jobs.has_any_running_job() {
        return Err(SCAN_RUNNING.to_string());
    }
    // Start-over invalidates every project grant. Use the same outer lock order
    // as request approval (authority gate, then any mutation/database locks) so
    // it either wins before an executor starts or waits for that executor to
    // finish. The native confirmation happens in the Tauri command before this
    // API is called, so no human prompt is held under the gate.
    #[cfg(feature = "agent_automation")]
    let _authority_guard = state
        .automation_policy_gate
        .lock()
        .map_err(|_| "Code Hangar couldn't safely lock connected-app authority. Restart Code Hangar, then try again.".to_string())?;
    // Scans hold this lock for reading; cleanup checks, backups, moves,
    // restores and permanent deletes hold it for writing. Holding it here means
    // none of them runs while the request (and the Recovery copy) is saved, and
    // after that every file-changing action refuses until the restart.
    let _gate = match state.inventory_mutation_gate.try_write() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return Err(ACTION_RUNNING.to_string()),
        Err(TryLockError::Poisoned(_)) => return Err(LOCK_POISONED.to_string()),
    };
    // Saving an edit and restoring a previous version hold this one for
    // reading, so none of them is halfway through while the request is saved.
    let _edits = match state.start_over_gate.try_write() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return Err(ACTION_RUNNING.to_string()),
        Err(TryLockError::Poisoned(_)) => return Err(LOCK_POISONED.to_string()),
    };
    // A permanent delete takes the lock only once its worker starts; its job
    // record exists from the moment it was accepted.
    #[cfg(feature = "mutation")]
    if state.final_remove_jobs.active().is_some() {
        return Err(DELETE_RUNNING.to_string());
    }
    let file_backed = !state.db_path().as_os_str().is_empty();
    // One start over at a time: replacing a waiting request (and its copy of
    // Recovery) could leave a request next to a copy made for another one.
    // Fails closed: a request file that can't be checked counts as waiting.
    // The database refuses too, for any other caller.
    if file_backed && hangar_db::start_over_pending(state.db_path()) {
        return Err(hangar_db::START_OVER_ALREADY_WAITING.to_string());
    }
    let db = state.db()?;
    // "Erase Recovery too" would drop the journal of Recycle Bin safety names
    // still on disk (hard links that keep sent files recoverable), leaving
    // extra names no record could ever clean up or put back.
    #[cfg(feature = "mutation")]
    if !keep_recovery && recycle_safety_names_outstanding(&db)? {
        return Err(RECYCLE_SAFETY_OUTSTANDING.to_string());
    }
    // "Erase Recovery too" deletes the whole viewer-versions folder, including
    // the only good copy of a file whose Viewer save didn't finish.
    if !keep_recovery && file_backed {
        if let Some(data_dir) = state.db_path().parent() {
            if viewer_save_unfinished(data_dir) {
                return Err(VIEWER_SAVE_UNFINISHED.to_string());
            }
        }
    }
    // The same for a project file whose save tore (its previous version in
    // edit-snapshots is the only good copy) and for an AI app's settings file
    // whose in-place change tore (app-removal-backups holds its only complete
    // copy). Only a save or change that isn't provably whole again refuses;
    // anything that can't be read refuses too.
    if !keep_recovery {
        if let Some(path) = unfinished_project_file_save(&db)? {
            return Err(project_file_save_unfinished_message(&path));
        }
        if file_backed {
            if let Some(data_dir) = state.db_path().parent() {
                if let Some(path) = unfinished_app_settings_write(data_dir)? {
                    return Err(app_settings_write_unfinished_message(&path));
                }
            }
        }
    }
    let (mode, tables) = if keep_recovery {
        (StartOverMode::KeepRecovery, recovery_tables(&db)?)
    } else {
        (StartOverMode::EraseRecovery, Vec::new())
    };
    if keep_recovery && file_backed && hangar_db::recovery_carry_pending(state.db_path()) {
        // Recovery kept by an earlier start over that couldn't be brought back
        // yet. Try once more now. If it still fails, the database refuses to
        // replace that copy and says what the person can do.
        let _ = db.import_pending_recovery_carry();
    }
    let removed = db.start_over(mode, &tables).map_err(to_message)?;
    state.invalidate_project_caches();
    Ok(removed)
}

/// Whether a start over is waiting for the next launch, for Settings ›
/// Project folders. It usually means the last launch couldn't delete the data
/// file because another program still had it open.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartOverStatus {
    pub waiting: bool,
    /// The choice made: `Some(true)` keeps Recovery, `Some(false)` erases it
    /// too, `None` when nothing waits or the request can't be read.
    pub keep_recovery: Option<bool>,
}

/// What "Cancel start over" did.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartOverCancelResult {
    /// False when no start over was waiting, so nothing was withdrawn.
    pub cancelled: bool,
    /// The withdrawn request had chosen Keep Recovery.
    pub kept_recovery: bool,
    /// The copy of Recovery saved for that request was deleted. The data file
    /// still holds everything it copied.
    pub recovery_copy_removed: bool,
}

const CANCEL_BUSY: &str = "Code Hangar is busy with a scan or another action, so it didn't cancel the start over. Nothing changed. Wait for it to finish, then try again.";
const CANCEL_LOCK_POISONED: &str = "Code Hangar hit an internal problem and didn't cancel the start over. Nothing changed. Restart Code Hangar, then try again.";

pub(crate) fn start_over_status(state: &AppState) -> StartOverStatus {
    let db_path = state.db_path();
    if db_path.as_os_str().is_empty() {
        return StartOverStatus {
            waiting: false,
            keep_recovery: None,
        };
    }
    match hangar_db::pending_start_over(db_path) {
        PendingStartOver::None => StartOverStatus {
            waiting: false,
            keep_recovery: None,
        },
        PendingStartOver::Waiting { keep_recovery } => StartOverStatus {
            waiting: true,
            keep_recovery,
        },
    }
}

/// Cancel start over: withdraw the waiting request and the copy of Recovery
/// saved for it. The data file, and everything in it, stays as it is. The
/// database refuses when it can't prove the request came from the open file.
pub(crate) fn cancel_start_over(state: &AppState) -> Result<StartOverCancelResult, String> {
    // The same lock Start over holds while it saves a request, so a request
    // can't be replaced while it is being withdrawn.
    let _gate = match state.inventory_mutation_gate.try_write() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return Err(CANCEL_BUSY.to_string()),
        Err(TryLockError::Poisoned(_)) => return Err(CANCEL_LOCK_POISONED.to_string()),
    };
    let _edits = match state.start_over_gate.try_write() {
        Ok(guard) => guard,
        Err(TryLockError::WouldBlock) => return Err(CANCEL_BUSY.to_string()),
        Err(TryLockError::Poisoned(_)) => return Err(CANCEL_LOCK_POISONED.to_string()),
    };
    let outcome = state
        .db()?
        .cancel_pending_start_over()
        .map_err(to_message)?;
    state.invalidate_project_caches();
    Ok(match outcome {
        StartOverCancelOutcome::NothingWaiting => StartOverCancelResult {
            cancelled: false,
            kept_recovery: false,
            recovery_copy_removed: false,
        },
        StartOverCancelOutcome::Cancelled {
            kept_recovery,
            recovery_copy_removed,
        } => StartOverCancelResult {
            cancelled: true,
            kept_recovery,
            recovery_copy_removed,
        },
    })
}

/// File actions outside the data file (such as removing a project from AI
/// apps' lists) wait for a pending start over too: what they save could be
/// erased by the restart, or miss the copy Recovery keeps.
#[cfg(feature = "mutation")]
pub(crate) fn ensure_no_start_over_waiting(state: &AppState) -> Result<(), String> {
    let db_path = state.db_path();
    if !db_path.as_os_str().is_empty() && hangar_db::start_over_pending(db_path) {
        return Err(WAITING_FOR_RESTART.to_string());
    }
    Ok(())
}

/// Keeps a start over from being saved while the caller changes files outside
/// the data file (an AI app's settings), and checks again under that hold that
/// none is waiting. Start over takes the same lock for writing without
/// waiting, so it is refused as busy instead of slipping in between this
/// check and the write: an Erase Recovery confirmed while Windows asks about
/// a removal could otherwise erase the only copy of a change that tears
/// (VF-8). Held across the person's Windows questions only as a read lock,
/// which nothing waits on.
#[cfg(feature = "mutation")]
pub(crate) fn hold_off_start_over(
    state: &AppState,
) -> Result<std::sync::RwLockReadGuard<'_, ()>, String> {
    let guard = state
        .start_over_gate
        .read()
        .map_err(|_| LOCK_POISONED.to_string())?;
    ensure_no_start_over_waiting(state)?;
    Ok(guard)
}

/// The tables Recovery needs, straight from the journal's own rules, after
/// bringing the live journal to this version's schema so every table and
/// column those rules name exists.
#[cfg(feature = "mutation")]
fn recovery_tables(db: &Db) -> Result<Vec<CarryTable>, String> {
    db.with_recovery_writer(|conn| {
        hangar_mutation::ensure_journal_schema(conn)
            .map_err(|error| DbError::FileRead(error.to_string()))
    })
    .map_err(to_message)?;
    Ok(hangar_mutation::START_OVER_CARRY_RULES
        .iter()
        .map(|rule| CarryTable {
            name: rule.table.to_string(),
            filter: rule.keep_rows_where.map(str::to_string),
            cleared_columns: rule
                .cleared_columns
                .iter()
                .map(|column| (*column).to_string())
                .collect(),
            unlinked_columns: rule
                .unlinked_columns
                .iter()
                .map(|column| (*column).to_string())
                .collect(),
        })
        .collect())
}

/// This version has no Recovery and can't tell which tables another edition
/// wrote. If any exist, it refuses to "keep" them rather than erase them.
#[cfg(not(feature = "mutation"))]
fn recovery_tables(db: &Db) -> Result<Vec<CarryTable>, String> {
    if db
        .has_any_table(&["operation", "operation_item", "backup", "edit_snapshot"])
        .map_err(to_message)?
    {
        return Err(NO_RECOVERY_IN_THIS_VERSION.to_string());
    }
    Ok(Vec::new())
}

/// Refusal given by every file-changing action while Recovery kept by a start
/// over still has to be brought back. The fresh journal starts its ids again
/// at 1, so anything recorded now would clash with the saved records and stop
/// them from ever coming back.
#[cfg(feature = "mutation")]
pub(crate) const RECOVERY_NOT_BACK: &str = "Code Hangar is still waiting to bring back Recovery from your last start over, so it didn't start this. Nothing changed. Restart Code Hangar to try again, or use Start over › Erase Recovery too.";

/// The same refusal for saving an edit or restoring a previous version: both
/// record a backup of the file first.
#[cfg(feature = "mutation")]
pub(crate) const RECOVERY_NOT_BACK_FOR_EDIT: &str = "Code Hangar is still waiting to bring back Recovery from your last start over, so it didn't save this change. Nothing changed. Restart Code Hangar to try again, or use Start over › Erase Recovery too.";

/// Every file-changing action calls this after taking the inventory lock.
#[cfg(feature = "mutation")]
pub(crate) fn ensure_not_waiting_to_start_over(state: &AppState) -> Result<(), String> {
    let db_path = state.db_path();
    if db_path.as_os_str().is_empty() {
        return Ok(());
    }
    if hangar_db::start_over_pending(db_path) {
        return Err(WAITING_FOR_RESTART.to_string());
    }
    if hangar_db::recovery_carry_pending(db_path) {
        return Err(RECOVERY_NOT_BACK.to_string());
    }
    Ok(())
}

/// Saving an edit and restoring a previous version write a previous-version
/// record and a saved copy. Previous
/// versions are part of what Keep Recovery copies, so both wait while a start
/// over waits for its restart: a record made then would stay in the old data
/// file, which the restart deletes, and its saved copy would be left unlisted.
/// Both also wait for Recovery
/// to come back after the restart.
#[cfg(feature = "mutation")]
pub(crate) fn ensure_recovery_is_back_before_editing(state: &AppState) -> Result<(), String> {
    let db_path = state.db_path();
    if db_path.as_os_str().is_empty() {
        return Ok(());
    }
    if hangar_db::start_over_pending(db_path) {
        return Err(WAITING_FOR_RESTART.to_string());
    }
    if hangar_db::recovery_carry_pending(db_path) {
        return Err(RECOVERY_NOT_BACK_FOR_EDIT.to_string());
    }
    Ok(())
}

fn notice(
    code: &str,
    tone: &str,
    title: &str,
    detail: &str,
    technical: Option<String>,
) -> StartupNotice {
    StartupNotice {
        code: code.to_string(),
        tone: tone.to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
        technical,
    }
}

/// The data file was in use and nothing names who held it: say only that.
const STILL_IN_USE: &str = "Code Hangar's data file was still in use when Code Hangar started, so nothing was erased yet. Restart Code Hangar (Exit Code Hangar from its icon near the clock, then open it again) to finish starting over.";
/// A connected AI app's Code Hangar server is running and may hold the data file.
/// Only the edition that ships that server can name it; every other edition
/// always uses [`STILL_IN_USE`].
#[cfg(feature = "agent_automation")]
const STILL_OPEN_BY_CONNECTOR: &str = "An AI app you connected to Code Hangar is running Code Hangar's connection (code-hangar-mcp), which may have Code Hangar's data file open, so nothing was erased yet. Close that AI app, then restart Code Hangar (Exit Code Hangar from its icon near the clock, then open it again) to finish starting over.";
/// The file name of the connected-AI-app server's executable.
#[cfg(all(windows, feature = "agent_automation"))]
const CONNECTOR_EXE: &str = "code-hangar-mcp.exe";
/// The data file could go, but the saved copy of Recovery (or the key that
/// opens it) couldn't be read, so nothing was erased.
const COPY_NOT_READABLE: &str = "Code Hangar couldn't read its saved copy of Recovery, so it erased nothing yet. Another program may have it open. Close it, then restart Code Hangar.";
/// The data file was erased, but Code Hangar could not durably arm the saved
/// copy. The old request id never authorizes erasing a later catalog, so this
/// state requires manual recovery rather than another automatic wipe.
#[cfg(feature = "mutation")]
const RECOVERY_NOT_ARMED_DETAIL: &str = "Code Hangar started over but couldn't durably mark the saved Recovery copy as ready. It kept the request and encrypted copy for manual recovery and won't erase a later project list because of that old request. Backing up, moving, restoring, deleting and editing files is paused. Close Code Hangar and preserve its data folder before resolving this recovery state.";
#[cfg(not(feature = "mutation"))]
const RECOVERY_NOT_ARMED_DETAIL: &str = "Code Hangar started over but couldn't durably mark the saved Recovery copy as ready. It kept the request and encrypted copy for manual recovery and won't erase a later project list because of that old request. Close Code Hangar and preserve its data folder before resolving this recovery state.";
/// The way out when the other program can't be closed.
const CANCEL_HINT: &str =
    " To keep everything as it is instead, cancel the start over in Settings › Project folders.";
#[cfg(feature = "mutation")]
const PAUSED_UNTIL_RESTART: &str =
    " Until then, backing up, moving, restoring, deleting and editing files is paused.";
#[cfg(not(feature = "mutation"))]
const PAUSED_UNTIL_RESTART: &str = "";
/// Matches what [`ensure_not_waiting_to_start_over`] and
/// [`ensure_recovery_is_back_before_editing`] refuse while the copy waits.
#[cfg(feature = "mutation")]
const RECOVERY_NOT_RESTORED_DETAIL: &str = "Code Hangar started over but couldn't bring back Recovery, and tries again each time it starts. Until then, backing up, moving, restoring, deleting and editing files is paused, and files in recovery folders stay on disk. To give up on the kept Recovery, use Start over › Erase Recovery too.";
#[cfg(not(feature = "mutation"))]
const RECOVERY_NOT_RESTORED_DETAIL: &str = "Code Hangar started over but couldn't bring back Recovery, and tries again each time it starts. Files in recovery folders stay on disk. To give up on the kept Recovery, use Start over › Erase Recovery too.";

/// The folders "Erase Recovery too" couldn't finish erasing, in the words the
/// Start over dialog uses for them.
fn folders_in_words(folders: &[String]) -> String {
    let words: Vec<&str> = folders
        .iter()
        .map(|folder| match folder.as_str() {
            EDIT_SNAPSHOTS_FOLDER => "previous versions of edited files",
            VIEWER_VERSIONS_FOLDER => "previous versions of files edited in Viewer",
            APP_REMOVAL_BACKUPS_FOLDER => "backups of AI app project lists",
            other => other,
        })
        .collect();
    match words.as_slice() {
        [] => "of Code Hangar's own files".to_string(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the person hears once the app is ready, after this launch applied (or
/// could not apply) a start over, or brought Recovery back.
pub(crate) fn startup_notice(
    reset: &PendingResetOutcome,
    import: &CarryImportOutcome,
) -> Option<StartupNotice> {
    // Only look for the connector when the notice would name it.
    let connector_running =
        matches!(reset, PendingResetOutcome::NotYetApplied) && connector_process_running();
    startup_notice_for(reset, import, connector_running)
}

/// Whether a connected-AI-app server (`code-hangar-mcp.exe`) of this Windows
/// session is running. One process snapshot; any failure reads as "no", so the
/// notice falls back to the neutral wording rather than blaming an AI app.
/// Compiled only into the edition that ships that server.
#[cfg(all(windows, feature = "agent_automation"))]
fn connector_process_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: plain Win32 call; the result is checked before use.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return false;
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut found = false;
    // SAFETY: `entry` is a valid PROCESSENTRY32W with dwSize set; the snapshot is open.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        if is_connector_exe_name(&String::from_utf16_lossy(&entry.szExeFile[..len])) {
            found = true;
            break;
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the snapshot handle is valid and closed exactly once.
    unsafe {
        CloseHandle(snapshot);
    }
    found
}

/// Editions without a connected-AI-app server never look for one.
#[cfg(not(all(windows, feature = "agent_automation")))]
fn connector_process_running() -> bool {
    false
}

#[cfg(all(windows, feature = "agent_automation"))]
fn is_connector_exe_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(CONNECTOR_EXE)
}

/// Why the data file is still in use: a running connector is named only in the
/// edition that ships it.
#[cfg(feature = "agent_automation")]
fn still_in_use_detail(connector_running: bool) -> &'static str {
    if connector_running {
        STILL_OPEN_BY_CONNECTOR
    } else {
        STILL_IN_USE
    }
}

#[cfg(not(feature = "agent_automation"))]
fn still_in_use_detail(_connector_running: bool) -> &'static str {
    STILL_IN_USE
}

/// [`startup_notice`] with the connector check already made.
pub(crate) fn startup_notice_for(
    reset: &PendingResetOutcome,
    import: &CarryImportOutcome,
    connector_running: bool,
) -> Option<StartupNotice> {
    if let CarryImportOutcome::Failed { carry_path, error } = import {
        return Some(notice(
            "start_over_recovery_not_restored",
            "attention",
            "Recovery isn't back yet",
            RECOVERY_NOT_RESTORED_DETAIL,
            Some(format!("{error} Saved copy: {}", carry_path.display())),
        ));
    }
    match reset {
        PendingResetOutcome::Erased => Some(notice(
            "start_over_done",
            "info",
            "Code Hangar started over",
            "Your project list and everything saved with it were erased, including Recovery, previous versions of edited files and backups of AI app project lists. Files in recovery folders stay on disk, but Code Hangar can't restore them anymore. Your project folders weren't touched.",
            None,
        )),
        PendingResetOutcome::WipedKeepingRecovery => Some(notice(
            "start_over_recovery_kept",
            "info",
            "Code Hangar started over and kept Recovery",
            "Your project list and everything saved with it were erased, except Recovery. Files in recovery folders can still be restored, and backups and past actions are still listed. Previous versions of edited files show again once you add their projects back.",
            None,
        )),
        PendingResetOutcome::NotYetApplied => Some(notice(
            "start_over_waiting",
            "attention",
            "Start over hasn't happened yet",
            &format!(
                "{}{PAUSED_UNTIL_RESTART}{CANCEL_HINT}",
                still_in_use_detail(connector_running)
            ),
            None,
        )),
        PendingResetOutcome::ErasedLeavingFolders {
            still_on_disk,
            not_retried,
        } => {
            let mut detail = String::from(
                "Your project list and everything saved with it were erased, including Recovery.",
            );
            let mut technical = Vec::new();
            if !still_on_disk.is_empty() {
                detail.push_str(&format!(
                    " Some {} are still on disk because another program has them open, and Code Hangar erases them the next time it starts.",
                    folders_in_words(still_on_disk)
                ));
                technical.push(format!(
                    "Still on disk, next to Code Hangar's data file: {}.",
                    still_on_disk.join(", ")
                ));
            }
            if !not_retried.is_empty() {
                // No list names what was left there, so no later launch
                // erases it: never promise that, say where it is instead.
                let names: Vec<String> = not_retried
                    .iter()
                    .map(|path| {
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                let paths: Vec<String> = not_retried
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                detail.push_str(&format!(
                    " Code Hangar couldn't erase some {} and won't try again. To free that space, close Code Hangar now, then delete {} in File Explorer: {}.",
                    folders_in_words(&names),
                    if paths.len() == 1 { "this folder" } else { "these folders" },
                    paths.join(" and ")
                ));
                technical.push(format!("Not erased: {}.", paths.join(", ")));
            }
            detail.push_str(" Files in recovery folders stay on disk, but Code Hangar can't restore them anymore. Your project folders weren't touched.");
            Some(notice(
                "start_over_done",
                "attention",
                "Code Hangar started over",
                &detail,
                Some(technical.join(" ")),
            ))
        }
        PendingResetOutcome::WipedRecoveryNotBackYet => Some(notice(
            "start_over_recovery_not_restored",
            "attention",
            "Recovery isn't back yet",
            RECOVERY_NOT_ARMED_DETAIL,
            None,
        )),
        PendingResetOutcome::CopyNotReadableYet => Some(notice(
            "start_over_waiting",
            "attention",
            "Start over hasn't happened yet",
            &format!("{COPY_NOT_READABLE}{PAUSED_UNTIL_RESTART}{CANCEL_HINT}"),
            None,
        )),
        PendingResetOutcome::SkippedCarryMissing => Some(notice(
            "start_over_not_done",
            "attention",
            "Start over didn't happen",
            "The copy of what Recovery needs was missing, so Code Hangar erased nothing. To try again, use Start over in Settings › Project folders.",
            None,
        )),
        PendingResetOutcome::SkippedCarryUnusable => Some(notice(
            "start_over_not_done",
            "attention",
            "Start over didn't happen",
            "The copy of what Recovery needs didn't pass its check, so Code Hangar erased nothing. Your project list, settings and Recovery are as they were. To try again, use Start over in Settings › Project folders.",
            None,
        )),
        PendingResetOutcome::NoReset => match import {
            CarryImportOutcome::Imported { .. } => Some(notice(
                "start_over_recovery_restored",
                "info",
                "Recovery is back",
                "Code Hangar brought back Recovery from when you started over. Files in recovery folders can be restored again.",
                None,
            )),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// VF-1, for a journal record written before the kept keys were recorded:
    /// the keys come from Recovery's verified copy minus the removed key, and
    /// a copy that is missing or changed is never proof.
    #[test]
    fn an_older_settings_record_settles_only_with_the_untouched_keys_of_its_copy() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("settings.json");
        let copy = temp.path().join("settings.copy.json");
        let original = br#"{"target":{"history":1},"theme":"dark","mcpServers":{}}"#;
        std::fs::write(&copy, original).unwrap();
        let identity = hangar_fs::inspect_path_identity(&config);
        let write = |kept: Option<Vec<String>>| PendingSettingsWrite {
            path: config.to_string_lossy().to_string(),
            kind: "json_key".to_string(),
            backup_blake3: Some(blake3::hash(original).to_hex().to_string()),
            applied_blake3: "0".repeat(64),
            target_volume_id: identity.volume_id.clone().unwrap_or_default(),
            target_inode_key: identity.inode_key.clone().unwrap_or_default(),
            kept_top_level_keys: kept,
            backup_path: copy.to_string_lossy().to_string(),
            removed_top_level_key: removed_top_level_key("json_key", Some(""), Some("target")),
            kept_projects_count: None,
        };
        // The app kept its settings (the removed key is not required back).
        std::fs::write(&config, br#"{"theme":"light","mcpServers":{"a":1}}"#).unwrap();
        assert!(settings_write_settled(&write(None)));
        // The app reset to defaults: parses, but lost "mcpServers".
        std::fs::write(&config, br#"{"theme":"dark"}"#).unwrap();
        assert!(!settings_write_settled(&write(None)));
        // Recorded keys win over the copy.
        assert!(settings_write_settled(&write(Some(vec![
            "theme".to_string()
        ]))));
        // Fail closed: the copy changed, or is gone.
        std::fs::write(&config, br#"{"theme":"light","mcpServers":{}}"#).unwrap();
        std::fs::write(&copy, br#"{"theme":1,"mcpServers":{}}"#).unwrap();
        assert!(!settings_write_settled(&write(None)));
        std::fs::remove_file(&copy).unwrap();
        assert!(!settings_write_settled(&write(None)));
        // Not valid settings at all.
        std::fs::write(&config, br#"{"theme":"#).unwrap();
        assert!(!settings_write_settled(&write(Some(Vec::new()))));
    }

    /// BV-10: an app that rewrites its settings with the same top-level keys
    /// but its `projects` map emptied (Claude Code writing a fresh
    /// `.claude.json`) has not made the file whole again when that map held
    /// many entries; one that keeps at least one, or a map that held one or
    /// none, settles as before. A record written before the count was recorded
    /// takes it from Recovery's verified copy.
    #[test]
    fn a_rewrite_that_empties_many_projects_is_not_whole_again() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join(".claude.json");
        let copy = temp.path().join("claude.copy.json");
        let original = br#"{"projects":{"a":{},"b":{},"c":{}},"theme":"dark"}"#;
        std::fs::write(&copy, original).unwrap();
        let identity = hangar_fs::inspect_path_identity(&config);
        let write = |count: Option<usize>| PendingSettingsWrite {
            path: config.to_string_lossy().to_string(),
            kind: "json_key".to_string(),
            backup_blake3: Some(blake3::hash(original).to_hex().to_string()),
            applied_blake3: "0".repeat(64),
            target_volume_id: identity.volume_id.clone().unwrap_or_default(),
            target_inode_key: identity.inode_key.clone().unwrap_or_default(),
            kept_top_level_keys: Some(vec!["projects".to_string(), "theme".to_string()]),
            backup_path: copy.to_string_lossy().to_string(),
            removed_top_level_key: None,
            kept_projects_count: count,
        };
        // Same keys, every project gone at once: not whole.
        std::fs::write(&config, br#"{"projects":{},"theme":"dark"}"#).unwrap();
        assert!(!settings_write_settled(&write(Some(2))));
        assert!(!settings_write_settled(&write(None)), "from the copy");
        // `projects` no longer a map: counts as empty.
        std::fs::write(&config, br#"{"projects":null,"theme":"dark"}"#).unwrap();
        assert!(!settings_write_settled(&write(Some(2))));
        // One project left: whole again, as before.
        std::fs::write(&config, br#"{"projects":{"b":{}},"theme":"light"}"#).unwrap();
        assert!(settings_write_settled(&write(Some(2))));
        assert!(settings_write_settled(&write(None)));
        // The map held one or none: emptying it is not "many to zero".
        std::fs::write(&config, br#"{"projects":{},"theme":"dark"}"#).unwrap();
        assert!(settings_write_settled(&write(Some(1))));
        assert!(settings_write_settled(&write(Some(0))));
        // An older record whose copy is gone: the floor adds nothing (the
        // recorded keys still decide, as before).
        std::fs::remove_file(&copy).unwrap();
        assert!(settings_write_settled(&write(None)));

        assert_eq!(
            settings_projects_count("json_key", br#"{"projects":{"a":1,"b":2}}"#),
            Some(2)
        );
        assert_eq!(settings_projects_count("json_key", br#"{"other":1}"#), None);
        assert_eq!(
            settings_projects_count("json_key", br#"["projects"]"#),
            None
        );
        assert_eq!(
            settings_projects_count("json_key", br#"{"projects":"#),
            None
        );
    }

    /// BV-10 for a TOML settings file another program wrote whole (Codex's
    /// `[projects]` trust table): the same floor applies.
    #[cfg(feature = "mutation")]
    #[test]
    fn a_toml_rewrite_that_empties_many_projects_is_not_whole_again() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config.toml");
        let write = PendingSettingsWrite {
            path: config.to_string_lossy().to_string(),
            kind: "toml_table".to_string(),
            backup_blake3: None,
            applied_blake3: "0".repeat(64),
            // Another object than the one changed in place.
            target_volume_id: "elsewhere".to_string(),
            target_inode_key: "elsewhere".to_string(),
            kept_top_level_keys: Some(vec!["model".to_string(), "projects".to_string()]),
            backup_path: String::new(),
            removed_top_level_key: None,
            kept_projects_count: Some(3),
        };
        std::fs::write(&config, "model = \"m\"\n[projects]\n").unwrap();
        assert!(!settings_write_settled(&write));
        std::fs::write(
            &config,
            "model = \"m\"\n[projects.\"one\"]\ntrust_level = \"trusted\"\n",
        )
        .unwrap();
        assert!(settings_write_settled(&write));
        assert_eq!(
            settings_projects_count("toml_table", b"[projects.a]\nx = 1\n[projects.b]\nx = 2\n"),
            Some(2)
        );
    }

    #[test]
    fn every_start_over_outcome_gets_the_right_notice() {
        let kept = startup_notice(
            &PendingResetOutcome::WipedKeepingRecovery,
            &CarryImportOutcome::Imported { rows: 3 },
        )
        .unwrap();
        assert_eq!(kept.code, "start_over_recovery_kept");
        assert!(kept.detail.contains("can still be restored"));
        assert!(kept.detail.contains("except Recovery"));
        assert!(kept
            .detail
            .contains("Previous versions of edited files show again"));

        let erased = startup_notice(
            &PendingResetOutcome::Erased,
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(erased.code, "start_over_done");
        assert!(erased.detail.contains("can't restore them anymore"));
        assert!(erased.detail.contains("including Recovery"));
        // Erase Recovery too also erases what only Recovery could use.
        assert!(erased.detail.contains("previous versions of edited files"));
        assert!(erased.detail.contains("backups of AI app project lists"));
        assert!(
            !erased.detail.contains("can still be restored"),
            "erase must never promise a restore"
        );

        // A failed import never reads as success, whatever the launch step did.
        for reset in [
            PendingResetOutcome::WipedKeepingRecovery,
            PendingResetOutcome::NoReset,
        ] {
            let failed = startup_notice(
                &reset,
                &CarryImportOutcome::Failed {
                    carry_path: PathBuf::from(r"C:\data\codehangar.sqlite3.recovery-carry"),
                    error: "file is not a database".to_string(),
                },
            )
            .unwrap();
            assert_eq!(failed.code, "start_over_recovery_not_restored");
            assert_eq!(failed.tone, "attention");
            assert!(failed.detail.contains("couldn't bring back Recovery"));
            assert!(failed.detail.contains("Start over › Erase Recovery too"));
            if cfg!(feature = "mutation") {
                // The notice names every action that waits, so no refusal
                // comes as a surprise.
                assert!(failed.detail.contains(
                    "backing up, moving, restoring, deleting and editing files is paused"
                ));
            }
            let technical = failed.technical.unwrap();
            assert!(technical.contains("file is not a database"));
            assert!(technical.contains("recovery-carry"));
        }

        for connector_running in [false, true] {
            let waiting = startup_notice_for(
                &PendingResetOutcome::NotYetApplied,
                &CarryImportOutcome::NothingPending,
                connector_running,
            )
            .unwrap();
            assert_eq!(waiting.code, "start_over_waiting");
            assert!(waiting.detail.contains("nothing was erased yet"));
            assert!(waiting.detail.contains(
                "restart Code Hangar (Exit Code Hangar from its icon near the clock, then open it again)"
            ) || waiting.detail.contains(
                "Restart Code Hangar (Exit Code Hangar from its icon near the clock, then open it again)"
            ));
            // An AI app is named only when its Code Hangar server is running,
            // and only in the edition that ships that server.
            let names_the_connector = connector_running && cfg!(feature = "agent_automation");
            assert_eq!(waiting.detail.contains("AI app"), names_the_connector);
            #[cfg(feature = "agent_automation")]
            {
                assert_eq!(
                    waiting.detail.contains("code-hangar-mcp"),
                    names_the_connector
                );
            }
            if !names_the_connector {
                assert!(waiting
                    .detail
                    .starts_with("Code Hangar's data file was still in use"));
            }
            // The way out when the file stays in use.
            assert!(waiting
                .detail
                .contains("cancel the start over in Settings › Project folders"));
            if cfg!(feature = "mutation") {
                // Editing waits too: previous versions are part of what Keep
                // Recovery copies.
                assert!(waiting.detail.contains(
                    "backing up, moving, restoring, deleting and editing files is paused"
                ));
            }
        }
        #[cfg(all(windows, feature = "agent_automation"))]
        {
            assert!(is_connector_exe_name("code-hangar-mcp.exe"));
            assert!(is_connector_exe_name("CODE-HANGAR-MCP.EXE"));
            assert!(!is_connector_exe_name("code-hangar-desktop.exe"));
            assert!(!is_connector_exe_name("code-hangar-mcp.exe.bak"));
        }
        // The real process snapshot runs (its answer depends on the machine);
        // editions without the connector never report one.
        let running = connector_process_running();
        if !cfg!(all(windows, feature = "agent_automation")) {
            assert!(!running);
        }

        let skipped = startup_notice(
            &PendingResetOutcome::SkippedCarryMissing,
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(skipped.code, "start_over_not_done");
        assert!(skipped.detail.contains("erased nothing"));

        // A copy that failed its check before the wipe erases nothing either.
        let unusable = startup_notice(
            &PendingResetOutcome::SkippedCarryUnusable,
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(unusable.code, "start_over_not_done");
        assert_eq!(unusable.tone, "attention");
        assert!(unusable.detail.contains("erased nothing"));
        assert!(unusable.detail.contains("Recovery are as they were"));

        // Never a full-erase claim while some of it is still on disk.
        let partly = startup_notice(
            &PendingResetOutcome::ErasedLeavingFolders {
                still_on_disk: vec![
                    EDIT_SNAPSHOTS_FOLDER.to_string(),
                    APP_REMOVAL_BACKUPS_FOLDER.to_string(),
                ],
                not_retried: Vec::new(),
            },
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert!(!partly.detail.contains("won't try again"));
        assert_eq!(partly.code, "start_over_done");
        assert_eq!(partly.tone, "attention");
        assert!(partly.detail.contains(
            "Some previous versions of edited files and backups of AI app project lists are still on disk"
        ));
        assert!(partly
            .detail
            .contains("erases them the next time it starts"));
        assert!(!partly.detail.contains(
            "previous versions of edited files and backups of AI app project lists were erased"
        ));
        assert!(partly
            .technical
            .unwrap()
            .contains("edit-snapshots, app-removal-backups"));

        // A folder no list names is never erased by a later launch: the
        // notice says so and names the folder instead of promising it.
        let data_dir = PathBuf::from(r"C:\data");
        let left = startup_notice(
            &PendingResetOutcome::ErasedLeavingFolders {
                still_on_disk: vec![EDIT_SNAPSHOTS_FOLDER.to_string()],
                not_retried: vec![data_dir.join(APP_REMOVAL_BACKUPS_FOLDER)],
            },
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(left.code, "start_over_done");
        assert_eq!(left.tone, "attention");
        assert!(left.detail.contains(
            "Some previous versions of edited files are still on disk because another program has them open, and Code Hangar erases them the next time it starts."
        ));
        assert!(left.detail.contains(
            "Code Hangar couldn't erase some backups of AI app project lists and won't try again."
        ));
        let full_path = data_dir
            .join(APP_REMOVAL_BACKUPS_FOLDER)
            .display()
            .to_string();
        assert!(left.detail.contains(&format!(
            "delete this folder in File Explorer: {full_path}."
        )));
        assert!(left.technical.unwrap().contains(&full_path));
        let only_left = startup_notice(
            &PendingResetOutcome::ErasedLeavingFolders {
                still_on_disk: Vec::new(),
                not_retried: vec![data_dir.join(EDIT_SNAPSHOTS_FOLDER)],
            },
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert!(!only_left.detail.contains("next time it starts"));
        assert!(!only_left.detail.contains("were erased, including previous"));

        // Wiped, but the wipe couldn't be recorded: never "hasn't happened".
        let unarmed = startup_notice(
            &PendingResetOutcome::WipedRecoveryNotBackYet,
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(unarmed.code, "start_over_recovery_not_restored");
        assert_eq!(unarmed.tone, "attention");
        assert!(unarmed.detail.starts_with(
            "Code Hangar started over but couldn't durably mark the saved Recovery copy as ready."
        ));
        assert!(unarmed.detail.contains("manual recovery"));
        assert!(unarmed.detail.contains("won't erase a later project list"));
        assert!(!unarmed.detail.contains("Restart Code Hangar to finish"));
        assert!(!unarmed.detail.contains("hasn't happened"));
        assert!(!unarmed.detail.contains("cancel the start over"));

        // The copy of Recovery can't be read: the notice names the copy, not
        // the data file.
        let unreadable = startup_notice(
            &PendingResetOutcome::CopyNotReadableYet,
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(unreadable.code, "start_over_waiting");
        assert_eq!(unreadable.tone, "attention");
        assert_eq!(unreadable.title, "Start over hasn't happened yet");
        assert!(unreadable.detail.starts_with(
            "Code Hangar couldn't read its saved copy of Recovery, so it erased nothing yet. Another program may have it open. Close it, then restart Code Hangar."
        ));
        assert!(!unreadable.detail.contains("data file open"));
        assert!(unreadable
            .detail
            .contains("cancel the start over in Settings › Project folders"));
        if cfg!(feature = "mutation") {
            assert!(unreadable
                .detail
                .contains("backing up, moving, restoring, deleting and editing files is paused"));
        }

        let retried = startup_notice(
            &PendingResetOutcome::NoReset,
            &CarryImportOutcome::Imported { rows: 1 },
        )
        .unwrap();
        assert_eq!(retried.code, "start_over_recovery_restored");

        assert!(startup_notice(
            &PendingResetOutcome::NoReset,
            &CarryImportOutcome::NothingPending
        )
        .is_none());
        assert!(startup_notice(
            &PendingResetOutcome::NoReset,
            &CarryImportOutcome::AlreadyImported
        )
        .is_none());
    }

    #[test]
    fn a_waiting_start_over_names_its_real_cause_in_the_technical_detail() {
        let cause = "file read error: Start over refused a file that changed after request validation: C:\\data\\codehangar.sqlite3-shm: exact file identity or contents changed while authority was held";
        let waiting = startup_notice_explained(
            &PendingResetOutcome::NotYetApplied,
            Some(cause),
            &CarryImportOutcome::NothingPending,
        )
        .unwrap();
        assert_eq!(waiting.title, "Start over hasn't happened yet");
        assert_eq!(waiting.technical.as_deref(), Some(cause));
        // No notice, no cause, and an existing detail is kept in front.
        assert!(startup_notice_explained(
            &PendingResetOutcome::NoReset,
            Some(cause),
            &CarryImportOutcome::NothingPending
        )
        .is_none());
        let failed = startup_notice_explained(
            &PendingResetOutcome::NoReset,
            Some("why"),
            &CarryImportOutcome::Failed {
                carry_path: PathBuf::from("carry"),
                error: "bad".into(),
            },
        )
        .unwrap();
        assert!(failed.technical.unwrap().ends_with(" why"));
    }

    #[cfg(feature = "mutation")]
    fn unique_dir(name: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        fixture_root().join(format!("{name}-{nonce}"))
    }

    /// A fixed, shallow place for these fixtures, independent of TEMP. A saved
    /// file's old copy is kept in `<data>\old-copies\vol-<ID>\<the file's own
    /// folders>`, so with both the data folder and the file under a deep TEMP
    /// (the QA campaign's is ~80 characters) the mirror passes MAX_PATH, which
    /// an unmanifested test binary cannot open (the shipped app is
    /// longPathAware). Windows: `<checkout drive>:\codehangar-tests\hangar-api`.
    #[cfg(all(feature = "mutation", windows))]
    fn fixture_root() -> PathBuf {
        let drive_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .last()
            .expect("the checkout has a drive root");
        let tests =
            hangar_test_fixtures::scratch::ensure_plain_child(drive_root, "codehangar-tests")
                .unwrap();
        hangar_test_fixtures::scratch::ensure_plain_child(&tests, "hangar-api").unwrap()
    }

    #[cfg(all(feature = "mutation", not(windows)))]
    fn fixture_root() -> PathBuf {
        std::env::temp_dir()
    }

    /// The fixtures' old-copy mirror stays inside MAX_PATH however deep TEMP is.
    #[cfg(feature = "mutation")]
    #[test]
    fn start_over_fixtures_do_not_depend_on_temp_depth() {
        let root = unique_dir("codehangar-start-over-keep-versions");
        let data_dir = root.join("data");
        let mirror = data_dir
            .join(crate::inplace_write::OLD_COPIES_FOLDER)
            .join("vol-00000000")
            .join(root.strip_prefix(root.ancestors().last().unwrap()).unwrap())
            .join("viewer-note.old.md");
        assert!(
            mirror.as_os_str().len() < 260,
            "{} characters: {}",
            mirror.as_os_str().len(),
            mirror.display()
        );
    }

    /// (a) A waiting start over is applied under the catalog's open lock:
    /// while another opener holds it, the list isn't wiped; once released,
    /// the start over is applied and the list opens.
    #[test]
    fn a_waiting_start_over_is_applied_under_the_open_lock() {
        let root = tempfile::tempdir().unwrap();
        let db_path = root.path().join("codehangar.sqlite3");
        let db = hangar_db::Db::open(&db_path).unwrap();
        db.start_over(StartOverMode::EraseRecovery, &[]).unwrap();
        drop(db);
        let sentinel = hangar_db::reset_sentinel_path(&db_path);
        assert!(
            sentinel.exists(),
            "the authenticated start over request waits"
        );

        let held =
            hangar_db::lock_catalog_for_open(&db_path, hangar_db::OpenLockWait::Short, &mut || {})
                .unwrap();
        let state = AppState::open(&db_path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(
            sentinel.exists(),
            "no start over while another opener holds the lock"
        );
        assert!(
            db_path.exists(),
            "the list isn't wiped under another opener"
        );
        assert_eq!(crate::startup_status(&state).state, "starting");
        drop(held);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let status = crate::startup_status(&state);
            if status.state == "ready" {
                break;
            }
            assert_ne!(status.state, "failed", "{}", status.message);
            assert!(std::time::Instant::now() < deadline, "startup timed out");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!sentinel.exists(), "the start over was applied");
        drop(state);
    }

    #[cfg(feature = "mutation")]
    fn open_ready(db_path: &std::path::Path) -> AppState {
        let state = AppState::open(db_path).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let status = crate::startup_status(&state);
            if status.state == "ready" {
                return state;
            }
            assert_ne!(status.state, "failed", "{}", status.message);
            assert!(std::time::Instant::now() < deadline, "startup timed out");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// The same shape a real scan leaves for one project with one file, so a
    /// cleanup check, backup and move run exactly as in the app.
    #[cfg(feature = "mutation")]
    fn add_movable_project(
        state: &AppState,
        project_dir: &std::path::Path,
        source: &std::path::Path,
    ) {
        use rusqlite::params;
        let now = "2026-01-01T00:00:00Z";
        let identity = hangar_fs::inspect_path_identity(source);
        let (stamp, _) = hangar_mutation::inspect_local_mutation_file(source).unwrap();
        let mtime = stamp.modified_unix_seconds.unwrap();
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, attributes, first_seen_at, last_seen_at, present)
                     VALUES(90000, 'project', ?1, 'start-over-fixture', '{\"source\":\"scan\"}', ?2, ?2, 1)",
                    params![project_dir.to_string_lossy().as_ref(), now],
                )?;
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count,
                                      size_apparent, size_allocated, mtime, first_seen_at, last_seen_at, present)
                     VALUES(90001, 'file', ?1, 'artifact.txt', ?2, ?3, 1, ?4, ?4, ?5, ?6, ?6, 1)",
                    params![
                        source.to_string_lossy().as_ref(),
                        identity.volume_id.as_deref(),
                        identity.inode_key.as_deref(),
                        identity.size_apparent.unwrap_or(0) as i64,
                        mtime.to_string(),
                        now
                    ],
                )?;
                conn.execute(
                    "INSERT INTO nav_item(id, project_id, node_id, path, display_path, display_name,
                                          item_kind, priority, sort_key, fully_scanned)
                     VALUES(90001, 90000, 90001, 'artifact.txt', 'artifact.txt', 'artifact.txt',
                            'file', 0, 'artifact.txt', 1)",
                    [],
                )?;
                for family in ["markdown", "workflow"] {
                    conn.execute(
                        "INSERT INTO relationship_index_state(project_id, family, schema_version, state, built_at, error)
                         VALUES(90000, ?1, 2, 'ready', ?2, NULL)",
                        params![family, now],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    #[cfg(feature = "mutation")]
    fn token(state: &AppState) -> String {
        crate::mutation_token_issue(state, "enter_mutation_mode".to_string())
            .unwrap()
            .token
    }

    /// Back up and move one real file, the way Review & clean does.
    #[cfg(feature = "mutation")]
    fn move_one_file(state: &AppState, root: &std::path::Path) -> (PathBuf, PathBuf) {
        let project_dir = root.join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let source = project_dir.join("artifact.txt");
        std::fs::write(&source, "kept across start over").unwrap();
        add_movable_project(state, &project_dir, &source);
        let plan =
            crate::operation_plan_build(state, 90_000, "Start over fixture".to_string(), None)
                .unwrap();
        let backup = crate::mutation_backup_start(
            state,
            plan.clone(),
            root.join("backup").to_string_lossy().to_string(),
            "standard".to_string(),
            Some(true),
            false,
            token(state),
        )
        .unwrap();
        let moved = crate::mutation_move_start(
            state,
            plan,
            root.join("recovery-folder").to_string_lossy().to_string(),
            backup.backup_id,
            false,
            token(state),
        )
        .unwrap();
        assert_eq!(moved.moved, 1);
        assert!(!source.exists());
        (project_dir, source)
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn keep_recovery_start_over_lists_and_restores_moved_files_after_the_restart() {
        let root = unique_dir("codehangar-start-over-keep");
        let db_path = root.join("data").join("codehangar.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let state = open_ready(&db_path);
        let (project_dir, source) = move_one_file(&state, &root);
        let before = crate::mutation_activity_log(&state, Some(20)).unwrap();
        let held = before
            .stored_entries
            .iter()
            .find(|entry| entry.status == "quarantined")
            .expect("the moved file is in the recovery folder")
            .clone();

        assert_eq!(reset_all_projects(&state, true).unwrap(), 1);
        // Until the restart, nothing may change what Recovery kept.
        assert_eq!(
            crate::mutation_restore_start(&state, held.id, token(&state)).unwrap_err(),
            WAITING_FOR_RESTART
        );
        assert_eq!(
            crate::recovery_resolve(&state, "rollback".to_string()).unwrap_err(),
            WAITING_FOR_RESTART
        );
        drop(state);

        let state = open_ready(&db_path);
        let notice = crate::startup_status(&state)
            .notice
            .expect("a start over notice");
        assert_eq!(notice.code, "start_over_recovery_kept", "{notice:?}");
        // Code Hangar's list is fresh: the project is gone from it.
        assert!(crate::projects_list(&state)
            .unwrap()
            .iter()
            .all(|project| project.path != project_dir.to_string_lossy()));
        // Recovery still lists the file, its backup and the past actions.
        let after = crate::mutation_activity_log(&state, Some(20)).unwrap();
        let listed = after
            .stored_entries
            .iter()
            .find(|entry| entry.id == held.id)
            .expect("the moved file is still listed in Recovery");
        assert_eq!(listed.status, "quarantined");
        assert_eq!(listed.original_path, held.original_path);
        assert_eq!(after.backups.len(), before.backups.len());
        assert_eq!(after.operations.len(), before.operations.len());
        assert!(
            after
                .operations
                .iter()
                .all(|operation| operation.target_node_id.is_none()),
            "old catalog ids must not point at whatever a new scan puts there"
        );
        assert!(!crate::recovery_pending(&state).unwrap().pending);

        // And it can be put back: the file returns and the project folder is
        // listed again.
        let restored = crate::mutation_restore_start(&state, held.id, token(&state)).unwrap();
        assert_eq!(restored.outcome, "restored");
        assert!(source.exists());
        assert!(restored.reregistered_path.is_some());
        drop(state);

        // Starting again changes nothing and shows no second notice.
        let state = open_ready(&db_path);
        assert!(crate::startup_status(&state).notice.is_none());
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn file_actions_and_edits_wait_while_kept_recovery_is_not_back() {
        let root = unique_dir("codehangar-start-over-not-back");
        let db_path = root.join("data").join("codehangar.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let state = open_ready(&db_path);
        let (_project_dir, source) = move_one_file(&state, &root);
        let held = crate::mutation_activity_log(&state, Some(20))
            .unwrap()
            .stored_entries
            .into_iter()
            .find(|entry| entry.status == "quarantined")
            .unwrap();
        let plan =
            crate::operation_plan_build(&state, 90_000, "Start over fixture".to_string(), None)
                .unwrap();
        assert_eq!(reset_all_projects(&state, true).unwrap(), 1);
        drop(state);

        // The first launch wipes, then can't read the copy, so Recovery
        // isn't back. (A copy damaged before the wipe erases nothing.)
        let carry = hangar_db::recovery_carry_path(&db_path);
        let good = std::fs::read(&carry).unwrap();
        assert_eq!(
            apply_pending_start_over(&db_path),
            PendingResetOutcome::WipedKeepingRecovery
        );
        std::fs::write(&carry, b"unreadable for now").unwrap();
        let state = open_ready(&db_path);
        let notice = crate::startup_status(&state).notice.unwrap();
        assert_eq!(notice.code, "start_over_recovery_not_restored");
        assert!(hangar_db::recovery_carry_pending(&db_path));

        // Nothing may record into the fresh journal meanwhile: its ids start
        // again at 1 and would clash with the saved records forever.
        assert_eq!(
            crate::mutation_backup_start(
                &state,
                plan.clone(),
                root.join("backup-2").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                token(&state),
            )
            .unwrap_err(),
            RECOVERY_NOT_BACK
        );
        assert_eq!(
            crate::mutation_move_start(
                &state,
                plan,
                root.join("recovery-folder-2").to_string_lossy().to_string(),
                1,
                false,
                token(&state),
            )
            .unwrap_err(),
            RECOVERY_NOT_BACK
        );
        assert_eq!(
            crate::mutation_restore_start(&state, held.id, token(&state)).unwrap_err(),
            RECOVERY_NOT_BACK
        );
        assert_eq!(
            crate::recovery_resolve(&state, "rollback".to_string()).unwrap_err(),
            RECOVERY_NOT_BACK
        );
        assert_eq!(
            crate::write_file_content(&state, 1, "changed").unwrap_err(),
            RECOVERY_NOT_BACK_FOR_EDIT
        );
        assert_eq!(
            crate::edit_snapshot::restore_snapshot(&state, 1).unwrap_err(),
            RECOVERY_NOT_BACK_FOR_EDIT
        );
        // Keeping again retries the import first; it still fails, so the
        // person is told the one way to start over now.
        let refused = reset_all_projects(&state, true).unwrap_err();
        assert!(refused.contains("Erase Recovery too"), "{refused}");
        assert!(!hangar_db::start_over_pending(&db_path));
        drop(state);

        // A later launch reads the copy and Recovery comes back whole.
        std::fs::write(&carry, &good).unwrap();
        let state = open_ready(&db_path);
        let notice = crate::startup_status(&state).notice.unwrap();
        assert_eq!(notice.code, "start_over_recovery_restored", "{notice:?}");
        assert!(!hangar_db::recovery_carry_pending(&db_path));
        let listed = crate::mutation_activity_log(&state, Some(20))
            .unwrap()
            .stored_entries
            .into_iter()
            .find(|entry| entry.id == held.id)
            .expect("the moved file is listed again");
        assert_eq!(listed.status, "quarantined");
        let restored = crate::mutation_restore_start(&state, held.id, token(&state)).unwrap();
        assert_eq!(restored.outcome, "restored");
        assert!(source.exists());
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// "Erase Recovery too" never drops the record of a Recycle Bin safety
    /// name that is still on disk; Keep Recovery carries it (journal rule).
    #[cfg(feature = "mutation")]
    #[test]
    fn erase_recovery_refused_while_recycle_safety_names_are_outstanding() {
        let state = crate::AppState::memory().unwrap();
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| hangar_db::DbError::FileRead(err.to_string()))?;
                conn.execute_batch(
                    "INSERT INTO operation(id, kind, status, plan_json, created_at)
                     VALUES(1, 'recycle', 'executing', '{}', '2026-01-01T00:00:00Z');
                     INSERT INTO recycle_safety_link(operation_id, item_seq, original_path, net_path,
                                                     volume_serial, file_id, status, created_at, updated_at)
                     VALUES(1, 0, 'C:/p/a.txt', 'C:/s/a.txt', 'v', 'f', 'created',
                            '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(
            reset_all_projects(&state, false).unwrap_err(),
            RECYCLE_SAFETY_OUTSTANDING
        );
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute("UPDATE recycle_safety_link SET status = 'removed'", [])?;
                Ok(())
            })
            .unwrap();
        assert!(recycle_safety_names_outstanding(&state.db().unwrap()).is_ok_and(|live| !live));
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn erase_recovery_start_over_forgets_moved_files_but_never_touches_them() {
        let root = unique_dir("codehangar-start-over-erase");
        let db_path = root.join("data").join("codehangar.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let state = open_ready(&db_path);
        let (_project_dir, source) = move_one_file(&state, &root);
        let held = crate::mutation_activity_log(&state, Some(20))
            .unwrap()
            .stored_entries
            .into_iter()
            .find(|entry| entry.status == "quarantined")
            .unwrap();

        reset_all_projects(&state, false).unwrap();
        drop(state);

        let state = open_ready(&db_path);
        let notice = crate::startup_status(&state)
            .notice
            .expect("a start over notice");
        assert_eq!(notice.code, "start_over_done");
        let after = crate::mutation_activity_log(&state, Some(20)).unwrap();
        assert!(after.stored_entries.is_empty());
        assert!(after.backups.is_empty());
        assert!(after.operations.is_empty());
        // The moved file itself is still in the recovery folder on disk.
        assert!(!source.exists());
        assert!(std::path::Path::new(&held.stored_path).exists());
        assert!(!hangar_db::recovery_carry_path(&db_path).exists());
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// One project with one text file that was edited once in Code Hangar, so
    /// it has a previous version, plus a backup of an AI app's project list.
    #[cfg(feature = "mutation")]
    fn edited_file_and_app_list_backup(
        state: &AppState,
        root: &std::path::Path,
        data_dir: &std::path::Path,
    ) -> (PathBuf, PathBuf, i64) {
        let project_dir = root.join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let source = project_dir.join("notes.md");
        std::fs::write(&source, "first version\n").unwrap();
        add_movable_project(state, &project_dir, &source);
        crate::write_file_content(state, 90_001, "second version\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&source).unwrap(),
            "second version\n"
        );
        let versions = crate::edit_snapshots_for_node(state, 90_001, 20).unwrap();
        assert_eq!(versions.len(), 1);
        let app_lists = data_dir.join(APP_REMOVAL_BACKUPS_FOLDER);
        std::fs::create_dir_all(app_lists.join("antigravity")).unwrap();
        std::fs::write(app_lists.join("removals.json"), "[]").unwrap();
        std::fs::write(app_lists.join("antigravity").join("storage.json"), "{}").unwrap();
        (project_dir, source, versions[0].id)
    }

    #[cfg(feature = "mutation")]
    fn unlinked_versions(state: &AppState) -> i64 {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM edit_snapshot WHERE node_id = ?1",
                    [hangar_mutation::START_OVER_UNLINKED_ID],
                    |row| row.get(0),
                )?)
            })
            .unwrap()
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn keep_recovery_keeps_previous_versions_usable_and_app_list_backups() {
        let root = unique_dir("codehangar-start-over-keep-versions");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (project_dir, source, version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);
        let viewer_file = root.join("viewer-note.md");
        std::fs::write(&viewer_file, "viewer before\n").unwrap();
        crate::standalone_save(
            &state,
            viewer_file.to_string_lossy().into_owned(),
            "viewer after\n".to_string(),
            blake3::hash(b"viewer before\n").to_hex().to_string(),
            blake3::hash(b"viewer after\n").to_hex().to_string(),
            None,
        )
        .unwrap();
        assert_eq!(reset_all_projects(&state, true).unwrap(), 1);
        drop(state);

        let state = open_ready(&db_path);
        let notice = crate::startup_status(&state).notice.unwrap();
        assert_eq!(notice.code, "start_over_recovery_kept", "{notice:?}");
        // The saved copies and the AI app list backups are still there.
        assert!(data_dir.join(EDIT_SNAPSHOTS_FOLDER).is_dir());
        // A Viewer save keeps the text from before as an old copy
        // (`viewer-note.old.md`) in Code Hangar's old copies folder: never
        // erased by Start over.
        let copies =
            crate::standalone_old_copies(&state, viewer_file.to_string_lossy().into_owned())
                .unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].name, "viewer-note.old.md");
        assert_eq!(
            std::fs::read_to_string(&copies[0].path).unwrap(),
            "viewer before\n"
        );
        let app_lists = data_dir.join(APP_REMOVAL_BACKUPS_FOLDER);
        assert_eq!(
            std::fs::read_to_string(app_lists.join("removals.json")).unwrap(),
            "[]"
        );
        assert!(app_lists.join("antigravity").join("storage.json").exists());
        // The version is kept but not linked to any file yet, and the
        // placeholder id never lists it.
        assert_eq!(unlinked_versions(&state), 1);
        assert!(crate::edit_snapshots_for_node(
            &state,
            hangar_mutation::START_OVER_UNLINKED_ID,
            20
        )
        .unwrap()
        .is_empty());

        // Add the project again: its file shows the same previous version.
        add_movable_project(&state, &project_dir, &source);
        let versions = crate::edit_snapshots_for_node(&state, 90_001, 20).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].id, version_id);
        assert_eq!(unlinked_versions(&state), 0);
        // And it still works: restoring brings the first version back.
        crate::edit_snapshot_restore(&state, version_id).unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "first version\n");
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Remove from Code Hangar treats previous versions like Keep Recovery
    /// does: they wait for their file by path (Recovery lists them), keep
    /// their saved copy, and come back usable when the folder is added again.
    #[cfg(feature = "mutation")]
    #[test]
    fn removing_a_project_keeps_its_previous_versions_waiting_for_its_file() {
        let root = unique_dir("codehangar-remove-keeps-versions");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (project_dir, source, version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);

        crate::projects_remove_from_list(&state, 90_000, true).unwrap();
        assert_eq!(unlinked_versions(&state), 1);
        assert!(crate::edit_snapshots_for_node(&state, 90_001, 20)
            .unwrap()
            .is_empty());
        let waiting = crate::edit_snapshots_unlinked(&state).unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, version_id);
        assert_eq!(waiting[0].path, source.to_string_lossy());
        assert!(data_dir.join(EDIT_SNAPSHOTS_FOLDER).is_dir());

        // Add the project again: its file shows the same previous version,
        // and restoring it still works.
        add_movable_project(&state, &project_dir, &source);
        let versions = crate::edit_snapshots_for_node(&state, 90_001, 20).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].id, version_id);
        assert_eq!(unlinked_versions(&state), 0);
        assert!(crate::edit_snapshots_unlinked(&state).unwrap().is_empty());
        crate::edit_snapshot_restore(&state, version_id).unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "first version\n");
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Keep Recovery, then the project comes back with the edited file renamed:
    /// the kept version can't link, so Recovery lists it, and deleting it
    /// removes only its record and Code Hangar's own saved copy.
    #[cfg(feature = "mutation")]
    #[test]
    fn a_kept_version_whose_file_was_renamed_is_listed_and_can_be_deleted() {
        let root = unique_dir("codehangar-start-over-unlinked-version");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (project_dir, source, version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);
        reset_all_projects(&state, true).unwrap();
        drop(state);

        let state = open_ready(&db_path);
        // Before the project is back, the version waits for it.
        let listed = crate::edit_snapshots_unlinked(&state).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, version_id);
        assert_eq!(listed[0].reason, crate::UNLINKED_PROJECT_NOT_LISTED);
        assert_eq!(listed[0].path, source.to_string_lossy());
        assert_eq!(listed[0].bytes, "first version\n".len() as u64);

        // The file was renamed before the project came back.
        let renamed = project_dir.join("renamed.md");
        std::fs::rename(&source, &renamed).unwrap();
        add_movable_project(&state, &project_dir, &renamed);
        assert!(crate::edit_snapshots_for_node(&state, 90_001, 20)
            .unwrap()
            .is_empty());
        let listed = crate::edit_snapshots_unlinked(&state).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].reason, crate::UNLINKED_FILE_NOT_FOUND);
        let saved_copy: PathBuf = state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                Ok(conn.query_row(
                    "SELECT b.destination FROM edit_snapshot es
                     JOIN backup b ON b.id = es.backup_id WHERE es.id = ?1",
                    [version_id],
                    |row| row.get::<_, String>(0),
                )?)
            })
            .unwrap()
            .into();
        assert!(saved_copy.starts_with(data_dir.join(EDIT_SNAPSHOTS_FOLDER)));
        assert!(saved_copy.is_dir());

        // Not while another action runs, and not while a start over waits.
        let busy = state.inventory_mutation_gate.write().unwrap();
        let refused = crate::edit_snapshot_delete_unlinked(&state, version_id).unwrap_err();
        assert!(refused.starts_with("Didn't delete"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
        drop(busy);
        reset_all_projects(&state, true).unwrap();
        assert_eq!(
            crate::edit_snapshot_delete_unlinked(&state, version_id).unwrap_err(),
            WAITING_FOR_RESTART
        );
        assert!(cancel_start_over(&state).unwrap().cancelled);
        assert!(saved_copy.is_dir());
        assert_eq!(crate::edit_snapshots_unlinked(&state).unwrap().len(), 1);

        let deleted = crate::edit_snapshot_delete_unlinked(&state, version_id).unwrap();
        assert!(!deleted.saved_copy_was_missing);
        assert!(deleted.message.contains("notes.md"), "{}", deleted.message);
        assert!(!saved_copy.exists());
        assert!(data_dir.join(EDIT_SNAPSHOTS_FOLDER).is_dir());
        assert!(crate::edit_snapshots_unlinked(&state).unwrap().is_empty());
        // The project file is never touched.
        assert_eq!(
            std::fs::read_to_string(&renamed).unwrap(),
            "second version\n"
        );
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn erase_recovery_also_erases_previous_versions_and_app_list_backups() {
        let root = unique_dir("codehangar-start-over-erase-versions");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (project_dir, source, _version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);
        // A file edited in Viewer, whose save finished.
        let viewer_file = root.join("viewer-note.md");
        std::fs::write(&viewer_file, "viewer before\n").unwrap();
        crate::standalone_save(
            &state,
            viewer_file.to_string_lossy().into_owned(),
            "viewer after\n".to_string(),
            blake3::hash(b"viewer before\n").to_hex().to_string(),
            blake3::hash(b"viewer after\n").to_hex().to_string(),
            None,
        )
        .unwrap();
        assert!(data_dir.join(VIEWER_VERSIONS_FOLDER).is_dir());
        // A Viewer draft still waiting, of another file outside projects.
        let drafted = root.join("viewer-draft.md");
        std::fs::write(&drafted, "on disk\n").unwrap();
        crate::standalone_draft_save(
            &state,
            drafted.to_string_lossy().into_owned(),
            blake3::hash(b"on disk\n").to_hex().to_string(),
            "typed, not saved yet\n".to_string(),
        )
        .unwrap();
        reset_all_projects(&state, false).unwrap();
        drop(state);

        let state = open_ready(&db_path);
        let notice = crate::startup_status(&state).notice.unwrap();
        assert_eq!(notice.code, "start_over_done", "{notice:?}");
        assert!(!data_dir.join(EDIT_SNAPSHOTS_FOLDER).exists());
        assert!(!data_dir.join(APP_REMOVAL_BACKUPS_FOLDER).exists());
        assert!(!data_dir.join(VIEWER_VERSIONS_FOLDER).exists());
        // The Viewer file itself is never touched.
        assert_eq!(
            std::fs::read_to_string(&viewer_file).unwrap(),
            "viewer after\n"
        );
        // Erase Recovery too erases drafts of project files only: the Viewer
        // draft and the Viewer file's old copy are kept.
        let draft = crate::standalone_draft_read(&state, drafted.to_string_lossy().into_owned())
            .unwrap()
            .expect("the Viewer draft is kept");
        assert_eq!(draft.text, "typed, not saved yet\n");
        let copies =
            crate::standalone_old_copies(&state, viewer_file.to_string_lossy().into_owned())
                .unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&copies[0].path).unwrap(),
            "viewer before\n"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&data_dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".erased-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        // Project files are never touched.
        assert_eq!(
            std::fs::read_to_string(&source).unwrap(),
            "second version\n"
        );
        add_movable_project(&state, &project_dir, &source);
        assert!(crate::edit_snapshots_for_node(&state, 90_001, 20)
            .unwrap()
            .is_empty());
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn cancel_start_over_withdraws_the_request_and_file_actions_work_again() {
        let root = unique_dir("codehangar-start-over-cancel");
        let db_path = root.join("data").join("codehangar.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let state = open_ready(&db_path);
        let (project_dir, source) = move_one_file(&state, &root);
        let held = crate::mutation_activity_log(&state, Some(20))
            .unwrap()
            .stored_entries
            .into_iter()
            .find(|entry| entry.status == "quarantined")
            .unwrap();

        assert_eq!(
            start_over_status(&state),
            StartOverStatus {
                waiting: false,
                keep_recovery: None
            }
        );
        assert!(!cancel_start_over(&state).unwrap().cancelled);

        reset_all_projects(&state, true).unwrap();
        assert_eq!(
            start_over_status(&state),
            StartOverStatus {
                waiting: true,
                keep_recovery: Some(true)
            }
        );
        let waiting = ensure_no_start_over_waiting(&state).unwrap_err();
        assert!(waiting.contains("cancel the start over"), "{waiting}");
        assert!(hangar_db::recovery_carry_path(&db_path).exists());

        assert_eq!(
            cancel_start_over(&state).unwrap(),
            StartOverCancelResult {
                cancelled: true,
                kept_recovery: true,
                recovery_copy_removed: true
            }
        );
        assert!(!start_over_status(&state).waiting);
        assert!(!hangar_db::recovery_carry_path(&db_path).exists());
        assert!(ensure_no_start_over_waiting(&state).is_ok());
        // File actions work again: the moved file can be put back now.
        let restored = crate::mutation_restore_start(&state, held.id, token(&state)).unwrap();
        assert_eq!(restored.outcome, "restored");
        assert!(source.exists());
        drop(state);

        // The next launch erases nothing and says nothing.
        let state = open_ready(&db_path);
        assert!(crate::startup_status(&state).notice.is_none());
        assert!(crate::projects_list(&state)
            .unwrap()
            .iter()
            .any(|project| project.path == project_dir.to_string_lossy()));
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn editing_waits_while_a_start_over_waits_and_works_again_after_cancel() {
        let root = unique_dir("codehangar-start-over-edit-waits");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (_project_dir, source, version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);

        for keep_recovery in [true, false] {
            reset_all_projects(&state, keep_recovery).unwrap();
            // A version saved now would miss the copy Keep Recovery made.
            assert_eq!(
                crate::write_file_content(&state, 90_001, "while waiting\n").unwrap_err(),
                WAITING_FOR_RESTART
            );
            assert_eq!(
                crate::edit_snapshot::restore_snapshot(&state, version_id).unwrap_err(),
                WAITING_FOR_RESTART
            );
            assert_eq!(
                std::fs::read_to_string(&source).unwrap(),
                "second version\n"
            );
            assert_eq!(
                crate::edit_snapshots_for_node(&state, 90_001, 20)
                    .unwrap()
                    .len(),
                1
            );
            assert!(cancel_start_over(&state).unwrap().cancelled);
        }

        // With the request withdrawn, both work again.
        crate::write_file_content(&state, 90_001, "third version\n").unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "third version\n");
        crate::edit_snapshot::restore_snapshot(&state, version_id).unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "first version\n");
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// One start over at a time: a second one is refused with the way out,
    /// and the waiting request and its copy of Recovery stay as they were.
    #[cfg(feature = "mutation")]
    #[test]
    fn a_second_start_over_is_refused_while_one_waits() {
        let root = unique_dir("codehangar-start-over-twice");
        let db_path = root.join("data").join("codehangar.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let state = open_ready(&db_path);
        move_one_file(&state, &root);
        reset_all_projects(&state, true).unwrap();
        let request = std::fs::read(hangar_db::reset_sentinel_path(&db_path)).unwrap();
        let copy = std::fs::read(hangar_db::recovery_carry_path(&db_path)).unwrap();
        for keep_recovery in [true, false] {
            let refused = reset_all_projects(&state, keep_recovery).unwrap_err();
            assert_eq!(refused, hangar_db::START_OVER_ALREADY_WAITING);
            assert!(refused.contains("Nothing changed"), "{refused}");
            assert!(refused.contains("Cancel start over"), "{refused}");
            assert_eq!(
                std::fs::read(hangar_db::reset_sentinel_path(&db_path)).unwrap(),
                request
            );
            assert_eq!(
                std::fs::read(hangar_db::recovery_carry_path(&db_path)).unwrap(),
                copy
            );
        }
        // The waiting request still belongs to the open data file.
        assert!(cancel_start_over(&state).unwrap().cancelled);
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Settings › previous versions of project files: counted per project,
    /// and deleted only when no save runs and no start over waits. The
    /// project file is never touched, and the clean-up is recorded.
    #[cfg(feature = "mutation")]
    #[test]
    fn previous_versions_clean_up_waits_for_saves_and_start_over_and_keeps_the_file() {
        let root = unique_dir("codehangar-project-versions-clean-up");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (_project_dir, source, _version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);
        crate::write_file_content(&state, 90_001, "third version\n").unwrap();
        let summary = crate::project_versions_summary(&state).unwrap();
        assert_eq!(summary.versions, 2);
        assert_eq!(summary.files, 1);
        assert!(summary.bytes > 0);
        assert_eq!(summary.projects.len(), 1);
        assert_eq!(summary.projects[0].project_id, 90_000);

        // Nothing chosen: refused.
        assert!(crate::project_versions_delete(&state, None, None)
            .unwrap_err()
            .contains("Nothing changed"));
        // A save in flight holds the lock: refused, nothing deleted.
        let saving = state.start_over_gate.read().unwrap();
        let refused = crate::project_versions_delete(&state, Some(90_000), None).unwrap_err();
        assert!(refused.contains("being saved"), "{refused}");
        drop(saving);
        // A waiting start over: refused.
        reset_all_projects(&state, true).unwrap();
        assert_eq!(
            crate::project_versions_delete(&state, Some(90_000), None).unwrap_err(),
            WAITING_FOR_RESTART
        );
        assert!(cancel_start_over(&state).unwrap().cancelled);
        assert_eq!(crate::project_versions_summary(&state).unwrap().versions, 2);

        // Versions saved moments ago aren't older than a day.
        let none = crate::project_versions_delete(&state, None, Some(1)).unwrap();
        assert_eq!(none.removed, 0);
        let done = crate::project_versions_delete(&state, Some(90_000), None).unwrap();
        assert_eq!(done.removed, 2, "{}", done.message);
        assert_eq!(done.kept, 0);
        assert_eq!(crate::project_versions_summary(&state).unwrap().versions, 0);
        assert!(crate::edit_snapshots_for_node(&state, 90_001, 20)
            .unwrap()
            .is_empty());
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "third version\n");
        let snapshots = data_dir.join(EDIT_SNAPSHOTS_FOLDER);
        assert_eq!(std::fs::read_dir(&snapshots).unwrap().count(), 0);
        let audited: i64 = state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM edit_snapshot_cleanup WHERE status = 'done' AND removed_versions = 2",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(audited, 1);
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Saving an edit holds Start over's own lock, and checks for a waiting
    /// start over under it. An edit that had to wait while a start over saved
    /// its request is refused, and records nothing in the data file the
    /// restart deletes.
    #[cfg(feature = "mutation")]
    #[test]
    fn an_edit_that_waits_for_a_start_over_is_refused_once_the_request_is_saved() {
        let root = unique_dir("codehangar-start-over-edit-race");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (_project_dir, source, version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);

        // While an edit is saving, Start over waits for it.
        let saving = state.start_over_gate.read().unwrap();
        assert_eq!(
            reset_all_projects(&state, true).unwrap_err(),
            ACTION_RUNNING
        );
        drop(saving);

        // Start over holds the lock while it saves its request; an edit that
        // arrives meanwhile waits, then is refused.
        let gate = state.start_over_gate.write().unwrap();
        std::thread::scope(|scope| {
            let edit = scope.spawn(|| crate::write_file_content(&state, 90_001, "raced\n"));
            let restore =
                scope.spawn(|| crate::edit_snapshot::restore_snapshot(&state, version_id));
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(!edit.is_finished(), "the edit waits for the lock");
            assert!(!restore.is_finished(), "the restore waits for the lock");
            let db = state.db().unwrap();
            let tables = recovery_tables(&db).unwrap();
            db.start_over(StartOverMode::KeepRecovery, &tables).unwrap();
            drop(gate);
            assert_eq!(edit.join().unwrap().unwrap_err(), WAITING_FOR_RESTART);
            assert_eq!(restore.join().unwrap().unwrap_err(), WAITING_FOR_RESTART);
        });
        assert_eq!(
            std::fs::read_to_string(&source).unwrap(),
            "second version\n"
        );
        assert_eq!(
            crate::edit_snapshots_for_node(&state, 90_001, 20)
                .unwrap()
                .len(),
            1
        );
        assert!(cancel_start_over(&state).unwrap().cancelled);
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A cleanup check, a backup, a move, a restore or a delete holds the
    /// file-action lock for as long as it runs. Saving an edit and restoring a
    /// previous version never wait for it: they wait only for Start over.
    #[cfg(feature = "mutation")]
    #[test]
    fn an_edit_saves_at_once_while_a_file_action_runs() {
        let root = unique_dir("codehangar-edit-during-file-action");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let (_project_dir, source, version_id) =
            edited_file_and_app_list_backup(&state, &root, &data_dir);

        let file_action = state.inventory_mutation_gate.write().unwrap();
        std::thread::scope(|scope| {
            let edit = scope.spawn(|| crate::write_file_content(&state, 90_001, "third version\n"));
            let started = std::time::Instant::now();
            while !edit.is_finished() {
                assert!(
                    started.elapsed() < std::time::Duration::from_secs(20),
                    "the edit must not wait for the file action"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(edit.join().unwrap().unwrap(), "second version\n");
        });
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "third version\n");
        let restored = crate::edit_snapshot::restore_snapshot(&state, version_id);
        assert!(restored.is_ok(), "{restored:?}");
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "first version\n");
        // Start over still refuses while the file action runs.
        assert_eq!(
            reset_all_projects(&state, true).unwrap_err(),
            ACTION_RUNNING
        );
        drop(file_action);
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Every refusal from saving an edit reaches the person as the sentence it
    /// is, never behind "file read error: ".
    #[cfg(feature = "mutation")]
    #[test]
    fn an_edit_refusal_reads_as_a_sentence() {
        let root = unique_dir("codehangar-edit-refusal");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        edited_file_and_app_list_backup(&state, &root, &data_dir);
        let refused = crate::write_file_content(&state, 90_001, "second version\n").unwrap_err();
        assert!(refused.starts_with("Not saved:"), "{refused}");
        assert!(!refused.contains("file read error"), "{refused}");
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_in_memory_state_never_has_a_start_over_waiting() {
        let state = AppState::memory().unwrap();
        assert!(!start_over_status(&state).waiting);
        assert!(!cancel_start_over(&state).unwrap().cancelled);
    }

    #[test]
    fn cancel_waits_for_a_running_action_and_changes_nothing() {
        let state = AppState::memory().unwrap();
        let guard = state.inventory_mutation_gate.write().unwrap();
        assert_eq!(cancel_start_over(&state).unwrap_err(), CANCEL_BUSY);
        drop(guard);
    }

    #[test]
    fn erase_recovery_too_names_only_code_hangar_folders() {
        for name in ERASED_WITH_RECOVERY {
            assert!(!name.is_empty());
            assert!(name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        }
        assert_eq!(
            ERASED_WITH_RECOVERY,
            ["edit-snapshots", "app-removal-backups", "viewer-versions"]
        );
    }

    #[test]
    fn erase_recovery_too_also_erases_viewer_versions_and_keep_leaves_them() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("codehangar.sqlite3");
        let versions = temp.path().join(VIEWER_VERSIONS_FOLDER);
        std::fs::create_dir_all(versions.join("0123456789abcdef0123456789abcdef")).unwrap();
        std::fs::write(
            versions
                .join("0123456789abcdef0123456789abcdef")
                .join("manifest.json"),
            "{}",
        )
        .unwrap();
        assert_eq!(
            folders_in_words(&[VIEWER_VERSIONS_FOLDER.to_string()]),
            "previous versions of files edited in Viewer"
        );
        // Nothing is waiting: the folder stays.
        let _ = apply_pending_start_over(&db_path);
        assert!(versions.is_dir());
        assert!(ERASED_WITH_RECOVERY.contains(&VIEWER_VERSIONS_FOLDER));
    }

    #[test]
    fn an_unfinished_viewer_save_is_found_by_its_manifest_in_every_edition() {
        let temp = tempfile::tempdir().unwrap();
        assert!(!viewer_save_unfinished(temp.path()));
        let folder = temp
            .path()
            .join(VIEWER_VERSIONS_FOLDER)
            .join("0123456789abcdef0123456789abcdef");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("manifest.json"),
            r#"{"schema":"viewer_versions/1","path":"C:\\n.md","pending":null,"versions":[]}"#,
        )
        .unwrap();
        assert!(!viewer_save_unfinished(temp.path()));
        std::fs::write(folder.join("manifest.json"), "not json").unwrap();
        assert!(!viewer_save_unfinished(temp.path()));
        std::fs::write(
            folder.join("manifest.json"),
            r#"{"schema":"viewer_versions/1","path":"C:\\n.md","pending":{"version_id":1},"versions":[]}"#,
        )
        .unwrap();
        assert!(viewer_save_unfinished(temp.path()));
    }

    #[cfg(feature = "mutation")]
    #[test]
    fn erase_recovery_is_refused_while_a_viewer_save_is_unfinished() {
        let root = unique_dir("codehangar-start-over-viewer-pending");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let file = root.join("torn.md");
        std::fs::write(&file, "before\n").unwrap();
        let key = crate::display_path_for_path(&file.to_string_lossy());
        let store =
            crate::viewer_versions::VersionStore::new(data_dir.join(VIEWER_VERSIONS_FOLDER));
        {
            let versions = store.lock(&key).unwrap();
            let hash = blake3::hash(b"before\n").to_hex().to_string();
            let kept = versions
                .keep(
                    b"before\n",
                    &hash,
                    crate::viewer_versions::REASON_BEFORE_EDIT,
                )
                .unwrap();
            versions
                .mark_pending(kept.id, &hash, "not-written")
                .unwrap();
        }
        // The file was half written: it matches neither side.
        std::fs::write(&file, "bef").unwrap();

        assert_eq!(
            reset_all_projects(&state, false).unwrap_err(),
            VIEWER_SAVE_UNFINISHED
        );
        assert!(!hangar_db::start_over_pending(state.db_path()));
        // Keep Recovery leaves the folder alone, so it is allowed.
        reset_all_projects(&state, true).unwrap();
        drop(state);
        let state = open_ready(&db_path);
        assert!(data_dir.join(VIEWER_VERSIONS_FOLDER).is_dir());
        assert!(store.read(&key).unwrap().unwrap().pending.is_some());
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Every file under `folder` with a hash of its bytes, sorted: the
    /// listing and content of Code Hangar's previous-version copies.
    #[cfg(feature = "mutation")]
    fn folder_listing(folder: &std::path::Path) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut pending = vec![folder.to_path_buf()];
        while let Some(current) = pending.pop() {
            for entry in std::fs::read_dir(&current).unwrap().flatten() {
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    pending.push(path);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    found.push((
                        path.strip_prefix(folder)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        blake3::hash(&bytes).to_hex().to_string(),
                    ));
                }
            }
        }
        found.sort();
        found
    }

    /// DI-2 (1): a project-file save that tore (write and put-back both
    /// failed, the shape `write_file_content` leaves) keeps its previous
    /// version as the only good copy. Erase Recovery too is refused, naming
    /// the file, with edit-snapshots untouched and nothing waiting; Keep
    /// Recovery stays possible; once the person restores the previous version
    /// the erase goes through.
    #[cfg(all(feature = "mutation", windows))]
    #[test]
    fn erase_recovery_is_refused_while_a_project_file_save_is_torn() {
        let root = unique_dir("codehangar-start-over-torn-save");
        let data_dir = root.join("data");
        let db_path = data_dir.join("codehangar.sqlite3");
        std::fs::create_dir_all(&data_dir).unwrap();
        let state = open_ready(&db_path);
        let project_dir = root.join("project");
        std::fs::create_dir_all(&project_dir).unwrap();
        let source = project_dir.join("notes.md");
        let before = "first version, long enough to tear\n";
        std::fs::write(&source, before).unwrap();
        add_movable_project(&state, &project_dir, &source);

        crate::edit_snapshot::tests::fail_next_in_place_writes(2);
        let error = crate::write_file_content(&state, 90_001, "second version\n").unwrap_err();
        crate::edit_snapshot::tests::fail_next_in_place_writes(0);
        assert!(error.contains("may be incomplete"), "{error}");
        assert_ne!(std::fs::read_to_string(&source).unwrap(), before);
        let versions = crate::edit_snapshots_for_node(&state, 90_001, 20).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].status, "prepared");
        let snapshots = data_dir.join(EDIT_SNAPSHOTS_FOLDER);
        let listing = folder_listing(&snapshots);
        assert!(!listing.is_empty());

        let refused = reset_all_projects(&state, false).unwrap_err();
        assert!(refused.contains("save that didn't finish"), "{refused}");
        assert!(refused.contains("notes.md"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
        assert!(!hangar_db::start_over_pending(state.db_path()));
        assert_eq!(folder_listing(&snapshots), listing, "nothing was erased");

        // Keep Recovery leaves edit-snapshots alone, so it is allowed.
        reset_all_projects(&state, true).unwrap();
        assert!(cancel_start_over(&state).unwrap().cancelled);

        // The person edits the cut-off text and saves it: that save's previous
        // version is the torn text, so the torn save's row is still the only
        // copy from before and the erase stays refused (VF-2).
        crate::write_file_content(&state, 90_001, "edited the cut-off text\n").unwrap();
        let refused = reset_all_projects(&state, false).unwrap_err();
        assert!(refused.contains("save that didn't finish"), "{refused}");
        assert_eq!(
            crate::edit_snapshots_for_node(&state, 90_001, 20)
                .unwrap()
                .len(),
            2
        );

        // The person puts the text back: the old 'prepared' row stays, but a
        // newer version now settles the file, so the erase goes through.
        crate::edit_snapshot_restore(&state, versions[0].id).unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), before);
        reset_all_projects(&state, false).unwrap();
        assert!(hangar_db::start_over_pending(state.db_path()));
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }

    /// DI-2 (1): which `prepared` saves count as unfinished. A file that is
    /// still the text from before (the write never started) or exactly the
    /// text the save meant to write is whole; anything else, a missing file
    /// and an unreadable journal are not proof, so the erase is refused.
    #[cfg(feature = "mutation")]
    #[test]
    fn only_a_save_whose_file_is_not_provably_whole_refuses_erase_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.md");
        std::fs::write(&file, "before\n").unwrap();
        let state = AppState::memory().unwrap();
        let db = state.db().unwrap();
        let hash = |text: &[u8]| blake3::hash(text).to_hex().to_string();
        db.with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            conn.execute(
                "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                 VALUES(1, 'standard', 'C:\\snapshots\\1', 'C:\\snapshots\\1\\m.json', 7, 1, 't')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let seed_from = |id: i64,
                         node: i64,
                         path: &std::path::Path,
                         status: &str,
                         before: &[u8],
                         after: Option<&str>| {
            db.with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|error| DbError::FileRead(error.to_string()))?;
                conn.execute(
                    "INSERT INTO edit_snapshot(id, node_id, project_id, path, backup_id, bytes,
                                               blake3_before, blake3_after, origin, status, created_at)
                     VALUES(?1, ?2, 1, ?3, 1, 7, ?4, ?5, 'manual', ?6, 't')",
                    rusqlite::params![
                        id,
                        node,
                        path.to_string_lossy(),
                        hash(before),
                        after,
                        status
                    ],
                )?;
                Ok(())
            })
            .unwrap();
        };
        let seed =
            |id: i64, node: i64, path: &std::path::Path, status: &str, after: Option<&str>| {
                seed_from(id, node, path, status, b"before\n", after)
            };
        assert_eq!(unfinished_project_file_save(&db).unwrap(), None);

        // The write never started: the file is still the text from before.
        seed(1, 5, &file, "prepared", None);
        assert_eq!(unfinished_project_file_save(&db).unwrap(), None);

        // Torn: neither side.
        std::fs::write(&file, "bef").unwrap();
        assert_eq!(
            unfinished_project_file_save(&db).unwrap().as_deref(),
            Some(file.to_string_lossy().as_ref())
        );
        assert!(reset_all_projects(&state, false)
            .unwrap_err()
            .contains("save that didn't finish"));

        // Wrote everything, but stopped before it was recorded as saved.
        let after_hash = hash(b"after\n");
        seed(2, 5, &file, "prepared", Some(&after_hash));
        std::fs::write(&file, "after\n").unwrap();
        assert_eq!(unfinished_project_file_save(&db).unwrap(), None);

        // The file is gone: never proof (fail closed).
        std::fs::remove_file(&file).unwrap();
        assert!(unfinished_project_file_save(&db).unwrap().is_some());

        // A later save made over the cut-off text keeps the torn text as its
        // previous version: it settles nothing (VF-2).
        std::fs::write(&file, "edited over bef").unwrap();
        seed_from(
            3,
            5,
            &file,
            "saved",
            b"bef",
            Some(&hash(b"edited over bef")),
        );
        assert!(unfinished_project_file_save(&db).unwrap().is_some());
        // A later save that started from the whole text settles the older rows.
        seed(4, 0, &file, "saved", Some(&hash(b"edited over bef")));
        assert_eq!(unfinished_project_file_save(&db).unwrap(), None);

        // A journal that can't be read refuses.
        db.with_recovery_writer(|conn| {
            conn.execute_batch(
                "ALTER TABLE edit_snapshot RENAME TO edit_snapshot_old;
                 CREATE TABLE edit_snapshot(id INTEGER PRIMARY KEY);",
            )?;
            Ok(())
        })
        .unwrap();
        let refused = reset_all_projects(&state, false).unwrap_err();
        assert!(
            refused.contains("couldn't check its previous versions"),
            "{refused}"
        );
    }

    #[cfg(not(feature = "mutation"))]
    #[test]
    fn a_version_without_recovery_can_keep_when_there_is_nothing_to_keep() {
        let state = AppState::memory().unwrap();
        // No Recovery tables exist, so keeping is the same as erasing.
        assert!(!state
            .db()
            .unwrap()
            .has_any_table(&["operation", "operation_item", "backup", "edit_snapshot"])
            .unwrap());
        assert!(reset_all_projects(&state, true).is_ok());
        assert!(reset_all_projects(&state, false).is_ok());
        assert!(!NO_RECOVERY_IN_THIS_VERSION.is_empty());
    }

    #[test]
    fn start_over_is_refused_while_a_file_changing_action_holds_the_lock() {
        let state = AppState::memory().unwrap();
        let guard = state.inventory_mutation_gate.write().unwrap();
        let refused = reset_all_projects(&state, true).unwrap_err();
        assert_eq!(refused, ACTION_RUNNING);
        let refused = reset_all_projects(&state, false).unwrap_err();
        assert_eq!(refused, ACTION_RUNNING);
        drop(guard);
        // A scan holds the same lock for reading: also refused.
        let reading = state.inventory_mutation_gate.read().unwrap();
        assert_eq!(
            reset_all_projects(&state, false).unwrap_err(),
            ACTION_RUNNING
        );
        drop(reading);
        assert!(reset_all_projects(&state, false).is_ok());
    }
}
