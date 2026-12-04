//! Reversible removal of a project's registration from the AI apps that track it.
//!
//! Part of the "remove project everywhere" feature: making a project disappear from
//! the AI apps' OWN records (Antigravity/Cursor/Hermes/…), not just from Code Hangar.
//! Every removal records exactly what it changed so it can always be restored — either
//! immediately (the in-session Undo) or later from the Recover view (the persisted
//! manifest). Feature-gated behind `mutation`; never compiled into the strict `core`
//! lane.
//!
//! Each app needs a different reversible primitive, so a removal is a list of records of
//! six kinds:
//!
//! - `file`: a per-project registry FILE backed up then deleted (Antigravity, single-root file).
//! - `dir`: a per-project registry FOLDER backed up then deleted (Cursor workspace).
//! - `json_key`: one key surgically removed from a SHARED json file; restore re-inserts exactly that key/value (Cursor `storage.json`, Claude `~/.claude.json`).
//! - `json_array_item`: one element surgically removed from a SHARED json array; restore re-appends exactly it (an Antigravity per-project file that ALSO registers sibling roots — only the target's `projectResources.resources[]` entry is removed so the siblings stay registered).
//! - `toml_table`: one `[projects.'<path>']` table removed from a SHARED toml file; restore re-inserts exactly it (Codex `config.toml`).
//! - `db_rows`: rows deleted from a SHARED sqlite table; restore re-INSERTs exactly those rows (Hermes `state.db`).

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn kind_file() -> String {
    "file".to_string()
}

/// One reversible change made while removing a project from an AI app. `kind` selects how
/// [`restore_app_removal`] puts it back.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppRemovalRecord {
    /// The AI app slug, e.g. `"antigravity"` / `"cursor"` / `"hermes"`.
    pub app: String,
    /// The file/folder/db this record concerns (where the restore writes).
    pub original_path: String,
    /// Where the verified backup copy lives (`file`/`dir` kinds and new
    /// crash-safe surgical config records); empty for database rows and older
    /// inline-only surgical records.
    #[serde(default)]
    pub backup_path: String,
    /// BLAKE3 of the exact file pre-image. New file records always carry it so
    /// Recovery can refuse a backup that was replaced while Code Hangar was
    /// closed. Directory records are identity-bound instead of content-hashed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_blake3: Option<String>,
    /// Filesystem identity of the recovery object. A directory keeps the
    /// identity it had before its same-volume move into Recovery; a file keeps
    /// the identity of the newly-created durable copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_volume_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_inode_key: Option<String>,
    /// Identity and intended post-write digest for a full-file pre-image kept
    /// before a surgical JSON/TOML write. Its presence means `backup_*` names a
    /// complete config copy that can repair a torn in-place write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_write: Option<ConfigWriteRecovery>,
    /// Exact source-file DACL captured before a whole-file removal. The SDDL is
    /// stored only inside the private Recovery manifest. Recovery backups
    /// themselves always retain Code Hangar's private DACL; this value is
    /// applied only to the newly-created external app file during restore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_windows_dacl: Option<String>,
    /// Exact per-object ACL and identity inventory for a whole-directory
    /// removal. This is native Recovery data: it is persisted only in Code
    /// Hangar's private manifest and is stripped before records reach the
    /// renderer. Relative components use lossless UTF-16 so case-sensitive and
    /// non-Unicode Windows names cannot collapse onto another object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory_acl_tree: Option<Vec<DirectoryAclSnapshotEntry>>,
    /// `"file"` | `"dir"` | `"json_key"` | `"db_rows"`.
    #[serde(default = "kind_file")]
    pub kind: String,
    /// `json_key`: JSON pointer to the object the key was removed from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_pointer: Option<String>,
    /// `json_key`: the removed key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_key: Option<String>,
    /// `json_key`: the removed value, re-inserted on restore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_value: Option<Value>,
    /// `json_array_item`: one-based occurrence of this exact value in the
    /// pre-image. This preserves legitimate duplicates while making a retry
    /// after a crash idempotent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_occurrence: Option<usize>,
    /// `db_rows`: the sqlite table the rows came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_table: Option<String>,
    /// `db_rows`: JSON array of the deleted rows (col -> value), re-INSERTed on restore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_rows_json: Option<String>,
    /// Set true once this record has been restored, so it is not restored (and clobbered) twice.
    #[serde(default)]
    pub restored: bool,
}

/// One exact object in a directory-removal pre-image. Public only because it
/// is part of the serialized native recovery record; UI boundaries must remove
/// the complete collection before serializing a record to the webview.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryAclSnapshotEntry {
    /// Empty for the directory root, otherwise one vector per relative path
    /// component. Each vector is the exact Windows UTF-16 spelling.
    pub relative_components_utf16: Vec<Vec<u16>>,
    pub volume_id: String,
    pub inode_key: String,
    pub is_directory: bool,
    /// Exact DACL plus its protected/unprotected control bit. Non-Windows
    /// builds have no Windows DACL and retain `None` for portable tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows_dacl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigWriteRecovery {
    pub target_volume_id: String,
    pub target_inode_key: String,
    pub applied_blake3: String,
    /// Top-level keys of the version the change meant to write (the part of
    /// the file the change left untouched). A file the app rewrote counts as
    /// whole again only while it still holds every one of them, so an app
    /// that reset its settings to defaults never settles a torn write
    /// (VF-1). Records written before this field derive it from the copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_top_level_keys: Option<Vec<String>>,
    /// How many entries the top-level `projects` map of the version the
    /// change meant to write holds (0 when it has none). A rewrite that
    /// keeps every top-level key but empties a map that held many is not the
    /// file being whole again (BV-10). Records written before this field
    /// derive it from the copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_projects_count: Option<usize>,
}

/// Serialises Recovery-manifest changes inside this process. The OS lock below
/// covers other Code Hangar processes and editions using the same app-data
/// folder; both are needed because file-lock semantics for two handles owned by
/// one process vary by platform.
static REMOVAL_MANIFEST_MUTEX: Mutex<()> = Mutex::new(());

/// A write-ahead sink for the exact inverse of an external change.
///
/// `prepare` must return only after `records` are durable and have been read
/// back successfully. The caller may then change the other application's
/// files. There deliberately is no "commit" step: a process can stop at any
/// instruction after the external write, so Recovery treats a prepared record
/// as possibly applied and restores it idempotently. A record prepared for a
/// write that subsequently failed is therefore a harmless no-op in Recovery,
/// never a missing pre-image.
trait RemovalJournal {
    fn prepare(&mut self, records: &[AppRemovalRecord]) -> Result<(), String>;

    /// Remove the just-prepared tail only when the caller has positively
    /// established that its external mutation never happened. Ambiguous
    /// failures deliberately keep the record for idempotent Recovery.
    fn cancel_unapplied(&mut self, records: &[AppRemovalRecord]) -> Result<(), String>;
}

/// Direct helpers remain useful to focused unit tests. Production orchestration
/// always uses [`DurableRemovalJournal`].
#[derive(Default)]
#[cfg(test)]
struct NoopRemovalJournal;

#[cfg(test)]
impl RemovalJournal for NoopRemovalJournal {
    fn prepare(&mut self, _records: &[AppRemovalRecord]) -> Result<(), String> {
        Ok(())
    }

    fn cancel_unapplied(&mut self, _records: &[AppRemovalRecord]) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
fn apply_after_journal(
    journal: &mut dyn RemovalJournal,
    records: Vec<AppRemovalRecord>,
    change: impl FnOnce() -> Result<(), String>,
) -> Result<Vec<AppRemovalRecord>, String> {
    if records.is_empty() {
        return Ok(records);
    }
    journal.prepare(&records)?;
    test_removal_fault(RemovalFaultPoint::AfterJournal)?;
    change()?;
    test_removal_fault(RemovalFaultPoint::AfterExternalChange)?;
    Ok(records)
}

fn cancel_unapplied_records(
    journal: &mut dyn RemovalJournal,
    records: &[AppRemovalRecord],
    cause: String,
) -> String {
    match journal.cancel_unapplied(records) {
        Ok(()) => cause,
        Err(error) => format!(
            "{cause} The external data is unchanged; Recovery kept a conservative record because the journal could not be rolled back: {error}"
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemovalFaultPoint {
    AfterJournal,
    BeforeDirectoryPrivatization,
    DuringDirectoryPrivatization,
    DirectoryPrivatizationFailure,
    AfterDirectoryPrivatization,
    AfterDirectoryRename,
    BeforeSqliteCommit,
    AfterExternalChange,
    BeforeBackupCleanup,
    JournalPreviousCleanupFailure,
    JournalDirectorySyncFailure,
}

#[cfg(test)]
thread_local! {
    static REMOVAL_FAULT: std::cell::Cell<Option<RemovalFaultPoint>> = const {
        std::cell::Cell::new(None)
    };
}

#[cfg(test)]
fn set_removal_fault(point: Option<RemovalFaultPoint>) {
    REMOVAL_FAULT.with(|slot| slot.set(point));
}

#[cfg(test)]
fn test_removal_fault(point: RemovalFaultPoint) -> Result<(), String> {
    REMOVAL_FAULT.with(|slot| {
        if slot.get() == Some(point) {
            slot.set(None);
            Err(format!("test interruption at {point:?}"))
        } else {
            Ok(())
        }
    })
}

#[cfg(test)]
fn take_removal_fault(point: RemovalFaultPoint) -> bool {
    REMOVAL_FAULT.with(|slot| {
        if slot.get() == Some(point) {
            slot.set(None);
            true
        } else {
            false
        }
    })
}

#[cfg(not(test))]
fn test_removal_fault(_point: RemovalFaultPoint) -> Result<(), String> {
    Ok(())
}

#[cfg(not(test))]
fn take_removal_fault(_point: RemovalFaultPoint) -> bool {
    false
}

// ----- small helpers -------------------------------------------------------------------

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// A stable spelling comparison may normalize separators and a trailing slash,
/// but must retain letter case. Windows directories can opt into case-sensitive
/// names, including two live `Foo` / `foo` siblings.
fn exact_path_spelling(path: &Path) -> String {
    let value = path.to_string_lossy().replace('/', "\\");
    let value = if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        value.strip_prefix(r"\\?\").unwrap_or(&value).to_string()
    };
    let trimmed = value.trim_end_matches('\\');
    if trimmed.len() == 2
        && trimmed.as_bytes()[1] == b':'
        && value.as_bytes().get(2) == Some(&b'\\')
    {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    }
}

fn existing_local_identity(path: &Path) -> Option<(String, String)> {
    let identity = hangar_fs::validate_local_content_path(path).ok()?;
    Some((identity.volume_id?, identity.inode_key?))
}

/// One user-selected project root, compared without ever granting authority to
/// lowercased text. Exact normalized spelling works for historical/missing
/// roots. Any other spelling must resolve now to the same native object.
#[derive(Debug, Clone)]
struct ProjectPathMatch {
    exact_spelling: String,
    identity: Option<(String, String)>,
}

impl ProjectPathMatch {
    fn new(path: &Path) -> Option<Self> {
        let exact_spelling = exact_path_spelling(path);
        if exact_spelling.is_empty() {
            return None;
        }
        Some(Self {
            exact_spelling,
            identity: existing_local_identity(path),
        })
    }

    fn matches(&self, candidate: &Path) -> bool {
        let candidate_spelling = exact_path_spelling(candidate);
        if candidate_spelling.is_empty() {
            return false;
        }
        if candidate_spelling == self.exact_spelling {
            return true;
        }
        self.identity
            .as_ref()
            .is_some_and(|expected| existing_local_identity(candidate).as_ref() == Some(expected))
    }
}

/// Resolve the deepest existing ancestor, then re-attach any missing tail. This keeps
/// containment comparisons correct on Windows runners where TEMP may use an 8.3 alias
/// (`RUNNER~1`) while USERPROFILE uses the long spelling. Resolving the ancestor also
/// prevents an in-profile junction from disguising an out-of-profile restore target.
#[cfg(test)]
fn canonicalize_with_missing_tail(path: &Path) -> PathBuf {
    let mut cursor = path;
    let mut missing: Vec<OsString> = Vec::new();

    while !cursor.exists() {
        let Some(name) = cursor.file_name() else {
            return path.to_path_buf();
        };
        missing.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return path.to_path_buf();
        };
        cursor = parent;
    }

    let Ok(mut resolved) = fs::canonicalize(cursor) else {
        return path.to_path_buf();
    };
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    resolved
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decode `%XX` percent-escapes (used in Cursor/VS Code `file://` URIs).
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Turn a `file:///c%3A/AI/Proj` URI into a Windows path.
fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .strip_prefix("file:///")
        .or_else(|| uri.strip_prefix("file://"))?;
    Some(PathBuf::from(percent_decode(rest).replace('/', "\\")))
}

fn stored_file_uri_matches(uri: &str, target: &ProjectPathMatch) -> bool {
    decode_file_uri(uri).is_some_and(|candidate| target.matches(&candidate))
}

/// The exact app stores this module can remove and restore. A profile-wide
/// check would let a forged Recovery manifest write arbitrary user files.
struct RegistryAllowRoots {
    home: Option<PathBuf>,
    appdata: Option<PathBuf>,
    opencode_db: Option<PathBuf>,
    hermes_dbs: Vec<PathBuf>,
}

impl RegistryAllowRoots {
    fn live_for(app: &str) -> Self {
        Self {
            home: user_home(),
            appdata: std::env::var_os("APPDATA").map(PathBuf::from),
            opencode_db: hangar_discovery::opencode_state_db(),
            hermes_dbs: if app == "hermes" {
                hangar_discovery::wsl_hermes_state_dbs()
            } else {
                Vec::new()
            },
        }
    }
}

fn surgical_config_kind(kind: &str) -> bool {
    matches!(kind, "json_key" | "json_array_item" | "toml_table")
}

fn record_has_recovery_backup(record: &AppRemovalRecord) -> bool {
    matches!(record.kind.as_str(), "file" | "dir")
        || (surgical_config_kind(&record.kind) && record.config_write.is_some())
}

fn is_managed_registry_record(record: &AppRemovalRecord, roots: &RegistryAllowRoots) -> bool {
    use std::path::Component;

    let path = Path::new(&record.original_path);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
        || (record_has_recovery_backup(record) == record.backup_path.is_empty())
        || record.config_write.is_some() && !surgical_config_kind(&record.kind)
        || validated_directory_acl_snapshot(record).is_err()
    {
        return false;
    }
    if let Some(write) = record.config_write.as_ref() {
        let valid_digest =
            |value: &str| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
        if write.target_volume_id.is_empty()
            || write.target_inode_key.is_empty()
            || !valid_digest(&write.applied_blake3)
            || !record.backup_blake3.as_deref().is_some_and(valid_digest)
            || record.backup_volume_id.as_deref().is_none_or(str::is_empty)
            || record.backup_inode_key.as_deref().is_none_or(str::is_empty)
        {
            return false;
        }
    }
    let same =
        |other: &Path| ProjectPathMatch::new(path).is_some_and(|expected| expected.matches(other));
    let child_of = |folder: &Path| {
        path.parent().is_some_and(|parent| {
            ProjectPathMatch::new(parent).is_some_and(|expected| expected.matches(folder))
        })
    };
    if record.app != "hermes" && crate::validate_external_local_drive(path).is_err() {
        return false;
    }
    match (record.app.as_str(), record.kind.as_str()) {
        ("antigravity", "file" | "json_array_item") => roots.home.as_ref().is_some_and(|home| {
            child_of(&home.join(".gemini").join("config").join("projects"))
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                && (record.kind == "file"
                    || (record.json_pointer.as_deref() == Some("/projectResources/resources")
                        && record.json_occurrence.is_some_and(|number| number > 0)))
        }),
        ("cursor", "dir") => roots.appdata.as_ref().is_some_and(|appdata| {
            child_of(&appdata.join("Cursor").join("User").join("workspaceStorage"))
        }),
        ("cursor", "json_key") => roots.appdata.as_ref().is_some_and(|appdata| {
            same(
                &appdata
                    .join("Cursor")
                    .join("User")
                    .join("globalStorage")
                    .join("storage.json"),
            ) && record.json_pointer.as_deref() == Some("/profileAssociations/workspaces")
        }),
        ("codex", "toml_table") => roots.home.as_ref().is_some_and(|home| {
            same(&home.join(".codex").join("config.toml"))
                && record.json_key.is_some()
                && record.json_value.as_ref().is_some_and(Value::is_string)
        }),
        ("claude", "json_key") => roots.home.as_ref().is_some_and(|home| {
            same(&home.join(".claude.json")) && record.json_pointer.as_deref() == Some("/projects")
        }),
        ("opencode", "db_rows") => {
            roots.opencode_db.as_ref().is_some_and(|db| same(db))
                && matches!(
                    record.db_table.as_deref(),
                    Some("project" | "project_directory" | "session")
                )
        }
        ("hermes", "db_rows") => {
            record.db_table.as_deref() == Some("sessions")
                && roots.hermes_dbs.iter().any(|db| same(db))
        }
        _ => false,
    }
}

fn is_safe_sql_ident(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn restore_db_key_columns(app: &str, table: &str) -> Option<&'static [&'static str]> {
    match (app, table) {
        ("hermes", "sessions") => Some(&["id"]),
        ("opencode", "project" | "session") => Some(&["id"]),
        ("opencode", "project_directory") => Some(&["project_id", "directory"]),
        _ => None,
    }
}

fn sqlite_value_to_json(value: &rusqlite::types::Value) -> Value {
    use rusqlite::types::Value as V;
    match value {
        V::Null => Value::Null,
        V::Integer(i) => Value::from(*i),
        V::Real(f) => Value::from(*f),
        V::Text(s) => Value::from(s.clone()),
        V::Blob(b) => Value::from(b.clone()),
    }
}

fn json_to_sqlite_value(value: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as V;
    match value {
        Value::Null => V::Null,
        Value::Bool(b) => V::Integer(*b as i64),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                V::Integer(i)
            } else if let Some(f) = n.as_f64() {
                V::Real(f)
            } else {
                V::Null
            }
        }
        Value::String(s) => V::Text(s.clone()),
        Value::Array(items) => {
            // A blob is serialized as an array of byte numbers.
            let bytes: Option<Vec<u8>> = items
                .iter()
                .map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect();
            match bytes {
                Some(b) => V::Blob(b),
                None => V::Text(value.to_string()),
            }
        }
        other => V::Text(other.to_string()),
    }
}

/// Create and verify the managed recovery folder before any external app data is changed.
/// In particular, `%APPDATA%` can be redirected to a UNC path or mapped drive; Recovery must
/// remain on a direct local volume because it can contain project names, config fragments and
/// session rows.
fn checked_backup_dir(backup_dir: &Path) -> Result<crate::PinnedLocalDirectory, String> {
    crate::prepare_private_storage_directory(backup_dir).map_err(|_| {
        "Code Hangar's Recovery folder must be a direct local folder without links, redirection or online-only storage. Nothing was changed."
            .to_string()
    })
}

/// Whether an unsuccessful compare-and-write can safely retire its prepared
/// journal entry. A failed rollback is always ambiguous, even if a later path
/// read happens to match the old bytes again.
#[derive(Debug)]
enum CasWriteError {
    Unapplied(String),
    Ambiguous(String),
}

impl CasWriteError {
    fn is_definitely_unapplied(&self) -> bool {
        matches!(self, Self::Unapplied(_))
    }
}

impl std::fmt::Display for CasWriteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unapplied(message) | Self::Ambiguous(message) => formatter.write_str(message),
        }
    }
}

#[cfg(test)]
type CasAfterCompareHook = Option<Box<dyn FnOnce(&Path)>>;

#[cfg(test)]
thread_local! {
    static CAS_AFTER_COMPARE_HOOK: std::cell::RefCell<CasAfterCompareHook> =
        std::cell::RefCell::new(None);
    static CAS_AFTER_WRITE_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CAS_MID_WRITE_CRASH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn test_cas_after_compare(path: &Path) {
    CAS_AFTER_COMPARE_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(not(test))]
fn test_cas_after_compare(_path: &Path) {}

#[cfg(test)]
fn test_cas_after_write_failure() -> std::io::Result<()> {
    CAS_AFTER_WRITE_FAILURE.with(|slot| {
        if slot.replace(false) {
            Err(std::io::Error::other("injected CAS readback failure"))
        } else {
            Ok(())
        }
    })
}

#[cfg(test)]
fn test_cas_mid_write_crash() -> bool {
    CAS_MID_WRITE_CRASH.with(|slot| slot.replace(false))
}

#[cfg(not(test))]
fn test_cas_mid_write_crash() -> bool {
    false
}

#[cfg(not(test))]
fn test_cas_after_write_failure() -> std::io::Result<()> {
    Ok(())
}

/// Compare the expected contents and replace them while the same Windows file
/// handle denies other writers, renames and deletion. Writing in place retains
/// the file identity, ACLs and alternate data streams.
fn open_cas_target(
    path: &Path,
    expected: &[u8],
) -> Result<crate::inplace_write::InPlaceFile, CasWriteError> {
    let mut opened = crate::inplace_write::open_in_place(path).map_err(|error| {
        CasWriteError::Unapplied(format!(
            "Could not safely open {} for editing: {error}",
            path.display()
        ))
    })?;
    if opened.link_count != 1 {
        return Err(CasWriteError::Unapplied(format!(
            "{} has {} hard links, so Code Hangar left this shared app file unchanged.",
            path.display(),
            opened.link_count
        )));
    }
    let current = opened.read_all(expected.len()).map_err(|error| {
        CasWriteError::Unapplied(format!(
            "Could not re-read {} before writing: {error}. Nothing was changed.",
            path.display()
        ))
    })?;
    if current != expected {
        return Err(CasWriteError::Unapplied(format!(
            "{} changed while we were editing it (the app may be running). Nothing was changed. Close the app or try again.",
            path.display()
        )));
    }
    Ok(opened)
}

fn replace_opened_cas(
    path: &Path,
    opened: &mut crate::inplace_write::InPlaceFile,
    bytes: &[u8],
    expected: &[u8],
) -> Result<(), CasWriteError> {
    test_cas_after_compare(path);
    if test_cas_mid_write_crash() {
        opened
            .replace_with_torn_prefix_for_test(bytes)
            .map_err(|error| {
                CasWriteError::Ambiguous(format!(
                    "Code Hangar stopped during the in-place update of {}: {error}",
                    path.display()
                ))
            })?;
        return Err(CasWriteError::Ambiguous(format!(
            "Code Hangar stopped during the in-place update of {}.",
            path.display()
        )));
    }
    let write_result = opened.replace_contents(bytes).and_then(|()| {
        test_cas_after_write_failure()?;
        let readback = opened.read_all(bytes.len())?;
        if readback != bytes {
            return Err(std::io::Error::other(
                "written bytes did not match readback",
            ));
        }
        Ok(())
    });
    if let Err(error) = write_result {
        let rollback_result = opened.replace_contents(expected).and_then(|()| {
            let readback = opened.read_all(expected.len())?;
            if readback != expected {
                return Err(std::io::Error::other(
                    "rollback bytes did not match readback",
                ));
            }
            Ok(())
        });
        return match rollback_result {
            Ok(()) => Err(CasWriteError::Unapplied(format!(
                "Could not update {}: {error}. Its previous contents were restored.",
                path.display()
            ))),
            Err(rollback_error) => Err(CasWriteError::Ambiguous(format!(
                "Could not update {}: {error}. Restoring its previous contents also failed: {rollback_error}.",
                path.display()
            ))),
        };
    }
    Ok(())
}

fn atomic_write_cas(path: &Path, bytes: &[u8], expected: &[u8]) -> Result<(), CasWriteError> {
    let mut opened = open_cas_target(path, expected)?;
    replace_opened_cas(path, &mut opened, bytes, expected)
}

/// Refuse to act through a symlink / reparse point so a pre-seeded link can't redirect
/// our read/write/delete to another target.
fn ensure_not_reparse(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[allow(unused_mut)]
            let mut is_link = meta.file_type().is_symlink();
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                is_link = is_link || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
            }
            if is_link {
                return Err(format!(
                    "Code Hangar won't change anything through a link or junction at {}",
                    path.display()
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// Refuse any existing symlink/reparse component in the full path. Checking only the leaf
/// is not enough for a restore: a tampered recovery manifest could point through a parent
/// junction and redirect an otherwise user-profile-looking path outside the managed area.
fn ensure_no_reparse_components(path: &Path) -> Result<(), String> {
    for component in path.ancestors() {
        ensure_not_reparse(component)?;
    }
    Ok(())
}

/// A directory whose exact identity is held open without delete sharing.  The
/// external AI app paths below are not Code Hangar-owned storage, so this is a
/// narrower counterpart of `PinnedLocalDirectory`: it does not create or
/// classify the directory, but it does bind every later path lookup to the
/// directory that was inspected and refuses links, junctions and identity
/// changes.
struct PinnedExternalDirectory {
    path: PathBuf,
    volume_id: String,
    inode_key: String,
    handle: File,
}

impl PinnedExternalDirectory {
    fn open(path: &Path, delete_access: bool, add_entries: bool) -> Result<Self, String> {
        Self::open_with_sharing(path, delete_access, add_entries, true)
    }

    fn open_sqlite_parent(path: &Path) -> Result<Self, String> {
        Self::open_with_sharing(path, false, true, false)
    }

    fn open_with_sharing(
        path: &Path,
        delete_access: bool,
        add_entries: bool,
        share_directory_writes: bool,
    ) -> Result<Self, String> {
        ensure_no_reparse_components(path)?;
        let expected = hangar_fs::inspect_path_identity(path);
        let volume_id = expected
            .volume_id
            .clone()
            .filter(|_| {
                !expected.inaccessible
                    && !expected.is_reparse
                    && !expected.is_symlink
                    && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
            })
            .ok_or_else(|| format!("Could not pin the folder at {}", path.display()))?;
        let inode_key = expected
            .inode_key
            .clone()
            .ok_or_else(|| format!("Could not verify the folder identity at {}", path.display()))?;

        let mut options = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
            const FILE_ADD_FILE: u32 = 0x0000_0002;
            const FILE_TRAVERSE: u32 = 0x0000_0020;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const DELETE: u32 = 0x0001_0000;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            const FILE_SHARE_READ: u32 = 0x0000_0001;
            const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            let mut access =
                FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
            if add_entries {
                access |= FILE_ADD_FILE;
            }
            if delete_access {
                access |= DELETE;
            }
            options
                .access_mode(access)
                // Holding this handle makes replacing this directory fail;
                // ordinary reads and writes below it remain available.
                .share_mode(if share_directory_writes {
                    FILE_SHARE_READ_WRITE
                } else {
                    FILE_SHARE_READ
                })
                .custom_flags(
                    FILE_FLAG_BACKUP_SEMANTICS
                        | FILE_FLAG_OPEN_REPARSE_POINT
                        | FILE_FLAG_OPEN_NO_RECALL,
                );
        }
        #[cfg(not(windows))]
        {
            let _ = (delete_access, add_entries, share_directory_writes);
            options.read(true);
        }
        let handle = options
            .open(path)
            .map_err(|error| format!("Could not pin {}: {error}", path.display()))?;
        let (opened_volume, opened_inode, opened_is_dir, opened_is_reparse, _) =
            opened_handle_identity(&handle)?;
        if !opened_is_dir
            || opened_is_reparse
            || opened_volume != volume_id
            || opened_inode != inode_key
        {
            return Err(format!(
                "{} changed while Code Hangar was opening it. Nothing was changed.",
                path.display()
            ));
        }
        let pinned = Self {
            path: path.to_path_buf(),
            volume_id,
            inode_key,
            handle,
        };
        pinned.verify()?;
        Ok(pinned)
    }

    fn verify(&self) -> Result<(), String> {
        ensure_no_reparse_components(&self.path)?;
        let current = hangar_fs::inspect_path_identity(&self.path);
        let (opened_volume, opened_inode, opened_is_dir, opened_is_reparse, _) =
            opened_handle_identity(&self.handle)?;
        if current.inaccessible
            || current.is_reparse
            || current.is_symlink
            || current.volume_id.as_deref() != Some(self.volume_id.as_str())
            || current.inode_key.as_deref() != Some(self.inode_key.as_str())
            || opened_volume != self.volume_id
            || opened_inode != self.inode_key
            || !opened_is_dir
            || opened_is_reparse
        {
            return Err(format!(
                "{} changed while Code Hangar was using it. Nothing else was changed.",
                self.path.display()
            ));
        }
        Ok(())
    }

    fn sync(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::{
                GetLastError, ERROR_ACCESS_DENIED, ERROR_INVALID_HANDLE,
            };
            use windows_sys::Win32::Storage::FileSystem::FlushFileBuffers;
            // NTFS does not promise that directory handles can be flushed. A
            // successful flush is useful; the two documented unsupported
            // results leave the already-atomic name operation as the durable
            // boundary used elsewhere in this module.
            if unsafe { FlushFileBuffers(self.handle.as_raw_handle() as _) } != 0 {
                return Ok(());
            }
            let code = unsafe { GetLastError() };
            if code == ERROR_ACCESS_DENIED || code == ERROR_INVALID_HANDLE {
                return Ok(());
            }
            Err(format!(
                "Could not make {} durable: {}",
                self.path.display(),
                std::io::Error::from_raw_os_error(code as i32)
            ))
        }
        #[cfg(not(windows))]
        {
            self.handle
                .sync_all()
                .map_err(|error| format!("Could not make {} durable: {error}", self.path.display()))
        }
    }
}

/// The exact regular file selected for whole-file removal.  The parent and the
/// file are both pinned; the file denies concurrent writers and renames.  The
/// final delete is issued against this handle, rather than looking the path up
/// again after the backup has been written.
enum NewRemovalFileDacl<'a> {
    Private,
    CopyFrom(&'a File),
}

struct PinnedRemovalFile {
    path: PathBuf,
    volume_id: String,
    inode_key: String,
    parent: PinnedExternalDirectory,
    file: File,
}

impl PinnedRemovalFile {
    /// Create a new recovery file and keep the exact object open without write
    /// or delete sharing. There is no close/reopen gap in which another
    /// same-user process can replace the verified pre-image.
    fn create_new(path: &Path, dacl: NewRemovalFileDacl<'_>) -> Result<Self, String> {
        let parent_path = path
            .parent()
            .ok_or_else(|| "The backup file has no parent folder.".to_string())?;
        let parent = PinnedExternalDirectory::open(parent_path, false, true)?;
        ensure_no_reparse_components(path)?;

        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const GENERIC_READ: u32 = 0x8000_0000;
            const GENERIC_WRITE: u32 = 0x4000_0000;
            const DELETE: u32 = 0x0001_0000;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            const READ_CONTROL: u32 = 0x0002_0000;
            const WRITE_DAC: u32 = 0x0004_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            options
                .access_mode(
                    GENERIC_READ
                        | GENERIC_WRITE
                        | DELETE
                        | READ_CONTROL
                        | WRITE_DAC
                        | FILE_READ_ATTRIBUTES
                        | SYNCHRONIZE,
                )
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        let file = options
            .open(path)
            .map_err(|error| format!("Could not create the identity-bound file: {error}"))?;
        let (volume_id, inode_key, opened_is_dir, opened_is_reparse, link_count) =
            opened_handle_identity(&file)?;
        if opened_is_dir || opened_is_reparse || link_count != 1 {
            return Err(format!(
                "{} is not one identity-bound plain backup file.",
                path.display()
            ));
        }
        let current = hangar_fs::inspect_path_identity(path);
        if current.inaccessible
            || current.is_reparse
            || current.is_symlink
            || current.volume_id.as_deref() != Some(volume_id.as_str())
            || current.inode_key.as_deref() != Some(inode_key.as_str())
        {
            return Err(format!(
                "{} changed while Code Hangar was creating the backup.",
                path.display()
            ));
        }
        let pinned = Self {
            path: path.to_path_buf(),
            volume_id,
            inode_key,
            parent,
            file,
        };
        let secured = match dacl {
            NewRemovalFileDacl::Private => {
                hangar_fs::apply_current_user_private_dacl(&pinned.file, false)
            }
            NewRemovalFileDacl::CopyFrom(source) => {
                hangar_fs::copy_windows_dacl(source, &pinned.file)
            }
        };
        if let Err(error) = secured {
            return match pinned.remove_exact() {
                Ok(()) => Err(format!("Could not protect the new Recovery file: {error}")),
                Err(cleanup) => Err(format!(
                    "Could not protect the new Recovery file: {error}. Its empty exact object also could not be removed: {cleanup}"
                )),
            };
        }
        pinned.verify()?;
        Ok(pinned)
    }

    fn open(path: &Path) -> Result<Self, String> {
        let parent_path = path
            .parent()
            .ok_or_else(|| "The file to remove has no parent folder.".to_string())?;
        let parent = PinnedExternalDirectory::open(parent_path, false, false)?;
        ensure_no_reparse_components(path)?;
        let expected = hangar_fs::inspect_path_identity(path);
        let volume_id = expected
            .volume_id
            .clone()
            .filter(|_| {
                !expected.inaccessible
                    && !expected.is_reparse
                    && !expected.is_symlink
                    && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
            })
            .ok_or_else(|| format!("Could not pin the file at {}", path.display()))?;
        let inode_key = expected
            .inode_key
            .clone()
            .ok_or_else(|| format!("Could not verify the file identity at {}", path.display()))?;

        let mut options = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const GENERIC_READ: u32 = 0x8000_0000;
            const DELETE: u32 = 0x0001_0000;
            const READ_CONTROL: u32 = 0x0002_0000;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            const FILE_SHARE_READ: u32 = 0x0000_0001;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            options
                .access_mode(
                    GENERIC_READ | DELETE | READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                )
                // No writer, rename or delete can interleave after this open.
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        #[cfg(not(windows))]
        {
            options.read(true);
        }
        let file = options
            .open(path)
            .map_err(|error| format!("Could not pin {}: {error}", path.display()))?;
        let (opened_volume, opened_inode, opened_is_dir, opened_is_reparse, link_count) =
            opened_handle_identity(&file)?;
        if opened_is_dir
            || opened_is_reparse
            || opened_volume != volume_id
            || opened_inode != inode_key
            || link_count != 1
        {
            return Err(format!(
                "{} is not one identity-bound plain file. Nothing was changed.",
                path.display()
            ));
        }
        let pinned = Self {
            path: path.to_path_buf(),
            volume_id,
            inode_key,
            parent,
            file,
        };
        pinned.verify()?;
        Ok(pinned)
    }

    fn read_all(&mut self) -> Result<Vec<u8>, String> {
        self.verify()?;
        let bytes = self
            .file
            .seek(SeekFrom::Start(0))
            .and_then(|_| {
                let mut bytes = Vec::new();
                self.file.read_to_end(&mut bytes).map(|_| bytes)
            })
            .map_err(|error| format!("Could not read {}: {error}", self.path.display()))?;
        self.verify()?;
        Ok(bytes)
    }

    fn write_all_durable(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.verify()?;
        self.file
            .seek(SeekFrom::Start(0))
            .and_then(|_| self.file.set_len(0))
            .and_then(|_| self.file.write_all(bytes))
            .and_then(|_| self.file.sync_all())
            .map_err(|error| format!("Could not write the file durably: {error}"))?;
        self.verify()
    }

    fn identity(&self) -> (&str, &str) {
        (&self.volume_id, &self.inode_key)
    }

    fn file(&self) -> &File {
        &self.file
    }

    fn verify(&self) -> Result<(), String> {
        self.parent.verify()?;
        ensure_no_reparse_components(&self.path)?;
        let current = hangar_fs::inspect_path_identity(&self.path);
        let (opened_volume, opened_inode, opened_is_dir, opened_is_reparse, link_count) =
            opened_handle_identity(&self.file)?;
        if current.inaccessible
            || current.is_reparse
            || current.is_symlink
            || current.volume_id.as_deref() != Some(self.volume_id.as_str())
            || current.inode_key.as_deref() != Some(self.inode_key.as_str())
            || opened_volume != self.volume_id
            || opened_inode != self.inode_key
            || opened_is_dir
            || opened_is_reparse
            || link_count != 1
        {
            return Err(format!(
                "{} changed after it was backed up. Nothing was removed.",
                self.path.display()
            ));
        }
        Ok(())
    }

    fn remove_exact(self) -> Result<(), String> {
        self.verify()?;
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
            };
            let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
            // SAFETY: `file` is the identity-checked handle opened with DELETE
            // access; `disposition` has the exact layout and size requested.
            if unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle() as _,
                    FileDispositionInfo,
                    std::ptr::addr_of!(disposition).cast(),
                    std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            } == 0
            {
                return Err(format!(
                    "Couldn't remove the AI app's project-list file: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let Self { parent, file, .. } = self;
            drop(file);
            parent.sync()?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            // Code Hangar ships on Windows.  Keep the portable test path
            // conservative and revalidate immediately before the unlink.
            fs::remove_file(&self.path).map_err(|error| {
                format!("Couldn't remove the AI app's project-list file: {error}")
            })?;
            self.parent.sync()
        }
    }
}

const DIRECTORY_ACL_TREE_MAX_ENTRIES: usize = 50_000;
const DIRECTORY_ACL_TREE_MAX_DEPTH: usize = 128;
const DIRECTORY_ACL_COMPONENT_MAX_UTF16: usize = 255;
const DIRECTORY_ACL_TREE_MAX_MANIFEST_UNITS: usize = 16 * 1024 * 1024;

#[cfg(windows)]
fn encode_relative_component(component: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    component.encode_wide().collect()
}

#[cfg(not(windows))]
fn encode_relative_component(component: &OsStr) -> Vec<u16> {
    component.to_string_lossy().encode_utf16().collect()
}

#[cfg(windows)]
fn decode_relative_component(component: &[u16]) -> OsString {
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(component)
}

#[cfg(not(windows))]
fn decode_relative_component(component: &[u16]) -> OsString {
    OsString::from(String::from_utf16_lossy(component))
}

fn validate_relative_component(component: &[u16]) -> Result<OsString, String> {
    use std::path::Component;

    if component.is_empty()
        || component.len() > DIRECTORY_ACL_COMPONENT_MAX_UTF16
        || component.iter().any(|unit| {
            *unit == 0 || *unit == b'/' as u16 || *unit == b'\\' as u16 || *unit == b':' as u16
        })
    {
        return Err(
            "The directory Recovery inventory contains an invalid path component.".to_string(),
        );
    }
    let decoded = decode_relative_component(component);
    let mut parts = Path::new(&decoded).components();
    if !matches!(parts.next(), Some(Component::Normal(value)) if value == decoded.as_os_str())
        || parts.next().is_some()
    {
        return Err(
            "The directory Recovery inventory contains an unsafe path component.".to_string(),
        );
    }
    Ok(decoded)
}

fn directory_acl_entry_path(
    root: &Path,
    relative_components_utf16: &[Vec<u16>],
) -> Result<PathBuf, String> {
    if relative_components_utf16.len() > DIRECTORY_ACL_TREE_MAX_DEPTH {
        return Err("The directory Recovery inventory exceeds the supported depth.".to_string());
    }
    let mut path = root.to_path_buf();
    for component in relative_components_utf16 {
        path.push(validate_relative_component(component)?);
    }
    Ok(path)
}

fn validate_directory_acl_snapshot(snapshot: &[DirectoryAclSnapshotEntry]) -> Result<(), String> {
    if snapshot.is_empty() || snapshot.len() > DIRECTORY_ACL_TREE_MAX_ENTRIES {
        return Err("The directory Recovery inventory has an invalid size.".to_string());
    }
    let mut keys = BTreeSet::new();
    let mut roots = 0_usize;
    let mut manifest_units = 0_usize;
    for entry in snapshot {
        if entry.volume_id.is_empty()
            || entry.inode_key.is_empty()
            || entry.volume_id.len() > 128
            || entry.inode_key.len() > 128
        {
            return Err(
                "The directory Recovery inventory is missing an object identity.".to_string(),
            );
        }
        manifest_units = manifest_units
            .checked_add(entry.volume_id.len())
            .and_then(|total| total.checked_add(entry.inode_key.len()))
            .ok_or_else(|| "The directory Recovery inventory is too large.".to_string())?;
        if entry.relative_components_utf16.is_empty() {
            roots += 1;
            if !entry.is_directory {
                return Err("The directory Recovery inventory root is not a directory.".to_string());
            }
        }
        for component in &entry.relative_components_utf16 {
            validate_relative_component(component)?;
            manifest_units = manifest_units
                .checked_add(component.len())
                .ok_or_else(|| "The directory Recovery inventory is too large.".to_string())?;
        }
        #[cfg(windows)]
        {
            let Some(dacl) = entry.windows_dacl.as_deref().filter(|value| {
                !value.is_empty() && value.len() <= 64 * 1024 && value.starts_with("D:")
            }) else {
                return Err(
                    "The directory Recovery inventory is missing a valid Windows DACL.".to_string(),
                );
            };
            manifest_units = manifest_units
                .checked_add(dacl.len())
                .ok_or_else(|| "The directory Recovery inventory is too large.".to_string())?;
        }
        #[cfg(not(windows))]
        if let Some(dacl) = entry.windows_dacl.as_deref() {
            manifest_units = manifest_units
                .checked_add(dacl.len())
                .ok_or_else(|| "The directory Recovery inventory is too large.".to_string())?;
        }
        if manifest_units > DIRECTORY_ACL_TREE_MAX_MANIFEST_UNITS {
            return Err("The directory Recovery inventory is too large.".to_string());
        }
        if !keys.insert(entry.relative_components_utf16.clone()) {
            return Err("The directory Recovery inventory contains a duplicate path.".to_string());
        }
    }
    if roots != 1 {
        return Err("The directory Recovery inventory must contain exactly one root.".to_string());
    }
    Ok(())
}

struct PinnedDirectoryAclEntry {
    snapshot: DirectoryAclSnapshotEntry,
    handle: File,
}

struct PinnedDirectoryAclTree {
    entries: Vec<PinnedDirectoryAclEntry>,
}

#[derive(Debug)]
enum DirectoryPrivatizationError {
    Interrupted(String),
    Apply {
        cause: String,
        attempted: Vec<usize>,
    },
}

impl PinnedDirectoryAclTree {
    fn capture(root: &Path) -> Result<Self, String> {
        let mut pending = vec![(root.to_path_buf(), Vec::<Vec<u16>>::new())];
        let mut entries = Vec::new();
        while let Some((path, relative)) = pending.pop() {
            if entries.len() >= DIRECTORY_ACL_TREE_MAX_ENTRIES {
                return Err(format!(
                    "Code Hangar won't remove {} because its Recovery ACL inventory exceeds {DIRECTORY_ACL_TREE_MAX_ENTRIES} objects.",
                    root.display()
                ));
            }
            if relative.len() > DIRECTORY_ACL_TREE_MAX_DEPTH {
                return Err(format!(
                    "Code Hangar won't remove {} because its folder depth exceeds {DIRECTORY_ACL_TREE_MAX_DEPTH}.",
                    root.display()
                ));
            }
            let entry = Self::open_and_capture(&path, relative)?;
            if entry.snapshot.is_directory {
                let mut children = fs::read_dir(&path)
                    .map_err(|error| format!("Could not inventory {}: {error}", path.display()))?
                    .map(|child| {
                        let child = child.map_err(|error| {
                            format!("Could not inventory {}: {error}", path.display())
                        })?;
                        let name = child.file_name();
                        let encoded = encode_relative_component(&name);
                        validate_relative_component(&encoded)?;
                        let mut child_relative = entry.snapshot.relative_components_utf16.clone();
                        child_relative.push(encoded);
                        Ok((child.path(), child_relative))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                children.sort_by(|left, right| left.1.cmp(&right.1));
                pending.extend(children.into_iter().rev());
            }
            entries.push(entry);
        }
        entries.sort_by(|left, right| {
            left.snapshot
                .relative_components_utf16
                .cmp(&right.snapshot.relative_components_utf16)
        });
        let tree = Self { entries };
        validate_directory_acl_snapshot(&tree.snapshot())?;
        tree.verify_complete_at(root)?;
        Ok(tree)
    }

    fn open_from_snapshot(
        root: &Path,
        snapshot: &[DirectoryAclSnapshotEntry],
    ) -> Result<Self, String> {
        validate_directory_acl_snapshot(snapshot)?;
        let mut ordered = snapshot.to_vec();
        ordered.sort_by(|left, right| {
            left.relative_components_utf16
                .len()
                .cmp(&right.relative_components_utf16.len())
                .then_with(|| {
                    left.relative_components_utf16
                        .cmp(&right.relative_components_utf16)
                })
        });
        let mut entries = Vec::with_capacity(ordered.len());
        for expected in ordered {
            let path = directory_acl_entry_path(root, &expected.relative_components_utf16)?;
            let actual = Self::open_and_capture(&path, expected.relative_components_utf16.clone())?;
            if actual.snapshot.volume_id != expected.volume_id
                || actual.snapshot.inode_key != expected.inode_key
                || actual.snapshot.is_directory != expected.is_directory
            {
                return Err(format!(
                    "{} is no longer the exact object recorded in the directory Recovery inventory.",
                    path.display()
                ));
            }
            entries.push(PinnedDirectoryAclEntry {
                snapshot: expected,
                handle: actual.handle,
            });
        }
        let tree = Self { entries };
        tree.verify_complete_at(root)?;
        Ok(tree)
    }

    fn open_and_capture(
        path: &Path,
        relative_components_utf16: Vec<Vec<u16>>,
    ) -> Result<PinnedDirectoryAclEntry, String> {
        ensure_no_reparse_components(path)?;
        let metadata = fs::symlink_metadata(path)
            .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() || (!metadata.is_dir() && !metadata.is_file()) {
            return Err(format!(
                "Code Hangar won't move {} because the folder tree contains a link or unsupported object.",
                path.display()
            ));
        }
        let expected = hangar_fs::inspect_path_identity(path);
        let volume_id = expected
            .volume_id
            .filter(|_| !expected.inaccessible && !expected.is_reparse && !expected.is_symlink)
            .ok_or_else(|| format!("Could not prove the identity of {}", path.display()))?;
        let inode_key = expected
            .inode_key
            .ok_or_else(|| format!("Could not prove the identity of {}", path.display()))?;
        let is_directory = metadata.is_dir();

        let mut options = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const READ_CONTROL: u32 = 0x0002_0000;
            const WRITE_DAC: u32 = 0x0004_0000;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0000_0007;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            let mut access = FILE_READ_ATTRIBUTES | READ_CONTROL | WRITE_DAC | SYNCHRONIZE;
            if is_directory {
                access |= FILE_LIST_DIRECTORY;
            }
            let mut flags = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;
            if is_directory {
                flags |= FILE_FLAG_BACKUP_SEMANTICS;
            }
            options
                .access_mode(access)
                // Descendant handles must permit the already-open root to be
                // renamed. Their identities remain pinned and are rechecked at
                // both names before ACL changes and after the rename.
                .share_mode(FILE_SHARE_READ_WRITE_DELETE)
                .custom_flags(flags);
        }
        #[cfg(not(windows))]
        options.read(true);
        let handle = options.open(path).map_err(|error| {
            format!(
                "Could not pin {} for private Recovery: {error}",
                path.display()
            )
        })?;
        let (opened_volume, opened_inode, opened_is_directory, opened_is_reparse, link_count) =
            opened_handle_identity(&handle)?;
        if opened_volume != volume_id
            || opened_inode != inode_key
            || opened_is_directory != is_directory
            || opened_is_reparse
            || (!is_directory && link_count != 1)
        {
            return Err(format!(
                "{} changed while Code Hangar was pinning its Recovery ACL inventory.",
                path.display()
            ));
        }
        let windows_dacl = hangar_fs::capture_windows_dacl_sddl(&handle).map_err(|error| {
            format!(
                "Could not capture the permissions for {}: {error}",
                path.display()
            )
        })?;
        Ok(PinnedDirectoryAclEntry {
            snapshot: DirectoryAclSnapshotEntry {
                relative_components_utf16,
                volume_id,
                inode_key,
                is_directory,
                windows_dacl,
            },
            handle,
        })
    }

    fn snapshot(&self) -> Vec<DirectoryAclSnapshotEntry> {
        self.entries
            .iter()
            .map(|entry| entry.snapshot.clone())
            .collect()
    }

    fn root_identity(&self) -> Result<(&str, &str), String> {
        self.entries
            .iter()
            .find(|entry| entry.snapshot.relative_components_utf16.is_empty())
            .map(|entry| {
                (
                    entry.snapshot.volume_id.as_str(),
                    entry.snapshot.inode_key.as_str(),
                )
            })
            .ok_or_else(|| "The directory ACL inventory has no root object.".to_string())
    }

    fn verify_entry_at(&self, root: &Path, entry: &PinnedDirectoryAclEntry) -> Result<(), String> {
        let path = directory_acl_entry_path(root, &entry.snapshot.relative_components_utf16)?;
        ensure_no_reparse_components(&path)?;
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("Could not verify {}: {error}", path.display()))?;
        let current = hangar_fs::inspect_path_identity(&path);
        let (volume, inode, is_directory, is_reparse, link_count) =
            opened_handle_identity(&entry.handle)?;
        if current.inaccessible
            || current.is_reparse
            || current.is_symlink
            || current.volume_id.as_deref() != Some(entry.snapshot.volume_id.as_str())
            || current.inode_key.as_deref() != Some(entry.snapshot.inode_key.as_str())
            || volume != entry.snapshot.volume_id
            || inode != entry.snapshot.inode_key
            || metadata.is_dir() != entry.snapshot.is_directory
            || is_directory != entry.snapshot.is_directory
            || is_reparse
            || (!entry.snapshot.is_directory && link_count != 1)
        {
            return Err(format!(
                "{} no longer matches the exact object in the directory Recovery inventory.",
                path.display()
            ));
        }
        Ok(())
    }

    fn inventory_paths(root: &Path) -> Result<BTreeSet<Vec<Vec<u16>>>, String> {
        let mut pending = vec![(root.to_path_buf(), Vec::<Vec<u16>>::new())];
        let mut paths = BTreeSet::new();
        while let Some((path, relative)) = pending.pop() {
            if paths.len() >= DIRECTORY_ACL_TREE_MAX_ENTRIES {
                return Err(
                    "The live directory exceeds the recorded Recovery inventory limit.".to_string(),
                );
            }
            let metadata = fs::symlink_metadata(&path)
                .map_err(|error| format!("Could not inventory {}: {error}", path.display()))?;
            let identity = hangar_fs::inspect_path_identity(&path);
            if metadata.file_type().is_symlink()
                || (!metadata.is_dir() && !metadata.is_file())
                || identity.inaccessible
                || identity.is_reparse
                || identity.is_symlink
            {
                return Err(format!(
                    "The directory tree contains an unsafe or inaccessible object at {}.",
                    path.display()
                ));
            }
            if !paths.insert(relative.clone()) {
                return Err("The live directory inventory contains a duplicate path.".to_string());
            }
            if metadata.is_dir() {
                let mut children = fs::read_dir(&path)
                    .map_err(|error| format!("Could not inventory {}: {error}", path.display()))?
                    .map(|child| {
                        let child = child.map_err(|error| {
                            format!("Could not inventory {}: {error}", path.display())
                        })?;
                        let encoded = encode_relative_component(&child.file_name());
                        validate_relative_component(&encoded)?;
                        let mut child_relative = relative.clone();
                        child_relative.push(encoded);
                        if child_relative.len() > DIRECTORY_ACL_TREE_MAX_DEPTH {
                            return Err(
                                "The live directory exceeds the Recovery depth limit.".to_string()
                            );
                        }
                        Ok((child.path(), child_relative))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                children.sort_by(|left, right| left.1.cmp(&right.1));
                pending.extend(children.into_iter().rev());
            }
        }
        Ok(paths)
    }

    fn verify_complete_at(&self, root: &Path) -> Result<(), String> {
        let expected = self
            .entries
            .iter()
            .map(|entry| entry.snapshot.relative_components_utf16.clone())
            .collect::<BTreeSet<_>>();
        let actual = Self::inventory_paths(root)?;
        if actual != expected {
            return Err(format!(
                "{} changed after its directory Recovery inventory was pinned.",
                root.display()
            ));
        }
        for entry in &self.entries {
            self.verify_entry_at(root, entry)?;
        }
        Ok(())
    }

    fn verify_private_at(&self, root: &Path) -> Result<(), String> {
        self.verify_complete_at(root)?;
        for entry in &self.entries {
            let private = hangar_fs::windows_dacl_is_current_user_private(
                &entry.handle,
                entry.snapshot.is_directory,
            )
            .map_err(|error| format!("Could not verify a private Recovery DACL: {error}"))?;
            if !private {
                let path =
                    directory_acl_entry_path(root, &entry.snapshot.relative_components_utf16)?;
                return Err(format!(
                    "{} is not private enough to enter or leave Recovery.",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    fn apply_private_at(&self, root: &Path) -> Result<(), DirectoryPrivatizationError> {
        let mut attempted = Vec::new();
        if let Err(cause) = self.verify_complete_at(root) {
            return Err(DirectoryPrivatizationError::Apply { cause, attempted });
        }
        let mut order = (0..self.entries.len()).collect::<Vec<_>>();
        order.sort_by(|left, right| {
            self.entries[*right]
                .snapshot
                .relative_components_utf16
                .len()
                .cmp(&self.entries[*left].snapshot.relative_components_utf16.len())
                .then_with(|| {
                    self.entries[*left]
                        .snapshot
                        .relative_components_utf16
                        .cmp(&self.entries[*right].snapshot.relative_components_utf16)
                })
        });
        for index in order {
            let entry = &self.entries[index];
            if let Err(cause) = self.verify_entry_at(root, entry) {
                return Err(DirectoryPrivatizationError::Apply { cause, attempted });
            }
            let original_dacl_matches =
                match entry.snapshot.windows_dacl.as_deref() {
                    Some(saved) => hangar_fs::windows_dacl_matches_sddl(&entry.handle, saved)
                        .map_err(|error| DirectoryPrivatizationError::Apply {
                            cause: format!(
                                "Could not compare a directory DACL before privatization: {error}"
                            ),
                            attempted: attempted.clone(),
                        })?,
                    None => true,
                };
            if !original_dacl_matches {
                return Err(DirectoryPrivatizationError::Apply {
                    cause: "A directory permission changed after its Recovery pre-image was captured. Nothing else was moved."
                        .to_string(),
                    attempted,
                });
            }
            // Once SetKernelObjectSecurity is attempted its outcome is treated
            // as a mutation even if the API reports an error; rollback must
            // include this exact handle before its journal can be retired.
            attempted.push(index);
            if let Err(error) = hangar_fs::apply_current_user_private_dacl(
                &entry.handle,
                entry.snapshot.is_directory,
            ) {
                return Err(DirectoryPrivatizationError::Apply {
                    cause: format!("Could not make a directory Recovery object private: {error}"),
                    attempted,
                });
            }
            match hangar_fs::windows_dacl_is_current_user_private(
                &entry.handle,
                entry.snapshot.is_directory,
            ) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(DirectoryPrivatizationError::Apply {
                        cause: "Windows did not retain a private Recovery DACL.".to_string(),
                        attempted,
                    });
                }
                Err(error) => {
                    return Err(DirectoryPrivatizationError::Apply {
                        cause: error.to_string(),
                        attempted,
                    });
                }
            }
            if take_removal_fault(RemovalFaultPoint::DuringDirectoryPrivatization) {
                return Err(DirectoryPrivatizationError::Interrupted(
                    "test interruption during directory privatization".to_string(),
                ));
            }
            if take_removal_fault(RemovalFaultPoint::DirectoryPrivatizationFailure) {
                return Err(DirectoryPrivatizationError::Apply {
                    cause: "test failure during directory privatization".to_string(),
                    attempted,
                });
            }
        }
        if let Err(cause) = self.verify_private_at(root) {
            return Err(DirectoryPrivatizationError::Apply { cause, attempted });
        }
        Ok(())
    }

    /// Roll back only handles on which privatization was attempted. Objects
    /// whose DACL changed independently after capture are never overwritten by
    /// an ordinary failed removal. The journal can be retired only after every
    /// attempted handle has exact-DACL readback and the tree identities remain
    /// complete at the original name.
    fn rollback_private_attempts_at(&self, root: &Path, attempted: &[usize]) -> Result<(), String> {
        self.verify_complete_at(root)?;
        let mut order = attempted.to_vec();
        order.sort_unstable();
        order.dedup();
        if order.iter().any(|index| *index >= self.entries.len()) {
            return Err("The directory ACL rollback inventory is invalid.".to_string());
        }
        order.sort_by(|left, right| {
            self.entries[*left]
                .snapshot
                .relative_components_utf16
                .len()
                .cmp(
                    &self.entries[*right]
                        .snapshot
                        .relative_components_utf16
                        .len(),
                )
                .then_with(|| {
                    self.entries[*left]
                        .snapshot
                        .relative_components_utf16
                        .cmp(&self.entries[*right].snapshot.relative_components_utf16)
                })
        });
        for index in &order {
            let entry = &self.entries[*index];
            self.verify_entry_at(root, entry)?;
            if let Some(saved) = entry.snapshot.windows_dacl.as_deref() {
                hangar_fs::apply_windows_dacl_sddl(&entry.handle, saved).map_err(|error| {
                    format!("Could not roll back a directory-tree DACL: {error}")
                })?;
            }
        }
        self.verify_complete_at(root)?;
        for index in order {
            let entry = &self.entries[index];
            if let Some(saved) = entry.snapshot.windows_dacl.as_deref() {
                if !hangar_fs::windows_dacl_matches_sddl(&entry.handle, saved)
                    .map_err(|error| format!("Could not verify a rolled-back DACL: {error}"))?
                {
                    return Err(
                        "Windows did not retain an exact rolled-back directory DACL.".to_string(),
                    );
                }
            }
        }
        Ok(())
    }

    /// Restore parent DACLs before child DACLs. This prevents a late parent
    /// inheritance update from changing a child after its exact pre-image has
    /// already been restored. Each handle write performs an exact readback.
    fn restore_saved_at(&self, root: &Path) -> Result<(), String> {
        self.verify_complete_at(root)?;
        let mut order = (0..self.entries.len()).collect::<Vec<_>>();
        order.sort_by(|left, right| {
            self.entries[*left]
                .snapshot
                .relative_components_utf16
                .len()
                .cmp(
                    &self.entries[*right]
                        .snapshot
                        .relative_components_utf16
                        .len(),
                )
                .then_with(|| {
                    self.entries[*left]
                        .snapshot
                        .relative_components_utf16
                        .cmp(&self.entries[*right].snapshot.relative_components_utf16)
                })
        });
        for index in order {
            let entry = &self.entries[index];
            self.verify_entry_at(root, entry)?;
            if let Some(saved) = entry.snapshot.windows_dacl.as_deref() {
                hangar_fs::apply_windows_dacl_sddl(&entry.handle, saved).map_err(|error| {
                    format!("Could not restore a saved directory-tree DACL: {error}")
                })?;
            }
        }
        self.verify_saved_at(root)
    }

    fn verify_saved_at(&self, root: &Path) -> Result<(), String> {
        self.verify_complete_at(root)?;
        for entry in &self.entries {
            let matches = match entry.snapshot.windows_dacl.as_deref() {
                Some(saved) => hangar_fs::windows_dacl_matches_sddl(&entry.handle, saved)
                    .map_err(|error| format!("Could not verify a restored DACL: {error}"))?,
                None => true,
            };
            if !matches {
                let path =
                    directory_acl_entry_path(root, &entry.snapshot.relative_components_utf16)?;
                return Err(format!(
                    "Windows did not restore the exact recorded DACL for {}.",
                    path.display()
                ));
            }
        }
        Ok(())
    }
}

/// The exact directory selected for a whole-directory removal.  Both its
/// current parent and the recovery destination stay pinned while Windows gives
/// this already-open directory a name relative to the recovery handle.
struct PinnedRemovalDirectory {
    path: PathBuf,
    parent: PinnedExternalDirectory,
    directory: PinnedExternalDirectory,
}

impl PinnedRemovalDirectory {
    fn open(path: &Path) -> Result<Self, String> {
        let parent_path = path
            .parent()
            .ok_or_else(|| "The folder to remove has no parent folder.".to_string())?;
        let parent = PinnedExternalDirectory::open(parent_path, false, false)?;
        let directory = PinnedExternalDirectory::open(path, true, false)?;
        parent.verify()?;
        directory.verify()?;
        Ok(Self {
            path: path.to_path_buf(),
            parent,
            directory,
        })
    }

    fn move_exact(
        &self,
        destination: &PinnedExternalDirectory,
        destination_name: &str,
    ) -> Result<(), String> {
        self.parent.verify()?;
        self.directory.verify()?;
        destination.verify()?;
        rename_open_directory_no_replace(
            &self.directory.handle,
            &self.path,
            destination,
            destination_name,
        )
        .map_err(|error| {
            format!(
                "Couldn't move the identity-bound AI app folder without replacing another entry. Both folders must be on the same drive, and the AI app must be closed so it isn't using the folder: {error}"
            )
        })?;
        destination.sync()?;
        self.parent.sync()?;
        Ok(())
    }
}

#[cfg(windows)]
fn rename_open_directory_no_replace(
    directory: &File,
    _source: &Path,
    destination: &PinnedExternalDirectory,
    destination_name: &str,
) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;
    const FILE_RENAME_INFORMATION: i32 = 10;
    const ERROR_FILE_EXISTS: i32 = 80;
    const ERROR_ALREADY_EXISTS: i32 = 183;
    #[repr(C)]
    struct IoStatusBlock {
        status: isize,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSetInformationFile(
            file_handle: HANDLE,
            io_status_block: *mut IoStatusBlock,
            file_information: *const core::ffi::c_void,
            length: u32,
            file_information_class: i32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    if destination_name.is_empty() || destination_name.contains(['\\', '/', ':']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a recovery name must be a plain name",
        ));
    }
    let name: Vec<u16> = destination_name.encode_utf16().collect();
    let header = std::mem::size_of::<FILE_RENAME_INFO>();
    let name_bytes = name.len() * 2;
    let total = header + name_bytes;
    let mut buffer = vec![0u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buffer` is aligned and large enough for the fixed header plus
    // the UTF-16 name. Both handles stay open for the call.
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = destination.handle.as_raw_handle() as _;
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
    }
    let mut status_block = IoStatusBlock {
        status: 0,
        information: 0,
    };
    // SAFETY: the handles and initialized rename buffer meet
    // NtSetInformationFile's FileRenameInformation contract.
    let status = unsafe {
        NtSetInformationFile(
            directory.as_raw_handle() as _,
            &mut status_block,
            info.cast(),
            total as u32,
            FILE_RENAME_INFORMATION,
        )
    };
    if status < 0 {
        // SAFETY: this only translates the returned status value.
        let code = unsafe { RtlNtStatusToDosError(status) };
        let error = std::io::Error::from_raw_os_error(code as i32);
        return Err(match error.raw_os_error() {
            Some(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS) => std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "a recovery entry already has that name",
            ),
            _ => error,
        });
    }
    Ok(())
}

#[cfg(not(windows))]
fn rename_open_directory_no_replace(
    _directory: &File,
    source: &Path,
    destination: &PinnedExternalDirectory,
    destination_name: &str,
) -> std::io::Result<()> {
    if destination_name.is_empty() || destination_name.contains(['\\', '/']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a recovery name must be a plain name",
        ));
    }
    let target = destination.path.join(destination_name);
    if target.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "a recovery entry already has that name",
        ));
    }
    fs::rename(source, target)
}

/// Pin an existing SQLite file and its parent while SQLite opens and uses the
/// pathname.  The lightweight file handle permits SQLite reads/writes but
/// deliberately withholds delete sharing, so a hostile process cannot replace
/// the checked database between validation and `Connection::open`.
struct PinnedSqlitePath {
    path: PathBuf,
    volume_id: String,
    inode_key: String,
    _parent: PinnedExternalDirectory,
    file: File,
}

impl PinnedSqlitePath {
    fn open(path: &Path) -> Result<Self, String> {
        let parent_path = path
            .parent()
            .ok_or_else(|| "The database has no parent folder.".to_string())?;
        let parent = PinnedExternalDirectory::open_sqlite_parent(parent_path)?;
        ensure_no_reparse_components(path)?;
        let expected = hangar_fs::inspect_path_identity(path);
        let volume_id = expected
            .volume_id
            .clone()
            .filter(|_| {
                !expected.inaccessible
                    && !expected.is_reparse
                    && !expected.is_symlink
                    && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
            })
            .ok_or_else(|| format!("Could not pin the database at {}", path.display()))?;
        let inode_key = expected
            .inode_key
            .clone()
            .ok_or_else(|| format!("Could not verify the database at {}", path.display()))?;
        let mut options = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
            const SYNCHRONIZE: u32 = 0x0010_0000;
            const FILE_SHARE_READ_WRITE: u32 = 0x0000_0003;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
            options
                .access_mode(FILE_READ_ATTRIBUTES | SYNCHRONIZE)
                .share_mode(FILE_SHARE_READ_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        #[cfg(not(windows))]
        {
            options.read(true);
        }
        let file = options
            .open(path)
            .map_err(|error| format!("Could not pin {}: {error}", path.display()))?;
        let (opened_volume, opened_inode, opened_is_dir, opened_is_reparse, _) =
            opened_handle_identity(&file)?;
        if opened_is_dir
            || opened_is_reparse
            || opened_volume != volume_id
            || opened_inode != inode_key
        {
            return Err(format!(
                "{} changed before its database could be opened. Nothing was changed.",
                path.display()
            ));
        }
        parent.verify()?;
        let guard = Self {
            path: path.to_path_buf(),
            volume_id,
            inode_key,
            _parent: parent,
            file,
        };
        guard.verify()?;
        Ok(guard)
    }

    fn verify(&self) -> Result<(), String> {
        ensure_no_reparse_components(&self.path)?;
        let current = hangar_fs::inspect_path_identity(&self.path);
        let (opened_volume, opened_inode, opened_is_dir, opened_is_reparse, _) =
            opened_handle_identity(&self.file)?;
        if current.inaccessible
            || current.is_reparse
            || current.is_symlink
            || current.volume_id.as_deref() != Some(self.volume_id.as_str())
            || current.inode_key.as_deref() != Some(self.inode_key.as_str())
            || opened_volume != self.volume_id
            || opened_inode != self.inode_key
            || opened_is_dir
            || opened_is_reparse
        {
            return Err(format!(
                "{} changed while its database was open. Recovery was left intact.",
                self.path.display()
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn opened_handle_identity(file: &File) -> Result<(String, String, bool, bool, u32), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns an open handle and `info` is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(format!(
            "Could not inspect an opened filesystem object: {}",
            std::io::Error::last_os_error()
        ));
    }
    let inode = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let attributes = info.dwFileAttributes;
    Ok((
        info.dwVolumeSerialNumber.to_string(),
        inode.to_string(),
        attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        attributes
            & (FILE_ATTRIBUTE_REPARSE_POINT
                | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0,
        info.nNumberOfLinks,
    ))
}

#[cfg(not(windows))]
fn opened_handle_identity(file: &File) -> Result<(String, String, bool, bool, u32), String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Could not inspect an opened filesystem object: {error}"))?;
    Ok((
        metadata.dev().to_string(),
        metadata.ino().to_string(),
        metadata.is_dir(),
        metadata.file_type().is_symlink(),
        metadata.nlink() as u32,
    ))
}

/// Removal backups are always created as direct children of the pinned Recovery
/// folder. A textual prefix check accepts `backup_dir\..\victim`, which could
/// otherwise be read and later deleted through a forged manifest.
fn checked_removal_backup_path(
    record: &AppRemovalRecord,
    backup_dir: &Path,
) -> Result<PathBuf, String> {
    use std::path::Component;

    let backup = PathBuf::from(&record.backup_path);
    let original = Path::new(&record.original_path);
    let valid_components = backup.is_absolute()
        && !backup
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir));
    if !valid_components || backup.parent() != Some(backup_dir) {
        return Err("skipped a backup outside the backup folder".to_string());
    }
    let original_name = original.file_name().and_then(|name| name.to_str());
    let backup_name = backup.file_name().and_then(|name| name.to_str());
    let expected_prefix = format!("{}-", record.app);
    let named_for_record = backup_name
        .and_then(|name| name.strip_prefix(&expected_prefix))
        .and_then(|suffix| suffix.split_once('-'))
        .is_some_and(|(stamp, name)| {
            !stamp.is_empty()
                && stamp.bytes().all(|byte| byte.is_ascii_digit())
                && Some(name) == original_name
        });
    if !named_for_record {
        return Err("skipped an invalid backup name in the recovery record".to_string());
    }
    // `ensure_no_reparse_components` refuses a link, junction or other reparse point in the backup
    // path *and every ancestor of it*, without following any of them. That already proves the
    // parent chain leads to the recovery folder, so the canonicalize comparison this used to do
    // added nothing but a check/use split: canonicalize follows reparse points, so a swap between
    // that call and the later pinned open would have been measured against a path that no longer
    // described what gets opened. The caller still opens this path with a no-follow handle and
    // checks the recorded volume and file identity against it.
    ensure_no_reparse_components(&backup)?;
    Ok(backup)
}

fn expected_backup_identity(record: &AppRemovalRecord) -> Result<(&str, &str), String> {
    match (
        record.backup_volume_id.as_deref(),
        record.backup_inode_key.as_deref(),
    ) {
        (Some(volume), Some(inode)) if !volume.is_empty() && !inode.is_empty() => {
            Ok((volume, inode))
        }
        _ => Err(format!(
            "Recovery cannot prove the identity of the old backup for {}. It was kept for manual review and nothing was restored or removed.",
            record.original_path
        )),
    }
}

fn verify_backup_identity(
    record: &AppRemovalRecord,
    actual_volume: &str,
    actual_inode: &str,
) -> Result<(), String> {
    let (expected_volume, expected_inode) = expected_backup_identity(record)?;
    if actual_volume != expected_volume || actual_inode != expected_inode {
        return Err(format!(
            "The Recovery backup for {} is no longer the exact object that Code Hangar recorded. It was kept and nothing was restored or removed.",
            record.original_path
        ));
    }
    Ok(())
}

fn open_verified_file_backup(
    record: &AppRemovalRecord,
    backup: &Path,
) -> Result<(PinnedRemovalFile, Vec<u8>), String> {
    let expected_hash = record.backup_blake3.as_deref().ok_or_else(|| {
        format!(
            "Recovery cannot prove the contents of the old backup for {}. It was kept for manual review and nothing was restored or removed.",
            record.original_path
        )
    })?;
    let mut pinned = PinnedRemovalFile::open(backup)?;
    let (volume, inode) = pinned.identity();
    verify_backup_identity(record, volume, inode)?;
    let bytes = pinned.read_all()?;
    if blake3::hash(&bytes).to_hex().as_str() != expected_hash {
        return Err(format!(
            "The Recovery backup for {} no longer matches its recorded pre-image. It was kept and nothing was restored or removed.",
            record.original_path
        ));
    }
    pinned.verify()?;
    Ok((pinned, bytes))
}

fn verify_directory_backup_identity(
    record: &AppRemovalRecord,
    pinned: &PinnedRemovalDirectory,
) -> Result<(), String> {
    pinned.parent.verify()?;
    pinned.directory.verify()?;
    verify_backup_identity(
        record,
        &pinned.directory.volume_id,
        &pinned.directory.inode_key,
    )
}

fn validated_directory_acl_snapshot(
    record: &AppRemovalRecord,
) -> Result<Option<&[DirectoryAclSnapshotEntry]>, String> {
    let Some(snapshot) = record.directory_acl_tree.as_deref() else {
        return Ok(None);
    };
    if record.kind != "dir" {
        return Err(
            "A directory ACL Recovery inventory is attached to a non-directory record.".to_string(),
        );
    }
    validate_directory_acl_snapshot(snapshot)?;
    let root = snapshot
        .iter()
        .find(|entry| entry.relative_components_utf16.is_empty())
        .ok_or_else(|| "The directory ACL Recovery inventory has no root.".to_string())?;
    let (expected_volume, expected_inode) = expected_backup_identity(record)?;
    if root.volume_id != expected_volume || root.inode_key != expected_inode {
        return Err(
            "The directory ACL Recovery inventory root does not match the recorded backup identity."
                .to_string(),
        );
    }
    Ok(Some(snapshot))
}

// ----- backup primitives ---------------------------------------------------------------

/// A collision-proof backup path: `<app>-<nanos>-<name>` inside `backup_dir`.
fn unique_backup_path(app: &str, name: &str, backup_dir: &Path) -> PathBuf {
    backup_dir.join(format!("{app}-{}-{name}", nanos()))
}

/// Journal and apply one surgical shared-config edit while retaining the exact
/// complete pre-image. The target handle is opened and compared before the
/// backup is made, then remains held through journal durability, write,
/// readback and any ordinary rollback. A process/power loss can therefore
/// leave only two durable companions: the possibly torn target and the exact,
/// identity-bound Recovery copy that can repair it.
fn apply_config_write_with_preimage(
    path: &Path,
    app: &str,
    backup_dir: &Path,
    original: &[u8],
    applied: &[u8],
    mut records: Vec<AppRemovalRecord>,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    if records.is_empty() {
        return Ok(records);
    }
    ensure_no_reparse_components(path)?;
    let mut target = open_cas_target(path, original).map_err(|error| error.to_string())?;
    let target_volume_id = target.volume_id.clone();
    let target_inode_key = target.file_id.clone();

    let backup_guard = checked_backup_dir(backup_dir)?;
    backup_guard.verify()?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The shared config file has no local filename.".to_string())?;
    let backup_path = unique_backup_path(app, file_name, backup_dir);
    ensure_not_reparse(&backup_path)?;
    let mut backup = PinnedRemovalFile::create_new(&backup_path, NewRemovalFileDacl::Private)?;
    if let Err(error) = backup.write_all_durable(original) {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup_error) => format!(
                "{error} The incomplete config pre-image could not be removed safely: {cleanup_error}"
            ),
        });
    }
    let reread = match backup.read_all() {
        Ok(bytes) => bytes,
        Err(error) => {
            let cleanup = backup.remove_exact();
            return Err(match cleanup {
                Ok(()) => error,
                Err(cleanup_error) => format!(
                    "{error} The unverified config pre-image could not be removed safely: {cleanup_error}"
                ),
            });
        }
    };
    if reread != original {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => "The complete config pre-image did not verify.".to_string(),
            Err(cleanup_error) => format!(
                "The complete config pre-image did not verify, and it could not be removed safely: {cleanup_error}"
            ),
        });
    }
    if let Err(error) = backup_guard.sync() {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup_error) => format!(
                "{error} The non-durable config pre-image could not be removed safely: {cleanup_error}"
            ),
        });
    }
    let (backup_volume_id, backup_inode_key) = backup.identity();
    let backup_volume_id = backup_volume_id.to_string();
    let backup_inode_key = backup_inode_key.to_string();
    let backup_blake3 = blake3::hash(original).to_hex().to_string();
    let applied_blake3 = blake3::hash(applied).to_hex().to_string();
    let kept_top_level_keys = crate::start_over::settings_top_level_keys(&records[0].kind, applied);
    let kept_projects_count =
        Some(crate::start_over::settings_projects_count(&records[0].kind, applied).unwrap_or(0));
    for record in &mut records {
        record.backup_path = backup_path.display().to_string();
        record.backup_blake3 = Some(backup_blake3.clone());
        record.backup_volume_id = Some(backup_volume_id.clone());
        record.backup_inode_key = Some(backup_inode_key.clone());
        record.config_write = Some(ConfigWriteRecovery {
            target_volume_id: target_volume_id.clone(),
            target_inode_key: target_inode_key.clone(),
            applied_blake3: applied_blake3.clone(),
            kept_top_level_keys: kept_top_level_keys.clone(),
            kept_projects_count,
        });
    }

    if let Err(error) = journal.prepare(&records) {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup_error) => format!(
                "{error} The unjournaled config pre-image could not be removed safely: {cleanup_error}"
            ),
        });
    }
    // This represents abrupt process death. The durable journal and pre-image
    // deliberately stay; no in-process cleanup is a valid crash simulation.
    test_removal_fault(RemovalFaultPoint::AfterJournal)?;

    if let Err(failure) = replace_opened_cas(path, &mut target, applied, original) {
        let cause = failure.to_string();
        if failure.is_definitely_unapplied() {
            if let Err(cancel_error) = journal.cancel_unapplied(&records) {
                return Err(format!(
                    "{cause} The target was rolled back, but Recovery kept its verified full pre-image because the journal could not be retired: {cancel_error}"
                ));
            }
            return match backup.remove_exact() {
                Ok(()) => Err(cause),
                Err(cleanup_error) => Err(format!(
                    "{cause} The unused config pre-image could not be removed safely: {cleanup_error}"
                )),
            };
        }
        return Err(format!(
            "{cause} Recovery kept the verified complete config pre-image because the final external state could not be proven."
        ));
    }
    test_removal_fault(RemovalFaultPoint::AfterExternalChange)?;
    backup.verify()?;
    Ok(records)
}

/// Back up a single FILE (verified byte-for-byte), then delete the original. A failure at
/// any point leaves the original intact.
#[cfg(test)]
fn backup_and_remove_file(
    registry_file: &Path,
    app: &str,
    backup_dir: &Path,
) -> Result<AppRemovalRecord, String> {
    let original = fs::read(registry_file)
        .map_err(|err| format!("Could not read {}: {err}", registry_file.display()))?;
    let mut journal = NoopRemovalJournal;
    backup_and_remove_file_expected_with_journal(
        registry_file,
        app,
        backup_dir,
        &original,
        &mut journal,
    )
}

#[cfg(test)]
fn backup_and_remove_file_expected(
    registry_file: &Path,
    app: &str,
    backup_dir: &Path,
    original: &[u8],
) -> Result<AppRemovalRecord, String> {
    let mut journal = NoopRemovalJournal;
    backup_and_remove_file_expected_with_journal(
        registry_file,
        app,
        backup_dir,
        original,
        &mut journal,
    )
}

fn backup_and_remove_file_expected_with_journal(
    registry_file: &Path,
    app: &str,
    backup_dir: &Path,
    original: &[u8],
    journal: &mut dyn RemovalJournal,
) -> Result<AppRemovalRecord, String> {
    // Full-ancestor reparse check (matching backup_and_remove_dir + restore): refuse if ANY
    // path component is a symlink/junction, so a redirected ancestor can't make us delete a
    // file outside the intended registry location. The leaf-only check missed that.
    ensure_no_reparse_components(registry_file)?;
    let backup_guard = checked_backup_dir(backup_dir)?;
    backup_guard.verify()?;
    let mut source = PinnedRemovalFile::open(registry_file)?;
    let pinned_original = source.read_all()?;
    if pinned_original != original {
        return Err(format!(
            "{} changed before Code Hangar could pin it. Nothing was removed. Close the app or try again.",
            registry_file.display()
        ));
    }
    let file_name = registry_file
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The file to back up has no name.".to_string())?;
    let backup_path = unique_backup_path(app, file_name, backup_dir);
    ensure_not_reparse(&backup_path)?;
    let original_windows_dacl = hangar_fs::capture_windows_dacl_sddl(source.file())
        .map_err(|error| format!("Could not preserve the source file permissions: {error}"))?;

    let mut backup = PinnedRemovalFile::create_new(&backup_path, NewRemovalFileDacl::Private)?;
    if let Err(error) = backup.write_all_durable(original) {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup_error) => format!(
                "{error} The incomplete recovery copy could not be removed safely: {cleanup_error}"
            ),
        });
    }
    let reread = match backup.read_all() {
        Ok(bytes) => bytes,
        Err(error) => {
            let cleanup = backup.remove_exact();
            return Err(match cleanup {
                Ok(()) => format!("Could not verify the backup: {error}"),
                Err(cleanup_error) => format!(
                    "Could not verify the backup: {error} The unverified recovery copy could not be removed safely: {cleanup_error}"
                ),
            });
        }
    };
    if reread != original {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => "The backup did not verify.".to_string(),
            Err(cleanup_error) => format!(
                "The backup did not verify, and its recovery copy could not be removed safely: {cleanup_error}"
            ),
        });
    }
    if let Err(error) = backup_guard.sync() {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => format!(
                "The backup bytes verified, but its directory entry could not be made durable: {error}"
            ),
            Err(cleanup_error) => format!(
                "The backup directory entry could not be made durable ({error}), and its recovery copy could not be removed safely: {cleanup_error}"
            ),
        });
    }
    let (backup_volume_id, backup_inode_key) = backup.identity();
    let record = AppRemovalRecord {
        app: app.to_string(),
        original_path: registry_file.display().to_string(),
        backup_path: backup_path.display().to_string(),
        backup_blake3: Some(blake3::hash(original).to_hex().to_string()),
        backup_volume_id: Some(backup_volume_id.to_string()),
        backup_inode_key: Some(backup_inode_key.to_string()),
        config_write: None,
        original_windows_dacl,
        directory_acl_tree: None,
        kind: "file".to_string(),
        json_pointer: None,
        json_key: None,
        json_value: None,
        json_occurrence: None,
        db_table: None,
        db_rows_json: None,
        restored: false,
    };
    // A failed journal write means there is no durable pointer to this backup.
    // The source is still untouched here, so remove the unreferenced copy.
    if let Err(error) = journal.prepare(std::slice::from_ref(&record)) {
        let cleanup = backup.remove_exact();
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup_error) => format!(
                "{error} The unjournaled recovery copy could not be removed safely: {cleanup_error}"
            ),
        });
    }
    test_removal_fault(RemovalFaultPoint::AfterJournal)?;
    backup.verify()?;
    source.verify()?;
    if let Err(cause) = source.remove_exact() {
        return Err(format!(
            "{cause} Recovery kept the verified pre-image because the final source state could not be proven."
        ));
    }
    backup.verify()?;
    test_removal_fault(RemovalFaultPoint::AfterExternalChange)?;
    Ok(record)
}

/// Move a whole registry folder atomically into the managed recovery area. Used for
/// Cursor's per-workspace folder, which is one project's registration. A same-volume
/// rename preserves the exact tree and either removes the registration in one step or
/// leaves it untouched; unlike copy-then-remove it cannot partially delete a live folder.
#[cfg(test)]
fn backup_and_remove_dir(
    dir: &Path,
    app: &str,
    backup_dir: &Path,
) -> Result<AppRemovalRecord, String> {
    let mut journal = NoopRemovalJournal;
    backup_and_remove_dir_with_journal(dir, app, backup_dir, &mut journal)
}

fn backup_and_remove_dir_with_journal(
    dir: &Path,
    app: &str,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<AppRemovalRecord, String> {
    ensure_no_reparse_components(dir)?;
    let source = PinnedRemovalDirectory::open(dir)?;
    // Pin and snapshot every object before the write-ahead record is made.
    // DACL replacement blocks new opens but cannot revoke a handle another
    // process already opened, so all identities remain held and are checked
    // immediately before and after the root's same-volume rename.
    let acl_tree = PinnedDirectoryAclTree::capture(dir)?;
    let (tree_volume_id, tree_inode_key) = acl_tree.root_identity()?;
    if tree_volume_id != source.directory.volume_id || tree_inode_key != source.directory.inode_key
    {
        return Err(format!(
            "{} changed while Code Hangar was pinning its directory Recovery inventory.",
            dir.display()
        ));
    }
    fs::create_dir_all(backup_dir)
        .map_err(|err| format!("Could not create the backup folder: {err}"))?;
    ensure_no_reparse_components(backup_dir)?;
    let backup_guard = checked_backup_dir(backup_dir)?;
    backup_guard.verify()?;
    let destination = PinnedExternalDirectory::open(backup_dir, false, true)?;
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The folder to back up has no name.".to_string())?;
    let backup_path = unique_backup_path(app, name, backup_dir);
    if backup_path.exists() {
        return Err("A backup with that name already exists.".to_string());
    }
    let backup_volume_id = tree_volume_id.to_string();
    let backup_inode_key = tree_inode_key.to_string();
    let acl_snapshot = acl_tree.snapshot();
    let record = AppRemovalRecord {
        app: app.to_string(),
        original_path: dir.display().to_string(),
        backup_path: backup_path.display().to_string(),
        backup_blake3: None,
        backup_volume_id: Some(backup_volume_id),
        backup_inode_key: Some(backup_inode_key),
        config_write: None,
        original_windows_dacl: None,
        directory_acl_tree: Some(acl_snapshot.clone()),
        kind: "dir".to_string(),
        json_pointer: None,
        json_key: None,
        json_value: None,
        json_occurrence: None,
        db_table: None,
        db_rows_json: None,
        restored: false,
    };
    journal.prepare(std::slice::from_ref(&record))?;
    test_removal_fault(RemovalFaultPoint::AfterJournal)?;
    test_removal_fault(RemovalFaultPoint::BeforeDirectoryPrivatization)?;
    match acl_tree.apply_private_at(dir) {
        Ok(()) => {}
        Err(DirectoryPrivatizationError::Interrupted(cause)) => {
            return Err(format!(
                "{cause}. Recovery kept the durable ACL inventory and will restore the exact directory permissions before retiring this record."
            ));
        }
        Err(DirectoryPrivatizationError::Apply { cause, attempted }) => {
            return match acl_tree.rollback_private_attempts_at(dir, &attempted) {
                Ok(()) => Err(cancel_unapplied_records(
                    journal,
                    std::slice::from_ref(&record),
                    format!(
                        "{cause}. Every permission Code Hangar attempted to change was restored exactly and the folder was not moved."
                    ),
                )),
                Err(rollback_error) => Err(format!(
                    "{cause}. Rolling back the directory permissions Code Hangar attempted to change also failed: {rollback_error}. Recovery kept the durable inventory for an idempotent retry."
                )),
            };
        }
    }
    test_removal_fault(RemovalFaultPoint::AfterDirectoryPrivatization)?;
    acl_tree.verify_private_at(dir).map_err(|error| {
        format!("Could not verify the private directory before moving it: {error}")
    })?;
    // Windows can refuse an ancestor rename while descendant handles remain
    // open even when they grant delete sharing. The entire tree is already
    // protected and verified; release those descendant handles immediately
    // before the identity-bound root rename, then reopen every recorded object
    // at the destination for the post-move proof.
    drop(acl_tree);
    let destination_name = backup_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The recovery folder name is not valid.".to_string())?;
    if let Err(cause) = source.move_exact(&destination, destination_name) {
        if PinnedDirectoryAclTree::open_from_snapshot(&backup_path, &acl_snapshot).is_ok() {
            return Err(format!(
                "{cause} The exact tree reached Recovery and its durable record was kept because completion could not be proven."
            ));
        }
        if let Ok(original_tree) = PinnedDirectoryAclTree::open_from_snapshot(dir, &acl_snapshot) {
            return match original_tree.restore_saved_at(dir) {
                Ok(()) => Err(cancel_unapplied_records(
                    journal,
                    std::slice::from_ref(&record),
                    format!(
                        "{cause} The folder remained at its original name and every recorded DACL was restored exactly."
                    ),
                )),
                Err(rollback_error) => Err(format!(
                    "{cause} The folder remained at its original name, but restoring its exact DACLs failed: {rollback_error}. Recovery kept the durable inventory."
                )),
            };
        }
        return Err(format!(
            "{cause} Recovery kept the prepared record because the final tree location or identity could not be proven."
        ));
    }
    backup_guard.sync()?;
    let moved_tree = PinnedDirectoryAclTree::open_from_snapshot(&backup_path, &acl_snapshot)
        .map_err(|error| {
            format!(
                "The directory reached Recovery, but its complete identity inventory could not be reopened: {error}. The durable Recovery record was kept."
            )
        })?;
    moved_tree.verify_private_at(&backup_path).map_err(|error| {
        format!(
            "The directory reached Recovery, but its complete private state could not be verified: {error}. The durable Recovery record was kept."
        )
    })?;
    test_removal_fault(RemovalFaultPoint::AfterDirectoryRename)?;
    test_removal_fault(RemovalFaultPoint::AfterExternalChange)?;
    Ok(record)
}

// ----- Antigravity ---------------------------------------------------------------------

/// True when a `projectResources.resources[]` entry registers `target` as its OWN root. We
/// match on the entry's primary `folderUri` (the root that entry registers); only when there
/// is no `folderUri` do we fall back to the nested `gitFolder.folderUri`. This deliberately
/// will NOT remove an entry whose primary root is a SIBLING even if its git folder happens to
/// be the target — under-removing is safe (the target stays listed), over-removing would
/// silently de-register a sibling.
fn antigravity_resource_matches(resource: &Value, target: &ProjectPathMatch) -> bool {
    if let Some(folder) = resource.get("folderUri").and_then(|v| v.as_str()) {
        return stored_file_uri_matches(folder, target);
    }
    if let Some(git) = resource
        .get("gitFolder")
        .and_then(|g| g.get("folderUri"))
        .and_then(|v| v.as_str())
    {
        return stored_file_uri_matches(git, target);
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AntigravityRemovalMode {
    NotPresent,
    WholeFile,
    Surgical,
}

fn antigravity_removal_mode(
    value: &Value,
    target: &ProjectPathMatch,
) -> Result<AntigravityRemovalMode, String> {
    let resources = value
        .pointer("/projectResources/resources")
        .and_then(|node| node.as_array())
        .ok_or_else(|| "The AI app's project list isn't in the format Code Hangar expects, so nothing was changed.".to_string())?;
    let matching_roots = resources
        .iter()
        .filter(|resource| antigravity_resource_matches(resource, target))
        .count();
    Ok(if matching_roots == 0 {
        AntigravityRemovalMode::NotPresent
    } else if matching_roots == resources.len() {
        AntigravityRemovalMode::WholeFile
    } else {
        AntigravityRemovalMode::Surgical
    })
}

/// Surgically remove only the target's `projectResources.resources[]` entries from a
/// multi-root Antigravity file, keeping every sibling entry registered. Each removed element
/// is recorded as a `json_array_item` so restore re-appends exactly it. Writes with a
/// compare-and-swap so a concurrent Antigravity write is not clobbered. Empty when nothing
/// matched (then the caller leaves the file untouched).
fn surgically_remove_antigravity_resources(
    registry_file: &Path,
    target: &ProjectPathMatch,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    ensure_no_reparse_components(registry_file)?;
    let text = fs::read_to_string(registry_file)
        .map_err(|err| format!("Could not read {}: {err}", registry_file.display()))?;
    let original_bytes = text.clone().into_bytes();
    let mut value: Value = serde_json::from_str(&text)
        .map_err(|err| format!("Could not parse {}: {err}", registry_file.display()))?;
    let pointer = "/projectResources/resources";
    let Some(array) = value.pointer_mut(pointer).and_then(|n| n.as_array_mut()) else {
        return Ok(Vec::new());
    };
    let mut removed: Vec<Value> = Vec::new();
    let mut kept: Vec<Value> = Vec::new();
    for element in array.drain(..) {
        if antigravity_resource_matches(&element, target) {
            removed.push(element);
        } else {
            kept.push(element);
        }
    }
    *array = kept;
    if removed.is_empty() {
        return Ok(Vec::new());
    }
    let serialized = serde_json::to_vec_pretty(&value)
        .map_err(|err| format!("Could not serialize {}: {err}", registry_file.display()))?;
    let occurrences = removed
        .iter()
        .enumerate()
        .map(|(index, element)| {
            1 + removed[..index]
                .iter()
                .filter(|earlier| *earlier == element)
                .count()
        })
        .collect::<Vec<_>>();
    let records = removed
        .into_iter()
        .zip(occurrences)
        .map(|(element, occurrence)| AppRemovalRecord {
            app: "antigravity".to_string(),
            original_path: registry_file.display().to_string(),
            backup_path: String::new(),
            backup_blake3: None,
            backup_volume_id: None,
            backup_inode_key: None,
            config_write: None,
            original_windows_dacl: None,
            directory_acl_tree: None,
            kind: "json_array_item".to_string(),
            json_pointer: Some(pointer.to_string()),
            json_key: None,
            json_value: Some(element),
            json_occurrence: Some(occurrence),
            db_table: None,
            db_rows_json: None,
            restored: false,
        })
        .collect::<Vec<_>>();
    apply_config_write_with_preimage(
        registry_file,
        "antigravity",
        backup_dir,
        &original_bytes,
        &serialized,
        records,
        journal,
    )
}

/// Remove a project from Antigravity's own project list, reversibly. The per-project registry
/// file (`~/.gemini/config/projects/<uuid>.json`) can bundle SEVERAL folder roots, so deleting
/// the whole file would silently de-register the sibling projects too. Therefore: if the file
/// registers ONLY this project's root, it is backed up and deleted (`file` kind). If it ALSO
/// lists sibling roots, only the target's `resources[]` entries are surgically removed
/// (`json_array_item`), leaving the siblings registered. Empty when the project is not in
/// Antigravity.
fn remove_antigravity_registration_with_journal(
    project_root: &str,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    let Some(target) = ProjectPathMatch::new(Path::new(project_root)) else {
        return Ok(Vec::new());
    };
    let Some(registry_file) =
        hangar_discovery::antigravity_registry_file_for_root(Path::new(project_root))
    else {
        return Ok(Vec::new());
    };
    // Parse once and fail closed. If the app changes format, the file becomes malformed, or the
    // target is no longer present, we must not guess that the whole registry belongs to this one
    // project and remove it.
    ensure_no_reparse_components(&registry_file)?;
    let original = fs::read(&registry_file)
        .map_err(|err| format!("Could not read {}: {err}", registry_file.display()))?;
    let value: Value = serde_json::from_slice(&original)
        .map_err(|err| format!("Could not parse {}: {err}", registry_file.display()))?;
    let removal_mode = antigravity_removal_mode(&value, &target)
        .map_err(|reason| format!("{} {reason} Nothing was removed.", registry_file.display()))?;
    match removal_mode {
        AntigravityRemovalMode::NotPresent => Ok(Vec::new()),
        AntigravityRemovalMode::Surgical => {
            surgically_remove_antigravity_resources(&registry_file, &target, backup_dir, journal)
        }
        AntigravityRemovalMode::WholeFile => backup_and_remove_file_expected_with_journal(
            &registry_file,
            "antigravity",
            backup_dir,
            &original,
            journal,
        )
        .map(|record| vec![record]),
    }
}

// ----- Cursor --------------------------------------------------------------------------

fn cursor_workspace_storage_dir() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(appdata).join("Cursor\\User\\workspaceStorage"))
}

fn cursor_global_storage_json() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(appdata).join("Cursor\\User\\globalStorage\\storage.json"))
}

/// Remove a project from Cursor, reversibly. Each `workspaceStorage/<hash>/` folder whose
/// `workspace.json` points at this project root is backed up and deleted (a clean
/// per-project registration), and the matching key in `storage.json` →
/// `profileAssociations.workspaces` is removed surgically (recorded as a `json_key` so
/// restore re-inserts exactly that key). Returns one record per change; empty when the
/// project is not in Cursor.
#[cfg(test)]
fn remove_cursor_registration(
    project_root: &str,
    backup_dir: &str,
) -> Result<Vec<AppRemovalRecord>, String> {
    let mut journal = NoopRemovalJournal;
    remove_cursor_registration_with_journal(project_root, Path::new(backup_dir), &mut journal)
}

fn remove_cursor_registration_with_journal(
    project_root: &str,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    let Some(target) = ProjectPathMatch::new(Path::new(project_root)) else {
        return Ok(Vec::new());
    };
    // Guard against an empty/never-populated project root: it would norm-equal every bare
    // `file:///` entry (which also decodes to "") and wipe unrelated Cursor registrations.
    let mut records = Vec::new();

    // 1. Per-workspace folders.
    if let Some(ws_root) = cursor_workspace_storage_dir() {
        ensure_no_reparse_components(&ws_root)?;
        if let Ok(entries) = fs::read_dir(&ws_root) {
            for entry in entries.flatten() {
                let folder = entry.path();
                ensure_no_reparse_components(&folder)?;
                if !fs::symlink_metadata(&folder).is_ok_and(|metadata| metadata.is_dir()) {
                    continue;
                }
                let workspace_json = folder.join("workspace.json");
                ensure_no_reparse_components(&workspace_json)?;
                let Ok(text) = fs::read_to_string(&workspace_json) else {
                    continue;
                };
                let Ok(value) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let folder_uri = value.get("folder").and_then(|v| v.as_str());
                let matches = folder_uri.is_some_and(|uri| stored_file_uri_matches(uri, &target));
                if matches {
                    records.push(backup_and_remove_dir_with_journal(
                        &folder, "cursor", backup_dir, journal,
                    )?);
                }
            }
        }
    }

    // 2. Surgical key removal from the shared storage.json.
    if let Some(storage) = cursor_global_storage_json() {
        ensure_no_reparse_components(&storage)?;
        if let Ok(text) = fs::read_to_string(&storage) {
            let original_bytes = text.clone().into_bytes();
            if let Ok(mut value) = serde_json::from_str::<Value>(&text) {
                let pointer = "/profileAssociations/workspaces";
                if let Some(map) = value
                    .pointer_mut(pointer)
                    .and_then(|node| node.as_object_mut())
                {
                    let matching: Vec<String> = map
                        .keys()
                        .filter(|key| stored_file_uri_matches(key, &target))
                        .cloned()
                        .collect();
                    let mut new_json_keys = Vec::new();
                    for key in matching {
                        if let Some(removed) = map.remove(&key) {
                            new_json_keys.push(AppRemovalRecord {
                                app: "cursor".to_string(),
                                original_path: storage.display().to_string(),
                                backup_path: String::new(),
                                backup_blake3: None,
                                backup_volume_id: None,
                                backup_inode_key: None,
                                config_write: None,
                                original_windows_dacl: None,
                                directory_acl_tree: None,
                                kind: "json_key".to_string(),
                                json_pointer: Some(pointer.to_string()),
                                json_key: Some(key),
                                json_value: Some(removed),
                                json_occurrence: None,
                                db_table: None,
                                db_rows_json: None,
                                restored: false,
                            });
                        }
                    }
                    if !new_json_keys.is_empty() {
                        let serialized = serde_json::to_vec_pretty(&value)
                            .map_err(|err| format!("Could not serialize storage.json: {err}"))?;
                        // CAS: never clobber a concurrent Cursor write.
                        let applied = apply_config_write_with_preimage(
                            &storage,
                            "cursor",
                            backup_dir,
                            &original_bytes,
                            &serialized,
                            new_json_keys,
                            journal,
                        )?;
                        records.extend(applied);
                    }
                }
            }
        }
    }

    Ok(records)
}

// ----- Hermes --------------------------------------------------------------------------

/// Best-effort: fold any WAL into the main DB so reads see committed rows.
/// The caller owns the identity-pinned pathname guard for this connection.
fn checkpoint_sqlite(conn: &rusqlite::Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
}

/// Remove a project from a Hermes `state.db`, reversibly and surgically. Exports the
/// matching `sessions` rows to the record (as JSON), then deletes only those rows. Restore
/// re-INSERTs exactly those rows, leaving every other session untouched — so removing or
/// restoring one project never disturbs another. Returns `None` if no session matched.
#[cfg(test)]
fn remove_hermes_registration(
    state_db: &Path,
    project_root: &str,
    backup_dir: &Path,
) -> Result<Option<AppRemovalRecord>, String> {
    let _ = backup_dir;
    let mut journal = NoopRemovalJournal;
    remove_hermes_registration_with_journal(state_db, project_root, &mut journal)
}

fn remove_hermes_registration_with_journal(
    state_db: &Path,
    project_root: &str,
    journal: &mut dyn RemovalJournal,
) -> Result<Option<AppRemovalRecord>, String> {
    ensure_no_reparse_components(state_db)?;
    if !state_db.is_file() {
        return Ok(None);
    }
    let sqlite_path = PinnedSqlitePath::open(state_db)?;
    let mut conn = rusqlite::Connection::open(state_db)
        .map_err(|err| format!("Could not open the Hermes database: {err}"))?;
    sqlite_path.verify()?;
    checkpoint_sqlite(&conn);
    sqlite_path.verify()?;
    // Freeze the read/export/delete window against Hermes writers.  A crash or
    // any error before COMMIT makes SQLite roll this transaction back, while
    // the durable journal already contains the exact rows when COMMIT begins.
    let mut transaction = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|err| format!("Could not lock the Hermes database for removal: {err}"))?;

    // Collect the distinct stored spellings which are either textually exact
    // after harmless separator normalization, or resolve to the same native
    // object now. A missing case-only spelling is deliberately not authority.
    let Some(target) = ProjectPathMatch::new(Path::new(project_root)) else {
        return Ok(None);
    };
    let matching_cwds: Vec<String> = {
        let mut stmt = transaction
            .prepare("SELECT DISTINCT cwd FROM sessions")
            .map_err(|err| format!("Could not read the Hermes sessions: {err}"))?;
        let mut out = Vec::new();
        let mut query = stmt
            .query([])
            .map_err(|err| format!("Could not query the Hermes sessions: {err}"))?;
        while let Some(row) = query
            .next()
            .map_err(|err| format!("Could not read a Hermes row: {err}"))?
        {
            let cwd: Option<String> = row
                .get(0)
                .map_err(|err| format!("Could not read a Hermes cwd: {err}"))?;
            if let Some(cwd) = cwd {
                if target.matches(Path::new(&cwd)) {
                    out.push(cwd);
                }
            }
        }
        out
    };
    if matching_cwds.is_empty() {
        return Ok(None);
    }
    let placeholders = (1..=matching_cwds.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");

    // Export the matching rows generically (whatever columns the table has).
    let rows: Vec<Value> = {
        let sql = format!("SELECT * FROM sessions WHERE cwd IN ({placeholders})");
        let mut stmt = transaction
            .prepare(&sql)
            .map_err(|err| format!("Could not read the Hermes sessions: {err}"))?;
        let columns: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();
        let mut out = Vec::new();
        let mut query = stmt
            .query(rusqlite::params_from_iter(matching_cwds.iter()))
            .map_err(|err| format!("Could not query the Hermes sessions: {err}"))?;
        while let Some(row) = query
            .next()
            .map_err(|err| format!("Could not read a Hermes row: {err}"))?
        {
            let mut obj = serde_json::Map::new();
            for (index, column) in columns.iter().enumerate() {
                let value: rusqlite::types::Value = row
                    .get(index)
                    .map_err(|err| format!("Could not read a Hermes column: {err}"))?;
                obj.insert(column.clone(), sqlite_value_to_json(&value));
            }
            out.push(Value::Object(obj));
        }
        out
    };

    if rows.is_empty() {
        return Ok(None);
    }

    let rows_json = serde_json::to_string(&rows)
        .map_err(|err| format!("Could not serialize the Hermes rows: {err}"))?;
    let record = AppRemovalRecord {
        app: "hermes".to_string(),
        original_path: state_db.display().to_string(),
        backup_path: String::new(),
        backup_blake3: None,
        backup_volume_id: None,
        backup_inode_key: None,
        config_write: None,
        original_windows_dacl: None,
        directory_acl_tree: None,
        kind: "db_rows".to_string(),
        json_pointer: None,
        json_key: None,
        json_value: None,
        json_occurrence: None,
        db_table: Some("sessions".to_string()),
        db_rows_json: Some(rows_json),
        restored: false,
    };
    let delete_sql = format!("DELETE FROM sessions WHERE cwd IN ({placeholders})");
    let records = vec![record];
    journal.prepare(&records)?;
    test_removal_fault(RemovalFaultPoint::AfterJournal)?;

    let mutation = transaction
        .execute(
            &delete_sql,
            rusqlite::params_from_iter(matching_cwds.iter()),
        )
        .map(|_| ())
        .map_err(|err| format!("Could not remove the Hermes sessions: {err}"))
        .and_then(|()| test_removal_fault(RemovalFaultPoint::BeforeSqliteCommit));
    if let Err(cause) = mutation {
        return match transaction.rollback() {
            Ok(()) => Err(cancel_unapplied_records(journal, &records, cause)),
            Err(rollback) => Err(format!(
                "{cause} Recovery kept the verified rows because SQLite could not prove the rollback: {rollback}"
            )),
        };
    }

    if let Err(error) = transaction.execute_batch("COMMIT") {
        let cause = format!("Could not complete the Hermes removal: {error}");
        return match transaction.rollback() {
            Ok(()) => Err(cancel_unapplied_records(journal, &records, cause)),
            Err(rollback) => Err(format!(
                "{cause} Recovery kept the verified rows because SQLite could not prove the rollback: {rollback}"
            )),
        };
    }
    transaction.set_drop_behavior(rusqlite::DropBehavior::Ignore);
    drop(transaction);
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    test_removal_fault(RemovalFaultPoint::AfterExternalChange)?;
    Ok(records.into_iter().next())
}

/// Derive the Linux path Hermes stores in `cwd` from a Code Hangar project root, covering
/// BOTH forms discovery produces: a `\\wsl.localhost\<distro>\home\<user>\proj` UNC path →
/// `/home/<user>/proj`, and a Windows-mounted-drive path `X:\a\b` → `/mnt/x/a/b`. Returns
/// `None` for anything else (so the caller no-ops).
fn linux_cwd_for_project(project_root: &str) -> Option<String> {
    let windows = project_root.replace('/', "\\");
    if let Some(rest) = windows
        .strip_prefix("\\\\wsl.localhost\\")
        .or_else(|| windows.strip_prefix("\\\\wsl$\\"))
    {
        let mut segments = rest.split('\\').filter(|s| !s.is_empty());
        let _distro = segments.next()?;
        let inner: Vec<&str> = segments.collect();
        if inner.is_empty() {
            return None;
        }
        return Some(format!("/{}", inner.join("/")));
    }
    let bytes = windows.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = windows[3..].replace('\\', "/");
        let rest = rest.trim_end_matches('/');
        return Some(format!("/mnt/{drive}/{rest}"));
    }
    None
}

/// Remove a project's Hermes sessions, when the project lives on WSL (Linux home OR a
/// `/mnt`-mounted Windows drive). Tries every WSL Hermes `state.db` with the derived Linux
/// cwd; a no-op (empty) for non-WSL projects or when no session matches, so it can never
/// touch the wrong rows.
fn remove_hermes_for_project(
    project_root: &str,
    _backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    let Some(linux_cwd) = linux_cwd_for_project(project_root) else {
        return Ok(Vec::new());
    };
    if linux_cwd.is_empty() || linux_cwd == "/" {
        return Ok(Vec::new());
    }
    let mut records = Vec::new();
    for state_db in hangar_discovery::wsl_hermes_state_dbs() {
        if let Some(record) =
            remove_hermes_registration_with_journal(&state_db, &linux_cwd, journal)?
        {
            records.push(record);
        }
    }
    Ok(records)
}

// ----- OpenCode -----------------------------------------------------------------------

/// Export every row of `table` whose `column` holds a path that NORMALISES to the
/// target, WITHOUT deleting anything. Returns the reversible record and the exact
/// stored values to delete later, or `None` when nothing matches or the table is
/// absent. Exporting is separated from deleting on purpose: OpenCode's sessions
/// cascade from its project row, so a delete interleaved with the reads would
/// destroy rows before they had been recorded.
fn export_rows_matching_path(
    conn: &rusqlite::Connection,
    db_path: &Path,
    app: &str,
    table: &str,
    column: &str,
    target: &ProjectPathMatch,
) -> Result<Option<(AppRemovalRecord, Vec<String>)>, String> {
    if !is_safe_sql_ident(table) || !is_safe_sql_ident(column) {
        return Err(format!("Unsafe identifier for the {app} store."));
    }
    let table_exists: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if !table_exists {
        // A schema this build has not seen is skipped, never guessed at.
        return Ok(None);
    }

    // Match exact normalized spelling, or a second spelling only when both
    // paths currently resolve to the same native object.
    let matching: Vec<String> = {
        let sql = format!(
            "SELECT DISTINCT {column} FROM {table} WHERE {column} IS NOT NULL AND TRIM({column}) <> ''"
        );
        let mut statement = conn
            .prepare(&sql)
            .map_err(|err| format!("Could not read the {app} {table} rows: {err}"))?;
        let mut rows = statement
            .query([])
            .map_err(|err| format!("Could not query the {app} {table} rows: {err}"))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .map_err(|err| format!("Could not read an {app} row: {err}"))?
        {
            let stored: Option<String> = row
                .get(0)
                .map_err(|err| format!("Could not read an {app} path: {err}"))?;
            if let Some(stored) = stored {
                if target.matches(Path::new(&stored)) {
                    out.push(stored);
                }
            }
        }
        out
    };
    if matching.is_empty() {
        return Ok(None);
    }
    let placeholders = (1..=matching.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");

    // Export generically, whatever columns the table happens to have, so a
    // schema change cannot produce a record that restores a partial row.
    let rows: Vec<Value> = {
        let sql = format!("SELECT * FROM {table} WHERE {column} IN ({placeholders})");
        let mut statement = conn
            .prepare(&sql)
            .map_err(|err| format!("Could not read the {app} {table} rows: {err}"))?;
        let columns: Vec<String> = statement
            .column_names()
            .iter()
            .map(|name| name.to_string())
            .collect();
        let mut query = statement
            .query(rusqlite::params_from_iter(matching.iter()))
            .map_err(|err| format!("Could not query the {app} {table} rows: {err}"))?;
        let mut out = Vec::new();
        while let Some(row) = query
            .next()
            .map_err(|err| format!("Could not read an {app} row: {err}"))?
        {
            let mut object = serde_json::Map::new();
            for (index, column_name) in columns.iter().enumerate() {
                let value: rusqlite::types::Value = row
                    .get(index)
                    .map_err(|err| format!("Could not read an {app} column: {err}"))?;
                object.insert(column_name.clone(), sqlite_value_to_json(&value));
            }
            out.push(Value::Object(object));
        }
        out
    };
    if rows.is_empty() {
        return Ok(None);
    }

    Ok(Some((
        AppRemovalRecord {
            app: app.to_string(),
            original_path: db_path.display().to_string(),
            backup_path: String::new(),
            backup_blake3: None,
            backup_volume_id: None,
            backup_inode_key: None,
            config_write: None,
            original_windows_dacl: None,
            directory_acl_tree: None,
            kind: "db_rows".to_string(),
            json_pointer: None,
            json_key: None,
            json_value: None,
            json_occurrence: None,
            db_table: Some(table.to_string()),
            db_rows_json: Some(
                serde_json::to_string(&rows)
                    .map_err(|err| format!("Could not serialize the {app} rows: {err}"))?,
            ),
            restored: false,
        },
        matching,
    )))
}

/// Remove a project from OpenCode's local store, reversibly.
///
/// Discovery reads an OpenCode project root from THREE places — `project.worktree`,
/// `project_directory.directory` and `session.directory` — so removing only the
/// registration would leave the project discoverable through its sessions and the
/// removal would look like it had not worked. All three are taken.
///
/// Two properties of OpenCode's real schema decide how this is done, and both were
/// read from the schema rather than assumed:
///
/// - `project_directory` and `session` declare `ON DELETE CASCADE` on `project.id`.
///   Deleting the project row first would therefore destroy the sessions BEFORE
///   they had been exported, and the restore could never put them back. Everything
///   is exported first and only then deleted, and foreign keys are disabled on this
///   connection so the outcome does not depend on an ambient setting.
/// - all three tables have a primary key, which is what makes the re-insert on
///   restore idempotent.
///
/// The conversation itself is deliberately left alone: `message`, `part` and `todo`
/// are keyed by `session_id`, not by a path, so they stay on disk untouched and are
/// re-linked the moment the session rows are restored. Nothing a user wrote is
/// destroyed by removing a project, and the restore has less to put back.
#[cfg(test)]
fn remove_opencode_registration(
    state_db: &Path,
    project_root: &str,
    backup_dir: &Path,
) -> Result<Vec<AppRemovalRecord>, String> {
    let _ = backup_dir;
    let mut journal = NoopRemovalJournal;
    remove_opencode_registration_with_journal(state_db, project_root, &mut journal)
}

fn remove_opencode_registration_with_journal(
    state_db: &Path,
    project_root: &str,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    ensure_no_reparse_components(state_db)?;
    if !state_db.is_file() {
        return Ok(Vec::new());
    }
    let Some(target) = ProjectPathMatch::new(Path::new(project_root)) else {
        return Ok(Vec::new());
    };
    let sqlite_path = PinnedSqlitePath::open(state_db)?;
    let mut conn = rusqlite::Connection::open(state_db)
        .map_err(|err| format!("Could not open the OpenCode database: {err}"))?;
    sqlite_path.verify()?;
    checkpoint_sqlite(&conn);
    sqlite_path.verify()?;
    // Local to this connection; it cannot change how OpenCode itself behaves.
    conn.execute_batch("PRAGMA foreign_keys = OFF;")
        .map_err(|err| format!("Could not prepare the OpenCode database: {err}"))?;
    let mut transaction = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|err| format!("Could not lock the OpenCode database for removal: {err}"))?;

    // Export while the same write transaction that performs the deletes is
    // already held. OpenCode therefore cannot change the selected rows between
    // our pre-image and COMMIT.
    let mut planned = Vec::new();
    for (table, column) in [
        ("project", "worktree"),
        ("project_directory", "directory"),
        ("session", "directory"),
    ] {
        if let Some(entry) =
            export_rows_matching_path(&transaction, state_db, "opencode", table, column, &target)?
        {
            planned.push((table, column, entry));
        }
    }
    if planned.is_empty() {
        return Ok(Vec::new());
    }

    // ONE transaction for all three tables. Deleting them one at a time meant a
    // failure on the third - the database busy because OpenCode is running, a
    // disk error - left the first two already deleted while the `?` discarded
    // the records that could have put them back. The caller turns the error
    // into a warning and persists nothing, so those rows would have been gone
    // for good. All three go together or none of them do.
    let records = planned
        .iter()
        .map(|(_, _, (record, _))| record.clone())
        .collect::<Vec<_>>();
    journal.prepare(&records)?;
    test_removal_fault(RemovalFaultPoint::AfterJournal)?;
    let mutation = (|| -> Result<(), String> {
        for (table, column, (_, matching)) in &planned {
            let placeholders = (1..=matching.len())
                .map(|index| format!("?{index}"))
                .collect::<Vec<_>>()
                .join(", ");
            transaction
                .execute(
                    &format!("DELETE FROM {table} WHERE {column} IN ({placeholders})"),
                    rusqlite::params_from_iter(matching.iter()),
                )
                .map_err(|err| format!("Could not remove the OpenCode {table} rows: {err}"))?;
        }
        test_removal_fault(RemovalFaultPoint::BeforeSqliteCommit)?;
        Ok(())
    })();
    if let Err(cause) = mutation {
        return match transaction.rollback() {
            Ok(()) => Err(cancel_unapplied_records(journal, &records, cause)),
            Err(rollback) => Err(format!(
                "{cause} Recovery kept the verified rows because SQLite could not prove the rollback: {rollback}"
            )),
        };
    }
    if let Err(error) = transaction.execute_batch("COMMIT") {
        let cause = format!("Could not complete the OpenCode removal: {error}");
        return match transaction.rollback() {
            Ok(()) => Err(cancel_unapplied_records(journal, &records, cause)),
            Err(rollback) => Err(format!(
                "{cause} Recovery kept the verified rows because SQLite could not prove the rollback: {rollback}"
            )),
        };
    }
    transaction.set_drop_behavior(rusqlite::DropBehavior::Ignore);
    drop(transaction);
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    test_removal_fault(RemovalFaultPoint::AfterExternalChange)?;
    Ok(records)
}

fn remove_opencode_for_project(
    project_root: &str,
    _backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    let Some(state_db) = hangar_discovery::opencode_state_db() else {
        return Ok(Vec::new());
    };
    remove_opencode_registration_with_journal(&state_db, project_root, journal)
}

// ----- Codex --------------------------------------------------------------------------

fn user_home() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .map(PathBuf::from)
}

fn codex_config_path() -> Option<PathBuf> {
    Some(user_home()?.join(".codex").join("config.toml"))
}

/// Remove a project from Codex's `~/.codex/config.toml`, reversibly and surgically. Removes
/// the `[projects.'<path>']` table(s) that match the project root and records each as a
/// `toml_table` (restore re-inserts exactly that table), leaving every other project and the
/// global config untouched. Empty when the project is not in Codex.
#[cfg(test)]
fn remove_codex_registration(
    project_root: &str,
    backup_dir: &str,
) -> Result<Vec<AppRemovalRecord>, String> {
    let mut journal = NoopRemovalJournal;
    remove_codex_registration_with_journal(project_root, Path::new(backup_dir), &mut journal)
}

fn remove_codex_registration_with_journal(
    project_root: &str,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    let Some(target) = ProjectPathMatch::new(Path::new(project_root)) else {
        return Ok(Vec::new());
    };
    let Some(config) = codex_config_path() else {
        return Ok(Vec::new());
    };
    ensure_no_reparse_components(&config)?;
    let Ok(text) = fs::read_to_string(&config) else {
        return Ok(Vec::new());
    };
    let original_bytes = text.clone().into_bytes();
    let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() else {
        // Unparseable — never overwrite.
        return Ok(Vec::new());
    };
    let keys: Vec<String> = match doc.get("projects").and_then(|item| item.as_table()) {
        Some(table) => table
            .iter()
            .map(|(key, _)| key.to_string())
            .filter(|key| target.matches(Path::new(key)))
            .collect(),
        None => Vec::new(),
    };
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut records = Vec::new();
    {
        let projects = doc["projects"]
            .as_table_mut()
            .ok_or_else(|| "ChatGPT CLI projects is not a table.".to_string())?;
        for key in &keys {
            if let Some(item) = projects.remove(key) {
                let mut wrapper = toml_edit::Table::new();
                wrapper.insert(key, item);
                let mut frag = toml_edit::DocumentMut::new();
                frag.insert("projects", toml_edit::Item::Table(wrapper));
                records.push(AppRemovalRecord {
                    app: "codex".to_string(),
                    original_path: config.display().to_string(),
                    backup_path: String::new(),
                    backup_blake3: None,
                    backup_volume_id: None,
                    backup_inode_key: None,
                    config_write: None,
                    original_windows_dacl: None,
                    directory_acl_tree: None,
                    kind: "toml_table".to_string(),
                    json_pointer: None,
                    json_key: Some(key.clone()),
                    json_value: Some(Value::String(frag.to_string())),
                    json_occurrence: None,
                    db_table: None,
                    db_rows_json: None,
                    restored: false,
                });
            }
        }
    }
    if !records.is_empty() {
        let serialized = doc.to_string().into_bytes();
        return apply_config_write_with_preimage(
            &config,
            "codex",
            backup_dir,
            &original_bytes,
            &serialized,
            records,
            journal,
        );
    }
    Ok(records)
}

// ----- Claude -------------------------------------------------------------------------

fn claude_config_path() -> Option<PathBuf> {
    Some(user_home()?.join(".claude.json"))
}

/// Remove a project from Claude's `~/.claude.json`, reversibly and surgically. Removes every
/// `projects` key matching the project root. Harmless separator variants match directly;
/// other spellings match only when native identity proves the same live directory. Each
/// removed entry is recorded as a `json_key`. Uses a compare-and-swap write so a
/// concurrent write by the RUNNING Claude is never clobbered (it aborts to retry instead).
/// Empty when the project is not in Claude.
#[cfg(test)]
fn remove_claude_registration(
    project_root: &str,
    backup_dir: &str,
) -> Result<Vec<AppRemovalRecord>, String> {
    let mut journal = NoopRemovalJournal;
    remove_claude_registration_with_journal(project_root, Path::new(backup_dir), &mut journal)
}

fn remove_claude_registration_with_journal(
    project_root: &str,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<Vec<AppRemovalRecord>, String> {
    let Some(target) = ProjectPathMatch::new(Path::new(project_root)) else {
        return Ok(Vec::new());
    };
    let Some(config) = claude_config_path() else {
        return Ok(Vec::new());
    };
    ensure_no_reparse_components(&config)?;
    let Ok(text) = fs::read_to_string(&config) else {
        return Ok(Vec::new());
    };
    let original_bytes = text.clone().into_bytes();
    let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
        return Ok(Vec::new());
    };
    let keys: Vec<String> = match value.get("projects").and_then(|v| v.as_object()) {
        Some(map) => map
            .keys()
            .filter(|key| target.matches(Path::new(key)))
            .cloned()
            .collect(),
        None => Vec::new(),
    };
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut records = Vec::new();
    {
        let map = value
            .get_mut("projects")
            .and_then(|v| v.as_object_mut())
            .ok_or_else(|| "Claude projects is not an object.".to_string())?;
        for key in &keys {
            if let Some(removed) = map.remove(key) {
                records.push(AppRemovalRecord {
                    app: "claude".to_string(),
                    original_path: config.display().to_string(),
                    backup_path: String::new(),
                    backup_blake3: None,
                    backup_volume_id: None,
                    backup_inode_key: None,
                    config_write: None,
                    original_windows_dacl: None,
                    directory_acl_tree: None,
                    kind: "json_key".to_string(),
                    json_pointer: Some("/projects".to_string()),
                    json_key: Some(key.clone()),
                    json_value: Some(removed),
                    json_occurrence: None,
                    db_table: None,
                    db_rows_json: None,
                    restored: false,
                });
            }
        }
    }
    if !records.is_empty() {
        let serialized = serde_json::to_vec_pretty(&value)
            .map_err(|err| format!("Could not serialize ~/.claude.json: {err}"))?;
        return apply_config_write_with_preimage(
            &config,
            "claude",
            backup_dir,
            &original_bytes,
            &serialized,
            records,
            journal,
        );
    }
    Ok(records)
}

// ----- orchestration -------------------------------------------------------------------

/// The outcome of a "remove from every AI app" run: the records of every change that was
/// ACTUALLY made on disk (so they can always be persisted and reversed) plus any per-app
/// warnings for apps that could not be updated (e.g. one was running and held its config).
#[derive(Debug, Clone, Default)]
pub struct AppRemovalOutcome {
    pub records: Vec<AppRemovalRecord>,
    pub warnings: Vec<String>,
}

/// Remove a project from EVERY supported AI app that registers it, reversibly. Each app's
/// registration is recorded before it is changed. Covers Antigravity + Cursor + Codex
/// (Windows files/config) and Hermes (WSL `state.db`), plus Claude's `~/.claude.json` —
/// the latter edited with a compare-and-swap so the running Claude is never clobbered.
///
/// BEST-EFFORT: each app runs independently; a failure in one (e.g. Codex's config changed
/// under the CAS because Codex is running) is captured as a warning and does NOT abort the
/// others or discard the records already collected. The caller MUST persist `records` even
/// when `warnings` is non-empty, so any change actually made on disk stays recoverable.
fn remove_project_app_registrations_with_journal(
    project_root: &str,
    backup_dir: &Path,
    journal: &mut dyn RemovalJournal,
) -> Result<AppRemovalOutcome, String> {
    // A blank root must never reach a matcher (it would norm-equal degenerate empty entries).
    if ProjectPathMatch::new(Path::new(project_root)).is_none() {
        return Ok(AppRemovalOutcome::default());
    }
    let mut out = AppRemovalOutcome::default();
    // Each app is run eagerly and independently; the per-app Result is captured here so one
    // app's failure cannot short-circuit the others or discard already-collected records.
    let steps: [(&str, Result<Vec<AppRemovalRecord>, String>); 6] = [
        (
            "Antigravity",
            remove_antigravity_registration_with_journal(project_root, backup_dir, journal),
        ),
        (
            "Cursor",
            remove_cursor_registration_with_journal(project_root, backup_dir, journal),
        ),
        (
            "ChatGPT",
            remove_codex_registration_with_journal(project_root, backup_dir, journal),
        ),
        (
            "Claude",
            remove_claude_registration_with_journal(project_root, backup_dir, journal),
        ),
        (
            "Hermes",
            remove_hermes_for_project(project_root, backup_dir, journal),
        ),
        (
            "OpenCode",
            remove_opencode_for_project(project_root, backup_dir, journal),
        ),
    ];
    for (app, result) in steps {
        match result {
            Ok(records) => out.records.extend(records),
            Err(err) => out.warnings.push(format!("{app}: {err}")),
        }
    }
    Ok(out)
}

#[cfg(test)]
fn remove_project_app_registrations(
    project_root: &str,
    backup_dir: &str,
) -> Result<AppRemovalOutcome, String> {
    let mut journal = NoopRemovalJournal;
    remove_project_app_registrations_with_journal(project_root, Path::new(backup_dir), &mut journal)
}

// ----- restore -------------------------------------------------------------------------

/// How a record was satisfied. For file/dir records `AlreadyPresent` is a
/// conflict: the app may have recreated its registration, and Recovery must
/// keep the pre-removal backup visible and pending. Surgical records use the
/// same value when their exact fragment was already put back by another path.
enum RecordRestore {
    Restored,
    AlreadyPresent,
}

/// Restore a backed-up file only into a genuinely vacant name. `atomic_write`
/// replaces an existing destination during its final rename, so it is not a
/// safe primitive when another app can recreate that name at any moment.
fn restore_file_create_new(
    path: &Path,
    bytes: &[u8],
    legacy_permissions_from: &File,
    original_windows_dacl: Option<&str>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create the restore folder: {error}"))?;
        ensure_no_reparse_components(parent)?;
    }
    ensure_not_reparse(path)?;
    let dacl = if original_windows_dacl.is_some() {
        NewRemovalFileDacl::Private
    } else {
        // Older Recovery records predate the separate source-DACL field and
        // their backup object still carries the source permissions.
        NewRemovalFileDacl::CopyFrom(legacy_permissions_from)
    };
    let mut file = PinnedRemovalFile::create_new(path, dacl).map_err(|error| {
        format!(
            "Could not create the restored file without replacing current data; its backup was kept ({error})."
        )
    })?;
    file.write_all_durable(bytes).map_err(|error| {
        format!("Could not finish the restored file ({error}). The pre-removal backup was kept; a partial destination may need attention before retrying.")
    })?;
    let restored = file.read_all().map_err(|error| {
        format!("Could not verify the restored file ({error}). The pre-removal backup was kept.")
    })?;
    if restored != bytes {
        return Err(
            "The restored file changed during verification. The pre-removal backup was kept."
                .to_string(),
        );
    }
    if let Some(saved) = original_windows_dacl {
        if let Err(error) = hangar_fs::apply_windows_dacl_sddl(file.file(), saved) {
            let cleanup = file.remove_exact();
            return Err(match cleanup {
                Ok(()) => format!(
                    "Could not restore the source file permissions ({error}). The incomplete external file was removed and the private pre-removal backup was kept."
                ),
                Err(cleanup_error) => format!(
                    "Could not restore the source file permissions ({error}). The private pre-removal backup was kept, but the exact incomplete external file could not be removed: {cleanup_error}"
                ),
            });
        }
    }
    Ok(())
}

fn decode_json_pointer_segment(segment: &str) -> Result<String, String> {
    let mut decoded = String::with_capacity(segment.len());
    let mut chars = segment.chars();
    while let Some(character) = chars.next() {
        if character != '~' {
            decoded.push(character);
            continue;
        }
        match chars.next() {
            Some('0') => decoded.push('~'),
            Some('1') => decoded.push('/'),
            _ => return Err("The recovery record has an invalid JSON pointer.".to_string()),
        }
    }
    Ok(decoded)
}

/// Locate an object-only JSON pointer, creating only genuinely missing object
/// nodes. Existing scalars/arrays are conflicts: Recovery must never replace
/// current app data merely to make an old pointer fit.
fn json_restore_target_mut<'a>(
    document: &'a mut Value,
    pointer: &str,
    missing_target: Value,
) -> Result<&'a mut Value, String> {
    if pointer.is_empty() {
        return Ok(document);
    }
    let raw = pointer
        .strip_prefix('/')
        .ok_or_else(|| "The recovery record has an invalid JSON pointer.".to_string())?;
    let segments = raw
        .split('/')
        .map(decode_json_pointer_segment)
        .collect::<Result<Vec<_>, _>>()?;
    let last = segments.len().saturating_sub(1);
    let mut node = document;
    for (index, segment) in segments.into_iter().enumerate() {
        let object = node.as_object_mut().ok_or_else(|| {
            "The app's current JSON no longer has the object structure Recovery recorded. Nothing was overwritten."
                .to_string()
        })?;
        node = object.entry(segment).or_insert_with(|| {
            if index == last {
                missing_target.clone()
            } else {
                Value::Object(serde_json::Map::new())
            }
        });
        if index != last && !node.is_object() {
            return Err(
                "The app's current JSON conflicts with the Recovery path. Nothing was overwritten."
                    .to_string(),
            );
        }
    }
    Ok(node)
}

const SHARED_CONFIG_RECOVERY_MAX_BYTES: usize = 64 * 1024 * 1024;

fn config_bytes_parse(record: &AppRemovalRecord, bytes: &[u8]) -> bool {
    match record.kind.as_str() {
        "json_key" | "json_array_item" => serde_json::from_slice::<Value>(bytes).is_ok(),
        "toml_table" => std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
            .is_some(),
        _ => true,
    }
}

/// Repair a torn surgical config before the inline fragment restore runs. A
/// complete old image is used only when the current file is the exact object
/// edited by Code Hangar and is either the recorded post-write bytes or no
/// longer parseable. A valid, independently changed config continues through
/// the ordinary surgical merge so unrelated app changes are preserved.
fn repair_config_from_preimage(record: &AppRemovalRecord) -> Result<Option<RecordRestore>, String> {
    let Some(write) = record.config_write.as_ref() else {
        // Backward-compatible older Recovery entries carried only the removed
        // inline fragment and retain their existing surgical restore behavior.
        return Ok(None);
    };
    let original = Path::new(&record.original_path);
    let mut target = open_cas_target(
        original,
        &fs::read(original).map_err(|error| {
            format!(
                "Could not read {} before Recovery: {error}",
                original.display()
            )
        })?,
    )
    .map_err(|error| error.to_string())?;
    let current = target
        .read_all(SHARED_CONFIG_RECOVERY_MAX_BYTES)
        .map_err(|error| {
            format!(
                "Could not read the held shared config {}: {error}",
                original.display()
            )
        })?;
    let current_blake3 = blake3::hash(&current).to_hex().to_string();
    if record.backup_blake3.as_deref() == Some(current_blake3.as_str()) {
        return Ok(Some(RecordRestore::AlreadyPresent));
    }

    let parseable = config_bytes_parse(record, &current);
    let looks_like_our_write = current_blake3 == write.applied_blake3;
    if !looks_like_our_write && parseable {
        return Ok(None);
    }
    if target.volume_id != write.target_volume_id || target.file_id != write.target_inode_key {
        return if parseable {
            Ok(None)
        } else {
            Err(format!(
                "{} is malformed but is no longer the exact config object Code Hangar edited. Recovery kept the verified full pre-image and did not overwrite the replacement.",
                original.display()
            ))
        };
    }

    let backup_path = Path::new(&record.backup_path);
    ensure_no_reparse_components(backup_path)?;
    let (backup, old_bytes) = open_verified_file_backup(record, backup_path)?;
    replace_opened_cas(original, &mut target, &old_bytes, &current)
        .map_err(|error| error.to_string())?;
    let repaired = target
        .read_all(old_bytes.len())
        .map_err(|error| format!("Could not verify the repaired config: {error}"))?;
    if repaired != old_bytes {
        return Err(
            "Recovery wrote the complete config pre-image but its readback differed. The verified Recovery copy was kept."
                .to_string(),
        );
    }
    backup.verify()?;
    Ok(Some(RecordRestore::Restored))
}

fn restore_acl_hardened_directory(
    record: &AppRemovalRecord,
    snapshot: &[DirectoryAclSnapshotEntry],
) -> Result<RecordRestore, String> {
    let original = Path::new(&record.original_path);
    let backup = Path::new(&record.backup_path);
    ensure_no_reparse_components(original)?;
    ensure_no_reparse_components(backup)?;

    let original_present = match fs::symlink_metadata(original) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            return Err(format!(
                "Could not inspect the original directory before Recovery: {error}"
            ));
        }
    };
    if original_present {
        if backup_might_exist(backup) {
            return Err(format!(
                "Both the original folder and its Recovery name exist for {}. The app may have recreated the original; Recovery kept both and did not guess which object to change.",
                original.display()
            ));
        }
        // A prepared or partially privatized pre-move crash leaves the exact
        // tree at its original name. Identity and complete inventory checks
        // distinguish that object from a folder the app recreated later.
        let tree = PinnedDirectoryAclTree::open_from_snapshot(original, snapshot)?;
        tree.restore_saved_at(original)?;
        return Ok(RecordRestore::Restored);
    }

    if !backup_might_exist(backup) {
        return Err(format!(
            "Neither the original directory nor its exact Recovery backup is available for {}.",
            original.display()
        ));
    }
    if let Some(parent) = original.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create the restore folder: {error}"))?;
        ensure_no_reparse_components(parent)?;
    }
    let source = PinnedRemovalDirectory::open(backup)?;
    verify_directory_backup_identity(record, &source)?;
    let tree = PinnedDirectoryAclTree::open_from_snapshot(backup, snapshot)?;
    // Recovery material must remain private until it is back at the external
    // app's name. A broad or altered backup is treated as tampering.
    tree.verify_private_at(backup)?;
    // As in removal, release descendant handles only after their private DACLs
    // and identities have been verified; Windows otherwise refuses the
    // ancestor rename on supported NTFS versions.
    drop(tree);
    let original_parent = original
        .parent()
        .ok_or_else(|| "The restore folder has no parent.".to_string())?;
    let destination = PinnedExternalDirectory::open(original_parent, false, true)?;
    let destination_name = original
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The restore folder name is not valid.".to_string())?;
    if let Err(error) = source.move_exact(&destination, destination_name) {
        let moved = PinnedDirectoryAclTree::open_from_snapshot(original, snapshot)
            .and_then(|tree| tree.verify_private_at(original));
        if moved.is_err() {
            return Err(format!(
                "Couldn't put the exact private directory backup back in one step: {error}. Recovery kept its record because the final location could not be proven."
            ));
        }
    }
    // If the process stops here, a retry finds the same identity at the
    // original name and repeats this exact, parent-first DACL restoration.
    let restored_tree = PinnedDirectoryAclTree::open_from_snapshot(original, snapshot)?;
    restored_tree.verify_private_at(original)?;
    restored_tree.restore_saved_at(original)?;
    Ok(RecordRestore::Restored)
}

/// Put one recorded change back. Atomic where it writes; never follows a reparse point.
fn restore_record(record: &AppRemovalRecord) -> Result<RecordRestore, String> {
    let original = Path::new(&record.original_path);
    ensure_no_reparse_components(original)?;
    match record.kind.as_str() {
        "file" => {
            if original.exists() {
                // Equal bytes cannot prove whether the original survived an interrupted
                // removal or the AI app recreated it. Preserve the pre-removal backup in
                // either case rather than silently discarding its Recovery entry.
                return Ok(RecordRestore::AlreadyPresent);
            }
            ensure_not_reparse(original)?;
            let backup = Path::new(&record.backup_path);
            ensure_no_reparse_components(backup)?;
            let (backup_guard, bytes) = open_verified_file_backup(record, backup)?;
            restore_file_create_new(
                original,
                &bytes,
                backup_guard.file(),
                record.original_windows_dacl.as_deref(),
            )?;
            // Keep the exact verified pre-image pinned for the whole restore.
            // A later cleanup reopens it and checks the persisted identity and
            // digest again before issuing an exact-handle delete.
            backup_guard.verify()?;
            Ok(RecordRestore::Restored)
        }
        "dir" => {
            if let Some(snapshot) = validated_directory_acl_snapshot(record)? {
                return restore_acl_hardened_directory(record, snapshot);
            }
            if original.exists() {
                // Already present — do not clobber a re-created registration; keep the backup.
                return Ok(RecordRestore::AlreadyPresent);
            }
            let backup = Path::new(&record.backup_path);
            ensure_no_reparse_components(backup)?;
            if let Some(parent) = original.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("Could not create the restore folder: {err}"))?;
                ensure_no_reparse_components(parent)?;
            }
            let source = PinnedRemovalDirectory::open(backup)?;
            verify_directory_backup_identity(record, &source)?;
            let original_parent = original
                .parent()
                .ok_or_else(|| "The restore folder has no parent.".to_string())?;
            let destination = PinnedExternalDirectory::open(original_parent, false, true)?;
            let destination_name = original
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| "The restore folder name is not valid.".to_string())?;
            source
                .move_exact(&destination, destination_name)
                .map(|_| RecordRestore::Restored)
                .map_err(|err| {
                    format!(
                        "Couldn't put the AI app's project-list folder back in one step. The copy in the recovery folder is still there: {err}"
                    )
                })
        }
        "json_key" => {
            if let Some(repaired) = repair_config_from_preimage(record)? {
                return Ok(repaired);
            }
            ensure_not_reparse(original)?;
            let pointer = record
                .json_pointer
                .as_deref()
                .ok_or_else(|| "Missing json pointer for restore.".to_string())?;
            let key = record
                .json_key
                .clone()
                .ok_or_else(|| "Missing json key for restore.".to_string())?;
            let value = record.json_value.clone().unwrap_or(Value::Null);
            let text = fs::read_to_string(original)
                .map_err(|err| format!("Could not read {}: {err}", original.display()))?;
            let expected = text.clone().into_bytes();
            let mut doc: Value = serde_json::from_str(&text)
                .map_err(|err| format!("Could not parse {}: {err}", original.display()))?;
            let node =
                json_restore_target_mut(&mut doc, pointer, Value::Object(serde_json::Map::new()))?;
            let object = node.as_object_mut().ok_or_else(|| {
                "The app's current JSON conflicts with the object Recovery recorded. Nothing was overwritten."
                    .to_string()
            })?;
            if let Some(current) = object.get(&key) {
                if current == &value {
                    return Ok(RecordRestore::AlreadyPresent);
                }
                return Err(format!(
                    "The app now has a different value for {key}. Recovery left it unchanged."
                ));
            }
            object.insert(key, value);
            let serialized = serde_json::to_vec_pretty(&doc)
                .map_err(|err| format!("Could not serialize {}: {err}", original.display()))?;
            // CAS: never clobber a concurrent write by the running app between our read and write.
            atomic_write_cas(original, &serialized, &expected)
                .map(|_| RecordRestore::Restored)
                .map_err(|error| error.to_string())
        }
        "json_array_item" => {
            if let Some(repaired) = repair_config_from_preimage(record)? {
                return Ok(repaired);
            }
            ensure_not_reparse(original)?;
            let pointer = record
                .json_pointer
                .as_deref()
                .ok_or_else(|| "Missing json pointer for restore.".to_string())?;
            let value = record.json_value.clone().unwrap_or(Value::Null);
            let text = fs::read_to_string(original)
                .map_err(|err| format!("Could not read {}: {err}", original.display()))?;
            let expected = text.clone().into_bytes();
            let mut doc: Value = serde_json::from_str(&text)
                .map_err(|err| format!("Could not parse {}: {err}", original.display()))?;
            let node = json_restore_target_mut(&mut doc, pointer, Value::Array(Vec::new()))?;
            let array = node.as_array_mut().ok_or_else(|| {
                "The app's current JSON conflicts with the array Recovery recorded. Nothing was overwritten."
                    .to_string()
            })?;
            let required = record.json_occurrence.unwrap_or(1);
            let present = array.iter().filter(|current| *current == &value).count();
            if present >= required {
                return Ok(RecordRestore::AlreadyPresent);
            }
            array.push(value);
            let serialized = serde_json::to_vec_pretty(&doc)
                .map_err(|err| format!("Could not serialize {}: {err}", original.display()))?;
            atomic_write_cas(original, &serialized, &expected)
                .map(|_| RecordRestore::Restored)
                .map_err(|error| error.to_string())
        }
        "db_rows" => {
            ensure_not_reparse(original)?;
            let table = record
                .db_table
                .as_deref()
                .ok_or_else(|| "Missing db table for restore.".to_string())?;
            if !is_safe_sql_ident(table) {
                return Err("Unsafe table name in restore record.".to_string());
            }
            let key_columns = restore_db_key_columns(&record.app, table)
                .ok_or_else(|| "Unknown database row type in restore record.".to_string())?;
            let rows: Vec<Value> =
                serde_json::from_str(record.db_rows_json.as_deref().unwrap_or("[]"))
                    .map_err(|err| format!("Could not parse the rows to restore: {err}"))?;
            let sqlite_path = PinnedSqlitePath::open(original)?;
            let mut conn = rusqlite::Connection::open(original)
                .map_err(|err| format!("Could not open the database to restore: {err}"))?;
            sqlite_path.verify()?;
            // Put back exactly what was taken. A foreign key would otherwise let an
            // ambient setting reinterpret that — OpenCode's sessions reference their
            // project, so restoring them before the project row would be refused.
            // Local to this connection; it cannot change how the app itself behaves.
            conn.execute_batch("PRAGMA foreign_keys = OFF;")
                .map_err(|err| format!("Could not prepare the database to restore: {err}"))?;
            // One transaction: all rows re-insert or none — never a half-applied restore.
            let tx = conn
                .transaction()
                .map_err(|err| format!("Could not start a restore transaction: {err}"))?;
            let mut inserted_any = false;
            for row in &rows {
                let object = row
                    .as_object()
                    .filter(|object| !object.is_empty())
                    .ok_or_else(|| "Invalid database row in restore record.".to_string())?;
                let columns: Vec<String> = object.keys().cloned().collect();
                if !columns.iter().all(|c| is_safe_sql_ident(c)) {
                    return Err("Unsafe column name in restore record.".to_string());
                }
                let key_values = key_columns
                    .iter()
                    .map(|column| {
                        object
                            .get(*column)
                            .map(json_to_sqlite_value)
                            .ok_or_else(|| {
                                "Missing database row key in restore record.".to_string()
                            })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let placeholders = (1..=columns.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                // A retry after a crash may see the exact row already present.
                // OR IGNORE handles that case, but every ignored insert is verified
                // below: a re-created row with the same key and different payload is
                // a conflict, not a successful recovery.
                let sql = format!(
                    "INSERT OR IGNORE INTO {table} ({}) VALUES ({placeholders})",
                    columns.join(", ")
                );
                let values: Vec<rusqlite::types::Value> = columns
                    .iter()
                    .map(|c| json_to_sqlite_value(&object[c]))
                    .collect();
                let inserted = tx
                    .execute(&sql, rusqlite::params_from_iter(values.iter()))
                    .map_err(|err| format!("Could not re-insert a row while restoring: {err}"))?;
                inserted_any |= inserted > 0;
                // OR IGNORE can also hide a different row with the same primary key.
                // Read the row back and compare every recorded SQLite value, including
                // type and BLOB bytes, before we can retire its recovery entry.
                let key_where = key_columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| format!("{column} IS ?{}", index + 1))
                    .collect::<Vec<_>>()
                    .join(" AND ");
                let select = format!(
                    "SELECT {} FROM {table} WHERE {key_where} LIMIT 2",
                    columns.join(", ")
                );
                let mut stmt = tx
                    .prepare(&select)
                    .map_err(|err| format!("Could not verify the restored row: {err}"))?;
                let mut matches = stmt
                    .query(rusqlite::params_from_iter(key_values.iter()))
                    .map_err(|err| format!("Could not verify the restored row: {err}"))?;
                let Some(existing) = matches
                    .next()
                    .map_err(|err| format!("Could not verify the restored row: {err}"))?
                else {
                    return Err("The app's database row conflicts with the recovery copy. Nothing was overwritten.".to_string());
                };
                let existing_values = (0..columns.len())
                    .map(|index| existing.get::<_, rusqlite::types::Value>(index))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(|err| format!("Could not verify the restored row: {err}"))?;
                let ambiguous = matches
                    .next()
                    .map_err(|err| format!("Could not verify the restored row: {err}"))?
                    .is_some();
                if ambiguous || existing_values != values {
                    return Err("The app's database row conflicts with the recovery copy. Nothing was overwritten.".to_string());
                }
            }
            tx.commit()
                .map_err(|err| format!("Could not commit the restore: {err}"))?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            sqlite_path.verify()?;
            Ok(if inserted_any {
                RecordRestore::Restored
            } else {
                RecordRestore::AlreadyPresent
            })
        }
        "toml_table" => {
            if let Some(repaired) = repair_config_from_preimage(record)? {
                return Ok(repaired);
            }
            ensure_not_reparse(original)?;
            let key = record
                .json_key
                .clone()
                .ok_or_else(|| "Missing toml key for restore.".to_string())?;
            let fragment = match record.json_value.as_ref() {
                Some(Value::String(s)) => s.clone(),
                _ => return Err("Missing toml fragment for restore.".to_string()),
            };
            let text = fs::read_to_string(original)
                .map_err(|err| format!("Could not read {}: {err}", original.display()))?;
            let expected = text.clone().into_bytes();
            let mut doc = text
                .parse::<toml_edit::DocumentMut>()
                .map_err(|err| format!("Could not parse {}: {err}", original.display()))?;
            let frag = fragment
                .parse::<toml_edit::DocumentMut>()
                .map_err(|err| format!("Could not parse the restore fragment: {err}"))?;
            let item = frag
                .get("projects")
                .and_then(|i| i.as_table())
                .and_then(|t| t.get(&key))
                .cloned()
                .ok_or_else(|| "The restore fragment is missing its table.".to_string())?;
            if doc.get("projects").is_none() {
                doc.insert("projects", toml_edit::Item::Table(toml_edit::Table::new()));
            }
            let projects = doc["projects"]
                .as_table_mut()
                .ok_or_else(|| "projects is not a table.".to_string())?;
            if let Some(current) = projects.get(&key) {
                if current.to_string() == item.to_string() {
                    return Ok(RecordRestore::AlreadyPresent);
                }
                return Err(format!(
                    "The app now has a different projects entry for {key}. Recovery left it unchanged."
                ));
            }
            projects.insert(&key, item);
            // CAS: never clobber a concurrent write by the running Codex.
            atomic_write_cas(original, doc.to_string().as_bytes(), &expected)
                .map(|_| RecordRestore::Restored)
                .map_err(|error| error.to_string())
        }
        other => Err(format!("Unknown removal record kind: {other}")),
    }
}

/// Reverse one removal record, so the AI app lists the project again. (Direct/test path;
/// the manifest path adds containment checks and the backup-preservation semantics.)
#[cfg(test)]
fn restore_app_removal(record: &AppRemovalRecord) -> Result<(), String> {
    restore_record(record).map(|_| ())
}

// ----- persisted manifest --------------------------------------------------------------

/// A persisted "remove from AI apps", recoverable from Recover even after a restart.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersistedAppRemoval {
    pub id: String,
    pub project_name: String,
    pub removed_at_unix: u64,
    pub records: Vec<AppRemovalRecord>,
}

const REMOVALS_MANIFEST_LEAF: &str = "removals.json";
const REMOVALS_PENDING_LEAF: &str = "removals.pending.json";
const REMOVALS_PREVIOUS_LEAF: &str = "removals.previous.json";

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecoveryLeafIdentity {
    volume_id: String,
    inode_key: String,
}

/// One regular, single-name file opened immediately below the already pinned
/// Recovery directory. On Windows the lookup itself is relative to the held
/// directory handle, so neither an absolute-path race nor a reparse leaf can
/// redirect a journal read or publication.
#[derive(Debug)]
struct RecoveryLeaf {
    name: OsString,
    path: PathBuf,
    identity: RecoveryLeafIdentity,
    file: File,
}

impl RecoveryLeaf {
    fn from_opened(
        folder: &crate::PinnedLocalDirectory,
        name: &OsStr,
        file: File,
    ) -> Result<Self, String> {
        let (volume_id, inode_key, is_directory, unsafe_attributes, links) =
            opened_handle_identity(&file)?;
        if is_directory || unsafe_attributes || links != 1 {
            return Err(format!(
                "The Recovery journal leaf {} is not one direct local regular file.",
                name.to_string_lossy()
            ));
        }
        let leaf = Self {
            name: name.to_os_string(),
            path: folder.path().join(name),
            identity: RecoveryLeafIdentity {
                volume_id,
                inode_key,
            },
            file,
        };
        leaf.verify(folder)?;
        Ok(leaf)
    }

    fn verify(&self, folder: &crate::PinnedLocalDirectory) -> Result<(), String> {
        folder.verify()?;
        let (volume_id, inode_key, is_directory, unsafe_attributes, links) =
            opened_handle_identity(&self.file)?;
        if is_directory
            || unsafe_attributes
            || links != 1
            || volume_id != self.identity.volume_id
            || inode_key != self.identity.inode_key
        {
            return Err(format!(
                "The Recovery journal leaf {} changed identity or became unsafe.",
                self.name.to_string_lossy()
            ));
        }
        Ok(())
    }

    fn read_all(&mut self, folder: &crate::PinnedLocalDirectory) -> Result<Vec<u8>, String> {
        self.verify(folder)?;
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|error| format!("Could not seek the Recovery journal: {error}"))?;
        let mut bytes = Vec::new();
        self.file
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Could not read the Recovery journal: {error}"))?;
        self.verify(folder)?;
        Ok(bytes)
    }

    fn write_private_durable(
        &mut self,
        folder: &crate::PinnedLocalDirectory,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.verify(folder)?;
        hangar_fs::apply_current_user_private_dacl(&self.file, false).map_err(|error| {
            format!("Could not make the temporary Recovery journal private: {error}")
        })?;
        self.file
            .seek(SeekFrom::Start(0))
            .and_then(|_| self.file.set_len(0))
            .and_then(|_| self.file.write_all(bytes))
            .and_then(|_| self.file.sync_all())
            .map_err(|error| format!("Could not write the Recovery journal durably: {error}"))?;
        let readback = self.read_all(folder)?;
        if readback != bytes {
            return Err(
                "The temporary Recovery journal did not match its durable read-back.".to_string(),
            );
        }
        Ok(())
    }

    fn rename_no_replace(
        &mut self,
        folder: &crate::PinnedLocalDirectory,
        new_name: &OsStr,
    ) -> Result<(), String> {
        self.verify(folder)?;
        validate_recovery_leaf_name(new_name)?;
        rename_recovery_leaf_no_replace(&self.file, &self.path, folder, new_name).map_err(
            |error| {
                format!(
                    "Could not publish the Recovery journal as {}: {error}",
                    new_name.to_string_lossy()
                )
            },
        )?;
        self.name = new_name.to_os_string();
        self.path = folder.path().join(new_name);
        // A successful rename operates on this already verified handle. Do not
        // add a new fallible step after the namespace transition: callers must
        // be able to distinguish an unchanged name from a completed rename.
        Ok(())
    }

    fn remove_exact(self, folder: &crate::PinnedLocalDirectory) -> Result<(), String> {
        self.verify(folder)?;
        remove_recovery_leaf_exact(&self.file, &self.path)?;
        drop(self);
        folder.sync()
    }
}

fn validate_recovery_leaf_name(name: &OsStr) -> Result<(), String> {
    use std::path::Component;

    let relative = Path::new(name);
    let mut components = relative.components();
    let valid = matches!(components.next(), Some(Component::Normal(part)) if part == name)
        && components.next().is_none();
    let spelling = name.to_string_lossy();
    if !valid
        || spelling.is_empty()
        || matches!(spelling.as_ref(), "." | "..")
        || spelling.contains(['\\', '/', ':'])
    {
        return Err("A Recovery journal leaf must be one plain filename.".to_string());
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum RecoveryLeafDisposition {
    Open,
    Create,
    OpenIf,
}

fn open_recovery_leaf_raw(
    folder: &crate::PinnedLocalDirectory,
    name: &OsStr,
    disposition: RecoveryLeafDisposition,
    writable: bool,
    delete_access: bool,
) -> io::Result<File> {
    folder
        .verify()
        .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
    validate_recovery_leaf_name(name)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

        #[repr(C)]
        struct UnicodeString {
            length: u16,
            maximum_length: u16,
            buffer: *mut u16,
        }
        #[repr(C)]
        struct ObjectAttributes {
            length: u32,
            root_directory: HANDLE,
            object_name: *mut UnicodeString,
            attributes: u32,
            security_descriptor: *mut core::ffi::c_void,
            security_quality_of_service: *mut core::ffi::c_void,
        }
        #[repr(C)]
        struct IoStatusBlock {
            status: isize,
            information: usize,
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtCreateFile(
                file_handle: *mut HANDLE,
                desired_access: u32,
                object_attributes: *mut ObjectAttributes,
                io_status_block: *mut IoStatusBlock,
                allocation_size: *const i64,
                file_attributes: u32,
                share_access: u32,
                create_disposition: u32,
                create_options: u32,
                ea_buffer: *const core::ffi::c_void,
                ea_length: u32,
            ) -> i32;
            fn RtlNtStatusToDosError(status: i32) -> u32;
        }

        let mut wide = name.encode_wide().collect::<Vec<_>>();
        let byte_len = wide
            .len()
            .checked_mul(2)
            .and_then(|length| u16::try_from(length).ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "journal name too long"))?;
        let mut unicode = UnicodeString {
            length: byte_len,
            maximum_length: byte_len,
            buffer: wide.as_mut_ptr(),
        };
        let mut attributes = ObjectAttributes {
            length: std::mem::size_of::<ObjectAttributes>() as u32,
            root_directory: folder.handle.as_raw_handle() as HANDLE,
            object_name: &mut unicode,
            // Preserve exact component spelling in a case-sensitive directory.
            attributes: 0,
            security_descriptor: std::ptr::null_mut(),
            security_quality_of_service: std::ptr::null_mut(),
        };
        let mut status_block = IoStatusBlock {
            status: 0,
            information: 0,
        };
        let mut handle = std::ptr::null_mut();
        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const DELETE: u32 = 0x0001_0000;
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
        const FILE_OPEN: u32 = 1;
        const FILE_CREATE: u32 = 2;
        const FILE_OPEN_IF: u32 = 3;
        const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
        const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
        const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_OPEN_NO_RECALL: u32 = 0x0040_0000;
        let desired_access = GENERIC_READ
            | FILE_READ_ATTRIBUTES
            | SYNCHRONIZE
            | if writable {
                GENERIC_WRITE | READ_CONTROL | WRITE_DAC
            } else {
                0
            }
            | if delete_access { DELETE } else { 0 };
        let share_access = FILE_SHARE_READ
            | if matches!(disposition, RecoveryLeafDisposition::OpenIf) {
                FILE_SHARE_WRITE
            } else {
                0
            };
        let create_disposition = match disposition {
            RecoveryLeafDisposition::Open => FILE_OPEN,
            RecoveryLeafDisposition::Create => FILE_CREATE,
            RecoveryLeafDisposition::OpenIf => FILE_OPEN_IF,
        };
        // SAFETY: every pointed-to value is initialized for the duration of the
        // synchronous call; the returned handle is adopted exactly once.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                desired_access,
                &mut attributes,
                &mut status_block,
                std::ptr::null(),
                FILE_ATTRIBUTE_NORMAL,
                share_access,
                create_disposition,
                FILE_NON_DIRECTORY_FILE
                    | FILE_SYNCHRONOUS_IO_NONALERT
                    | FILE_OPEN_REPARSE_POINT
                    | FILE_OPEN_NO_RECALL,
                std::ptr::null(),
                0,
            )
        };
        if status < 0 || handle.is_null() || handle == INVALID_HANDLE_VALUE {
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(handle) };
            }
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        Ok(unsafe { File::from_raw_handle(handle as _) })
    }

    #[cfg(not(windows))]
    {
        let path = folder.path().join(name);
        let mut options = fs::OpenOptions::new();
        options.read(true).write(writable);
        match disposition {
            RecoveryLeafDisposition::Open => {}
            RecoveryLeafDisposition::Create => {
                options.create_new(true);
            }
            RecoveryLeafDisposition::OpenIf => {
                options.create(true);
            }
        }
        options.open(path)
    }
}

fn open_existing_recovery_leaf(
    folder: &crate::PinnedLocalDirectory,
    name: &OsStr,
) -> Result<Option<RecoveryLeaf>, String> {
    match open_recovery_leaf_raw(folder, name, RecoveryLeafDisposition::Open, false, true) {
        Ok(file) => RecoveryLeaf::from_opened(folder, name, file).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "Could not open the Recovery journal leaf {} safely: {error}",
            name.to_string_lossy()
        )),
    }
}

fn create_recovery_leaf(
    folder: &crate::PinnedLocalDirectory,
    name: &OsStr,
) -> Result<RecoveryLeaf, String> {
    let file = open_recovery_leaf_raw(folder, name, RecoveryLeafDisposition::Create, true, true)
        .map_err(|error| format!("Could not create the Recovery journal temporary: {error}"))?;
    RecoveryLeaf::from_opened(folder, name, file)
}

fn open_recovery_lock_leaf(
    folder: &crate::PinnedLocalDirectory,
    name: &OsStr,
) -> Result<RecoveryLeaf, String> {
    let file = open_recovery_leaf_raw(folder, name, RecoveryLeafDisposition::OpenIf, true, false)
        .map_err(|error| format!("Could not open the Recovery journal lock: {error}"))?;
    let leaf = RecoveryLeaf::from_opened(folder, name, file)?;
    hangar_fs::apply_current_user_private_dacl(&leaf.file, false)
        .map_err(|error| format!("Could not protect the Recovery journal lock: {error}"))?;
    leaf.verify(folder)?;
    Ok(leaf)
}

#[cfg(windows)]
fn rename_recovery_leaf_no_replace(
    file: &File,
    _from: &Path,
    folder: &crate::PinnedLocalDirectory,
    to: &OsStr,
) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;

    const FILE_RENAME_INFORMATION: i32 = 10;
    #[repr(C)]
    struct IoStatusBlock {
        status: isize,
        information: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSetInformationFile(
            file_handle: HANDLE,
            io_status_block: *mut IoStatusBlock,
            file_information: *const core::ffi::c_void,
            length: u32,
            file_information_class: i32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    validate_recovery_leaf_name(to)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let name = to.encode_wide().collect::<Vec<_>>();
    let name_bytes = name.len().checked_mul(2).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Recovery journal name too long",
        )
    })?;
    let total = std::mem::size_of::<FILE_RENAME_INFO>()
        .checked_add(name_bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "rename size overflow"))?;
    let mut buffer = vec![0_u64; total.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = folder.handle.as_raw_handle() as _;
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
    }
    let mut status_block = IoStatusBlock {
        status: 0,
        information: 0,
    };
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle() as _,
            &mut status_block,
            info.cast(),
            total as u32,
            FILE_RENAME_INFORMATION,
        )
    };
    if status < 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        Err(io::Error::from_raw_os_error(code as i32))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn rename_recovery_leaf_no_replace(
    _file: &File,
    from: &Path,
    folder: &crate::PinnedLocalDirectory,
    to: &OsStr,
) -> io::Result<()> {
    let destination = folder.path().join(to);
    fs::hard_link(from, &destination)?;
    fs::remove_file(from)
}

#[cfg(windows)]
fn remove_recovery_leaf_exact(file: &File, _path: &Path) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfo,
            std::ptr::addr_of!(disposition).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        Err(format!(
            "Could not remove the exact Recovery journal temporary: {}",
            io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn remove_recovery_leaf_exact(_file: &File, path: &Path) -> Result<(), String> {
    fs::remove_file(path)
        .map_err(|error| format!("Could not remove the Recovery journal temporary: {error}"))
}

#[cfg(test)]
type JournalPathHook = Option<Box<dyn FnOnce(&Path)>>;

#[cfg(test)]
thread_local! {
    static JOURNAL_AFTER_READ_HOOK: std::cell::RefCell<JournalPathHook> =
        std::cell::RefCell::new(None);
    static JOURNAL_AFTER_PENDING_SYNC_HOOK: std::cell::RefCell<JournalPathHook> =
        std::cell::RefCell::new(None);
    static JOURNAL_AFTER_PREVIOUS_RENAME_HOOK: std::cell::RefCell<JournalPathHook> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_journal_hook(
    slot: &'static std::thread::LocalKey<std::cell::RefCell<JournalPathHook>>,
    path: &Path,
) {
    slot.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook(path);
        }
    });
}

#[cfg(test)]
fn removals_manifest_path(backup_dir: &Path) -> PathBuf {
    backup_dir.join(REMOVALS_MANIFEST_LEAF)
}

const REMOVAL_LOCK_WAIT: Duration = Duration::from_secs(3);

struct RemovalManifestGuard {
    _process: MutexGuard<'static, ()>,
    /// Pins the validated recovery directory without delete sharing, preventing
    /// an ancestor rename into a junction while path-based writes are in flight.
    _folder: crate::PinnedLocalDirectory,
    /// Cross-process/edition exclusive lock. The OS releases it on process exit.
    _lock: RecoveryLeaf,
}

fn lock_removals(backup_dir: &Path) -> Result<RemovalManifestGuard, String> {
    let process = REMOVAL_MANIFEST_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let folder = checked_backup_dir(backup_dir)?;
    folder.verify()?;
    let started = Instant::now();
    loop {
        let lock = match open_recovery_lock_leaf(&folder, OsStr::new("removals.lock")) {
            Ok(lock) => lock,
            #[cfg(windows)]
            Err(error)
                if error.contains("used by another process")
                    && started.elapsed() < REMOVAL_LOCK_WAIT =>
            {
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }
            Err(error) => {
                return Err(format!(
                    "Could not open the Recovery journal lock. Nothing was changed: {error}"
                ))
            }
        };
        match lock.file.try_lock() {
            Ok(()) => {
                let guard = RemovalManifestGuard {
                    _process: process,
                    _folder: folder,
                    _lock: lock,
                };
                reconcile_manifest_transaction(backup_dir, &guard._folder)?;
                return Ok(guard);
            }
            Err(fs::TryLockError::WouldBlock) if started.elapsed() < REMOVAL_LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(
                    "Recovery is busy in another Code Hangar window. Nothing was changed."
                        .to_string(),
                )
            }
            Err(fs::TryLockError::Error(error)) => {
                return Err(format!(
                    "Could not lock the Recovery journal. Nothing was changed: {error}"
                ))
            }
        }
    }
}

/// True while the manifest in this folder is one "Erase Recovery too" erased
/// and is still waiting to be deleted (see `hangar_db::is_erase_pending`).
fn manifest_is_being_erased(backup_dir: &Path) -> bool {
    hangar_db::is_erase_pending(backup_dir, "removals.json")
}

struct RemovalManifestSnapshot {
    list: Vec<PersistedAppRemoval>,
    leaf: Option<RecoveryLeaf>,
}

/// Read the manifest through the same exact handle that remains held for the
/// next publication. Returns an empty list only when the direct child is absent
/// (or Start over has already declared that exact name erased).
fn read_removals_unlocked(
    backup_dir: &Path,
    pinned_dir: &crate::PinnedLocalDirectory,
) -> Result<RemovalManifestSnapshot, String> {
    let mut leaf = open_existing_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_MANIFEST_LEAF))?;
    #[cfg(test)]
    if leaf.is_some() {
        run_journal_hook(
            &JOURNAL_AFTER_READ_HOOK,
            &removals_manifest_path(backup_dir),
        );
    }
    // "Start over › Erase Recovery too" erased this list, but couldn't delete
    // the file yet (another program held it open). It is deleted at a later
    // launch; until then it is never read as current Recovery data.
    if manifest_is_being_erased(backup_dir) {
        return Ok(RemovalManifestSnapshot {
            list: Vec::new(),
            leaf,
        });
    }
    let list = match leaf.as_mut() {
        Some(leaf) => {
            let bytes = leaf.read_all(pinned_dir)?;
            serde_json::from_slice(&bytes).map_err(|err| {
                format!(
                    "The recovery manifest is unreadable and was left untouched. Nothing was changed: {err}"
                )
            })?
        }
        None => Vec::new(),
    };
    Ok(RemovalManifestSnapshot { list, leaf })
}

fn rollback_uncommitted_manifest_publication(
    pinned_dir: &crate::PinnedLocalDirectory,
    snapshot: &mut RemovalManifestSnapshot,
    pending: RecoveryLeaf,
    mut previous: Option<RecoveryLeaf>,
    cause: String,
) -> String {
    if let Some(previous_leaf) = previous.as_mut() {
        if let Err(rollback) =
            previous_leaf.rename_no_replace(pinned_dir, OsStr::new(REMOVALS_MANIFEST_LEAF))
        {
            return format!(
                "{cause} The exact previous Recovery journal and temporary were preserved because rollback failed: {rollback}"
            );
        }
        snapshot.leaf = previous.take();
    }

    match pending.remove_exact(pinned_dir) {
        Ok(()) => cause,
        Err(cleanup) => format!(
            "{cause} The exact temporary Recovery journal was preserved because cleanup failed: {cleanup}"
        ),
    }
}

fn sync_committed_manifest_directory(
    pinned_dir: &crate::PinnedLocalDirectory,
) -> Result<(), String> {
    if take_removal_fault(RemovalFaultPoint::JournalDirectorySyncFailure) {
        return Err("test interruption at JournalDirectorySyncFailure".to_string());
    }
    pinned_dir.sync()
}

fn cleanup_committed_previous_manifest(
    previous: RecoveryLeaf,
    pinned_dir: &crate::PinnedLocalDirectory,
) -> Result<(), String> {
    if take_removal_fault(RemovalFaultPoint::JournalPreviousCleanupFailure) {
        return Err("test interruption at JournalPreviousCleanupFailure".to_string());
    }
    previous.remove_exact(pinned_dir)
}

fn write_removals_unlocked(
    _backup_dir: &Path,
    pinned_dir: &crate::PinnedLocalDirectory,
    snapshot: &mut RemovalManifestSnapshot,
    list: &[PersistedAppRemoval],
) -> Result<(), String> {
    pinned_dir.verify()?;
    if open_existing_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_PENDING_LEAF))?.is_some()
        || open_existing_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_PREVIOUS_LEAF))?.is_some()
    {
        return Err(
            "Recovery found an unfinished journal publication after reconciliation. Nothing else was changed."
                .to_string(),
        );
    }
    let json = serde_json::to_vec_pretty(list)
        .map_err(|err| format!("Could not serialize the recovery manifest: {err}"))?;
    let verified: Vec<PersistedAppRemoval> = serde_json::from_slice(&json)
        .map_err(|error| format!("Could not verify the serialized Recovery journal: {error}"))?;
    if verified != list {
        return Err("The serialized Recovery journal did not match its input.".to_string());
    }

    let mut pending = create_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_PENDING_LEAF))?;
    if let Err(error) = pending.write_private_durable(pinned_dir, &json) {
        let cleanup = pending.remove_exact(pinned_dir);
        return Err(match cleanup {
            Ok(()) => error,
            Err(cleanup) => format!("{error} Exact temporary cleanup also failed: {cleanup}"),
        });
    }
    #[cfg(test)]
    run_journal_hook(&JOURNAL_AFTER_PENDING_SYNC_HOOK, &pending.path);
    if let Err(error) = pending.verify(pinned_dir) {
        return Err(match pending.remove_exact(pinned_dir) {
            Ok(()) => error,
            Err(cleanup) => format!(
                "{error} The exact temporary Recovery journal was preserved because cleanup failed: {cleanup}"
            ),
        });
    }

    let mut previous = snapshot.leaf.take();
    if let Some(previous_leaf) = previous.as_mut() {
        if let Err(error) =
            previous_leaf.rename_no_replace(pinned_dir, OsStr::new(REMOVALS_PREVIOUS_LEAF))
        {
            snapshot.leaf = previous.take();
            return Err(match pending.remove_exact(pinned_dir) {
                Ok(()) => error,
                Err(cleanup) => format!(
                    "{error} The exact temporary Recovery journal was preserved because cleanup failed: {cleanup}"
                ),
            });
        }
        #[cfg(test)]
        run_journal_hook(
            &JOURNAL_AFTER_PREVIOUS_RENAME_HOOK,
            &pinned_dir.path().join(REMOVALS_MANIFEST_LEAF),
        );
    }

    // All fallible durability and content checks happen before the final-name
    // transition. If one fails, restore the exact old handle and return an
    // error while the caller still knows no new manifest was committed.
    if let Err(error) = pinned_dir.sync().and_then(|_| pending.verify(pinned_dir)) {
        return Err(rollback_uncommitted_manifest_publication(
            pinned_dir, snapshot, pending, previous, error,
        ));
    }
    if let Err(error) = pending.rename_no_replace(pinned_dir, OsStr::new(REMOVALS_MANIFEST_LEAF)) {
        return Err(rollback_uncommitted_manifest_publication(
            pinned_dir, snapshot, pending, previous, error,
        ));
    }

    // The handle-relative, no-replace rename is the commit point. The exact
    // handle was already identity-checked, synced and read back, and it remains
    // open without write/delete sharing. From here on the caller must receive
    // success so its corresponding external mutation stays aligned with this
    // committed write-ahead record. Cleanup is restartable and non-authoritative.
    snapshot.leaf = Some(pending);
    snapshot.list = list.to_vec();

    if sync_committed_manifest_directory(pinned_dir).is_ok() {
        if let Some(previous) = previous {
            let _ = cleanup_committed_previous_manifest(previous, pinned_dir);
        }
    }
    Ok(())
}

/// Reconcile a publication that stopped before `write_removals_unlocked`
/// returned. A durable pending file that has not reached the final name is
/// rolled back. Once that exact file reached the final name, it is committed
/// forward: the candidate was already synced and read back, and this writer is
/// also used after restore mutations where rolling the journal back would lose
/// persisted progress. Every transition is an exact-handle, relative operation
/// and is itself restartable.
fn reconcile_manifest_transaction(
    _backup_dir: &Path,
    pinned_dir: &crate::PinnedLocalDirectory,
) -> Result<(), String> {
    let current = open_existing_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_MANIFEST_LEAF))?;
    let mut pending = open_existing_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_PENDING_LEAF))?;
    let mut previous = open_existing_recovery_leaf(pinned_dir, OsStr::new(REMOVALS_PREVIOUS_LEAF))?;

    match (current.is_some(), pending.is_some(), previous.is_some()) {
        (_, false, false) => return Ok(()),
        (true, true, false) | (false, true, false) => {
            pending
                .take()
                .expect("matched pending")
                .remove_exact(pinned_dir)?;
        }
        (false, true, true) => {
            previous
                .as_mut()
                .expect("matched previous")
                .rename_no_replace(pinned_dir, OsStr::new(REMOVALS_MANIFEST_LEAF))?;
            pending
                .take()
                .expect("matched pending")
                .remove_exact(pinned_dir)?;
        }
        (false, false, true) => {
            previous
                .as_mut()
                .expect("matched previous")
                .rename_no_replace(pinned_dir, OsStr::new(REMOVALS_MANIFEST_LEAF))?;
        }
        (true, false, true) => {
            previous
                .take()
                .expect("matched previous")
                .remove_exact(pinned_dir)?;
        }
        (true, true, true) => {
            return Err(
                "Recovery found three conflicting journal publication objects and kept all of them for review."
                    .to_string(),
            );
        }
    }
    pinned_dir.sync()
}

struct DurableRemovalJournal<'a> {
    backup_dir: &'a Path,
    pinned_dir: &'a crate::PinnedLocalDirectory,
    manifest: RemovalManifestSnapshot,
    entry: PersistedAppRemoval,
}

impl<'a> DurableRemovalJournal<'a> {
    fn new(
        backup_dir: &'a Path,
        pinned_dir: &'a crate::PinnedLocalDirectory,
        project_name: &str,
        manifest: RemovalManifestSnapshot,
    ) -> Self {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            backup_dir,
            pinned_dir,
            manifest,
            entry: PersistedAppRemoval {
                id: format!("rm-{}-{}", std::process::id(), elapsed.as_nanos()),
                project_name: project_name.to_string(),
                removed_at_unix: elapsed.as_secs(),
                records: Vec::new(),
            },
        }
    }

    fn persisted(&self) -> Option<PersistedAppRemoval> {
        (!self.entry.records.is_empty()).then(|| self.entry.clone())
    }
}

impl RemovalJournal for DurableRemovalJournal<'_> {
    fn prepare(&mut self, records: &[AppRemovalRecord]) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        let mut next_entry = self.entry.clone();
        next_entry.records.extend_from_slice(records);
        let mut next_list = self.manifest.list.clone();
        match next_list.iter().position(|entry| entry.id == next_entry.id) {
            Some(index) => next_list[index] = next_entry.clone(),
            None => next_list.push(next_entry.clone()),
        }
        // Publish the candidate only after its complete representation is on
        // disk, synced and read back. On failure self remains at the last known
        // durable state, and the caller performs no external mutation.
        write_removals_unlocked(
            self.backup_dir,
            self.pinned_dir,
            &mut self.manifest,
            &next_list,
        )?;
        self.entry = next_entry;
        Ok(())
    }

    fn cancel_unapplied(&mut self, records: &[AppRemovalRecord]) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        if self.entry.records.len() < records.len()
            || self.entry.records[self.entry.records.len() - records.len()..] != *records
        {
            return Err(
                "The Recovery journal changed before an unused record could be retired."
                    .to_string(),
            );
        }
        let mut next_entry = self.entry.clone();
        next_entry
            .records
            .truncate(next_entry.records.len() - records.len());
        let mut next_list = self.manifest.list.clone();
        let Some(index) = next_list.iter().position(|entry| entry.id == self.entry.id) else {
            return Err("The Recovery journal entry is no longer present.".to_string());
        };
        if next_entry.records.is_empty() {
            next_list.remove(index);
        } else {
            next_list[index] = next_entry.clone();
        }
        write_removals_unlocked(
            self.backup_dir,
            self.pinned_dir,
            &mut self.manifest,
            &next_list,
        )?;
        self.entry = next_entry;
        Ok(())
    }
}

/// Adds a native-consent boundary immediately before each exact pre-image is
/// journaled and the corresponding external mutation runs. At this point file
/// and directory sources are identity-pinned, database transactions are held,
/// and surgical config writes still carry their byte-for-byte CAS pre-image.
struct AuthorizingRemovalJournal<'a, 'b> {
    inner: DurableRemovalJournal<'a>,
    authorize: &'b mut dyn FnMut(&[AppRemovalRecord]) -> Result<(), String>,
}

impl RemovalJournal for AuthorizingRemovalJournal<'_, '_> {
    fn prepare(&mut self, records: &[AppRemovalRecord]) -> Result<(), String> {
        (self.authorize)(records)?;
        self.inner.prepare(records)
    }

    fn cancel_unapplied(&mut self, records: &[AppRemovalRecord]) -> Result<(), String> {
        self.inner.cancel_unapplied(records)
    }
}

/// Remove a project from supported AI-app registries with a verified durable
/// write-ahead Recovery record. The manifest lock is held from the initial
/// read through every external mutation, so a second Code Hangar process cannot
/// lose or overwrite records. Each individual app stays best-effort; its exact
/// pre-image is appended and read back before that app is changed.
///
/// **This variant refuses.** It has no way to ask the person, and nothing may
/// change an AI app's registry without that consent, so it delegates to the
/// authorized variant with an always-refusing answer instead of mutating. Any
/// caller that can ask uses
/// [`remove_project_app_registrations_persisted_authorized`] directly, which
/// receives the exact inverse records while the executor still holds its
/// identity/CAS boundary. Kept so an in-process caller cannot reach an
/// unconsented delete through this name.
pub fn remove_project_app_registrations_persisted(
    project_root: &str,
    backup_dir: &Path,
    project_name: &str,
) -> Result<(AppRemovalOutcome, Option<PersistedAppRemoval>), String> {
    remove_project_app_registrations_persisted_authorized(
        project_root,
        backup_dir,
        project_name,
        |_records| {
            Err(
                "Removing a project from an AI app needs your confirmation in Code Hangar. Nothing was removed."
                    .to_string(),
            )
        },
    )
}

/// Desktop/native-consent variant. The callback receives the complete exact
/// inverse records for each live app object while the executor still holds the
/// identity/CAS boundary used by the subsequent mutation. Refusal leaves the
/// external object untouched; file pre-images created before this point are
/// removed by their exact pinned backup handle.
pub fn remove_project_app_registrations_persisted_authorized(
    project_root: &str,
    backup_dir: &Path,
    project_name: &str,
    mut authorize: impl FnMut(&[AppRemovalRecord]) -> Result<(), String>,
) -> Result<(AppRemovalOutcome, Option<PersistedAppRemoval>), String> {
    let guard = lock_removals(backup_dir)?;
    let manifest = read_removals_unlocked(backup_dir, &guard._folder)?;
    let inner = DurableRemovalJournal::new(backup_dir, &guard._folder, project_name, manifest);
    let mut journal = AuthorizingRemovalJournal {
        inner,
        authorize: &mut authorize,
    };
    let outcome =
        remove_project_app_registrations_with_journal(project_root, backup_dir, &mut journal)?;
    Ok((outcome, journal.inner.persisted()))
}

/// Persist a completed removal so it can be recovered from Recover at any time. Returns the
/// persisted entry (incl. its id, for a durable Undo). No-op (`None`) when nothing to record.
#[cfg(test)]
fn record_app_removal(
    backup_dir: &Path,
    project_name: &str,
    records: &[AppRemovalRecord],
) -> Result<Option<PersistedAppRemoval>, String> {
    if records.is_empty() {
        return Ok(None);
    }
    let guard = lock_removals(backup_dir)?;
    let manifest = read_removals_unlocked(backup_dir, &guard._folder)?;
    let mut journal =
        DurableRemovalJournal::new(backup_dir, &guard._folder, project_name, manifest);
    journal.prepare(records)?;
    Ok(journal.persisted())
}

/// True when a record's change is still in effect (so it is worth showing as recoverable).
fn record_still_pending(record: &AppRemovalRecord) -> bool {
    match record.kind.as_str() {
        // A recreated destination is a conflict, not proof that the old data was restored.
        // A successfully restored record stays visible too until its plaintext
        // backup is proven gone. A metadata error is not proof of absence.
        "dir" if record.directory_acl_tree.is_some() => {
            // A durable record can precede the first ACL write, so a missing
            // backup does not mean the prepared/partially-private original no
            // longer needs Recovery.
            !record.restored || backup_might_exist(Path::new(&record.backup_path))
        }
        "file" | "dir" => backup_might_exist(Path::new(&record.backup_path)),
        // New surgical edits also retain a full config pre-image until exact
        // cleanup is verified. Older records keep only their inline inverse.
        "json_key" | "toml_table" | "json_array_item" => {
            !record.restored
                || (record.config_write.is_some()
                    && backup_might_exist(Path::new(&record.backup_path)))
        }
        "db_rows" => !record.restored,
        _ => false,
    }
}

fn backup_might_exist(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

fn cleanup_restored_backup(record: &AppRemovalRecord, backup: &Path) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(backup) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("Could not inspect the restored backup: {error}")),
    };
    test_removal_fault(RemovalFaultPoint::BeforeBackupCleanup)?;
    match record.kind.as_str() {
        kind if metadata.is_file()
            && (kind == "file" || surgical_config_kind(kind) && record.config_write.is_some()) =>
        {
            let (pinned, _) = open_verified_file_backup(record, backup)?;
            pinned
                .remove_exact()
                .map_err(|error| format!("Could not remove the restored backup: {error}"))
        }
        // A successful directory restore is the exact-handle move of the
        // recovery object itself, so no backup directory remains to clean.
        // Seeing one here is a conflict or tampering signal. Recursive
        // path-based deletion would risk deleting a concurrent occupant.
        "dir" if metadata.is_dir() => Err(format!(
            "Recovery found an unexpected directory still using the backup name for {}. It was kept and the recovery entry remains for review.",
            record.original_path
        )),
        _ => Err(format!(
            "The Recovery backup type for {} changed. It was kept and nothing was removed.",
            record.original_path
        )),
    }
}

/// Start over › Erase Recovery too: every in-place change to an AI app's
/// settings file (`config_write`) not restored yet, read under the manifest
/// lock. Recovery's full copy from before is that file's only complete copy
/// while the change may have torn. A folder that isn't there (NotFound) holds
/// none; any other failure, or a manifest that can't be read, is an error so
/// the erase is refused.
pub(crate) fn pending_settings_writes(
    backup_dir: &Path,
) -> Result<Vec<crate::start_over::PendingSettingsWrite>, String> {
    match fs::symlink_metadata(backup_dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "Code Hangar couldn't read its list of AI app settings it changed ({error}), so it didn't erase Recovery. Nothing changed."
            ))
        }
        Ok(_) => {}
    }
    let guard = lock_removals(backup_dir)?;
    let list = read_removals_unlocked(backup_dir, &guard._folder)?.list;
    Ok(list
        .iter()
        .flat_map(|entry| entry.records.iter())
        .filter(|record| !record.restored)
        .filter_map(|record| {
            record
                .config_write
                .as_ref()
                .map(|write| crate::start_over::PendingSettingsWrite {
                    path: record.original_path.clone(),
                    kind: record.kind.clone(),
                    backup_blake3: record.backup_blake3.clone(),
                    applied_blake3: write.applied_blake3.clone(),
                    target_volume_id: write.target_volume_id.clone(),
                    target_inode_key: write.target_inode_key.clone(),
                    kept_top_level_keys: write.kept_top_level_keys.clone(),
                    backup_path: record.backup_path.clone(),
                    removed_top_level_key: crate::start_over::removed_top_level_key(
                        &record.kind,
                        record.json_pointer.as_deref(),
                        record.json_key.as_deref(),
                    ),
                    kept_projects_count: write.kept_projects_count,
                })
        })
        .collect())
}

/// Every removal still pending recovery (at least one of its records is still in effect).
pub fn list_app_removals(backup_dir: &Path) -> Result<Vec<PersistedAppRemoval>, String> {
    let guard = lock_removals(backup_dir)?;
    Ok(read_removals_unlocked(backup_dir, &guard._folder)?
        .list
        .into_iter()
        .filter(|entry| entry.records.iter().any(record_still_pending))
        .collect())
}

/// Restore a persisted removal by id. Restores each not-yet-restored record, marking it
/// restored as it goes; a record that fails containment or restore is SKIPPED (not aborted)
/// so its siblings still recover, and progress is PERSISTED so a retry never re-runs a record
/// that already succeeded (which would, for `db_rows`, duplicate). Drops the entry only when
/// every record is restored.
pub fn restore_app_removal_by_id(backup_dir: &Path, id: &str) -> Result<(), String> {
    restore_app_removal_by_id_with(backup_dir, id, None, |record| {
        is_managed_registry_record(record, &RegistryAllowRoots::live_for(&record.app))
    })
}

/// Restore only when the complete recovery entry is still byte-for-byte the
/// entry approved by the native desktop dialog. The comparison and restore run
/// under the same cross-process manifest lock.
pub fn restore_app_removal_confirmed(
    backup_dir: &Path,
    expected: &PersistedAppRemoval,
) -> Result<(), String> {
    restore_app_removal_by_id_with(backup_dir, &expected.id, Some(expected), |record| {
        is_managed_registry_record(record, &RegistryAllowRoots::live_for(&record.app))
    })
}

fn restore_app_removal_by_id_with<F>(
    backup_dir: &Path,
    id: &str,
    expected: Option<&PersistedAppRemoval>,
    allowed: F,
) -> Result<(), String>
where
    F: Fn(&AppRemovalRecord) -> bool,
{
    let guard = lock_removals(backup_dir)?;
    let mut manifest = read_removals_unlocked(backup_dir, &guard._folder)?;
    let mut list = manifest.list.clone();
    let Some(pos) = list.iter().position(|entry| entry.id == id) else {
        return Err("That removal is no longer recorded.".to_string());
    };
    if expected.is_some_and(|expected| list[pos] != *expected) {
        return Err(
            "That Recovery entry changed after the Windows confirmation. Nothing was restored."
                .to_string(),
        );
    }

    let mut errors: Vec<String> = Vec::new();
    for record in &mut list[pos].records {
        if record.restored {
            continue;
        }
        // Containment: never let a tampered manifest redirect a restore outside the managed
        // registries, and keep file/dir backups strictly inside the backup dir. Skip on fail.
        if !allowed(record) {
            errors.push(format!(
                "skipped an unmanaged location ({})",
                record.original_path
            ));
            continue;
        }
        if record_has_recovery_backup(record) {
            if let Err(error) = guard
                ._folder
                .verify()
                .and_then(|_| checked_removal_backup_path(record, backup_dir).map(|_| ()))
            {
                errors.push(error);
                continue;
            }
        }
        match restore_record(record) {
            Ok(RecordRestore::Restored) => {
                record.restored = true;
            }
            Ok(RecordRestore::AlreadyPresent) if matches!(record.kind.as_str(), "file" | "dir") => {
                errors.push(format!(
                    "the AI app recreated {}. Recovery kept its current registration and pre-removal backup; resolve the conflict before retrying",
                    record.original_path
                ));
            }
            Ok(RecordRestore::AlreadyPresent) => record.restored = true,
            Err(err) => errors.push(err),
        }
    }

    // A failed cleanup is a distinct, retryable state: the original is restored,
    // but its plaintext backup must remain visible until deletion is verified.
    // Retrying such a record skips restore and only repeats this cleanup.
    let mut backups_clean = true;
    for index in 0..list[pos].records.len() {
        let record = &list[pos].records[index];
        if record_has_recovery_backup(record) && record.restored {
            let backup = match guard
                ._folder
                .verify()
                .and_then(|_| checked_removal_backup_path(record, backup_dir))
            {
                Ok(backup) => backup,
                Err(error) => {
                    backups_clean = false;
                    errors.push(error);
                    continue;
                }
            };
            let cleanup = cleanup_restored_backup(record, &backup);
            if let Err(error) = cleanup {
                errors.push(error);
            }
            if backup_might_exist(&backup) {
                backups_clean = false;
                errors.push(format!(
                    "Recovery kept the backup for {} because its cleanup was not verified",
                    record.original_path
                ));
            }
        }
    }

    // Drop the entry only when fully restored; otherwise persist progress so a retry skips
    // the records already done.
    if backups_clean && list[pos].records.iter().all(|record| record.restored) {
        list.remove(pos);
    }
    write_removals_unlocked(backup_dir, &guard._folder, &mut manifest, &list)?;

    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Restored what it could; {} item(s) could not be restored: {}",
            errors.len(),
            errors.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[cfg(windows)]
    fn enable_case_sensitive_directory(path: &Path) -> bool {
        std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(path)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(windows)]
    fn open_test_file_for_dacl(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
        const READ_CONTROL: u32 = 0x0002_0000;
        const WRITE_DAC: u32 = 0x0004_0000;
        const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0000_0007;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
        let mut options = fs::OpenOptions::new();
        let mut flags = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;
        if path.is_dir() {
            flags |= FILE_FLAG_BACKUP_SEMANTICS;
        }
        options
            .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL | WRITE_DAC)
            .share_mode(FILE_SHARE_READ_WRITE_DELETE)
            .custom_flags(flags);
        options.open(path).unwrap()
    }

    #[cfg(windows)]
    fn install_test_dacl(path: &Path, sddl: &str) -> String {
        let handle = open_test_file_for_dacl(path);
        hangar_fs::apply_windows_dacl_sddl(&handle, sddl).unwrap();
        hangar_fs::capture_windows_dacl_sddl(&handle)
            .unwrap()
            .unwrap()
    }

    #[cfg(windows)]
    fn assert_test_dacl(path: &Path, expected: &str) {
        let handle = open_test_file_for_dacl(path);
        assert!(
            hangar_fs::windows_dacl_matches_sddl(&handle, expected).unwrap(),
            "{} did not retain its exact expected DACL",
            path.display()
        );
    }

    #[cfg(windows)]
    #[test]
    fn case_sensitive_project_identity_separates_cursor_and_database_records() {
        assert_ne!(
            exact_path_spelling(Path::new(r"C:\")),
            exact_path_spelling(Path::new("C:")),
            "a drive root is not the drive-relative current directory"
        );
        let dir = tempdir().unwrap();
        let ordinary = dir.path().join("OrdinaryAlias");
        fs::create_dir(&ordinary).unwrap();
        assert!(
            ProjectPathMatch::new(&ordinary)
                .unwrap()
                .matches(&dir.path().join("ordinaryalias")),
            "an existing alias on ordinary case-insensitive NTFS must match by identity"
        );
        let parent = dir.path().join("case-sensitive-removal");
        fs::create_dir(&parent).unwrap();
        if !enable_case_sensitive_directory(&parent) {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper = parent.join("Foo");
        let lower = parent.join("foo");
        fs::create_dir(&upper).unwrap();
        fs::create_dir(&lower).unwrap();
        let target = ProjectPathMatch::new(&upper).unwrap();
        assert!(!target.matches(&lower));
        assert!(
            target.matches(&upper.join(".")),
            "a native alias must retain access"
        );
        let missing_upper = parent.join("MissingFoo");
        let missing_lower = parent.join("missingfoo");
        let missing = ProjectPathMatch::new(&missing_upper).unwrap();
        assert!(missing.matches(&missing_upper));
        assert!(
            !missing.matches(&missing_lower),
            "missing case-only spellings must fail closed"
        );

        let codex_real_dir = parent.join(".codex");
        let codex_decoy_dir = parent.join(".CODEX");
        fs::create_dir(&codex_real_dir).unwrap();
        fs::create_dir(&codex_decoy_dir).unwrap();
        let codex_real = codex_real_dir.join("config.toml");
        let codex_decoy = codex_decoy_dir.join("config.toml");
        fs::write(&codex_real, b"[projects]").unwrap();
        fs::write(&codex_decoy, b"[projects]").unwrap();
        let roots = RegistryAllowRoots {
            home: Some(parent.clone()),
            appdata: None,
            opencode_db: None,
            hermes_dbs: Vec::new(),
        };
        let recovery_record = |path: &Path| AppRemovalRecord {
            app: "codex".into(),
            original_path: path.to_string_lossy().into_owned(),
            backup_path: String::new(),
            backup_blake3: None,
            backup_volume_id: None,
            backup_inode_key: None,
            config_write: None,
            original_windows_dacl: None,
            directory_acl_tree: None,
            kind: "toml_table".into(),
            json_pointer: None,
            json_key: Some(upper.to_string_lossy().into_owned()),
            json_value: Some(Value::String("[projects]".into())),
            json_occurrence: None,
            db_table: None,
            db_rows_json: None,
            restored: false,
        };
        assert!(is_managed_registry_record(
            &recovery_record(&codex_real),
            &roots
        ));
        assert!(
            !is_managed_registry_record(&recovery_record(&codex_decoy), &roots),
            "case-distinct recovery targets must not pass the managed-path allowlist"
        );

        // Cursor uses the same matcher for each workspace.json folder value and
        // each profileAssociations.workspaces map key.
        let uri = |path: &Path| format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
        let upper_uri = uri(&upper);
        let lower_uri = uri(&lower);
        let upper_workspace = serde_json::json!({ "folder": upper_uri });
        let lower_workspace = serde_json::json!({ "folder": lower_uri });
        assert!(stored_file_uri_matches(
            upper_workspace["folder"].as_str().unwrap(),
            &target
        ));
        assert!(!stored_file_uri_matches(
            lower_workspace["folder"].as_str().unwrap(),
            &target
        ));
        let mut cursor_map = serde_json::Map::new();
        cursor_map.insert(upper_uri.clone(), Value::String("upper".into()));
        cursor_map.insert(lower_uri.clone(), Value::String("lower".into()));
        let matching_cursor_keys = cursor_map
            .keys()
            .filter(|key| stored_file_uri_matches(key, &target))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(matching_cursor_keys, [upper_uri]);
        assert!(antigravity_resource_matches(
            &serde_json::json!({ "folderUri": uri(&upper) }),
            &target
        ));
        assert!(!antigravity_resource_matches(
            &serde_json::json!({ "folderUri": uri(&lower) }),
            &target
        ));

        // Hermes represents the project path directly in sessions.cwd.
        let hermes_db = dir.path().join("hermes.db");
        let upper_text = upper.to_string_lossy().into_owned();
        let lower_text = lower.to_string_lossy().into_owned();
        {
            let conn = rusqlite::Connection::open(&hermes_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, title TEXT, cwd TEXT, started_at REAL, ended_at REAL);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sessions VALUES ('upper','hermes','Upper',?1,1.0,2.0)",
                [&upper_text],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sessions VALUES ('lower','hermes','Lower',?1,1.0,2.0)",
                [&lower_text],
            )
            .unwrap();
        }
        let hermes_record = remove_hermes_registration(
            &hermes_db,
            &upper_text,
            &dir.path().join("hermes-recovery"),
        )
        .unwrap()
        .unwrap();
        let hermes = rusqlite::Connection::open(&hermes_db).unwrap();
        assert_eq!(
            hermes
                .query_row(
                    "SELECT COUNT(*) FROM sessions WHERE id='upper'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            hermes
                .query_row(
                    "SELECT COUNT(*) FROM sessions WHERE id='lower'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
        drop(hermes);
        restore_app_removal(&hermes_record).unwrap();

        // OpenCode stores the same path in three related tables. All upper
        // records are removed together; every lower sibling record survives.
        let opencode_db = dir.path().join("opencode-case.db");
        {
            let conn = rusqlite::Connection::open(&opencode_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE project (id TEXT PRIMARY KEY, worktree TEXT NOT NULL, name TEXT);
                 CREATE TABLE project_directory (project_id TEXT NOT NULL, directory TEXT NOT NULL, type TEXT, PRIMARY KEY(project_id, directory));
                 CREATE TABLE session (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, directory TEXT NOT NULL, title TEXT);",
            )
            .unwrap();
            for (id, path) in [("upper", &upper_text), ("lower", &lower_text)] {
                conn.execute(
                    "INSERT INTO project VALUES (?1,?2,?1)",
                    rusqlite::params![id, path],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO project_directory VALUES (?1,?2,'root')",
                    rusqlite::params![id, path],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO session VALUES (?1,?1,?2,?1)",
                    rusqlite::params![id, path],
                )
                .unwrap();
            }
        }
        let records = remove_opencode_registration(
            &opencode_db,
            &upper_text,
            &dir.path().join("opencode-recovery"),
        )
        .unwrap();
        assert_eq!(records.len(), 3);
        let opencode = rusqlite::Connection::open(&opencode_db).unwrap();
        for (table, key) in [
            ("project", "id"),
            ("project_directory", "project_id"),
            ("session", "project_id"),
        ] {
            assert_eq!(
                opencode
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE {key}='lower'"),
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap(),
                1,
                "lower sibling lost from {table}"
            );
            assert_eq!(
                opencode
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE {key}='upper'"),
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap(),
                0,
                "upper target survived in {table}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn recovery_preimage_and_manifest_are_private_before_contents_are_written() {
        let dir = tempdir().unwrap();
        let source_path = dir.path().join("source.json");
        fs::write(&source_path, b"{\"thirdPartyKey\":\"private\"}").unwrap();
        const GENERIC_READ: u32 = 0x8000_0000;
        const READ_CONTROL: u32 = 0x0002_0000;
        use std::os::windows::fs::OpenOptionsExt;
        let source_acl = open_test_file_for_dacl(&source_path);
        hangar_fs::apply_windows_dacl_sddl(&source_acl, "D:P(A;;FA;;;OW)(A;;FR;;;WD)").unwrap();
        assert!(!hangar_fs::windows_dacl_is_current_user_private(&source_acl, false).unwrap());
        drop(source_acl);
        let _source = PinnedRemovalFile::open(&source_path).unwrap();

        let recovery = dir.path().join("app-removal-backups");
        let _recovery_guard = checked_backup_dir(&recovery).unwrap();
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let mut recovery_options = fs::OpenOptions::new();
        recovery_options
            .access_mode(GENERIC_READ | READ_CONTROL)
            .share_mode(0x0000_0007)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
        let recovery_acl = recovery_options.open(&recovery).unwrap();
        assert!(hangar_fs::windows_dacl_is_current_user_private(&recovery_acl, true).unwrap());
        let backup_path = recovery.join("preimage.json");
        let mut backup =
            PinnedRemovalFile::create_new(&backup_path, NewRemovalFileDacl::Private).unwrap();
        assert!(hangar_fs::windows_dacl_is_current_user_private(backup.file(), false).unwrap());
        backup
            .write_all_durable(b"{\"thirdPartyKey\":\"private\"}")
            .unwrap();
        drop(backup);

        let guard = lock_removals(&recovery).unwrap();
        let mut snapshot = read_removals_unlocked(&recovery, &guard._folder).unwrap();
        write_removals_unlocked(&recovery, &guard._folder, &mut snapshot, &[]).unwrap();
        drop(snapshot);
        drop(guard);
        let manifest = recovery.join("removals.json");
        let manifest = fs::File::open(manifest).unwrap();
        assert!(hangar_fs::windows_dacl_is_current_user_private(&manifest, false).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn whole_file_backup_stays_private_and_restore_recovers_the_external_dacl() {
        let dir = tempdir().unwrap();
        let source_path = dir.path().join("broad-source.json");
        fs::write(&source_path, b"source bytes").unwrap();
        let source = open_test_file_for_dacl(&source_path);
        hangar_fs::apply_windows_dacl_sddl(&source, "D:P(A;;FA;;;OW)(A;;FR;;;WD)").unwrap();
        let expected_dacl = hangar_fs::capture_windows_dacl_sddl(&source)
            .unwrap()
            .unwrap();
        assert!(!hangar_fs::windows_dacl_is_current_user_private(&source, false).unwrap());
        drop(source);

        let recovery = dir.path().join("recovery");
        let record = backup_and_remove_file(&source_path, "antigravity", &recovery).unwrap();
        assert_eq!(
            record.original_windows_dacl.as_deref(),
            Some(expected_dacl.as_str())
        );
        let backup = open_test_file_for_dacl(Path::new(&record.backup_path));
        assert!(hangar_fs::windows_dacl_is_current_user_private(&backup, false).unwrap());
        drop(backup);

        restore_app_removal(&record).unwrap();
        let restored = open_test_file_for_dacl(&source_path);
        assert_eq!(
            hangar_fs::capture_windows_dacl_sddl(&restored)
                .unwrap()
                .as_deref(),
            Some(expected_dacl.as_str())
        );
        assert!(!hangar_fs::windows_dacl_is_current_user_private(&restored, false).unwrap());
        let backup = open_test_file_for_dacl(Path::new(&record.backup_path));
        assert!(hangar_fs::windows_dacl_is_current_user_private(&backup, false).unwrap());
    }

    #[cfg(windows)]
    fn durable_directory_attempt(
        source: &Path,
        recovery: &Path,
        fault: Option<RemovalFaultPoint>,
    ) -> Result<AppRemovalRecord, String> {
        let guard = lock_removals(recovery).unwrap();
        let manifest = read_removals_unlocked(recovery, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(recovery, &guard._folder, "P", manifest);
        set_removal_fault(fault);
        let result = backup_and_remove_dir_with_journal(source, "cursor", recovery, &mut journal);
        set_removal_fault(None);
        drop(journal);
        drop(guard);
        result
    }

    #[cfg(windows)]
    fn broad_acl_workspace(base: &Path, name: &str) -> (PathBuf, PathBuf, PathBuf, [String; 3]) {
        let root = base.join(name);
        let child = root.join("child");
        let file = child.join("history.bin");
        fs::create_dir_all(&child).unwrap();
        fs::write(&file, b"private app history").unwrap();
        let root_dacl = install_test_dacl(&root, "D:P(A;OICI;FA;;;OW)(A;OICI;FR;;;WD)");
        let child_dacl = install_test_dacl(&child, "D:P(A;OICI;FA;;;OW)(A;OICI;FR;;;WD)");
        let file_dacl = install_test_dacl(&file, "D:P(A;;FA;;;OW)(A;;FR;;;WD)");
        (root, child, file, [root_dacl, child_dacl, file_dacl])
    }

    #[cfg(windows)]
    fn assert_workspace_dacls(root: &Path, child: &Path, file: &Path, expected: &[String; 3]) {
        assert_test_dacl(root, &expected[0]);
        assert_test_dacl(child, &expected[1]);
        assert_test_dacl(file, &expected[2]);
    }

    #[cfg(windows)]
    #[test]
    fn directory_recovery_tree_is_private_and_restore_recovers_every_exact_dacl() {
        let dir = tempdir().unwrap();
        let (root, child, file, expected) = broad_acl_workspace(dir.path(), "workspace");
        let recovery = dir.path().join("Recovery");

        let record = backup_and_remove_dir(&root, "cursor", &recovery).unwrap();
        let snapshot = record
            .directory_acl_tree
            .as_ref()
            .expect("new directory records carry the private ACL inventory");
        assert_eq!(snapshot.len(), 3);
        assert!(!root.exists());
        let backup = Path::new(&record.backup_path);
        for (path, directory) in [
            (backup.to_path_buf(), true),
            (backup.join("child"), true),
            (backup.join("child").join("history.bin"), false),
        ] {
            let handle = open_test_file_for_dacl(&path);
            assert!(
                hangar_fs::windows_dacl_is_current_user_private(&handle, directory).unwrap(),
                "{} became readable through its broad source ACL in Recovery",
                path.display()
            );
        }

        restore_app_removal(&record).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"private app history");
        assert_workspace_dacls(&root, &child, &file, &expected);
        assert!(!backup.exists());
    }

    #[cfg(windows)]
    #[test]
    fn dacl_changed_after_snapshot_is_not_overwritten_by_failed_privatization() {
        let dir = tempdir().unwrap();
        let (root, child, file, original) = broad_acl_workspace(dir.path(), "dacl-race");
        let tree = PinnedDirectoryAclTree::capture(&root).unwrap();
        let changed = install_test_dacl(&root, "D:P(A;OICI;FA;;;OW)(A;OICI;FW;;;WD)");

        let (cause, attempted) = match tree.apply_private_at(&root).unwrap_err() {
            DirectoryPrivatizationError::Apply { cause, attempted } => (cause, attempted),
            DirectoryPrivatizationError::Interrupted(cause) => {
                panic!("unexpected synthetic interruption: {cause}")
            }
        };
        assert!(cause.contains("permission changed"), "{cause}");
        assert!(
            !attempted.is_empty(),
            "descendants are privatized before the changed root is detected"
        );
        tree.rollback_private_attempts_at(&root, &attempted)
            .unwrap();

        assert_test_dacl(&root, &changed);
        assert_test_dacl(&child, &original[1]);
        assert_test_dacl(&file, &original[2]);
    }

    #[cfg(windows)]
    #[test]
    fn directory_acl_faults_recover_before_during_after_privatization_and_after_rename() {
        for fault in [
            RemovalFaultPoint::BeforeDirectoryPrivatization,
            RemovalFaultPoint::DuringDirectoryPrivatization,
            RemovalFaultPoint::AfterDirectoryPrivatization,
            RemovalFaultPoint::AfterDirectoryRename,
        ] {
            let dir = tempdir().unwrap();
            let (root, child, file, expected) =
                broad_acl_workspace(dir.path(), &format!("workspace-{fault:?}"));
            let recovery = dir.path().join("Recovery");
            let error = durable_directory_attempt(&root, &recovery, Some(fault)).unwrap_err();
            assert!(
                error.contains("Recovery") || error.contains("interruption"),
                "{error}"
            );
            let pending = list_app_removals(&recovery).unwrap();
            assert_eq!(pending.len(), 1, "missing journal after {fault:?}");
            let record = &pending[0].records[0];

            match fault {
                RemovalFaultPoint::BeforeDirectoryPrivatization => {
                    assert!(root.exists());
                    assert_workspace_dacls(&root, &child, &file, &expected);
                }
                RemovalFaultPoint::DuringDirectoryPrivatization => {
                    assert!(root.exists());
                    let handles = [
                        (open_test_file_for_dacl(&root), true),
                        (open_test_file_for_dacl(&child), true),
                        (open_test_file_for_dacl(&file), false),
                    ];
                    assert!(handles.iter().any(|(handle, directory)| {
                        hangar_fs::windows_dacl_is_current_user_private(handle, *directory).unwrap()
                    }));
                }
                RemovalFaultPoint::AfterDirectoryPrivatization => {
                    assert!(root.exists());
                    for (path, directory) in [(&root, true), (&child, true), (&file, false)] {
                        assert!(hangar_fs::windows_dacl_is_current_user_private(
                            &open_test_file_for_dacl(path),
                            directory,
                        )
                        .unwrap());
                    }
                }
                RemovalFaultPoint::AfterDirectoryRename => {
                    assert!(!root.exists());
                    let backup = Path::new(&record.backup_path);
                    for (path, directory) in [
                        (backup.to_path_buf(), true),
                        (backup.join("child"), true),
                        (backup.join("child").join("history.bin"), false),
                    ] {
                        assert!(hangar_fs::windows_dacl_is_current_user_private(
                            &open_test_file_for_dacl(&path),
                            directory,
                        )
                        .unwrap());
                    }
                }
                _ => unreachable!(),
            }

            let id = pending[0].id.clone();
            restore_app_removal_by_id_with(&recovery, &id, None, |_| true).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"private app history");
            assert_workspace_dacls(&root, &child, &file, &expected);
            assert!(list_app_removals(&recovery).unwrap().is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_directory_privatization_failure_rolls_back_exactly_and_retires_journal() {
        let dir = tempdir().unwrap();
        let (root, child, file, expected) = broad_acl_workspace(dir.path(), "rollback-workspace");
        let recovery = dir.path().join("Recovery");
        let error = durable_directory_attempt(
            &root,
            &recovery,
            Some(RemovalFaultPoint::DirectoryPrivatizationFailure),
        )
        .unwrap_err();
        assert!(error.contains("restored"), "{error}");
        assert_eq!(fs::read(&file).unwrap(), b"private app history");
        assert_workspace_dacls(&root, &child, &file, &expected);
        assert!(list_app_removals(&recovery).unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn directory_recovery_refuses_root_replacement_child_replacement_and_child_reparse() {
        // A prepared pre-move record may only touch the exact original root.
        {
            let dir = tempdir().unwrap();
            let (root, _, _, _) = broad_acl_workspace(dir.path(), "original-replaced");
            let recovery = dir.path().join("Recovery");
            durable_directory_attempt(
                &root,
                &recovery,
                Some(RemovalFaultPoint::BeforeDirectoryPrivatization),
            )
            .unwrap_err();
            let displaced = dir.path().join("exact-old-root");
            fs::rename(&root, &displaced).unwrap();
            fs::create_dir(&root).unwrap();
            fs::write(root.join("fresh.txt"), b"fresh app data").unwrap();
            let pending = list_app_removals(&recovery).unwrap();
            let error = restore_app_removal_by_id_with(&recovery, &pending[0].id, None, |_| true)
                .unwrap_err();
            assert!(
                error.contains("exact object") || error.contains("inventory"),
                "{error}"
            );
            assert_eq!(fs::read(root.join("fresh.txt")).unwrap(), b"fresh app data");
            assert_eq!(list_app_removals(&recovery).unwrap().len(), 1);
        }

        // A same-name child replacement cannot satisfy the saved child identity.
        {
            let dir = tempdir().unwrap();
            let (root, _, _, _) = broad_acl_workspace(dir.path(), "child-replaced");
            let recovery = dir.path().join("Recovery");
            durable_directory_attempt(&root, &recovery, None).unwrap();
            let pending = list_app_removals(&recovery).unwrap();
            let backup = PathBuf::from(&pending[0].records[0].backup_path);
            let child_file = backup.join("child").join("history.bin");
            fs::rename(&child_file, backup.join("old-history.bin")).unwrap();
            fs::write(&child_file, b"replacement").unwrap();
            let error = restore_app_removal_by_id_with(&recovery, &pending[0].id, None, |_| true)
                .unwrap_err();
            assert!(
                error.contains("exact object") || error.contains("inventory"),
                "{error}"
            );
            assert!(!root.exists());
            assert_eq!(fs::read(&child_file).unwrap(), b"replacement");
            assert_eq!(list_app_removals(&recovery).unwrap().len(), 1);
        }

        // A reparse inserted below the backup root is rejected before restore.
        {
            let dir = tempdir().unwrap();
            let (root, _, _, _) = broad_acl_workspace(dir.path(), "child-reparse");
            let recovery = dir.path().join("Recovery");
            durable_directory_attempt(&root, &recovery, None).unwrap();
            let pending = list_app_removals(&recovery).unwrap();
            let backup = PathBuf::from(&pending[0].records[0].backup_path);
            let child = backup.join("child");
            let genuine = dir.path().join("genuine-child");
            fs::rename(&child, &genuine).unwrap();
            let unrelated = dir.path().join("unrelated-child");
            fs::create_dir(&unrelated).unwrap();
            fs::write(unrelated.join("outside.txt"), b"outside").unwrap();
            make_test_junction(&unrelated, &child).unwrap();
            let error = restore_app_removal_by_id_with(&recovery, &pending[0].id, None, |_| true)
                .unwrap_err();
            assert!(
                error.contains("link or junction")
                    || error.contains("unsafe")
                    || error.contains("Recovery folder"),
                "{error}"
            );
            assert!(!root.exists());
            assert_eq!(fs::read(unrelated.join("outside.txt")).unwrap(), b"outside");
            fs::remove_dir(&child).unwrap();
            assert_eq!(list_app_removals(&recovery).unwrap().len(), 1);
        }
    }

    #[cfg(windows)]
    #[test]
    fn cas_blocks_writer_and_same_name_replacement_during_compare_write() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("storage.json");
        let replacement = dir.path().join("replacement.json");
        let displaced = dir.path().join("displaced.json");
        fs::write(&config, b"before").unwrap();
        fs::write(&replacement, b"hostile replacement").unwrap();

        let config_for_hook = config.clone();
        let replacement_for_hook = replacement.clone();
        let displaced_for_hook = displaced.clone();
        CAS_AFTER_COMPARE_HOOK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |_| {
                let writer_target = config_for_hook.clone();
                let writer = std::thread::spawn(move || {
                    fs::OpenOptions::new()
                        .write(true)
                        .open(&writer_target)
                        .and_then(|mut file| file.write_all(b"concurrent update"))
                });
                assert!(writer.join().unwrap().is_err());
                assert!(fs::rename(&config_for_hook, &displaced_for_hook).is_err());
                assert!(fs::rename(&replacement_for_hook, &config_for_hook).is_err());
            }));
        });

        atomic_write_cas(&config, b"after", b"before").unwrap();
        assert_eq!(fs::read(&config).unwrap(), b"after");
        assert_eq!(fs::read(&replacement).unwrap(), b"hostile replacement");
        assert!(!displaced.exists());
    }

    #[cfg(windows)]
    #[test]
    fn cas_refuses_replaced_or_hard_linked_app_file() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let former = dir.path().join("former.toml");
        let alias = dir.path().join("alias.toml");
        fs::write(&config, b"original").unwrap();
        fs::rename(&config, &former).unwrap();
        fs::write(&config, b"concurrent update").unwrap();
        let mismatch = atomic_write_cas(&config, b"new content", b"original").unwrap_err();
        assert!(mismatch.is_definitely_unapplied());
        assert_eq!(fs::read(&config).unwrap(), b"concurrent update");
        assert_eq!(fs::read(&former).unwrap(), b"original");

        fs::hard_link(&config, &alias).unwrap();
        let linked = atomic_write_cas(&config, b"new content", b"concurrent update").unwrap_err();
        assert!(linked.is_definitely_unapplied());
        assert!(linked.to_string().contains("hard links"));
        assert_eq!(fs::read(&config).unwrap(), b"concurrent update");
        assert_eq!(fs::read(&alias).unwrap(), b"concurrent update");
    }

    #[cfg(windows)]
    #[test]
    fn cas_restores_previous_bytes_after_write_verification_failure() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("claude.json");
        fs::write(&config, b"before").unwrap();
        CAS_AFTER_WRITE_FAILURE.with(|slot| slot.set(true));

        let failure = atomic_write_cas(&config, b"after", b"before").unwrap_err();
        assert!(failure.is_definitely_unapplied());
        assert!(failure
            .to_string()
            .contains("previous contents were restored"));
        assert_eq!(fs::read(&config).unwrap(), b"before");
    }

    #[cfg(windows)]
    fn make_test_junction(target: &Path, link: &Path) -> Result<(), String> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

        let mut wide = vec![0u16; 32_768];
        let len = unsafe { GetSystemDirectoryW(wide.as_mut_ptr(), wide.len() as u32) } as usize;
        if len == 0 || len >= wide.len() {
            return Err("could not locate Windows System32".into());
        }
        let cmd = PathBuf::from(OsString::from_wide(&wide[..len])).join("cmd.exe");
        let status = std::process::Command::new(cmd)
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .map_err(|error| error.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| "could not create a local test junction".to_string())
    }

    #[test]
    fn canonicalizes_an_existing_parent_before_comparing_a_missing_restore_target() {
        let dir = tempdir().unwrap();
        let managed = dir.path().join(".gemini").join("config").join("projects");
        fs::create_dir_all(&managed).unwrap();
        let missing = managed.join("project.json");

        let resolved = canonicalize_with_missing_tail(&missing);
        assert_eq!(
            resolved,
            fs::canonicalize(&managed).unwrap().join("project.json")
        );
    }

    #[test]
    fn file_remove_then_restore_roundtrips() {
        let dir = tempdir().unwrap();
        let registry = dir.path().join("abc-123.json");
        let body = br#"{"name":"My Proj"}"#;
        fs::write(&registry, body).unwrap();
        let backups = dir.path().join("backups");

        let record = backup_and_remove_file(&registry, "antigravity", &backups).unwrap();
        assert!(!registry.exists());
        assert!(Path::new(&record.backup_path).exists());
        assert_eq!(record.kind, "file");

        restore_app_removal(&record).unwrap();
        assert!(registry.exists());
        assert_eq!(fs::read(&registry).unwrap(), body);
    }

    #[test]
    fn dir_remove_then_restore_roundtrips() {
        let dir = tempdir().unwrap();
        let ws = dir.path().join("7d0d846999");
        fs::create_dir_all(&ws).unwrap();
        fs::write(ws.join("workspace.json"), br#"{"folder":"file:///x"}"#).unwrap();
        fs::write(ws.join("state.vscdb"), b"binary").unwrap();
        let backups = dir.path().join("backups");

        let record = backup_and_remove_dir(&ws, "cursor", &backups).unwrap();
        assert!(!ws.exists());
        restore_app_removal(&record).unwrap();
        assert!(ws.join("workspace.json").exists());
        assert_eq!(fs::read(ws.join("state.vscdb")).unwrap(), b"binary");
    }

    #[cfg(windows)]
    #[test]
    fn pinned_file_rejects_swap_and_removes_only_the_opened_identity() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("registry.json");
        let displaced = dir.path().join("old-registry.json");
        let replacement = dir.path().join("replacement.json");
        fs::write(&source, b"original registration").unwrap();
        fs::write(&replacement, b"hostile replacement").unwrap();

        let mut pinned = PinnedRemovalFile::open(&source).unwrap();
        assert_eq!(pinned.read_all().unwrap(), b"original registration");

        // This is the former compare/delete window: a hostile process tries to
        // move the checked object away and put another object under its name.
        assert!(fs::rename(&source, &displaced).is_err());
        assert!(fs::rename(&replacement, &source).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original registration");
        assert_eq!(fs::read(&replacement).unwrap(), b"hostile replacement");

        pinned.remove_exact().unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(&replacement).unwrap(), b"hostile replacement");
    }

    #[cfg(windows)]
    #[test]
    fn pinned_directory_rejects_swap_and_moves_only_the_opened_identity() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("workspace");
        let displaced = dir.path().join("old-workspace");
        let replacement = dir.path().join("replacement");
        let recovery = dir.path().join("recovery");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("history.txt"), b"original history").unwrap();
        fs::create_dir(&replacement).unwrap();
        fs::write(replacement.join("fresh.txt"), b"hostile replacement").unwrap();
        fs::create_dir(&recovery).unwrap();

        let pinned = PinnedRemovalDirectory::open(&source).unwrap();
        let destination = PinnedExternalDirectory::open(&recovery, false, true).unwrap();
        assert!(fs::rename(&source, &displaced).is_err());
        assert!(fs::rename(&replacement, &source).is_err());

        pinned.move_exact(&destination, "saved-workspace").unwrap();
        assert!(!source.exists());
        assert_eq!(
            fs::read(recovery.join("saved-workspace").join("history.txt")).unwrap(),
            b"original history"
        );
        assert_eq!(
            fs::read(replacement.join("fresh.txt")).unwrap(),
            b"hostile replacement"
        );
    }

    #[cfg(windows)]
    #[test]
    fn pinned_sqlite_path_rejects_swap_before_path_open() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("state.db");
        let displaced = dir.path().join("old-state.db");
        let replacement = dir.path().join("replacement.db");
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE marker(value TEXT); INSERT INTO marker VALUES ('original');",
            )
            .unwrap();
        }
        {
            let conn = rusqlite::Connection::open(&replacement).unwrap();
            conn.execute_batch(
                "CREATE TABLE marker(value TEXT); INSERT INTO marker VALUES ('replacement');",
            )
            .unwrap();
        }

        let pinned = PinnedSqlitePath::open(&state_db).unwrap();
        assert!(fs::rename(&state_db, &displaced).is_err());
        assert!(fs::rename(&replacement, &state_db).is_err());

        let conn = rusqlite::Connection::open(&state_db).unwrap();
        pinned.verify().unwrap();
        let value: String = conn
            .query_row("SELECT value FROM marker", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "original");
        drop(conn);
        assert!(replacement.exists());
    }

    #[test]
    fn backup_containment_requires_a_path_component_boundary() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("app-removal-backups");
        let original = dir.path().join("project.json");
        fs::write(&original, b"old registration").unwrap();
        let record = backup_and_remove_file(&original, "antigravity", &backups).unwrap();
        assert!(checked_removal_backup_path(&record, &backups).is_ok());

        let mut escaped = record.clone();
        escaped.backup_path = backups.join("..").join("victim").display().to_string();
        assert!(checked_removal_backup_path(&escaped, &backups).is_err());
    }

    #[test]
    fn json_key_remove_then_restore_reinserts_only_that_key() {
        let dir = tempdir().unwrap();
        let storage = dir.path().join("storage.json");
        fs::write(
            &storage,
            br#"{"profileAssociations":{"workspaces":{"file:///c%3A/AI/Proj":"__default__profile__","file:///c%3A/Other":"p2"}}}"#,
        )
        .unwrap();

        // Simulate a json_key removal of the first workspace, then restore it.
        let mut value: Value =
            serde_json::from_str(&fs::read_to_string(&storage).unwrap()).unwrap();
        let removed = value
            .pointer_mut("/profileAssociations/workspaces")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("file:///c%3A/AI/Proj")
            .unwrap();
        fs::write(&storage, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

        let record = AppRemovalRecord {
            app: "cursor".into(),
            original_path: storage.display().to_string(),
            backup_path: String::new(),
            backup_blake3: None,
            backup_volume_id: None,
            backup_inode_key: None,
            config_write: None,
            original_windows_dacl: None,
            directory_acl_tree: None,
            kind: "json_key".into(),
            json_pointer: Some("/profileAssociations/workspaces".into()),
            json_key: Some("file:///c%3A/AI/Proj".into()),
            json_value: Some(removed),
            json_occurrence: None,
            db_table: None,
            db_rows_json: None,
            restored: false,
        };
        restore_app_removal(&record).unwrap();
        let after: Value = serde_json::from_str(&fs::read_to_string(&storage).unwrap()).unwrap();
        let ws = after
            .pointer("/profileAssociations/workspaces")
            .unwrap()
            .as_object()
            .unwrap();
        assert_eq!(ws.len(), 2, "both keys present after restore");
        assert_eq!(ws["file:///c%3A/Other"], Value::from("p2"));
    }

    #[test]
    fn hermes_row_removal_is_surgical_and_reversible() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("state.db");
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT, source TEXT, title TEXT, cwd TEXT, started_at REAL, ended_at REAL);
                 INSERT INTO sessions VALUES ('1','hermes','A','/home/u/proj', 1.0, 2.0);
                 INSERT INTO sessions VALUES ('2','hermes','B','/home/u/other', 1.0, 2.0);",
            )
            .unwrap();
        }
        let backups = dir.path().join("backups");

        let record = remove_hermes_registration(&state_db, "/home/u/proj", &backups)
            .unwrap()
            .expect("the project's session should match");
        assert_eq!(record.kind, "db_rows");
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            let remaining: i64 = conn
                .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
                .unwrap();
            assert_eq!(remaining, 1);
        }

        // Restore re-inserts only the removed row; the other project is never disturbed.
        restore_app_removal(&record).unwrap();
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            let total: i64 = conn
                .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
                .unwrap();
            assert_eq!(total, 2);
            let restored_title: String = conn
                .query_row(
                    "SELECT title FROM sessions WHERE cwd = '/home/u/proj'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(restored_title, "A");
        }

        assert!(
            remove_hermes_registration(&state_db, "/home/u/missing", &backups)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn recreated_sqlite_row_with_same_key_and_different_payload_stays_pending() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("state.db");
        let backups = dir.path().join("recovery");
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, title TEXT, cwd TEXT, started_at REAL, ended_at REAL);
                 INSERT INTO sessions VALUES ('1','hermes','Old title','/home/u/proj', 1.0, 2.0);",
            )
            .unwrap();
        }
        let record = remove_hermes_registration(&state_db, "/home/u/proj", &backups)
            .unwrap()
            .expect("one removed session");
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "INSERT INTO sessions VALUES ('1','hermes','New title','/home/u/proj', 1.0, 2.0);",
            )
            .unwrap();
        }

        let id = list_app_removals(&backups).unwrap()[0].id.clone();
        let error = restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap_err();
        assert!(error.contains("conflicts"), "{error}");
        let title: String = rusqlite::Connection::open(&state_db)
            .unwrap()
            .query_row("SELECT title FROM sessions WHERE id = '1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "New title");
        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].records[0].restored);
        assert_eq!(pending[0].records[0].db_rows_json, record.db_rows_json);

        rusqlite::Connection::open(&state_db)
            .unwrap()
            .execute("DELETE FROM sessions WHERE id = '1'", [])
            .unwrap();
        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        let title: String = rusqlite::Connection::open(&state_db)
            .unwrap()
            .query_row("SELECT title FROM sessions WHERE id = '1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "Old title");
        let pending = list_app_removals(&backups).unwrap();
        assert!(
            pending.is_empty(),
            "unexpected pending journal: {pending:#?}"
        );
    }

    #[test]
    fn hermes_failure_before_commit_rolls_back_rows_and_the_durable_journal() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("state.db");
        let backups = dir.path().join("recovery");
        let conn = rusqlite::Connection::open(&state_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT, source TEXT, title TEXT, cwd TEXT, started_at REAL, ended_at REAL);
             INSERT INTO sessions VALUES ('1','hermes','A','/home/u/proj', 1.0, 2.0);
             INSERT INTO sessions VALUES ('2','hermes','B','/home/u/other', 1.0, 2.0);",
        )
        .unwrap();
        drop(conn);

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        set_removal_fault(Some(RemovalFaultPoint::BeforeSqliteCommit));
        let result =
            remove_hermes_registration_with_journal(&state_db, "/home/u/proj", &mut journal);
        assert!(result.is_err());
        assert!(journal.persisted().is_none());
        drop(journal);
        drop(guard);

        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM sessions"), 2);
        let pending = list_app_removals(&backups).unwrap();
        assert!(
            pending.is_empty(),
            "unexpected pending journal: {pending:#?}"
        );
    }

    /// A store shaped like OpenCode's REAL schema, read from the DDL of a live
    /// store rather than invented: the primary keys that make the re-insert
    /// idempotent, and the `ON DELETE CASCADE` that makes the export order matter.
    fn opencode_store(path: &Path) {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE project (id TEXT PRIMARY KEY, worktree TEXT NOT NULL, name TEXT);
             CREATE TABLE project_directory (
                project_id TEXT NOT NULL, directory TEXT NOT NULL, type TEXT,
                CONSTRAINT project_directory_pk PRIMARY KEY(project_id, directory),
                FOREIGN KEY (project_id) REFERENCES project(id) ON DELETE CASCADE);
             CREATE TABLE session (
                id TEXT PRIMARY KEY, project_id TEXT NOT NULL, directory TEXT NOT NULL, title TEXT,
                FOREIGN KEY (project_id) REFERENCES project(id) ON DELETE CASCADE);
             CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, data TEXT);
             INSERT INTO project VALUES ('p1','C:\\AI\\proj','proj');
             INSERT INTO project VALUES ('p2','C:\\AI\\other','other');
             INSERT INTO project_directory VALUES ('p1','C:\\AI\\proj','root');
             INSERT INTO project_directory VALUES ('p2','C:\\AI\\other','root');
             INSERT INTO session VALUES ('s1','p1','C:\\AI\\proj','Session A');
             INSERT INTO session VALUES ('s2','p2','C:\\AI\\other','Session B');
             INSERT INTO message VALUES ('m1','s1','what the user wrote');
             INSERT INTO message VALUES ('m2','s2','the other project');",
        )
        .unwrap();
    }

    fn count(path: &Path, sql: &str) -> i64 {
        rusqlite::Connection::open(path)
            .unwrap()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    }

    /// Discovery reads an OpenCode project root from `project.worktree`,
    /// `project_directory.directory` AND `session.directory`. Taking only the
    /// first would leave the project discoverable through its sessions, so the
    /// removal would look like it had not worked.
    #[test]
    fn opencode_removal_covers_every_place_the_project_is_recorded() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        opencode_store(&state_db);

        let records =
            remove_opencode_registration(&state_db, "C:\\AI\\proj", &dir.path().join("backups"))
                .unwrap();
        let tables: Vec<String> = records
            .iter()
            .map(|record| record.db_table.clone().unwrap())
            .collect();
        assert_eq!(tables, ["project", "project_directory", "session"]);
        assert!(records.iter().all(|record| record.kind == "db_rows"));

        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM project"), 1);
        assert_eq!(
            count(&state_db, "SELECT COUNT(*) FROM project_directory"),
            1
        );
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM session"), 1);
        // The other project is never disturbed.
        assert_eq!(
            count(&state_db, "SELECT COUNT(*) FROM project WHERE id = 'p2'"),
            1
        );
    }

    /// What the user actually wrote is never destroyed by removing a project:
    /// messages are keyed by session, not by a path, so they stay on disk and are
    /// re-linked the moment the session rows come back.
    #[test]
    fn opencode_removal_leaves_the_conversation_on_disk_and_restores_the_session() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        opencode_store(&state_db);

        let records =
            remove_opencode_registration(&state_db, "C:\\AI\\proj", &dir.path().join("backups"))
                .unwrap();
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM message"), 2);

        for record in &records {
            restore_app_removal(record).unwrap();
        }
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM project"), 2);
        assert_eq!(
            count(&state_db, "SELECT COUNT(*) FROM project_directory"),
            2
        );
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM session"), 2);
        let title: String = rusqlite::Connection::open(&state_db)
            .unwrap()
            .query_row(
                "SELECT title FROM session WHERE directory = 'C:\\AI\\proj'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(title, "Session A");
        // A repeated restore must not duplicate anything.
        for record in &records {
            restore_app_removal(record).unwrap();
        }
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM session"), 2);
    }

    #[test]
    fn opencode_removal_matches_tolerantly_but_never_takes_a_non_match() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        opencode_store(&state_db);

        // A trailing slash and the other slash direction still find an exact
        // spelling. Letter case is retained when the path does not exist.
        let records =
            remove_opencode_registration(&state_db, "C:/AI/proj/", &dir.path().join("backups"))
                .unwrap();
        assert_eq!(records.len(), 3);

        // A project that is not there changes nothing, and neither does a blank
        // root, which must never norm-equal a degenerate empty entry.
        opencode_store(&dir.path().join("second.db"));
        let second = dir.path().join("second.db");
        assert!(remove_opencode_registration(
            &second,
            "C:\\AI\\absent",
            &dir.path().join("backups")
        )
        .unwrap()
        .is_empty());
        assert!(
            remove_opencode_registration(&second, "   ", &dir.path().join("backups"))
                .unwrap()
                .is_empty()
        );
        assert_eq!(count(&second, "SELECT COUNT(*) FROM session"), 2);

        // A missing store is a no-op, not an error.
        assert!(remove_opencode_registration(
            &dir.path().join("nope.db"),
            "C:\\AI\\proj",
            dir.path()
        )
        .unwrap()
        .is_empty());
    }

    /// The trap this nearly shipped with. OpenCode's sessions and directories
    /// declare `ON DELETE CASCADE` on the project row, so deleting the project
    /// before reading the sessions destroys them BEFORE they are exported, and no
    /// restore can bring back a row that was never recorded. Everything is
    /// exported first, and foreign keys are disabled on our own connection, so the
    /// outcome cannot depend on an ambient setting.
    #[test]
    fn opencode_removal_records_the_sessions_a_cascade_would_have_destroyed() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        opencode_store(&state_db);
        {
            // Make the hazard real: enforce the cascade for anyone else who opens it.
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        }

        let records =
            remove_opencode_registration(&state_db, "C:\\AI\\proj", &dir.path().join("backups"))
                .unwrap();

        // The session must be IN the records, not merely gone from the table.
        let session = records
            .iter()
            .find(|record| record.db_table.as_deref() == Some("session"))
            .expect("the session must be recorded before anything is deleted");
        let rows: Vec<Value> =
            serde_json::from_str(session.db_rows_json.as_deref().unwrap()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], Value::String("Session A".to_string()));

        for record in &records {
            restore_app_removal(record).unwrap();
        }
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM session"), 2);
        assert_eq!(
            count(&state_db, "SELECT COUNT(*) FROM project_directory"),
            2
        );
    }

    /// Deleting the three tables one at a time meant a failure on the third left
    /// the first two already deleted, while the `?` discarded the records that
    /// could have put them back — the caller turns the error into a warning and
    /// persists nothing, so those rows were gone for good. The failure is forced
    /// here with a trigger, so this is the real partial-failure path and not a
    /// description of one.
    #[test]
    fn a_failure_part_way_through_leaves_the_opencode_store_exactly_as_it_was() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        opencode_store(&state_db);
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "CREATE TRIGGER refuse_session_delete BEFORE DELETE ON session
                 BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
            )
            .unwrap();
        }

        let error = remove_opencode_registration(&state_db, "C:\\AI\\proj", &dir.path().join("b"))
            .expect_err("the third delete must fail");
        assert!(error.contains("OpenCode"), "{error}");

        // Nothing was given up: the two tables whose deletes DID run are intact.
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM project"), 2);
        assert_eq!(
            count(&state_db, "SELECT COUNT(*) FROM project_directory"),
            2
        );
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM session"), 2);
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM message"), 2);
    }

    #[test]
    fn sqlite_failure_before_commit_rolls_back_rows_and_the_durable_journal() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        let backups = dir.path().join("recovery");
        opencode_store(&state_db);

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        set_removal_fault(Some(RemovalFaultPoint::BeforeSqliteCommit));
        let result =
            remove_opencode_registration_with_journal(&state_db, "C:\\AI\\proj", &mut journal);
        assert!(result.is_err());
        assert!(
            journal.persisted().is_none(),
            "a proven SQLite rollback must retire the unused pre-image"
        );
        drop(journal);
        drop(guard);

        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM project"), 2);
        assert_eq!(
            count(&state_db, "SELECT COUNT(*) FROM project_directory"),
            2
        );
        assert_eq!(count(&state_db, "SELECT COUNT(*) FROM session"), 2);
        assert!(list_app_removals(&backups).unwrap().is_empty());
    }

    /// A store whose schema this build has not seen is skipped, never guessed at.
    #[test]
    fn opencode_removal_skips_a_table_it_does_not_recognise() {
        let dir = tempdir().unwrap();
        let state_db = dir.path().join("opencode.db");
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE session (id TEXT, directory TEXT);
                 INSERT INTO session VALUES ('s1','C:\\AI\\proj');",
            )
            .unwrap();
        }
        let records =
            remove_opencode_registration(&state_db, "C:\\AI\\proj", &dir.path().join("backups"))
                .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].db_table.as_deref(), Some("session"));
    }

    #[test]
    fn linux_cwd_derivation_handles_unc_and_mounted_drive() {
        // UNC home form -> /home/...
        assert_eq!(
            linux_cwd_for_project("\\\\wsl.localhost\\Ubuntu\\home\\u\\proj").as_deref(),
            Some("/home/u/proj")
        );
        // Forward-slash UNC also works.
        assert_eq!(
            linux_cwd_for_project("//wsl.localhost/Ubuntu/home/u/proj").as_deref(),
            Some("/home/u/proj")
        );
        // Windows-mounted-drive form -> /mnt/<drive>/...
        assert_eq!(
            linux_cwd_for_project("C:\\AI\\proj").as_deref(),
            Some("/mnt/c/AI/proj")
        );
        // A relative/garbage path yields nothing (caller no-ops).
        assert_eq!(linux_cwd_for_project("proj").as_deref(), None);
        assert_eq!(linux_cwd_for_project("").as_deref(), None);
    }

    #[test]
    fn codex_toml_table_remove_then_restore_roundtrips() {
        let dir = tempdir().unwrap();
        let config = dir.path().join("config.toml");
        // Real Codex keys are single-quoted literals with single backslashes; `\\` in this
        // Rust string is one backslash in the file.
        fs::write(
            &config,
            "[projects.'C:\\AI\\Keep']\ntrust_level = \"trusted\"\n\n[projects.'C:\\AI\\Proj']\ntrust_level = \"trusted\"\n",
        )
        .unwrap();
        // Simulate the surgical removal directly against this config via the same primitives.
        let original = fs::read_to_string(&config).unwrap();
        let mut doc = original.parse::<toml_edit::DocumentMut>().unwrap();
        let item = doc["projects"]
            .as_table_mut()
            .unwrap()
            .remove("C:\\AI\\Proj")
            .unwrap();
        let mut wrapper = toml_edit::Table::new();
        wrapper.insert("C:\\AI\\Proj", item);
        let mut frag = toml_edit::DocumentMut::new();
        frag.insert("projects", toml_edit::Item::Table(wrapper));
        fs::write(&config, doc.to_string().as_bytes()).unwrap();

        let record = AppRemovalRecord {
            app: "codex".into(),
            original_path: config.display().to_string(),
            backup_path: String::new(),
            backup_blake3: None,
            backup_volume_id: None,
            backup_inode_key: None,
            config_write: None,
            original_windows_dacl: None,
            directory_acl_tree: None,
            kind: "toml_table".into(),
            json_pointer: None,
            json_key: Some("C:\\AI\\Proj".into()),
            json_value: Some(Value::String(frag.to_string())),
            json_occurrence: None,
            db_table: None,
            db_rows_json: None,
            restored: false,
        };
        // After removal the kept project is still there, the removed one gone.
        let after = fs::read_to_string(&config).unwrap();
        assert!(after.contains("Keep"));
        assert!(!after.contains("Proj"));
        // Restore re-inserts exactly the removed table; the kept one is untouched.
        restore_app_removal(&record).unwrap();
        let restored = fs::read_to_string(&config).unwrap();
        let doc2 = restored.parse::<toml_edit::DocumentMut>().unwrap();
        let projects = doc2["projects"].as_table().unwrap();
        assert!(projects.contains_key("C:\\AI\\Keep"));
        assert!(projects.contains_key("C:\\AI\\Proj"));
    }

    #[test]
    fn empty_project_root_never_matches_anything() {
        // The critical guard: a blank root must remove nothing anywhere.
        assert!(remove_cursor_registration("", "backups")
            .unwrap()
            .is_empty());
        assert!(remove_codex_registration("", "backups").unwrap().is_empty());
        assert!(remove_claude_registration("", "backups")
            .unwrap()
            .is_empty());
        let outcome = remove_project_app_registrations("", "backups").unwrap();
        assert!(outcome.records.is_empty());
        assert!(outcome.warnings.is_empty());
    }

    #[test]
    fn antigravity_multi_root_removal_keeps_siblings_and_roundtrips() {
        // An Antigravity per-project file that bundles THREE folder roots: removing one must
        // surgically drop ONLY its resource and leave the two siblings registered (not delete
        // the whole file, which would silently de-register the siblings too).
        let dir = tempdir().unwrap();
        let registry = dir.path().join("uuid-1.json");
        let proj_a = dir.path().join("ProjA");
        let proj_b = dir.path().join("ProjB");
        let proj_c = dir.path().join("ProjC");
        let uri = |p: &Path| format!("file:///{}", p.to_string_lossy().replace('\\', "/"));
        let body = serde_json::json!({
            "projectResources": {
                "resources": [
                    { "folderUri": uri(&proj_a) },
                    { "folderUri": uri(&proj_b) },
                    { "folderUri": uri(&proj_c) },
                ]
            }
        });
        fs::write(&registry, serde_json::to_vec_pretty(&body).unwrap()).unwrap();

        let target = ProjectPathMatch::new(&proj_a).unwrap();
        let backups = dir.path().join("recovery");
        let mut journal = NoopRemovalJournal;
        let records =
            surgically_remove_antigravity_resources(&registry, &target, &backups, &mut journal)
                .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].kind, "json_array_item");
        assert_eq!(
            records[0].json_pointer.as_deref(),
            Some("/projectResources/resources")
        );
        assert!(record_still_pending(&records[0]));

        // The file still exists and now lists ONLY the two siblings.
        assert!(registry.exists(), "multi-root file must NOT be deleted");
        let after: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
        let roots_after: Vec<String> = after
            .pointer("/projectResources/resources")
            .and_then(|n| n.as_array())
            .unwrap()
            .iter()
            .filter_map(|r| r.get("folderUri").and_then(|v| v.as_str()))
            .filter_map(decode_file_uri)
            .map(|path| exact_path_spelling(&path))
            .collect();
        assert!(
            !roots_after.contains(&exact_path_spelling(&proj_a)),
            "target must be gone"
        );
        assert!(
            roots_after.contains(&exact_path_spelling(&proj_b)),
            "sibling B must stay"
        );
        assert!(
            roots_after.contains(&exact_path_spelling(&proj_c)),
            "sibling C must stay"
        );

        // Restore re-appends exactly the removed resource — the target is registered again,
        // and the siblings are untouched.
        restore_record(&records[0]).unwrap();
        let restored: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
        let roots_restored: Vec<String> = restored
            .pointer("/projectResources/resources")
            .and_then(|n| n.as_array())
            .unwrap()
            .iter()
            .filter_map(|r| r.get("folderUri").and_then(|v| v.as_str()))
            .filter_map(decode_file_uri)
            .map(|path| exact_path_spelling(&path))
            .collect();
        assert!(roots_restored.contains(&exact_path_spelling(&proj_a)));
        assert!(roots_restored.contains(&exact_path_spelling(&proj_b)));
        assert!(roots_restored.contains(&exact_path_spelling(&proj_c)));
        assert_eq!(roots_restored.len(), 3);
    }

    #[test]
    fn antigravity_registry_shape_is_fail_closed() {
        let target = ProjectPathMatch::new(Path::new(r"C:\AI\Project")).unwrap();
        let malformed_shape = serde_json::json!({ "name": "Project" });
        assert!(antigravity_removal_mode(&malformed_shape, &target).is_err());

        let unrelated = serde_json::json!({
            "projectResources": {
                "resources": [{ "folderUri": "file:///C:/AI/Other" }]
            }
        });
        assert_eq!(
            antigravity_removal_mode(&unrelated, &target).unwrap(),
            AntigravityRemovalMode::NotPresent
        );
    }

    #[test]
    fn backup_failure_leaves_the_original_intact() {
        let dir = tempdir().unwrap();
        let registry = dir.path().join("keep.json");
        fs::write(&registry, b"data").unwrap();
        let blocker = dir.path().join("not-a-dir");
        fs::write(&blocker, b"x").unwrap();
        let result = backup_and_remove_file(&registry, "antigravity", &blocker.join("sub"));
        assert!(result.is_err());
        assert!(registry.exists());
    }

    #[test]
    fn file_removal_refuses_when_the_registry_changed_after_inspection() {
        let dir = tempdir().unwrap();
        let registry = dir.path().join("project.json");
        let original = br#"{"project":"one"}"#;
        fs::write(&registry, original).unwrap();
        fs::write(&registry, br#"{"project":"one","newSibling":"two"}"#).unwrap();

        let result = backup_and_remove_file_expected(
            &registry,
            "antigravity",
            &dir.path().join("backups"),
            original,
        );

        assert!(result.is_err());
        assert!(
            registry.exists(),
            "a changed registry must never be removed"
        );
        assert!(dir
            .path()
            .join("backups")
            .read_dir()
            .unwrap()
            .next()
            .is_none());
    }

    #[test]
    fn manifest_corruption_does_not_wipe_records() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        fs::create_dir_all(&backups).unwrap();
        // A real removal recorded.
        let registry = dir.path().join("p.json");
        fs::write(&registry, b"{}").unwrap();
        let record = backup_and_remove_file(&registry, "antigravity", &backups).unwrap();
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();
        // Corrupt the manifest, then attempt another record — must NOT silently clobber.
        fs::write(removals_manifest_path(&backups), b"{ not json").unwrap();
        let registry2 = dir.path().join("q.json");
        fs::write(&registry2, b"{}").unwrap();
        let record2 = backup_and_remove_file(&registry2, "antigravity", &backups).unwrap();
        let result = record_app_removal(&backups, "Q", std::slice::from_ref(&record2));
        assert!(
            result.is_err(),
            "a corrupt manifest must abort, not overwrite"
        );
        assert!(
            backups.join("removals.json").exists(),
            "the original manifest survives"
        );
    }

    #[test]
    fn list_then_restore_by_id_clears_the_entry() {
        let dir = tempdir().unwrap();
        let registry = dir.path().join("xyz.json");
        let body = br#"{"name":"P"}"#;
        fs::write(&registry, body).unwrap();
        let backups = dir.path().join("backups");
        // Put the registry under a managed segment so containment passes.
        let managed = dir.path().join(".gemini").join("config").join("projects");
        fs::create_dir_all(&managed).unwrap();
        let managed_registry = managed.join("xyz.json");
        fs::write(&managed_registry, body).unwrap();

        let record = backup_and_remove_file(&managed_registry, "antigravity", &backups).unwrap();
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();

        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);

        restore_app_removal_by_id_with(&backups, &pending[0].id, None, |_| true).unwrap();
        assert!(managed_registry.exists());
        assert_eq!(fs::read(&managed_registry).unwrap(), body);
        assert!(list_app_removals(&backups).unwrap().is_empty());
        assert!(!Path::new(&record.backup_path).exists());
    }

    #[test]
    fn restore_keeps_a_conflicted_record_pending_while_restoring_its_sibling() {
        // The app re-created its registration between the removal and the restore
        // (e.g. reopening the project in Cursor recreates an empty workspace).
        // Restore must not clobber the fresh registration — and must NOT delete
        // the backup either: that backup may be the only copy of the pre-removal
        // data, and the fresh registration is not it.
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let managed = dir.path().join(".gemini").join("config").join("projects");
        fs::create_dir_all(&managed).unwrap();
        let recreated_registry = managed.join("xyz.json");
        let original_body = br#"{"name":"P","history":"precious"}"#;
        fs::write(&recreated_registry, original_body).unwrap();
        let sibling_registry = managed.join("abc.json");
        let sibling_body = br#"{"name":"P-sibling"}"#;
        fs::write(&sibling_registry, sibling_body).unwrap();

        let recreated_record =
            backup_and_remove_file(&recreated_registry, "antigravity", &backups).unwrap();
        let sibling_record =
            backup_and_remove_file(&sibling_registry, "antigravity", &backups).unwrap();
        record_app_removal(
            &backups,
            "P",
            &[recreated_record.clone(), sibling_record.clone()],
        )
        .unwrap()
        .unwrap();
        assert!(!recreated_registry.exists());

        // The app re-creates ONE registration with fresh (different) content;
        // the sibling stays removed. The conflicted record itself must keep
        // the entry visible after the sibling has been restored too.
        let recreated_body = br#"{"name":"P"}"#;
        fs::write(&recreated_registry, recreated_body).unwrap();

        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(
            restore_app_removal_by_id_with(&backups, &pending[0].id, None, |_| true)
                .unwrap_err()
                .contains("recreated")
        );

        // Fresh registration untouched; sibling actually restored (its backup
        // cleaned as usual); the recreated record and backup remain pending.
        assert_eq!(fs::read(&recreated_registry).unwrap(), recreated_body);
        assert_eq!(fs::read(&sibling_registry).unwrap(), sibling_body);
        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].records[0].restored);
        assert!(pending[0].records[1].restored);
        assert!(!Path::new(&sibling_record.backup_path).exists());
        assert!(
            Path::new(&recreated_record.backup_path).exists(),
            "the pre-removal backup must survive an AlreadyPresent restore"
        );
        assert_eq!(
            fs::read(&recreated_record.backup_path).unwrap(),
            original_body
        );
    }

    #[test]
    fn one_recreated_file_stays_pending_before_and_after_restore_conflict() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let managed = dir.path().join(".gemini").join("config").join("projects");
        fs::create_dir_all(&managed).unwrap();
        let registry = managed.join("only.json");
        let original_body = br#"{"history":"pre-removal"}"#;
        fs::write(&registry, original_body).unwrap();
        let record = backup_and_remove_file(&registry, "antigravity", &backups).unwrap();
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();

        // Equal bytes still cannot prove that the application did not recreate
        // the name. A single conflicted record must not vanish from Recovery.
        fs::write(&registry, original_body).unwrap();
        let before = list_app_removals(&backups).unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].records.len(), 1);
        let id = before[0].id.clone();
        assert!(
            restore_app_removal_by_id_with(&backups, &id, None, |_| true)
                .unwrap_err()
                .contains("recreated")
        );
        let after = list_app_removals(&backups).unwrap();
        assert_eq!(after.len(), 1);
        assert!(!after[0].records[0].restored);
        assert_eq!(fs::read(&registry).unwrap(), original_body);
        assert_eq!(fs::read(&record.backup_path).unwrap(), original_body);

        fs::remove_file(&registry).unwrap();
        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        assert_eq!(fs::read(&registry).unwrap(), original_body);
        assert!(list_app_removals(&backups).unwrap().is_empty());
    }

    #[test]
    fn failed_backup_cleanup_stays_visible_and_retry_does_not_reapply_restore() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let managed = dir.path().join(".gemini").join("config").join("projects");
        fs::create_dir_all(&managed).unwrap();
        let registry = managed.join("only.json");
        fs::write(&registry, b"pre-removal history").unwrap();
        let record = backup_and_remove_file(&registry, "antigravity", &backups).unwrap();
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();
        let id = list_app_removals(&backups).unwrap()[0].id.clone();

        set_removal_fault(Some(RemovalFaultPoint::BeforeBackupCleanup));
        let error = restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap_err();
        assert!(error.contains("cleanup"), "{error}");
        assert_eq!(fs::read(&registry).unwrap(), b"pre-removal history");
        assert_eq!(
            fs::read(&record.backup_path).unwrap(),
            b"pre-removal history"
        );
        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].records[0].restored);

        // The app changed its restored registration while the cleanup was
        // waiting. A retry may delete the verified backup but must not restore
        // the old bytes over this current content.
        fs::write(&registry, b"current app history").unwrap();
        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        assert_eq!(fs::read(&registry).unwrap(), b"current app history");
        assert!(!Path::new(&record.backup_path).exists());
        assert!(list_app_removals(&backups).unwrap().is_empty());
    }

    #[test]
    fn one_recreated_directory_stays_pending_before_and_after_restore_conflict() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let managed = dir.path().join(".cursor").join("workspaceStorage");
        fs::create_dir_all(&managed).unwrap();
        let workspace = managed.join("only");
        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("history.txt"), b"pre-removal").unwrap();
        let record = backup_and_remove_dir(&workspace, "cursor", &backups).unwrap();
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();

        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("fresh.txt"), b"new app data").unwrap();
        let before = list_app_removals(&backups).unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].records.len(), 1);
        let id = before[0].id.clone();
        assert!(
            restore_app_removal_by_id_with(&backups, &id, None, |_| true)
                .unwrap_err()
                .contains("recreated")
        );
        let after = list_app_removals(&backups).unwrap();
        assert_eq!(after.len(), 1);
        assert!(!after[0].records[0].restored);
        assert_eq!(
            fs::read(workspace.join("fresh.txt")).unwrap(),
            b"new app data"
        );
        assert_eq!(
            fs::read(Path::new(&record.backup_path).join("history.txt")).unwrap(),
            b"pre-removal"
        );
    }

    #[test]
    fn tampered_manifest_cannot_redirect_restore_to_another_profile_file() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let managed = dir.path().join(".gemini").join("config").join("projects");
        fs::create_dir_all(&managed).unwrap();
        let registry = managed.join("real.json");
        fs::write(&registry, b"original app registration").unwrap();
        let real = backup_and_remove_file(&registry, "antigravity", &backups).unwrap();
        let roots = RegistryAllowRoots {
            home: Some(dir.path().to_path_buf()),
            appdata: Some(dir.path().to_path_buf()),
            opencode_db: None,
            hermes_dbs: Vec::new(),
        };
        assert!(is_managed_registry_record(&real, &roots));

        let unrelated = dir.path().join("private-notes.txt");
        let mut tampered = real.clone();
        tampered.original_path = unrelated.display().to_string();
        assert!(!is_managed_registry_record(&tampered, &roots));
        record_app_removal(&backups, "P", &[tampered])
            .unwrap()
            .unwrap();
        let id = list_app_removals(&backups).unwrap()[0].id.clone();
        assert!(restore_app_removal_by_id(&backups, &id)
            .unwrap_err()
            .contains("unmanaged"));
        assert!(!unrelated.exists());
        assert_eq!(
            fs::read(&real.backup_path).unwrap(),
            b"original app registration"
        );
        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].records[0].restored);
    }

    #[test]
    fn tampered_backup_parent_traversal_cannot_read_or_delete_a_sibling() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let original = dir.path().join("project.json");
        fs::write(&original, b"original registration").unwrap();
        let mut record = backup_and_remove_file(&original, "antigravity", &backups).unwrap();
        let victim = dir.path().join("victim");
        fs::write(&victim, b"private sibling data").unwrap();
        record.backup_path = backups.join("..").join("victim").display().to_string();
        record_app_removal(&backups, "P", &[record])
            .unwrap()
            .unwrap();

        let id = list_app_removals(&backups).unwrap()[0].id.clone();
        let error = restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap_err();
        assert!(error.contains("backup outside"), "{error}");
        assert!(!original.exists());
        assert_eq!(fs::read(&victim).unwrap(), b"private sibling data");
        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].records[0].restored);
    }

    #[test]
    fn restore_refuses_a_reparse_backup_inside_the_recovery_folder() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("backups");
        let managed = dir
            .path()
            .join("Cursor")
            .join("User")
            .join("workspaceStorage");
        fs::create_dir_all(&managed).unwrap();
        let registry = managed.join("real-workspace");
        fs::create_dir(&registry).unwrap();
        fs::write(registry.join("history.txt"), b"original app history").unwrap();
        let record = backup_and_remove_dir(&registry, "cursor", &backups).unwrap();
        record_app_removal(&backups, "P", std::slice::from_ref(&record))
            .unwrap()
            .unwrap();
        let id = list_app_removals(&backups).unwrap()[0].id.clone();
        let link = PathBuf::from(&record.backup_path);
        let genuine_backup = dir.path().join("genuine-backup");
        fs::rename(&link, &genuine_backup).unwrap();
        let outside = dir.path().join("unrelated");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("copy.json"), b"must not be restored").unwrap();
        #[cfg(windows)]
        make_test_junction(&outside, &link).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let error = restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap_err();
        assert!(
            error.contains("link or junction") || error.contains("Recovery folder"),
            "{error}"
        );
        assert!(!registry.exists());
        assert_eq!(
            fs::read(outside.join("copy.json")).unwrap(),
            b"must not be restored"
        );
        assert_eq!(
            fs::read(genuine_backup.join("history.txt")).unwrap(),
            b"original app history"
        );
        assert!(link.exists());
        #[cfg(windows)]
        fs::remove_dir(&link).unwrap();
        #[cfg(unix)]
        fs::remove_file(&link).unwrap();
        fs::rename(&genuine_backup, &link).unwrap();
        let pending = list_app_removals(&backups).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].records[0].restored);
    }

    // Adversarial: the atomic-move primitive must preserve a DEEP nested tree byte-for-byte,
    // and a FAILED move must never partially delete the live folder (the property the old
    // copy-then-remove could violate). Independent runtime check on a sandbox tempdir.
    #[test]
    fn dir_atomic_move_preserves_nested_tree_and_never_partial_deletes_on_failure() {
        let dir = tempdir().unwrap();

        // A fake Cursor-style workspace with a nested tree of binary + text files.
        let ws = dir.path().join("workspace-7d0d");
        fs::create_dir_all(ws.join("sub").join("deeper")).unwrap();
        fs::write(
            ws.join("workspace.json"),
            br#"{"folder":"file:///c%3A/AI/Fake"}"#,
        )
        .unwrap();
        fs::write(ws.join("state.vscdb"), [0u8, 1, 2, 3, 255]).unwrap();
        fs::write(ws.join("sub").join("notes.txt"), b"hello").unwrap();
        fs::write(
            ws.join("sub").join("deeper").join("blob.bin"),
            vec![7u8; 4096],
        )
        .unwrap();
        let recovery = dir.path().join("recovery");

        // Atomic move: the live folder is gone and the recovery copy holds the EXACT tree.
        let record = backup_and_remove_dir(&ws, "cursor", &recovery).unwrap();
        assert!(!ws.exists(), "the live folder is gone after an atomic move");
        let moved = Path::new(&record.backup_path);
        assert_eq!(
            fs::read(moved.join("state.vscdb")).unwrap(),
            [0u8, 1, 2, 3, 255]
        );
        assert_eq!(
            fs::read(moved.join("sub").join("notes.txt")).unwrap(),
            b"hello"
        );
        assert_eq!(
            fs::read(moved.join("sub").join("deeper").join("blob.bin")).unwrap(),
            vec![7u8; 4096]
        );

        // Restore brings the exact tree back and consumes the recovery copy.
        restore_app_removal(&record).unwrap();
        assert_eq!(
            fs::read(ws.join("sub").join("deeper").join("blob.bin")).unwrap(),
            vec![7u8; 4096]
        );
        assert!(
            !moved.exists(),
            "a successful restore consumes the recovery copy"
        );

        // Failure path: the recovery parent is a FILE, so the move cannot proceed. The live
        // folder and every file in it must remain fully intact — no partial deletion.
        let ws2 = dir.path().join("workspace-abcd");
        fs::create_dir_all(&ws2).unwrap();
        fs::write(ws2.join("keep.json"), b"precious").unwrap();
        fs::write(ws2.join("inner.bin"), vec![9u8; 1024]).unwrap();
        let blocker = dir.path().join("blocker-is-a-file");
        fs::write(&blocker, b"not a dir").unwrap();

        let result = backup_and_remove_dir(&ws2, "cursor", &blocker.join("under"));
        assert!(
            result.is_err(),
            "a move that cannot create its recovery area must error"
        );
        assert!(ws2.exists(), "the source folder must survive a failed move");
        assert_eq!(
            fs::read(ws2.join("keep.json")).unwrap(),
            b"precious",
            "no partial deletion of the live folder"
        );
        assert_eq!(fs::read(ws2.join("inner.bin")).unwrap(), vec![9u8; 1024]);
    }

    fn crash_test_json_record(path: &Path) -> AppRemovalRecord {
        AppRemovalRecord {
            app: "test-app".to_string(),
            original_path: path.display().to_string(),
            backup_path: String::new(),
            backup_blake3: None,
            backup_volume_id: None,
            backup_inode_key: None,
            config_write: None,
            original_windows_dacl: None,
            directory_acl_tree: None,
            kind: "json_key".to_string(),
            json_pointer: Some("/projects".to_string()),
            json_key: Some("target".to_string()),
            json_value: Some(serde_json::json!({ "history": "kept" })),
            json_occurrence: None,
            db_table: None,
            db_rows_json: None,
            restored: false,
        }
    }

    #[test]
    fn crash_after_journal_before_external_change_is_a_recoverable_noop() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        let config = dir.path().join("app.json");
        let original = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": { "target": { "history": "kept" } }
        }))
        .unwrap();
        let removed = serde_json::to_vec_pretty(&serde_json::json!({ "projects": {} })).unwrap();
        fs::write(&config, &original).unwrap();
        let record = crash_test_json_record(&config);

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        set_removal_fault(Some(RemovalFaultPoint::AfterJournal));
        let result = apply_config_write_with_preimage(
            &config,
            "test-app",
            &backups,
            &original,
            &removed,
            vec![record],
            &mut journal,
        );
        assert!(result.is_err());
        let persisted = journal.persisted().unwrap();
        let id = persisted.id.clone();
        let preimage = PathBuf::from(&persisted.records[0].backup_path);
        drop(journal);
        drop(guard);

        assert_eq!(fs::read(&config).unwrap(), original);
        assert_eq!(fs::read(&preimage).unwrap(), original);
        assert!(persisted.records[0].config_write.is_some());
        assert_eq!(list_app_removals(&backups).unwrap().len(), 1);
        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        assert_eq!(fs::read(&config).unwrap(), original);
        assert!(!preimage.exists());
        assert!(list_app_removals(&backups).unwrap().is_empty());
    }

    #[test]
    fn crash_after_external_change_keeps_the_preimage_until_recovery() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        let config = dir.path().join("app.json");
        let original = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": { "target": { "history": "kept" } }
        }))
        .unwrap();
        let removed = serde_json::to_vec_pretty(&serde_json::json!({ "projects": {} })).unwrap();
        fs::write(&config, &original).unwrap();
        let record = crash_test_json_record(&config);

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        set_removal_fault(Some(RemovalFaultPoint::AfterExternalChange));
        let result = apply_config_write_with_preimage(
            &config,
            "test-app",
            &backups,
            &original,
            &removed,
            vec![record],
            &mut journal,
        );
        assert!(result.is_err());
        let persisted = journal.persisted().unwrap();
        let id = persisted.id.clone();
        let preimage = PathBuf::from(&persisted.records[0].backup_path);
        drop(journal);
        drop(guard);

        assert_eq!(fs::read(&config).unwrap(), removed);
        assert_eq!(fs::read(&preimage).unwrap(), original);
        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        assert_eq!(fs::read(&config).unwrap(), original);
        assert!(!preimage.exists());
        assert!(list_app_removals(&backups).unwrap().is_empty());
    }

    #[test]
    fn recovery_repairs_a_torn_in_place_config_write_from_the_full_preimage() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        let config = dir.path().join("app.json");
        let original = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": { "target": { "history": "kept" } },
            "unrelated": { "preference": true }
        }))
        .unwrap();
        let removed = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": {},
            "unrelated": { "preference": true }
        }))
        .unwrap();
        fs::write(&config, &original).unwrap();

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        CAS_MID_WRITE_CRASH.with(|slot| slot.set(true));
        let error = apply_config_write_with_preimage(
            &config,
            "test-app",
            &backups,
            &original,
            &removed,
            vec![crash_test_json_record(&config)],
            &mut journal,
        )
        .unwrap_err();
        assert!(error.contains("final external state could not be proven"));

        let persisted = journal.persisted().unwrap();
        let id = persisted.id.clone();
        let record = &persisted.records[0];
        let preimage = PathBuf::from(&record.backup_path);
        assert!(record.config_write.is_some());
        assert_eq!(fs::read(&preimage).unwrap(), original);
        drop(journal);
        drop(guard);

        let torn = fs::read(&config).unwrap();
        assert_ne!(torn, original);
        assert_ne!(torn, removed);
        assert!(serde_json::from_slice::<Value>(&torn).is_err());
        assert_eq!(list_app_removals(&backups).unwrap().len(), 1);

        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        assert_eq!(fs::read(&config).unwrap(), original);
        assert!(!preimage.exists());
        assert!(list_app_removals(&backups).unwrap().is_empty());
    }

    /// DI-2 (2a): an in-place change to an AI app's settings file that tore
    /// (the real write path, stopped mid-write) leaves Recovery's full copy as
    /// the file's only complete one. Start over › Erase Recovery too is
    /// refused, naming the file, with app-removal-backups untouched; Keep
    /// Recovery is still allowed; a whole rewrite by the app (valid JSON
    /// again) or a restore lets the erase through. A missing settings file
    /// and an unreadable journal refuse.
    #[test]
    fn erase_recovery_waits_for_a_torn_app_settings_write() {
        let dir = tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let backups = data_dir.join(crate::start_over::APP_REMOVAL_BACKUPS_FOLDER);
        let config = dir.path().join("app.json");
        let original = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": { "target": { "history": "kept" } },
            "unrelated": { "preference": true }
        }))
        .unwrap();
        let removed = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": {},
            "unrelated": { "preference": true }
        }))
        .unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(&config, &original).unwrap();
        // Nothing journaled yet: nothing waits.
        assert_eq!(
            crate::start_over::unfinished_app_settings_write(&data_dir).unwrap(),
            None
        );

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        CAS_MID_WRITE_CRASH.with(|slot| slot.set(true));
        apply_config_write_with_preimage(
            &config,
            "test-app",
            &backups,
            &original,
            &removed,
            vec![crash_test_json_record(&config)],
            &mut journal,
        )
        .unwrap_err();
        let id = journal.persisted().unwrap().id.clone();
        drop(journal);
        drop(guard);
        assert!(serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).is_err());

        let state = {
            let state = crate::AppState::open(data_dir.join("codehangar.sqlite3")).unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            while crate::startup_status(&state).state != "ready" {
                assert_ne!(crate::startup_status(&state).state, "failed");
                assert!(Instant::now() < deadline, "startup timed out");
                std::thread::sleep(Duration::from_millis(20));
            }
            state
        };
        let manifest_before = fs::read(backups.join(REMOVALS_MANIFEST_LEAF)).unwrap();
        let refused = crate::start_over::reset_all_projects(&state, false).unwrap_err();
        assert!(refused.contains("settings file"), "{refused}");
        assert!(refused.contains("app.json"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
        assert!(!hangar_db::start_over_pending(state.db_path()));
        assert_eq!(
            fs::read(backups.join(REMOVALS_MANIFEST_LEAF)).unwrap(),
            manifest_before,
            "the journal is untouched"
        );
        // Keep Recovery keeps app-removal-backups, so it is allowed.
        crate::start_over::reset_all_projects(&state, true).unwrap();
        assert!(
            crate::start_over::cancel_start_over(&state)
                .unwrap()
                .cancelled
        );

        // Fail closed: the settings file is gone (never proof it is whole).
        let torn = fs::read(&config).unwrap();
        let aside = dir.path().join("app.json.aside");
        fs::rename(&config, &aside).unwrap();
        assert!(crate::start_over::unfinished_app_settings_write(&data_dir)
            .unwrap()
            .is_some());
        fs::rename(&aside, &config).unwrap();

        // The app found its file cut off and wrote fresh defaults: valid JSON,
        // but the person's other settings are gone, so Recovery's copy is
        // still the only complete one and the erase waits (VF-1).
        fs::write(&config, br#"{"projects":{}}"#).unwrap();
        assert!(crate::start_over::unfinished_app_settings_write(&data_dir)
            .unwrap()
            .is_some());
        fs::write(&config, br#"{"projects":{},"rewritten":true}"#).unwrap();
        assert!(crate::start_over::unfinished_app_settings_write(&data_dir)
            .unwrap()
            .is_some());
        // The app rewrote its file keeping everything the change left
        // untouched (values may differ): whole again, so nothing waits.
        fs::write(
            &config,
            br#"{"projects":{},"unrelated":{"preference":false},"rewritten":true}"#,
        )
        .unwrap();
        assert_eq!(
            crate::start_over::unfinished_app_settings_write(&data_dir).unwrap(),
            None
        );
        // Torn again, then restored by the person: nothing waits either.
        fs::write(&config, &torn).unwrap();
        assert!(crate::start_over::unfinished_app_settings_write(&data_dir)
            .unwrap()
            .is_some());
        restore_app_removal_by_id_with(&backups, &id, None, |_| true).unwrap();
        assert_eq!(fs::read(&config).unwrap(), original);
        assert_eq!(
            crate::start_over::unfinished_app_settings_write(&data_dir).unwrap(),
            None
        );
        crate::start_over::reset_all_projects(&state, false).unwrap();
        drop(state);

        // A journal that can't be read refuses (never "nothing waits").
        let other = dir.path().join("other-data");
        let other_backups = other.join(crate::start_over::APP_REMOVAL_BACKUPS_FOLDER);
        fs::create_dir_all(&other).unwrap();
        drop(checked_backup_dir(&other_backups).unwrap());
        fs::write(other_backups.join(REMOVALS_MANIFEST_LEAF), b"not json").unwrap();
        assert!(crate::start_over::unfinished_app_settings_write(&other).is_err());
    }

    /// BV-10: the journal records how many projects the written version keeps,
    /// and a torn write that the app then "repairs" by writing the same
    /// top-level keys with every project gone still waits; one that keeps a
    /// project is whole again.
    #[test]
    fn a_torn_write_rewritten_without_its_projects_still_waits() {
        let dir = tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let backups = data_dir.join(crate::start_over::APP_REMOVAL_BACKUPS_FOLDER);
        let config = dir.path().join(".claude.json");
        let original = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": { "target": {}, "two": {}, "three": {} },
            "unrelated": { "preference": true }
        }))
        .unwrap();
        let removed = serde_json::to_vec_pretty(&serde_json::json!({
            "projects": { "two": {}, "three": {} },
            "unrelated": { "preference": true }
        }))
        .unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(&config, &original).unwrap();

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        CAS_MID_WRITE_CRASH.with(|slot| slot.set(true));
        apply_config_write_with_preimage(
            &config,
            "test-app",
            &backups,
            &original,
            &removed,
            vec![crash_test_json_record(&config)],
            &mut journal,
        )
        .unwrap_err();
        let persisted = journal.persisted().unwrap();
        assert_eq!(
            persisted.records[0]
                .config_write
                .as_ref()
                .and_then(|write| write.kept_projects_count),
            Some(2)
        );
        drop(journal);
        drop(guard);

        // The same top-level keys, every project gone at once.
        fs::write(
            &config,
            br#"{"projects":{},"unrelated":{"preference":true}}"#,
        )
        .unwrap();
        assert!(crate::start_over::unfinished_app_settings_write(&data_dir)
            .unwrap()
            .is_some());
        // A project kept: whole again.
        fs::write(
            &config,
            br#"{"projects":{"two":{}},"unrelated":{"preference":true}}"#,
        )
        .unwrap();
        assert_eq!(
            crate::start_over::unfinished_app_settings_write(&data_dir).unwrap(),
            None
        );
    }

    #[test]
    fn journal_refuses_a_hardlinked_manifest_without_parsing_the_other_name() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        drop(checked_backup_dir(&backups).unwrap());
        let outside = backups.join("other-private-name.json");
        fs::write(&outside, b"[]").unwrap();
        fs::hard_link(&outside, removals_manifest_path(&backups)).unwrap();

        let error = list_app_removals(&backups).unwrap_err();
        assert!(
            error.contains("not one direct local regular file")
                || error.contains("Recovery folder must be a direct local folder"),
            "{error}"
        );
        assert_eq!(fs::read(&outside).unwrap(), b"[]");
    }

    #[cfg(windows)]
    #[test]
    fn journal_refuses_a_reparse_manifest_without_following_its_target() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        drop(checked_backup_dir(&backups).unwrap());
        assert!(list_app_removals(&backups).unwrap().is_empty());
        let outside = dir.path().join("outside-valid-manifest.json");
        fs::write(&outside, b"[]").unwrap();
        let manifest = removals_manifest_path(&backups);
        if std::os::windows::fs::symlink_file(&outside, &manifest).is_err() {
            return;
        }

        let error = list_app_removals(&backups).unwrap_err();
        assert!(
            error.contains("not one direct local regular file")
                || error.contains("Recovery folder must be a direct local folder"),
            "{error}"
        );
        assert_eq!(fs::read(&outside).unwrap(), b"[]");
        assert!(fs::symlink_metadata(&manifest)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[cfg(windows)]
    #[test]
    fn journal_pending_handle_cannot_be_swapped_after_durable_write() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        let record = crash_test_json_record(&dir.path().join("app.json"));
        let stolen = backups.join("stolen-pending.json");
        JOURNAL_AFTER_PENDING_SYNC_HOOK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |pending| {
                assert!(fs::rename(pending, &stolen).is_err());
                assert!(fs::write(pending, b"attacker replacement").is_err());
            }));
        });

        record_app_removal(&backups, "P", &[record]).unwrap();
        assert_eq!(list_app_removals(&backups).unwrap().len(), 1);
        assert!(!backups.join(REMOVALS_PENDING_LEAF).exists());
    }

    #[cfg(windows)]
    #[test]
    fn journal_manifest_handle_blocks_a_swap_after_the_authoritative_read() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        record_app_removal(
            &backups,
            "first",
            &[crash_test_json_record(&dir.path().join("one.json"))],
        )
        .unwrap();
        let stolen = backups.join("stolen-current.json");
        JOURNAL_AFTER_READ_HOOK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |manifest| {
                assert!(fs::rename(manifest, &stolen).is_err());
                assert!(fs::write(manifest, b"attacker replacement").is_err());
            }));
        });

        record_app_removal(
            &backups,
            "second",
            &[crash_test_json_record(&dir.path().join("two.json"))],
        )
        .unwrap();
        let entries = list_app_removals(&backups).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].project_name, "first");
        assert_eq!(entries[1].project_name, "second");
    }

    #[cfg(windows)]
    #[test]
    fn journal_publication_never_replaces_a_concurrent_final_occupant() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        record_app_removal(
            &backups,
            "first",
            &[crash_test_json_record(&dir.path().join("one.json"))],
        )
        .unwrap();
        let final_path = removals_manifest_path(&backups);
        JOURNAL_AFTER_PREVIOUS_RENAME_HOOK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |missing_final| {
                assert_eq!(missing_final, final_path);
                fs::write(missing_final, b"attacker occupant").unwrap();
            }));
        });

        let changed = std::cell::Cell::new(false);
        let result = (|| -> Result<(), String> {
            let guard = lock_removals(&backups)?;
            let manifest = read_removals_unlocked(&backups, &guard._folder)?;
            let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
            apply_after_journal(
                &mut journal,
                vec![crash_test_json_record(&dir.path().join("two.json"))],
                || {
                    changed.set(true);
                    Ok(())
                },
            )?;
            Ok(())
        })();
        assert!(result.is_err());
        assert!(!changed.get());
        assert_eq!(
            fs::read(removals_manifest_path(&backups)).unwrap(),
            b"attacker occupant"
        );
        assert!(backups.join(REMOVALS_PENDING_LEAF).exists());
        assert!(backups.join(REMOVALS_PREVIOUS_LEAF).exists());
    }

    #[test]
    fn late_cleanup_and_sync_failures_keep_the_committed_journal_and_run_the_change() {
        for fault in [
            RemovalFaultPoint::JournalPreviousCleanupFailure,
            RemovalFaultPoint::JournalDirectorySyncFailure,
        ] {
            let dir = tempdir().unwrap();
            let backups = dir.path().join("recovery");
            record_app_removal(
                &backups,
                "first",
                &[crash_test_json_record(&dir.path().join("one.json"))],
            )
            .unwrap();

            let changed = std::cell::Cell::new(false);
            set_removal_fault(Some(fault));
            let result = (|| -> Result<(), String> {
                let guard = lock_removals(&backups)?;
                let manifest = read_removals_unlocked(&backups, &guard._folder)?;
                let mut journal =
                    DurableRemovalJournal::new(&backups, &guard._folder, "second", manifest);
                apply_after_journal(
                    &mut journal,
                    vec![crash_test_json_record(&dir.path().join("two.json"))],
                    || {
                        changed.set(true);
                        Ok(())
                    },
                )?;
                Ok(())
            })();
            set_removal_fault(None);

            result.unwrap();
            assert!(changed.get(), "the external change must follow the commit");
            assert!(
                backups.join(REMOVALS_PREVIOUS_LEAF).exists(),
                "the injected late failure must leave exact cleanup for reconciliation"
            );
            let entries = list_app_removals(&backups).unwrap();
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].project_name, "first");
            assert_eq!(entries[1].project_name, "second");
            assert!(!backups.join(REMOVALS_PREVIOUS_LEAF).exists());
        }
    }

    #[test]
    fn interrupted_journal_publications_rollback_or_commit_at_the_final_rename() {
        for promoted in [false, true] {
            let dir = tempdir().unwrap();
            let backups = dir.path().join("recovery");
            record_app_removal(
                &backups,
                "previous",
                &[crash_test_json_record(&dir.path().join("one.json"))],
            )
            .unwrap();

            let guard = lock_removals(&backups).unwrap();
            let mut snapshot = read_removals_unlocked(&backups, &guard._folder).unwrap();
            let mut pending =
                create_recovery_leaf(&guard._folder, OsStr::new(REMOVALS_PENDING_LEAF)).unwrap();
            pending
                .write_private_durable(&guard._folder, b"[]")
                .unwrap();
            snapshot
                .leaf
                .as_mut()
                .unwrap()
                .rename_no_replace(&guard._folder, OsStr::new(REMOVALS_PREVIOUS_LEAF))
                .unwrap();
            if promoted {
                pending
                    .rename_no_replace(&guard._folder, OsStr::new(REMOVALS_MANIFEST_LEAF))
                    .unwrap();
            }
            drop(pending);
            drop(snapshot);
            drop(guard);

            let entries = list_app_removals(&backups).unwrap();
            if promoted {
                assert!(entries.is_empty());
            } else {
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].project_name, "previous");
            }
            assert!(!backups.join(REMOVALS_PENDING_LEAF).exists());
            assert!(!backups.join(REMOVALS_PREVIOUS_LEAF).exists());
        }
    }

    #[test]
    fn a_late_previous_occupant_cannot_roll_back_the_published_manifest() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        record_app_removal(
            &backups,
            "published",
            &[crash_test_json_record(&dir.path().join("one.json"))],
        )
        .unwrap();
        fs::write(backups.join(REMOVALS_PREVIOUS_LEAF), b"[]").unwrap();

        let entries = list_app_removals(&backups).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].project_name, "published");
        assert!(!backups.join(REMOVALS_PREVIOUS_LEAF).exists());
    }

    #[test]
    fn corrupt_journal_blocks_the_change_before_it_can_run() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        fs::create_dir_all(&backups).unwrap();
        fs::write(removals_manifest_path(&backups), b"{ definitely not json").unwrap();
        let changed = std::cell::Cell::new(false);

        let result = (|| -> Result<(), String> {
            let _guard = lock_removals(&backups)?;
            let manifest = read_removals_unlocked(&backups, &_guard._folder)?;
            let mut journal = DurableRemovalJournal::new(&backups, &_guard._folder, "P", manifest);
            let record = crash_test_json_record(&dir.path().join("app.json"));
            apply_after_journal(&mut journal, vec![record], || {
                changed.set(true);
                Ok(())
            })?;
            Ok(())
        })();

        assert!(result.is_err());
        assert!(
            !changed.get(),
            "a corrupt journal must fail before mutation"
        );
        assert_eq!(
            fs::read(removals_manifest_path(&backups)).unwrap(),
            b"{ definitely not json"
        );
    }

    #[cfg(windows)]
    #[test]
    fn locked_journal_blocks_the_change_before_it_can_run() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        fs::create_dir_all(&backups).unwrap();
        let manifest = removals_manifest_path(&backups);
        fs::write(&manifest, b"[]").unwrap();
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&manifest)
            .unwrap();
        let changed = std::cell::Cell::new(false);

        let result = (|| -> Result<(), String> {
            let _guard = lock_removals(&backups)?;
            let manifest = read_removals_unlocked(&backups, &_guard._folder)?;
            let mut journal = DurableRemovalJournal::new(&backups, &_guard._folder, "P", manifest);
            let record = crash_test_json_record(&dir.path().join("app.json"));
            apply_after_journal(&mut journal, vec![record], || {
                changed.set(true);
                Ok(())
            })?;
            Ok(())
        })();
        drop(held);

        assert!(result.is_err());
        assert!(!changed.get(), "a locked journal must fail before mutation");
        assert_eq!(fs::read(&manifest).unwrap(), b"[]");
    }

    #[test]
    fn journal_updates_from_concurrent_threads_do_not_lose_entries() {
        let dir = tempdir().unwrap();
        let backups = std::sync::Arc::new(dir.path().join("recovery"));
        let mut threads = Vec::new();
        for index in 0..8 {
            let backups = backups.clone();
            threads.push(std::thread::spawn(move || {
                let record = AppRemovalRecord {
                    app: format!("app-{index}"),
                    original_path: format!(r"C:\fake\{index}.json"),
                    backup_path: String::new(),
                    backup_blake3: None,
                    backup_volume_id: None,
                    backup_inode_key: None,
                    config_write: None,
                    original_windows_dacl: None,
                    directory_acl_tree: None,
                    kind: "json_key".to_string(),
                    json_pointer: Some("/projects".to_string()),
                    json_key: Some(index.to_string()),
                    json_value: Some(Value::from(index)),
                    json_occurrence: None,
                    db_table: None,
                    db_rows_json: None,
                    restored: false,
                };
                record_app_removal(&backups, &format!("P-{index}"), &[record])
                    .unwrap()
                    .unwrap()
                    .id
            }));
        }
        let ids = threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<std::collections::HashSet<_>>();
        let entries = list_app_removals(&backups).unwrap();
        assert_eq!(ids.len(), 8);
        assert_eq!(entries.len(), 8);
    }

    #[test]
    fn proven_failed_file_mutation_rolls_back_its_journal_record() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        let registry = dir.path().join("project.json");
        let expected = br#"{"project":"one"}"#;
        let current = br#"{"project":"one","newSibling":"two"}"#;
        fs::write(&registry, current).unwrap();

        let guard = lock_removals(&backups).unwrap();
        let manifest = read_removals_unlocked(&backups, &guard._folder).unwrap();
        let mut journal = DurableRemovalJournal::new(&backups, &guard._folder, "P", manifest);
        let result = backup_and_remove_file_expected_with_journal(
            &registry,
            "antigravity",
            &backups,
            expected,
            &mut journal,
        );
        assert!(result.is_err());
        assert!(journal.persisted().is_none());
        drop(journal);
        drop(guard);

        assert_eq!(fs::read(&registry).unwrap(), current);
        let pending = list_app_removals(&backups).unwrap();
        assert!(
            pending.is_empty(),
            "unexpected pending journal: {pending:#?}"
        );
        assert!(!fs::read_dir(&backups).unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("antigravity-")
        }));
    }

    #[test]
    fn array_restore_preserves_duplicates_and_is_idempotent_per_record() {
        let dir = tempdir().unwrap();
        let backups = dir.path().join("recovery");
        let registry = dir.path().join("antigravity.json");
        let target = dir.path().join("Target");
        let sibling = dir.path().join("Sibling");
        let uri = |path: &Path| format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
        let duplicate = serde_json::json!({ "folderUri": uri(&target) });
        fs::write(
            &registry,
            serde_json::to_vec_pretty(&serde_json::json!({
                "projectResources": {
                    "resources": [duplicate.clone(), duplicate, { "folderUri": uri(&sibling) }]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let mut journal = NoopRemovalJournal;
        let records = surgically_remove_antigravity_resources(
            &registry,
            &ProjectPathMatch::new(&target).unwrap(),
            &backups,
            &mut journal,
        )
        .unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].json_occurrence, Some(1));
        assert_eq!(records[1].json_occurrence, Some(2));

        restore_record(&records[0]).unwrap();
        restore_record(&records[0]).unwrap();
        restore_record(&records[1]).unwrap();
        restore_record(&records[1]).unwrap();
        let restored: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
        let resources = restored
            .pointer("/projectResources/resources")
            .and_then(Value::as_array)
            .unwrap();
        let target_uri = uri(&target);
        assert_eq!(
            resources
                .iter()
                .filter(|item| {
                    item.get("folderUri").and_then(Value::as_str) == Some(target_uri.as_str())
                })
                .count(),
            2
        );
    }
}
