//! Notes and comments kept when a project leaves Code Hangar's list.
//!
//! Comments (`comment`) and code notes (`code_annotation`) hang off catalog
//! nodes. Removing a project from the list deletes its nodes, so these rows
//! used to cascade away with it. The person now chooses what happens to them:
//!
//! * **keep**: before the catalog rows go, every note that would be lost is
//!   copied into `kept_comment` / `kept_code_annotation`, keyed by the project
//!   folder ([`folder_key`]) and by the item's path inside that folder, and the
//!   original row is deleted in the same transaction. When the same folder is
//!   added to the list again, and after each scan of it, every kept note whose
//!   item exists again goes back on that item and leaves the kept table.
//! * **delete**: the notes go with the catalog rows, and so does anything kept
//!   from an earlier removal of the same folder.
//!
//! Rules that keep a note where it belongs:
//!
//! * Only the exact same folder gets its notes back: never a folder inside it,
//!   around it, or merely with the same name.
//! * A temporary look at a folder (an ad-hoc root) and the example projects
//!   never get kept notes back, and closing a temporary look never deletes
//!   notes kept from an earlier removal of that folder.
//! * A note on an item that is gone when the folder comes back stays kept
//!   until the item appears again. Start over erases it with the rest.
//! * Kept notes are never deleted automatically. Every note still waiting (its
//!   folder isn't in the list, or its item isn't in the re-added project) is
//!   listed by [`Db::kept_notes_waiting`] for Settings › Project folders, where
//!   the person can delete one note or every waiting note of one folder.
//! * Putting a note back is idempotent: an identical live note on the same item
//!   is never duplicated, so a retry after a crash or a busy database is safe.

use hangar_core::display_path_for_path;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

use super::{collect_rows, now, Db, DbResult};

pub(crate) const KEPT_NOTES_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS kept_comment (
  id INTEGER PRIMARY KEY,
  folder_key TEXT NOT NULL,
  folder_path TEXT,
  folder_volume_id TEXT,
  folder_file_id TEXT,
  item_path TEXT NOT NULL,
  body TEXT NOT NULL,
  author TEXT NOT NULL,
  source TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  kept_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_kept_comment_folder ON kept_comment(folder_key, id);

CREATE TABLE IF NOT EXISTS kept_code_annotation (
  id INTEGER PRIMARY KEY,
  folder_key TEXT NOT NULL,
  folder_path TEXT,
  folder_volume_id TEXT,
  folder_file_id TEXT,
  item_path TEXT NOT NULL,
  snippet_hash TEXT NOT NULL,
  line_start INTEGER NOT NULL,
  line_end INTEGER NOT NULL,
  snippet_text TEXT NOT NULL,
  note TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  kept_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_kept_code_annotation_folder
  ON kept_code_annotation(folder_key, id);
"#;

pub(crate) fn ensure_kept_notes_schema(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(KEPT_NOTES_SCHEMA)?;
    // The folder as the person knew it, for Settings › Project folders.
    // Rows kept before this column existed show the key instead and remain
    // deliberately ineligible for automatic matching: their original case was
    // lost by the old folded key.
    super::ensure_column(conn, "kept_comment", "folder_path", "TEXT")?;
    super::ensure_column(conn, "kept_code_annotation", "folder_path", "TEXT")?;
    super::ensure_column(conn, "kept_comment", "folder_volume_id", "TEXT")?;
    super::ensure_column(conn, "kept_comment", "folder_file_id", "TEXT")?;
    super::ensure_column(conn, "kept_code_annotation", "folder_volume_id", "TEXT")?;
    super::ensure_column(conn, "kept_code_annotation", "folder_file_id", "TEXT")?;
    migrate_case_preserving_folder_keys(conn, "kept_comment")?;
    migrate_case_preserving_folder_keys(conn, "kept_code_annotation")?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_kept_comment_folder_identity
           ON kept_comment(folder_volume_id, folder_file_id, id);
         CREATE INDEX IF NOT EXISTS idx_kept_code_annotation_folder_identity
           ON kept_code_annotation(folder_volume_id, folder_file_id, id);",
    )?;
    Ok(())
}

/// Upgrade the immediately preceding schema without guessing at native
/// identity. `folder_path` retained the spelling that was folded into the old
/// key, so it can be normalized losslessly. Rows older than `folder_path` keep
/// their legacy key and are handled as untrusted legacy records below.
fn migrate_case_preserving_folder_keys(conn: &Connection, table: &str) -> DbResult<()> {
    let rows = {
        let mut stmt = conn.prepare(&format!(
            "SELECT id, folder_key, folder_path FROM {table} ORDER BY id"
        ))?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?;
        collect_rows(rows)?
    };
    let mut update = conn.prepare(&format!("UPDATE {table} SET folder_key = ?1 WHERE id = ?2"))?;
    for (id, old_key, folder_path) in rows {
        let Some(folder_path) = folder_path.filter(|path| !path.trim().is_empty()) else {
            continue;
        };
        let new_key = folder_key(&folder_path);
        if !new_key.is_empty() && new_key != old_key {
            update.execute(params![new_key, id])?;
        }
    }
    Ok(())
}

/// What happens to a project's notes and comments when it leaves Code
/// Hangar's list. Its folder and files are never touched either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovedProjectNotes {
    /// Keep them out of sight. They come back when the same folder is added again.
    Keep,
    /// Erase them, together with notes kept from an earlier removal of the same folder.
    Delete,
}

impl RemovedProjectNotes {
    /// The frontend sends the person's choice as `keepNotes`.
    pub fn from_keep_choice(keep: bool) -> Self {
        if keep {
            Self::Keep
        } else {
            Self::Delete
        }
    }
}

/// What removing a project from the list would affect, for the confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProjectRemovalSummary {
    /// Live notes and comments that would leave with the project, plus notes
    /// kept from an earlier removal of the same folder that haven't come back.
    pub notes_and_comments: u64,
    /// Review marks or reviews saved for the project exist. They are erased
    /// whatever the person chooses for the notes.
    pub review_history: bool,
    /// One of the example projects. Their folders can't be added again, so
    /// keeping their notes would only hide them: the choice isn't offered.
    pub example_project: bool,
    /// Comments filed under the project on an item that is neither listed by
    /// it nor inside its folder. They have no place to come back to, so they
    /// are erased with the project whatever the person chooses, and are not
    /// part of `notes_and_comments`.
    pub unkeepable_notes: u64,
}

/// Exact user-authored and review state that a project-list removal can erase
/// or move. The digest is derived inside the same SQLite transaction that will
/// perform the removal, so native consent can run while concurrent writers are
/// blocked and the approved set cannot grow afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRemovalAuthorization {
    pub project_id: i64,
    pub project_path: String,
    pub summary: ProjectRemovalSummary,
    pub content_digest: String,
}

/// Case-preserving authority key for one folder spelling: `\\?\` prefixes are
/// dropped, `/` is the separator, and trailing separators are removed. A
/// second spelling is the same folder only when live native identity proves it
/// below; text case is never authority because NTFS directories can opt into
/// case-sensitive names.
pub fn folder_key(path: &str) -> String {
    let mut key = display_path_for_path(path.trim()).replace('\\', "/");
    while key.len() > 1
        && key.ends_with('/')
        && !(key.len() == 3 && key.as_bytes().get(1) == Some(&b':'))
    {
        key.pop();
    }
    key
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NativeFolderIdentity {
    volume_id: String,
    file_id: String,
}

#[derive(Debug, Clone)]
struct ProjectFolderAuthority {
    key: String,
    identity: Option<NativeFolderIdentity>,
    identity_fallback_is_unique: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredFolderAuthority {
    key: String,
    folder_path: Option<String>,
    identity: Option<NativeFolderIdentity>,
}

impl StoredFolderAuthority {
    fn new(
        key: String,
        folder_path: Option<String>,
        volume_id: Option<String>,
        file_id: Option<String>,
    ) -> Self {
        let identity = match (volume_id, file_id) {
            (Some(volume_id), Some(file_id)) if !volume_id.is_empty() && !file_id.is_empty() => {
                Some(NativeFolderIdentity { volume_id, file_id })
            }
            _ => None,
        };
        Self {
            key,
            folder_path,
            identity,
        }
    }

    /// A pre-`folder_path` row has only a case-folded legacy key. It cannot
    /// prove which case-sensitive sibling owned its text.
    fn reliable_key(&self) -> Option<&str> {
        let folder_path = self
            .folder_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())?;
        (folder_key(folder_path) == self.key).then_some(self.key.as_str())
    }

    fn matches(&self, target: &ProjectFolderAuthority) -> bool {
        let Some(key) = self.reliable_key() else {
            return false;
        };
        if key == target.key {
            return true;
        }
        target.identity_fallback_is_unique
            && self.identity.is_some()
            && self.identity == target.identity
    }
}

/// Capture a direct-local directory identity while every ancestor is pinned.
/// Missing, WSL, mapped, linked or otherwise unproved paths retain exact-path
/// semantics and never gain an identity fallback.
fn live_folder_identity(path: &str) -> Option<NativeFolderIdentity> {
    let path = Path::new(path);
    let _pins = hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(path).ok()?;
    let identity = hangar_fs::inspect_path_identity(path);
    match (identity.volume_id, identity.inode_key) {
        (Some(volume_id), Some(file_id)) if !volume_id.is_empty() && !file_id.is_empty() => {
            Some(NativeFolderIdentity { volume_id, file_id })
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct ListedFolder {
    key: String,
    project_id: Option<i64>,
    identity: Option<NativeFolderIdentity>,
}

fn listed_folders(conn: &Connection) -> DbResult<Vec<ListedFolder>> {
    let paths = {
        let mut stmt = conn.prepare("SELECT path FROM scan_root WHERE adhoc = 0 ORDER BY id")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        collect_rows(rows)?
    };
    let mut listed = Vec::with_capacity(paths.len());
    for path in paths {
        let project_id = conn
            .query_row(
                "SELECT id FROM node WHERE kind = 'project' AND path = ?1 ORDER BY id LIMIT 1",
                params![path],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        listed.push(ListedFolder {
            key: folder_key(&path),
            project_id,
            identity: live_folder_identity(&path),
        });
    }
    Ok(listed)
}

fn project_folder_authority(conn: &Connection, path: &str) -> DbResult<ProjectFolderAuthority> {
    let key = folder_key(path);
    let identity = live_folder_identity(path);
    let listed = listed_folders(conn)?;
    let identity_fallback_is_unique = identity.as_ref().is_some_and(|identity| {
        !listed
            .iter()
            .any(|folder| folder.key != key && folder.identity.as_ref() == Some(identity))
    });
    Ok(ProjectFolderAuthority {
        key,
        identity,
        identity_fallback_is_unique,
    })
}

struct LeavingComment {
    id: i64,
    item_path: Option<String>,
    body: String,
    author: String,
    source: String,
    created_at: String,
    updated_at: String,
}

struct LeavingAnnotation {
    id: i64,
    item_path: Option<String>,
    snippet_hash: String,
    line_start: i64,
    line_end: i64,
    snippet_text: String,
    note: String,
    created_at: String,
    updated_at: String,
}

/// Live comments that removing project `?1` would delete: those on the
/// project itself, those filed under it, and those on an item that no other
/// project lists (its node is deleted with the project). The item path is the
/// item's place inside the project, `''` for the project itself, or NULL when
/// the project doesn't list the item. The last column is the item's own path,
/// so [`leaving_comments`] can still place a comment whose item a later scan
/// dropped from the list (a file that left the folder, for example).
const LEAVING_COMMENTS_SQL: &str = "
SELECT c.id,
       CASE WHEN c.node_id = ?1 THEN ''
            ELSE (SELECT ni.path FROM nav_item ni
                   WHERE ni.project_id = ?1 AND ni.node_id = c.node_id
                   ORDER BY ni.id LIMIT 1)
       END,
       c.body, c.author, c.source, c.created_at, c.updated_at,
       (SELECT n.path FROM node n WHERE n.id = c.node_id)
FROM comment c
WHERE c.deleted_at IS NULL
  AND (c.project_id = ?1
       OR c.node_id = ?1
       OR (EXISTS (SELECT 1 FROM nav_item ni
                    WHERE ni.project_id = ?1 AND ni.node_id = c.node_id)
           AND NOT EXISTS (SELECT 1 FROM nav_item other
                            WHERE other.node_id = c.node_id AND other.project_id <> ?1)))
ORDER BY c.id";

/// Code notes whose item is deleted with project `?1` (same item path rule).
const LEAVING_ANNOTATIONS_SQL: &str = "
SELECT a.id,
       CASE WHEN a.node_id = ?1 THEN ''
            ELSE (SELECT ni.path FROM nav_item ni
                   WHERE ni.project_id = ?1 AND ni.node_id = a.node_id
                   ORDER BY ni.id LIMIT 1)
       END,
       a.snippet_hash, a.line_start, a.line_end, a.snippet_text, a.note,
       a.created_at, a.updated_at
FROM code_annotation a
WHERE a.node_id = ?1
   OR (EXISTS (SELECT 1 FROM nav_item ni
                WHERE ni.project_id = ?1 AND ni.node_id = a.node_id)
       AND NOT EXISTS (SELECT 1 FROM nav_item other
                        WHERE other.node_id = a.node_id AND other.project_id <> ?1))
ORDER BY a.id";

/// The item's place inside the project folder, worked out from the item's own
/// path, in the same form as `nav_item.path` (`/` separators, no leading
/// separator). None when the item isn't inside the project folder, so a note
/// on it could never be placed again.
fn item_path_inside(project_path: &str, item_path: &str) -> Option<String> {
    let normalize = |path: &str| {
        let mut path = display_path_for_path(path.trim()).replace('\\', "/");
        while path.len() > 1 && path.ends_with('/') {
            path.pop();
        }
        path
    };
    let root = normalize(project_path);
    let item = normalize(item_path);
    let head = item.get(..root.len())?;
    // This fallback is used when the item is no longer listed and therefore
    // has no stored membership to prove containment. Case folding here would
    // let `Foo` claim an unlisted item below a distinct `foo` on a
    // case-sensitive NTFS directory, so uncertainty is unkeepable.
    if head != root {
        return None;
    }
    let rest = item[root.len()..].strip_prefix('/')?;
    (!rest.is_empty()).then(|| rest.to_string())
}

/// Every comment removing the project would delete. A comment whose item the
/// project no longer lists still gets an item path when the item lies inside
/// the project folder, so Keep keeps it and it comes back if the item is
/// listed again. The rest keep `item_path: None`: they can't be kept.
fn leaving_comments(conn: &Connection, project_id: i64) -> DbResult<Vec<LeavingComment>> {
    let project_folder = project_path(conn, project_id)?;
    let mut stmt = conn.prepare(LEAVING_COMMENTS_SQL)?;
    let rows = stmt.query_map(params![project_id], |row| {
        let listed_path: Option<String> = row.get(1)?;
        let own_path: Option<String> = row.get(7)?;
        let item_path = listed_path.or_else(|| {
            let folder = project_folder.as_deref()?;
            item_path_inside(folder, own_path.as_deref()?)
        });
        Ok(LeavingComment {
            id: row.get(0)?,
            item_path,
            body: row.get(2)?,
            author: row.get(3)?,
            source: row.get(4)?,
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
        })
    })?;
    collect_rows(rows)
}

fn leaving_annotations(conn: &Connection, project_id: i64) -> DbResult<Vec<LeavingAnnotation>> {
    let mut stmt = conn.prepare(LEAVING_ANNOTATIONS_SQL)?;
    let rows = stmt.query_map(params![project_id], |row| {
        Ok(LeavingAnnotation {
            id: row.get(0)?,
            item_path: row.get(1)?,
            snippet_hash: row.get(2)?,
            line_start: row.get(3)?,
            line_end: row.get(4)?,
            snippet_text: row.get(5)?,
            note: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    })?;
    collect_rows(rows)
}

fn project_path(conn: &Connection, project_id: i64) -> DbResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT path FROM node WHERE id = ?1 AND kind = 'project'",
            params![project_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

#[derive(Debug, Clone)]
struct KeptFolderRecord {
    id: i64,
    authority: StoredFolderAuthority,
}

fn kept_folder_records(conn: &Connection, table: &str) -> DbResult<Vec<KeptFolderRecord>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id, folder_key, folder_path, folder_volume_id, folder_file_id
         FROM {table} ORDER BY id"
    ))?;
    let rows = stmt.query_map([], |row| {
        Ok(KeptFolderRecord {
            id: row.get(0)?,
            authority: StoredFolderAuthority::new(
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ),
        })
    })?;
    collect_rows(rows)
}

fn matching_kept_ids(
    conn: &Connection,
    table: &str,
    target: &ProjectFolderAuthority,
) -> DbResult<Vec<i64>> {
    Ok(kept_folder_records(conn, table)?
        .into_iter()
        .filter(|record| record.authority.matches(target))
        .map(|record| record.id)
        .collect())
}

fn kept_count_for_folder(conn: &Connection, target: &ProjectFolderAuthority) -> DbResult<u64> {
    let comments = matching_kept_ids(conn, "kept_comment", target)?.len() as u64;
    let annotations = matching_kept_ids(conn, "kept_code_annotation", target)?.len() as u64;
    Ok(comments.saturating_add(annotations))
}

fn delete_kept_for_folder(conn: &Connection, target: &ProjectFolderAuthority) -> DbResult<()> {
    for (table, ids) in [
        (
            "kept_comment",
            matching_kept_ids(conn, "kept_comment", target)?,
        ),
        (
            "kept_code_annotation",
            matching_kept_ids(conn, "kept_code_annotation", target)?,
        ),
    ] {
        let mut delete = conn.prepare(&format!("DELETE FROM {table} WHERE id = ?1"))?;
        for id in ids {
            delete.execute(params![id])?;
        }
    }
    Ok(())
}

/// Runs inside the removal's transaction, BEFORE the project's list rows are
/// deleted (the item paths are read from them). `None` is a temporary look
/// being closed: its own notes go with it, and notes kept from an earlier
/// removal of the same folder stay kept.
pub(crate) fn before_project_removal(
    conn: &Connection,
    project_id: i64,
    project_path: &str,
    notes: Option<RemovedProjectNotes>,
    expected_authorization: Option<&ProjectRemovalAuthorization>,
) -> DbResult<()> {
    let target = project_folder_authority(conn, project_path)?;
    if let Some(expected) = expected_authorization {
        let current = removal_authorization_for_target(conn, project_id, project_path, &target)?;
        if &current != expected {
            return Err(super::DbError::Message(
                "The project folder or its kept notes changed after the Windows question. Nothing was removed; try again."
                    .to_string(),
            ));
        }
    }
    match notes {
        None => Ok(()),
        Some(RemovedProjectNotes::Delete) => {
            // Live notes cascade with the project's list rows. Notes kept from
            // an earlier removal of this exact folder (or its one proved
            // native alias) are erased too. Legacy or ambiguous rows stay.
            delete_kept_for_folder(conn, &target)
        }
        Some(RemovedProjectNotes::Keep) => {
            keep_leaving_notes(conn, project_id, &target, project_path)
        }
    }
}

fn keep_leaving_notes(
    conn: &Connection,
    project_id: i64,
    target: &ProjectFolderAuthority,
    folder_path: &str,
) -> DbResult<()> {
    let kept_at = now();
    let folder_volume_id = target
        .identity
        .as_ref()
        .map(|identity| identity.volume_id.as_str());
    let folder_file_id = target
        .identity
        .as_ref()
        .map(|identity| identity.file_id.as_str());
    for comment in leaving_comments(conn, project_id)? {
        // A comment on an item outside the project folder has no place to
        // come back to; it goes with the project. The confirmation counts
        // these separately (`unkeepable_notes`) and says they are erased.
        let Some(item_path) = comment.item_path else {
            continue;
        };
        conn.execute(
            "INSERT INTO kept_comment(folder_key, folder_path, folder_volume_id,
                                      folder_file_id, item_path, body, author, source,
                                      created_at, updated_at, kept_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                target.key,
                folder_path,
                folder_volume_id,
                folder_file_id,
                item_path,
                comment.body,
                comment.author,
                comment.source,
                comment.created_at,
                comment.updated_at,
                kept_at,
            ],
        )?;
        conn.execute("DELETE FROM comment WHERE id = ?1", params![comment.id])?;
    }
    for annotation in leaving_annotations(conn, project_id)? {
        let Some(item_path) = annotation.item_path else {
            continue;
        };
        conn.execute(
            "INSERT INTO kept_code_annotation(folder_key, folder_path, folder_volume_id,
                                              folder_file_id, item_path, snippet_hash,
                                              line_start, line_end, snippet_text, note,
                                              created_at, updated_at, kept_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                target.key,
                folder_path,
                folder_volume_id,
                folder_file_id,
                item_path,
                annotation.snippet_hash,
                annotation.line_start,
                annotation.line_end,
                annotation.snippet_text,
                annotation.note,
                annotation.created_at,
                annotation.updated_at,
                kept_at,
            ],
        )?;
        conn.execute(
            "DELETE FROM code_annotation WHERE id = ?1",
            params![annotation.id],
        )?;
    }
    Ok(())
}

fn item_node(conn: &Connection, project_id: i64, item_path: &str) -> DbResult<Option<i64>> {
    if item_path.is_empty() {
        return Ok(Some(project_id));
    }
    Ok(conn
        .query_row(
            "SELECT node_id FROM nav_item
             WHERE project_id = ?1 AND path = ?2 AND node_id IS NOT NULL
             ORDER BY id LIMIT 1",
            params![project_id, item_path],
            |row| row.get::<_, i64>(0),
        )
        .optional()?)
}

/// Put kept notes back on a project that is in the list again. Returns how
/// many came back. Only a listed project (a project folder that isn't a
/// temporary look) with the exact stored spelling, or one unambiguous live
/// native identity, gets them.
pub(crate) fn reattach_kept_notes(conn: &Connection, project_id: i64) -> DbResult<u64> {
    let Some(path) = project_path(conn, project_id)? else {
        return Ok(0);
    };
    let listed = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM scan_root WHERE path = ?1 AND adhoc = 0)",
        params![path],
        |row| row.get::<_, i64>(0),
    )? == 1;
    if !listed {
        return Ok(0);
    }
    let target = project_folder_authority(conn, &path)?;
    if kept_count_for_folder(conn, &target)? == 0 {
        return Ok(0);
    }

    let comments = {
        let mut stmt = conn.prepare(
            "SELECT id, item_path, body, author, source, created_at, updated_at,
                    folder_key, folder_path, folder_volume_id, folder_file_id
             FROM kept_comment ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                StoredFolderAuthority::new(row.get(7)?, row.get(8)?, row.get(9)?, row.get(10)?),
                LeavingComment {
                    id: row.get(0)?,
                    item_path: row.get(1)?,
                    body: row.get(2)?,
                    author: row.get(3)?,
                    source: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                },
            ))
        })?;
        collect_rows(rows)?
            .into_iter()
            .filter(|(authority, _)| authority.matches(&target))
            .collect::<Vec<_>>()
    };
    let annotations = {
        let mut stmt = conn.prepare(
            "SELECT id, item_path, snippet_hash, line_start, line_end, snippet_text, note,
                    created_at, updated_at, folder_key, folder_path,
                    folder_volume_id, folder_file_id
             FROM kept_code_annotation ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                StoredFolderAuthority::new(row.get(9)?, row.get(10)?, row.get(11)?, row.get(12)?),
                LeavingAnnotation {
                    id: row.get(0)?,
                    item_path: row.get(1)?,
                    snippet_hash: row.get(2)?,
                    line_start: row.get(3)?,
                    line_end: row.get(4)?,
                    snippet_text: row.get(5)?,
                    note: row.get(6)?,
                    created_at: row.get(7)?,
                    updated_at: row.get(8)?,
                },
            ))
        })?;
        collect_rows(rows)?
            .into_iter()
            .filter(|(authority, _)| authority.matches(&target))
            .map(|(_, annotation)| annotation)
            .collect::<Vec<_>>()
    };

    let mut restored = 0;
    for (_, comment) in comments {
        let item_path = comment.item_path.unwrap_or_default();
        let Some(node_id) = item_node(conn, project_id, &item_path)? else {
            continue;
        };
        conn.execute(
            "INSERT INTO comment(node_id, project_id, body, author, source, created_at, updated_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
             WHERE NOT EXISTS (
               SELECT 1 FROM comment
               WHERE node_id = ?1 AND body = ?3 AND author = ?4 AND source = ?5
                 AND created_at = ?6 AND deleted_at IS NULL
             )",
            params![
                node_id,
                project_id,
                comment.body,
                comment.author,
                comment.source,
                comment.created_at,
                comment.updated_at
            ],
        )?;
        conn.execute(
            "DELETE FROM kept_comment WHERE id = ?1",
            params![comment.id],
        )?;
        restored += 1;
    }
    for annotation in annotations {
        let item_path = annotation.item_path.unwrap_or_default();
        let Some(node_id) = item_node(conn, project_id, &item_path)? else {
            continue;
        };
        conn.execute(
            "INSERT INTO code_annotation(node_id, snippet_hash, line_start, line_end,
                                         snippet_text, note, created_at, updated_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
             WHERE NOT EXISTS (
               SELECT 1 FROM code_annotation
               WHERE node_id = ?1 AND snippet_hash = ?2 AND line_start = ?3
                 AND line_end = ?4 AND note = ?6 AND created_at = ?7
             )",
            params![
                node_id,
                annotation.snippet_hash,
                annotation.line_start,
                annotation.line_end,
                annotation.snippet_text,
                annotation.note,
                annotation.created_at,
                annotation.updated_at
            ],
        )?;
        conn.execute(
            "DELETE FROM kept_code_annotation WHERE id = ?1",
            params![annotation.id],
        )?;
        restored += 1;
    }
    Ok(restored)
}

fn removal_summary(conn: &Connection, project_id: i64) -> DbResult<ProjectRemovalSummary> {
    let Some(path) = project_path(conn, project_id)? else {
        return Ok(ProjectRemovalSummary::default());
    };
    let target = project_folder_authority(conn, &path)?;
    removal_summary_for_target(conn, project_id, &target)
}

fn removal_summary_for_target(
    conn: &Connection,
    project_id: i64,
    target: &ProjectFolderAuthority,
) -> DbResult<ProjectRemovalSummary> {
    let comments = leaving_comments(conn, project_id)?;
    let unkeepable_notes = comments
        .iter()
        .filter(|comment| comment.item_path.is_none())
        .count() as u64;
    let live_comments = comments.len() as u64 - unkeepable_notes;
    let live_annotations = leaving_annotations(conn, project_id)?
        .into_iter()
        .filter(|annotation| annotation.item_path.is_some())
        .count() as u64;
    let kept = kept_count_for_folder(conn, target)?;
    let review_history = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_review_checkpoint WHERE project_id = ?1)
             OR EXISTS(SELECT 1 FROM change_ledger WHERE project_id = ?1)
             OR EXISTS(SELECT 1 FROM review_evidence WHERE project_id = ?1)",
        params![project_id],
        |row| row.get::<_, i64>(0),
    )? == 1;
    let example_project = conn.query_row(
        "SELECT COALESCE(json_extract(attributes, '$.source'), 'fixture') = 'fixture'
         FROM node WHERE id = ?1",
        params![project_id],
        |row| row.get::<_, i64>(0),
    )? == 1;
    Ok(ProjectRemovalSummary {
        notes_and_comments: live_comments + live_annotations + kept,
        review_history,
        example_project,
        unkeepable_notes,
    })
}

fn hash_projection(hasher: &mut blake3::Hasher, label: &str, value: &str) {
    hasher.update(&(label.len() as u64).to_le_bytes());
    hasher.update(label.as_bytes());
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}

fn json_projection(conn: &Connection, sql: &str, project_id: i64) -> DbResult<String> {
    let value = conn.query_row(sql, params![project_id], |row| row.get(0))?;
    Ok(value)
}

fn matching_kept_json_projection(
    conn: &Connection,
    table: &str,
    target: &ProjectFolderAuthority,
    row_sql: &str,
) -> DbResult<String> {
    let mut rows = Vec::new();
    for id in matching_kept_ids(conn, table, target)? {
        rows.push(conn.query_row(row_sql, params![id], |row| row.get::<_, String>(0))?);
    }
    Ok(format!("[{}]", rows.join(",")))
}

pub(crate) fn removal_authorization(
    conn: &Connection,
    project_id: i64,
    project_path: &str,
) -> DbResult<ProjectRemovalAuthorization> {
    let target = project_folder_authority(conn, project_path)?;
    removal_authorization_for_target(conn, project_id, project_path, &target)
}

fn removal_authorization_for_target(
    conn: &Connection,
    project_id: i64,
    project_path: &str,
    target: &ProjectFolderAuthority,
) -> DbResult<ProjectRemovalAuthorization> {
    let summary = removal_summary_for_target(conn, project_id, target)?;
    let projections = [
        (
            "project",
            "SELECT COALESCE(json_group_array(json_array(id, kind, path, name, attributes, first_seen_at, last_seen_at)), '[]')
             FROM (SELECT id, kind, path, name, attributes, first_seen_at, last_seen_at
                   FROM node WHERE id = ?1 ORDER BY id)",
        ),
        (
            "nav_memberships",
            "SELECT COALESCE(json_group_array(json_array(id, project_id, node_id, path)), '[]')
             FROM (SELECT id, project_id, node_id, path FROM nav_item
                   WHERE node_id = ?1
                      OR node_id IN (SELECT node_id FROM nav_item WHERE project_id = ?1)
                   ORDER BY node_id, project_id, id)",
        ),
        (
            "comments",
            "SELECT COALESCE(json_group_array(json_array(id, node_id, project_id, body, author, source, created_at, updated_at, deleted_at)), '[]')
             FROM (SELECT c.id, c.node_id, c.project_id, c.body, c.author, c.source,
                          c.created_at, c.updated_at, c.deleted_at
                   FROM comment c
                   WHERE c.project_id = ?1 OR c.node_id = ?1
                      OR (EXISTS (SELECT 1 FROM nav_item ni
                                  WHERE ni.project_id = ?1 AND ni.node_id = c.node_id)
                          AND NOT EXISTS (SELECT 1 FROM nav_item other
                                          WHERE other.node_id = c.node_id
                                            AND other.project_id <> ?1))
                   ORDER BY c.id)",
        ),
        (
            "annotations",
            "SELECT COALESCE(json_group_array(json_array(id, node_id, snippet_hash, line_start, line_end, snippet_text, note, created_at, updated_at)), '[]')
             FROM (SELECT a.id, a.node_id, a.snippet_hash, a.line_start, a.line_end,
                          a.snippet_text, a.note, a.created_at, a.updated_at
                   FROM code_annotation a
                   WHERE a.node_id = ?1
                      OR (EXISTS (SELECT 1 FROM nav_item ni
                                  WHERE ni.project_id = ?1 AND ni.node_id = a.node_id)
                          AND NOT EXISTS (SELECT 1 FROM nav_item other
                                          WHERE other.node_id = a.node_id
                                            AND other.project_id <> ?1))
                   ORDER BY a.id)",
        ),
        (
            "review_checkpoint",
            "SELECT COALESCE(json_group_array(json_array(project_id, reviewed_at, session_cutoff_ms, undated_session_fingerprint, git_fingerprint, git_head)), '[]')
             FROM (SELECT project_id, reviewed_at, session_cutoff_ms, undated_session_fingerprint,
                          git_fingerprint, git_head
                   FROM project_review_checkpoint WHERE project_id = ?1 ORDER BY project_id)",
        ),
        (
            "check_approvals",
            "SELECT COALESCE(json_group_array(json_array(project_id, check_id, fingerprint, approved_at)), '[]')
             FROM (SELECT project_id, check_id, fingerprint, approved_at
                   FROM project_check_approval WHERE project_id = ?1 ORDER BY check_id)",
        ),
        (
            "review_evidence",
            "SELECT COALESCE(json_group_array(json_array(id, project_id, source_kind, source_ref, source_modified_ms, observed_at, change_set_json)), '[]')
             FROM (SELECT id, project_id, source_kind, source_ref, source_modified_ms,
                          observed_at, change_set_json
                   FROM review_evidence WHERE project_id = ?1 ORDER BY id)",
        ),
        (
            "change_ledger",
            "SELECT COALESCE(json_group_array(json_array(id, project_id, node_id, source_kind, source_ref, source_modified_ms, observed_at, origin, session_id, before_hash, after_hash, content_hash, previous_entry_hash, entry_hash, encoded_bytes, change_set_json)), '[]')
             FROM (SELECT id, project_id, node_id, source_kind, source_ref, source_modified_ms,
                          observed_at, origin, session_id, before_hash, after_hash, content_hash,
                          previous_entry_hash, entry_hash, encoded_bytes, change_set_json
                   FROM change_ledger WHERE project_id = ?1 ORDER BY id)",
        ),
        (
            "agent_requests",
            "SELECT COALESCE(json_group_array(json_array(id, agent_id, agent_name, kind, target_comment_id, proposed_body, detail, status, created_at, resolved_at, target_kind, target_id, project_id, payload_json, result_json, cross_scope)), '[]')
             FROM (SELECT id, agent_id, agent_name, kind, target_comment_id, proposed_body, detail,
                          status, created_at, resolved_at, target_kind, target_id, project_id,
                          payload_json, result_json, cross_scope
                   FROM agent_request
                   WHERE project_id = ?1
                      OR target_comment_id IN (
                           SELECT c.id FROM comment c
                           WHERE c.project_id = ?1 OR c.node_id = ?1
                              OR (EXISTS (SELECT 1 FROM nav_item ni
                                          WHERE ni.project_id = ?1 AND ni.node_id = c.node_id)
                                  AND NOT EXISTS (SELECT 1 FROM nav_item other
                                                  WHERE other.node_id = c.node_id
                                                    AND other.project_id <> ?1)))
                   ORDER BY id)",
        ),
    ];
    let mut hasher = blake3::Hasher::new();
    hash_projection(&mut hasher, "project_id", &project_id.to_string());
    hash_projection(&mut hasher, "project_path", project_path);
    for (label, sql) in projections {
        let value = json_projection(conn, sql, project_id)?;
        hash_projection(&mut hasher, label, &value);
    }
    let kept_comments = matching_kept_json_projection(
        conn,
        "kept_comment",
        target,
        "SELECT json_array(id, folder_key, folder_path, folder_volume_id, folder_file_id,
                           item_path, body, author, source, created_at, updated_at, kept_at)
         FROM kept_comment WHERE id = ?1",
    )?;
    hash_projection(&mut hasher, "kept_comments", &kept_comments);
    let kept_annotations = matching_kept_json_projection(
        conn,
        "kept_code_annotation",
        target,
        "SELECT json_array(id, folder_key, folder_path, folder_volume_id, folder_file_id,
                           item_path, snippet_hash, line_start, line_end, snippet_text, note,
                           created_at, updated_at, kept_at)
         FROM kept_code_annotation WHERE id = ?1",
    )?;
    hash_projection(&mut hasher, "kept_annotations", &kept_annotations);
    Ok(ProjectRemovalAuthorization {
        project_id,
        project_path: project_path.to_string(),
        summary,
        content_digest: hasher.finalize().to_hex().to_string(),
    })
}

/// Which kept table a kept note lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptNoteKind {
    /// A comment (`kept_comment`), on the project itself or on one of its items.
    Comment,
    /// A code note on a few lines of a file (`kept_code_annotation`).
    CodeNote,
}

/// Why a kept note hasn't come back yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptNoteWaitReason {
    /// No project folder in the list is exactly this folder (a temporary look
    /// doesn't count). The note comes back when the folder is added again.
    FolderNotAdded,
    /// The folder is back in the list, but the project doesn't list the item
    /// the note was on. It comes back if the item appears after a scan.
    ItemNotInList,
}

/// A kept note that is still waiting to come back. Reading it changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingKeptNote {
    pub kind: KeptNoteKind,
    /// The row id inside the kept table named by `kind`.
    pub id: i64,
    /// [`folder_key`] of the project folder; groups the notes of one folder.
    pub folder_key: String,
    /// The folder as it was in the list when the project was removed (the key
    /// for notes kept before the folder was recorded).
    pub folder: String,
    /// The item's place inside the folder, `''` for the project itself.
    pub item_path: String,
    /// The comment text, or the code note.
    pub text: String,
    /// Lines of a code note (`None` for comments).
    pub lines: Option<(i64, i64)>,
    /// When the note was written and when it was kept.
    pub created_at: String,
    pub kept_at: String,
    pub reason: KeptNoteWaitReason,
    /// Internal proof used by exact confirmations. It is intentionally absent
    /// from renderer DTOs; the user-facing folder and key above are enough to
    /// explain the record.
    folder_authority: StoredFolderAuthority,
}

/// Exact, non-secret identity of one waiting kept note. The digest covers the
/// complete waiting record, including the full text, so a confirmation cannot
/// delete a note that changed after it was shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptNoteDeleteTarget {
    pub kind: KeptNoteKind,
    pub id: i64,
    pub record_digest: String,
}

fn digest_field(hasher: &mut blake3::Hasher, value: &[u8]) {
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value);
}

fn waiting_kept_note_digest(note: &WaitingKeptNote) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"code-hangar-kept-note-v2\0");
    hasher.update(&[match note.kind {
        KeptNoteKind::Comment => 0,
        KeptNoteKind::CodeNote => 1,
    }]);
    hasher.update(&note.id.to_le_bytes());
    for value in [
        note.folder_key.as_bytes(),
        note.folder.as_bytes(),
        note.item_path.as_bytes(),
        note.text.as_bytes(),
        note.created_at.as_bytes(),
        note.kept_at.as_bytes(),
    ] {
        digest_field(&mut hasher, value);
    }
    digest_field(
        &mut hasher,
        note.folder_authority
            .folder_path
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
    );
    digest_field(
        &mut hasher,
        note.folder_authority
            .identity
            .as_ref()
            .map(|identity| identity.volume_id.as_str())
            .unwrap_or_default()
            .as_bytes(),
    );
    digest_field(
        &mut hasher,
        note.folder_authority
            .identity
            .as_ref()
            .map(|identity| identity.file_id.as_str())
            .unwrap_or_default()
            .as_bytes(),
    );
    match note.lines {
        Some((start, end)) => {
            hasher.update(&[1]);
            hasher.update(&start.to_le_bytes());
            hasher.update(&end.to_le_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
    hasher.update(&[match note.reason {
        KeptNoteWaitReason::FolderNotAdded => 0,
        KeptNoteWaitReason::ItemNotInList => 1,
    }]);
    format!("blake3:{}", hasher.finalize().to_hex())
}

impl WaitingKeptNote {
    pub fn delete_target(&self) -> KeptNoteDeleteTarget {
        KeptNoteDeleteTarget {
            kind: self.kind,
            id: self.id,
            record_digest: waiting_kept_note_digest(self),
        }
    }
}

fn listed_folder_for_record<'a>(
    authority: &StoredFolderAuthority,
    listed: &'a [ListedFolder],
) -> Option<&'a ListedFolder> {
    let key = authority.reliable_key()?;
    let mut exact = listed.iter().filter(|folder| folder.key == key);
    if let Some(first) = exact.next() {
        return exact.next().is_none().then_some(first);
    }
    let identity = authority.identity.as_ref()?;
    let mut native = listed
        .iter()
        .filter(|folder| folder.identity.as_ref() == Some(identity));
    let first = native.next()?;
    native.next().is_none().then_some(first)
}

/// Every kept note still waiting, newest kept first. With `only_key`, just
/// the notes of that one folder. A note whose folder is back and whose item is
/// listed again is about to come back (the next scan puts it back), so it isn't
/// waiting and isn't returned.
fn waiting_kept_notes(conn: &Connection, only_key: Option<&str>) -> DbResult<Vec<WaitingKeptNote>> {
    let listed = listed_folders(conn)?;
    let mut candidates = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, folder_key, folder_path, item_path, body,
                    created_at, kept_at, folder_volume_id, folder_file_id
             FROM kept_comment
             WHERE ?1 IS NULL OR folder_key = ?1",
        )?;
        let rows = stmt.query_map(params![only_key], |row| {
            let key = row.get::<_, String>(1)?;
            let folder_path = row.get::<_, Option<String>>(2)?;
            let folder = folder_path.clone().unwrap_or_else(|| key.clone());
            Ok((
                KeptNoteKind::Comment,
                row.get::<_, i64>(0)?,
                key.clone(),
                folder,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                None,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                StoredFolderAuthority::new(key, folder_path, row.get(7)?, row.get(8)?),
            ))
        })?;
        candidates.extend(collect_rows(rows)?);
    }
    {
        let mut stmt = conn.prepare(
            "SELECT id, folder_key, folder_path, item_path, note,
                    line_start, line_end, created_at, kept_at,
                    folder_volume_id, folder_file_id
             FROM kept_code_annotation
             WHERE ?1 IS NULL OR folder_key = ?1",
        )?;
        let rows = stmt.query_map(params![only_key], |row| {
            let key = row.get::<_, String>(1)?;
            let folder_path = row.get::<_, Option<String>>(2)?;
            let folder = folder_path.clone().unwrap_or_else(|| key.clone());
            Ok((
                KeptNoteKind::CodeNote,
                row.get::<_, i64>(0)?,
                key.clone(),
                folder,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                Some((row.get::<_, i64>(5)?, row.get::<_, i64>(6)?)),
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                StoredFolderAuthority::new(key, folder_path, row.get(9)?, row.get(10)?),
            ))
        })?;
        candidates.extend(collect_rows(rows)?);
    }

    let mut waiting = Vec::new();
    for (kind, id, key, folder, item_path, text, lines, created_at, kept_at, authority) in
        candidates
    {
        let reason = match listed_folder_for_record(&authority, &listed) {
            None => KeptNoteWaitReason::FolderNotAdded,
            Some(ListedFolder {
                project_id: None, ..
            }) => KeptNoteWaitReason::ItemNotInList,
            Some(ListedFolder {
                project_id: Some(project_id),
                ..
            }) => {
                if item_node(conn, *project_id, &item_path)?.is_some() {
                    continue;
                }
                KeptNoteWaitReason::ItemNotInList
            }
        };
        waiting.push(WaitingKeptNote {
            kind,
            id,
            folder_key: key,
            folder,
            item_path,
            text,
            lines,
            created_at,
            kept_at,
            reason,
            folder_authority: authority,
        });
    }
    waiting.sort_by(|a, b| {
        b.kept_at
            .cmp(&a.kept_at)
            .then_with(|| a.folder_key.cmp(&b.folder_key))
            .then_with(|| a.item_path.cmp(&b.item_path))
            .then_with(|| (a.kind as u8).cmp(&(b.kind as u8)))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(waiting)
}

fn kept_table(kind: KeptNoteKind) -> &'static str {
    match kind {
        KeptNoteKind::Comment => "kept_comment",
        KeptNoteKind::CodeNote => "kept_code_annotation",
    }
}

impl Db {
    /// Kept notes that haven't come back: their folder isn't in the list, or
    /// the re-added project doesn't list their item. Reads only. Code Hangar
    /// never deletes them by itself; Settings › Project folders lists them.
    pub fn kept_notes_waiting(&self) -> DbResult<Vec<WaitingKeptNote>> {
        self.with_read_conn(|conn| waiting_kept_notes(conn, None))
    }

    /// Delete one kept note for good, when the person asks. Returns how many
    /// rows went (0 when it already came back or was deleted). Never touches
    /// live notes or any file.
    pub fn kept_note_delete(&self, kind: KeptNoteKind, id: i64) -> DbResult<u64> {
        self.with_writer(|conn| {
            let deleted = conn.execute(
                &format!("DELETE FROM {} WHERE id = ?1", kept_table(kind)),
                params![id],
            )?;
            Ok(deleted as u64)
        })
    }

    /// Delete only the complete waiting record that was natively confirmed.
    pub fn kept_note_delete_exact(&self, expected: &KeptNoteDeleteTarget) -> DbResult<u64> {
        self.with_writer(|conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current = waiting_kept_notes(&tx, None)?
                .into_iter()
                .find(|note| note.kind == expected.kind && note.id == expected.id)
                .map(|note| note.delete_target());
            if current.as_ref() != Some(expected) {
                return Err(super::DbError::Message(
                    "That kept note changed after the Windows question. Nothing was deleted."
                        .to_string(),
                ));
            }
            let deleted = tx.execute(
                &format!("DELETE FROM {} WHERE id = ?1", kept_table(expected.kind)),
                params![expected.id],
            )?;
            if deleted != 1 {
                return Err(super::DbError::Message(
                    "That kept note changed after the Windows question. Nothing was deleted."
                        .to_string(),
                ));
            }
            tx.commit()?;
            Ok(1)
        })
    }

    /// Delete, for good, every kept note of one folder that is still waiting
    /// (the ones Settings shows). A note of that folder that is about to come
    /// back stays. Returns how many went. Never touches live notes or files.
    pub fn kept_notes_delete_folder(&self, folder_key: &str) -> DbResult<u64> {
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let waiting = waiting_kept_notes(&tx, Some(folder_key))?;
            if waiting.iter().any(|note| {
                note.folder_authority.reliable_key() != Some(folder_key)
            }) {
                return Err(super::DbError::Message(
                    "Those kept notes use a legacy or ambiguous folder identity. Nothing was deleted; delete individual notes instead."
                        .to_string(),
                ));
            }
            let mut deleted = 0u64;
            for note in &waiting {
                deleted += tx.execute(
                    &format!("DELETE FROM {} WHERE id = ?1", kept_table(note.kind)),
                    params![note.id],
                )? as u64;
            }
            tx.commit()?;
            Ok(deleted)
        })
    }

    /// Delete one exact, complete set of waiting notes for a folder. A newly
    /// kept, restored, or edited record makes the whole transaction refuse.
    pub fn kept_notes_delete_folder_exact(
        &self,
        folder_key: &str,
        expected: &[KeptNoteDeleteTarget],
    ) -> DbResult<u64> {
        self.with_writer(|conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let waiting = waiting_kept_notes(&tx, Some(folder_key))?;
            if waiting.iter().any(|note| {
                note.folder_authority.reliable_key() != Some(folder_key)
            }) {
                return Err(super::DbError::Message(
                    "Those kept notes use a legacy or ambiguous folder identity. Nothing was deleted; delete individual notes instead."
                        .to_string(),
                ));
            }
            let mut current = waiting
                .into_iter()
                .map(|note| note.delete_target())
                .collect::<Vec<_>>();
            let mut expected = expected.to_vec();
            let sort = |left: &KeptNoteDeleteTarget, right: &KeptNoteDeleteTarget| {
                (left.kind as u8)
                    .cmp(&(right.kind as u8))
                    .then(left.id.cmp(&right.id))
                    .then(left.record_digest.cmp(&right.record_digest))
            };
            current.sort_by(sort);
            expected.sort_by(sort);
            if current != expected || expected.is_empty() {
                return Err(super::DbError::Message(
                    "The kept notes for that folder changed after the Windows question. Nothing was deleted."
                        .to_string(),
                ));
            }
            let mut deleted = 0u64;
            for note in &expected {
                deleted += tx.execute(
                    &format!("DELETE FROM {} WHERE id = ?1", kept_table(note.kind)),
                    params![note.id],
                )? as u64;
            }
            if deleted != expected.len() as u64 {
                return Err(super::DbError::Message(
                    "The kept notes for that folder changed after the Windows question. Nothing was deleted."
                        .to_string(),
                ));
            }
            tx.commit()?;
            Ok(deleted)
        })
    }

    /// What removing this project from the list would affect: how many notes
    /// and comments the person can keep or delete, and whether review marks
    /// or saved reviews exist (they are erased either way). Reads only.
    pub fn project_removal_summary(&self, project_id: i64) -> DbResult<ProjectRemovalSummary> {
        self.with_read_conn(|conn| removal_summary(conn, project_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DbError;
    use hangar_core::ScannedFile;
    use std::fs;
    use tempfile::tempdir;

    fn file(path: &std::path::Path, relative: &str) -> ScannedFile {
        ScannedFile {
            absolute_path: path.to_string_lossy().to_string(),
            relative_path: relative.to_string(),
            display_path: relative.to_string(),
            display_name: relative.to_string(),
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
        }
    }

    struct Scanned {
        root_id: i64,
        project_id: i64,
        readme: i64,
        main: i64,
        path: String,
    }

    /// Add a folder to the list and scan two files into it.
    fn add_and_scan(db: &Db, dir: &std::path::Path) -> Scanned {
        let readme_path = dir.join("README.md");
        let main_path = dir.join("src").join("main.rs");
        fs::create_dir_all(main_path.parent().unwrap()).unwrap();
        fs::write(&readme_path, "# Notes demo").unwrap();
        fs::write(&main_path, "fn main() {}\n").unwrap();
        let path = dir.to_string_lossy().to_string();
        let root = db.roots_add(&path).unwrap();
        db.load_scanned_root(
            &path,
            &[
                file(&readme_path, "README.md"),
                file(&main_path, "src/main.rs"),
            ],
            None,
        )
        .unwrap();
        let project_id = db.project_id_for_root_path(&path).unwrap().unwrap();
        let node = |relative: &str| {
            db.with_read_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT node_id FROM nav_item WHERE project_id = ?1 AND path = ?2",
                    params![project_id, relative],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .unwrap()
        };
        Scanned {
            root_id: root.id,
            project_id,
            readme: node("README.md"),
            main: node("src/main.rs"),
            path,
        }
    }

    fn bodies(db: &Db, node_id: i64) -> Vec<String> {
        db.comments_for_node(node_id)
            .unwrap()
            .into_iter()
            .map(|comment| comment.body)
            .collect()
    }

    fn table_count(db: &Db, table: &str) -> i64 {
        db.with_read_conn(|conn| {
            Ok(
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })?,
            )
        })
        .unwrap()
    }

    fn add_code_note(db: &Db, node_id: i64, note: &str) {
        db.code_annotation_add(node_id, "hash-1", 1, 1, "fn main() {}", note)
            .unwrap();
    }

    #[test]
    fn folder_key_preserves_case_for_authority() {
        assert_eq!(folder_key(r"\\?\C:\Work\App\"), folder_key(r"C:\Work\App"));
        assert_eq!(folder_key("C:/Work/App/"), folder_key(r"C:\Work\App"));
        assert_ne!(folder_key(r"C:\Work\App"), folder_key(r"C:\Work\App\sub"));
        assert_ne!(folder_key(r"C:\Work\App"), folder_key(r"C:\Work"));
        assert_ne!(
            folder_key(r"\\wsl$\Ubuntu\home\me\app"),
            folder_key(r"\\wsl.localhost\Ubuntu\home\me\app")
        );
        // Linux names are case-sensitive, so two WSL folders that differ only
        // in case are different folders.
        assert_ne!(
            folder_key(r"\\wsl.localhost\Ubuntu\home\me\App"),
            folder_key(r"\\wsl.localhost\Ubuntu\home\me\app")
        );
        assert_ne!(folder_key(r"C:\WORK\App"), folder_key(r"c:\work\app"));
    }

    #[test]
    fn prior_schema_migrates_saved_spellings_without_inventing_identity() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE kept_comment (
               id INTEGER PRIMARY KEY, folder_key TEXT NOT NULL, item_path TEXT NOT NULL,
               body TEXT NOT NULL, author TEXT NOT NULL, source TEXT NOT NULL,
               created_at TEXT NOT NULL, updated_at TEXT NOT NULL, kept_at TEXT NOT NULL,
               folder_path TEXT
             );
             CREATE TABLE kept_code_annotation (
               id INTEGER PRIMARY KEY, folder_key TEXT NOT NULL, item_path TEXT NOT NULL,
               snippet_hash TEXT NOT NULL, line_start INTEGER NOT NULL, line_end INTEGER NOT NULL,
               snippet_text TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL,
               updated_at TEXT NOT NULL, kept_at TEXT NOT NULL, folder_path TEXT
             );
             INSERT INTO kept_comment(
               id, folder_key, folder_path, item_path, body, author, source,
               created_at, updated_at, kept_at
             ) VALUES
               (1, 'c:/projects/foo', 'C:\\Projects\\Foo', '', 'upper', 'user', 'user', 't', 't', 't'),
               (2, 'c:/projects/foo', 'C:\\Projects\\foo', '', 'lower', 'user', 'user', 't', 't', 't'),
               (3, 'c:/projects/foo', NULL, '', 'oldest', 'user', 'user', 't', 't', 't');",
        )
        .unwrap();

        ensure_kept_notes_schema(&conn).unwrap();
        let rows = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, folder_key, folder_volume_id, folder_file_id
                     FROM kept_comment ORDER BY id",
                )
                .unwrap();
            collect_rows(
                stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(rows[0].1, folder_key(r"C:\Projects\Foo"));
        assert_eq!(rows[1].1, folder_key(r"C:\Projects\foo"));
        assert_ne!(rows[0].1, rows[1].1);
        assert_eq!(rows[2].1, "c:/projects/foo");
        assert!(rows.iter().all(|row| row.2.is_none() && row.3.is_none()));

        // Startup reconciliation is idempotent.
        ensure_kept_notes_schema(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM kept_comment", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 3);
    }

    #[test]
    fn legacy_key_without_saved_spelling_never_reattaches_counts_or_bulk_deletes() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let project = add_and_scan(&db, dir.path());
        let key = folder_key(&project.path);
        db.with_writer(|conn| {
            let stamped = now();
            conn.execute(
                "INSERT INTO kept_comment(
                   folder_key, item_path, body, author, source, created_at, updated_at, kept_at
                 ) VALUES(?1, '', 'legacy ambiguous', 'user', 'user', ?2, ?2, ?2)",
                params![key, stamped],
            )?;
            Ok(())
        })
        .unwrap();

        assert_eq!(
            db.project_removal_summary(project.project_id)
                .unwrap()
                .notes_and_comments,
            0
        );
        db.roots_remove_from_list(project.root_id, RemovedProjectNotes::Delete)
            .unwrap();
        let waiting = db.kept_notes_waiting().unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].text, "legacy ambiguous");
        assert_eq!(waiting[0].reason, KeptNoteWaitReason::FolderNotAdded);
        let error = db.kept_notes_delete_folder(&key).unwrap_err().to_string();
        assert!(error.contains("legacy or ambiguous"), "{error}");
        assert_eq!(db.kept_notes_waiting().unwrap().len(), 1);
        assert_eq!(
            db.kept_note_delete_exact(&waiting[0].delete_target())
                .unwrap(),
            1
        );
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_ntfs_case_alias_reattaches_by_persisted_native_identity() {
        let db = Db::open_memory().unwrap();
        let outer = tempdir().unwrap();
        let actual = outer.path().join("OrdinaryAlias");
        fs::create_dir(&actual).unwrap();
        let first = add_and_scan(&db, &actual);
        db.comment_add(first.project_id, "same native folder", "user", "user")
            .unwrap();
        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();

        let identity: (Option<String>, Option<String>) = db
            .with_read_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT folder_volume_id, folder_file_id FROM kept_comment",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .unwrap();
        assert!(identity.0.is_some() && identity.1.is_some());

        let alias = outer.path().join("ordinaryalias");
        if !alias.is_dir()
            || live_folder_identity(actual.to_string_lossy().as_ref())
                != live_folder_identity(alias.to_string_lossy().as_ref())
        {
            eprintln!("skipped: this volume does not provide an ordinary case alias");
            return;
        }
        assert_ne!(
            folder_key(actual.to_string_lossy().as_ref()),
            folder_key(alias.to_string_lossy().as_ref())
        );
        db.roots_add(alias.to_string_lossy().as_ref()).unwrap();
        let alias_project = db
            .project_id_for_root_path(alias.to_string_lossy().as_ref())
            .unwrap()
            .unwrap();
        assert_eq!(bodies(&db, alias_project), vec!["same native folder"]);
        assert_eq!(table_count(&db, "kept_comment"), 0);
    }

    #[cfg(windows)]
    #[test]
    fn real_case_sensitive_folder_twins_never_share_reattach_summary_or_delete_authority() {
        let db = Db::open_memory().unwrap();
        let outer = tempdir().unwrap();
        let parent = outer.path().join("case-sensitive-kept-notes");
        fs::create_dir(&parent).unwrap();
        let enabled = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&parent)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper = parent.join("Foo");
        let lower = parent.join("foo");
        fs::create_dir(&upper).unwrap();
        fs::create_dir(&lower).unwrap();

        let first = add_and_scan(&db, &upper);
        db.comment_add(first.project_id, "upper body", "user", "user")
            .unwrap();
        add_code_note(&db, first.main, "upper snippet note");
        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();
        assert_eq!(table_count(&db, "kept_comment"), 1);
        assert_eq!(table_count(&db, "kept_code_annotation"), 1);

        let second = add_and_scan(&db, &lower);
        assert!(bodies(&db, second.project_id).is_empty());
        assert!(bodies(&db, second.readme).is_empty());
        assert!(db
            .code_annotations_for_node(second.main)
            .unwrap()
            .is_empty());
        assert_eq!(
            db.project_removal_summary(second.project_id)
                .unwrap()
                .notes_and_comments,
            0,
            "Foo's kept text must not appear in foo's removal summary"
        );
        db.comment_add(second.project_id, "lower live body", "user", "user")
            .unwrap();
        assert_eq!(
            db.project_removal_summary(second.project_id)
                .unwrap()
                .notes_and_comments,
            1
        );
        db.roots_remove_from_list(second.root_id, RemovedProjectNotes::Delete)
            .unwrap();
        assert_eq!(table_count(&db, "kept_comment"), 1);
        assert_eq!(table_count(&db, "kept_code_annotation"), 1);
        let waiting = db.kept_notes_waiting().unwrap();
        assert_eq!(waiting.len(), 2);
        assert!(waiting
            .iter()
            .all(|note| note.folder_key == folder_key(upper.to_string_lossy().as_ref())));

        let restored = add_and_scan(&db, &upper);
        assert_eq!(bodies(&db, restored.project_id), vec!["upper body"]);
        let annotations = db.code_annotations_for_node(restored.main).unwrap();
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].annotation.note, "upper snippet note");
        assert_eq!(table_count(&db, "kept_comment"), 0);
        assert_eq!(table_count(&db, "kept_code_annotation"), 0);
    }

    #[test]
    fn kept_notes_come_back_when_the_same_folder_is_added_again() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let first = add_and_scan(&db, dir.path());
        db.comment_add(first.project_id, "About the whole project", "user", "user")
            .unwrap();
        db.comment_add(first.readme, "Rewrite the intro", "user", "user")
            .unwrap();
        add_code_note(&db, first.main, "Entry point");
        let deleted = db
            .comment_add(first.readme, "Already deleted", "user", "user")
            .unwrap();
        db.comment_delete(deleted.id, "user").unwrap();

        let summary = db.project_removal_summary(first.project_id).unwrap();
        assert_eq!(summary.notes_and_comments, 3);
        assert!(!summary.review_history);

        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();
        // The folder and its files stay; only the list forgets it.
        assert!(dir.path().join("README.md").exists());
        assert!(db
            .projects_list()
            .unwrap()
            .iter()
            .all(|project| project.path != first.path));
        assert_eq!(table_count(&db, "comment"), 0);
        assert_eq!(table_count(&db, "code_annotation"), 0);
        assert_eq!(table_count(&db, "kept_comment"), 2);
        assert_eq!(table_count(&db, "kept_code_annotation"), 1);

        // Adding the folder again brings back the note on the project itself
        // at once; the file notes come back when the files are scanned again.
        let root = db.roots_add(&first.path).unwrap();
        let project_id = db.project_id_for_root_path(&first.path).unwrap().unwrap();
        assert_eq!(bodies(&db, project_id), vec!["About the whole project"]);
        assert_eq!(table_count(&db, "kept_comment"), 1);

        let second = add_and_scan(&db, dir.path());
        assert_eq!(second.root_id, root.id);
        assert_eq!(bodies(&db, second.readme), vec!["Rewrite the intro"]);
        let notes = db.code_annotations_for_node(second.main).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].annotation.note, "Entry point");
        assert_eq!(notes[0].snippet, "fn main() {}");
        assert_eq!(table_count(&db, "kept_comment"), 0);
        assert_eq!(table_count(&db, "kept_code_annotation"), 0);
        // The soft-deleted comment stayed deleted.
        assert_eq!(table_count(&db, "comment"), 2);

        // Scanning again never duplicates them.
        add_and_scan(&db, dir.path());
        assert_eq!(bodies(&db, second.readme), vec!["Rewrite the intro"]);
        assert_eq!(db.code_annotations_for_node(second.main).unwrap().len(), 1);
    }

    #[test]
    fn waiting_kept_notes_are_listed_and_deleted_only_when_asked() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let first = add_and_scan(&db, dir.path());
        db.comment_add(first.project_id, "About the whole project", "user", "user")
            .unwrap();
        db.comment_add(first.readme, "Rewrite the intro", "user", "user")
            .unwrap();
        add_code_note(&db, first.main, "Entry point");
        assert!(db.kept_notes_waiting().unwrap().is_empty());

        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();
        let waiting = db.kept_notes_waiting().unwrap();
        assert_eq!(waiting.len(), 3);
        assert!(waiting
            .iter()
            .all(|note| note.reason == KeptNoteWaitReason::FolderNotAdded));
        // Shown with the folder as it was listed, not the folded key.
        assert!(waiting.iter().all(|note| note.folder == first.path));
        assert!(waiting
            .iter()
            .all(|note| note.folder_key == folder_key(&first.path)));
        let code_note = waiting
            .iter()
            .find(|note| note.kind == KeptNoteKind::CodeNote)
            .unwrap();
        assert_eq!(code_note.text, "Entry point");
        assert_eq!(code_note.item_path, "src/main.rs");
        assert_eq!(code_note.lines, Some((1, 1)));

        // A temporary look at the same folder doesn't bring them back, so
        // they still wait for the folder itself.
        let look = db.roots_add_adhoc(&first.path).unwrap();
        assert_eq!(db.kept_notes_waiting().unwrap().len(), 3);
        db.roots_unregister(look.id).unwrap();

        // The folder comes back without README.md: the project note and the
        // code note come back, the README note waits for its file.
        db.roots_add(&first.path).unwrap();
        let main_path = dir.path().join("src").join("main.rs");
        db.load_scanned_root(&first.path, &[file(&main_path, "src/main.rs")], None)
            .unwrap();
        let waiting = db.kept_notes_waiting().unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].text, "Rewrite the intro");
        assert_eq!(waiting[0].item_path, "README.md");
        assert_eq!(waiting[0].reason, KeptNoteWaitReason::ItemNotInList);

        // Nothing deletes it by itself: another scan leaves it waiting.
        db.load_scanned_root(&first.path, &[file(&main_path, "src/main.rs")], None)
            .unwrap();
        assert_eq!(db.kept_notes_waiting().unwrap().len(), 1);

        // Deleting it removes only that kept row; live notes stay.
        assert_eq!(
            db.kept_note_delete(KeptNoteKind::Comment, waiting[0].id)
                .unwrap(),
            1
        );
        assert_eq!(
            db.kept_note_delete(KeptNoteKind::Comment, waiting[0].id)
                .unwrap(),
            0
        );
        assert!(db.kept_notes_waiting().unwrap().is_empty());
        assert_eq!(table_count(&db, "comment"), 1);
        assert_eq!(table_count(&db, "code_annotation"), 1);
    }

    #[test]
    fn exact_kept_note_deletes_refuse_changed_or_new_records_atomically() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let project = add_and_scan(&db, dir.path());
        db.comment_add(project.readme, "First note", "user", "user")
            .unwrap();
        db.comment_add(project.readme, "Second note", "user", "user")
            .unwrap();
        db.roots_remove_from_list(project.root_id, RemovedProjectNotes::Keep)
            .unwrap();

        let before = db.kept_notes_waiting().unwrap();
        let first = before[0].delete_target();
        db.with_writer(|conn| {
            conn.execute(
                "UPDATE kept_comment SET body = 'changed after confirmation' WHERE id = ?1",
                params![first.id],
            )?;
            Ok(())
        })
        .unwrap();
        let error = db.kept_note_delete_exact(&first).unwrap_err().to_string();
        assert!(error.contains("changed after"), "{error}");
        assert_eq!(db.kept_notes_waiting().unwrap().len(), 2);

        let key = folder_key(&project.path);
        let expected = db
            .kept_notes_waiting()
            .unwrap()
            .into_iter()
            .map(|note| note.delete_target())
            .collect::<Vec<_>>();
        db.with_writer(|conn| {
            let stamped = now();
            conn.execute(
                "INSERT INTO kept_comment(
                     folder_key, folder_path, item_path, body, author, source,
                     created_at, updated_at, kept_at
                 ) VALUES(?1, ?2, '', 'new after confirmation', 'user', 'user', ?3, ?3, ?3)",
                params![&key, &project.path, &stamped],
            )?;
            Ok(())
        })
        .unwrap();
        let error = db
            .kept_notes_delete_folder_exact(&key, &expected)
            .unwrap_err()
            .to_string();
        assert!(error.contains("changed after"), "{error}");
        assert_eq!(db.kept_notes_waiting().unwrap().len(), 3);
    }

    #[test]
    fn deleting_a_folders_kept_notes_leaves_other_folders_and_notes_about_to_come_back() {
        let db = Db::open_memory().unwrap();
        let outer = tempdir().unwrap();
        let alpha_dir = outer.path().join("alpha");
        let beta_dir = outer.path().join("beta");
        fs::create_dir_all(&alpha_dir).unwrap();
        fs::create_dir_all(&beta_dir).unwrap();
        let alpha = add_and_scan(&db, &alpha_dir);
        let beta = add_and_scan(&db, &beta_dir);
        db.comment_add(alpha.readme, "Alpha README", "user", "user")
            .unwrap();
        add_code_note(&db, alpha.main, "Alpha entry");
        db.comment_add(beta.readme, "Beta README", "user", "user")
            .unwrap();
        db.roots_remove_from_list(alpha.root_id, RemovedProjectNotes::Keep)
            .unwrap();
        db.roots_remove_from_list(beta.root_id, RemovedProjectNotes::Keep)
            .unwrap();

        // Alpha is back and lists README.md again. A note kept for that file
        // after the scan is about to come back, so it isn't waiting.
        let back = add_and_scan(&db, &alpha_dir);
        assert!(db
            .kept_notes_waiting()
            .unwrap()
            .iter()
            .all(|note| note.folder_key == folder_key(&beta.path)));
        let alpha_key = folder_key(&alpha.path);
        db.with_writer(|conn| {
            conn.execute(
                "INSERT INTO kept_comment(folder_key, folder_path, item_path, body, author, source,
                                          created_at, updated_at, kept_at)
                 VALUES(?1, ?2, 'README.md', 'About to come back', 'user', 'user', ?3, ?3, ?3)",
                params![alpha_key, alpha.path, now()],
            )?;
            conn.execute(
                "INSERT INTO kept_comment(folder_key, folder_path, item_path, body, author, source,
                                          created_at, updated_at, kept_at)
                 VALUES(?1, ?2, 'gone.md', 'Waiting for gone.md', 'user', 'user', ?3, ?3, ?3)",
                params![alpha_key, alpha.path, now()],
            )?;
            Ok(())
        })
        .unwrap();
        let waiting = db.kept_notes_waiting().unwrap();
        assert_eq!(waiting.len(), 2);
        let alpha_waiting: Vec<_> = waiting
            .iter()
            .filter(|note| note.folder_key == alpha_key)
            .collect();
        assert_eq!(alpha_waiting.len(), 1);
        assert_eq!(alpha_waiting[0].text, "Waiting for gone.md");
        assert_eq!(alpha_waiting[0].folder, alpha.path);

        assert_eq!(db.kept_notes_delete_folder(&alpha_key).unwrap(), 1);
        assert_eq!(db.kept_notes_delete_folder(&alpha_key).unwrap(), 0);
        let left = db.kept_notes_waiting().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].text, "Beta README");
        // The note about to come back is still kept, and the next scan puts
        // it back on README.md.
        add_and_scan(&db, &alpha_dir);
        assert!(bodies(&db, back.readme).contains(&"About to come back".to_string()));
        assert!(bodies(&db, back.readme).contains(&"Alpha README".to_string()));
    }

    #[test]
    fn deleting_notes_erases_them_and_anything_kept_before() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let first = add_and_scan(&db, dir.path());
        db.comment_add(first.readme, "Kept last time", "user", "user")
            .unwrap();
        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();
        // Back in the list, but README.md is not scanned yet, so its note waits.
        let root = db.roots_add(&first.path).unwrap();
        let project_id = db.project_id_for_root_path(&first.path).unwrap().unwrap();
        db.comment_add(project_id, "Written after re-adding", "user", "user")
            .unwrap();
        assert_eq!(
            db.project_removal_summary(project_id)
                .unwrap()
                .notes_and_comments,
            2
        );

        db.roots_remove_from_list(root.id, RemovedProjectNotes::Delete)
            .unwrap();
        assert_eq!(table_count(&db, "comment"), 0);
        assert_eq!(table_count(&db, "kept_comment"), 0);

        let again = add_and_scan(&db, dir.path());
        assert!(bodies(&db, again.project_id).is_empty());
        assert!(bodies(&db, again.readme).is_empty());
    }

    #[test]
    fn authorized_delete_binds_current_rows_and_cancel_rolls_everything_back() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let scanned = add_and_scan(&db, dir.path());
        db.comment_add(scanned.readme, "First note", "user", "user")
            .unwrap();

        let mut cancelled_facts = None;
        let error = db
            .roots_remove_from_list_authorized(scanned.root_id, |facts| {
                cancelled_facts = Some(facts.clone());
                Err(DbError::Message("cancelled for test".to_string()))
            })
            .unwrap_err();
        assert!(error.to_string().contains("cancelled for test"));
        let cancelled_facts = cancelled_facts.expect("authorization facts");
        assert_eq!(cancelled_facts.project_id, scanned.project_id);
        assert_eq!(cancelled_facts.project_path, scanned.path);
        assert_eq!(cancelled_facts.summary.notes_and_comments, 1);
        assert_eq!(cancelled_facts.content_digest.len(), 64);
        assert!(db
            .roots_list()
            .unwrap()
            .iter()
            .any(|root| root.id == scanned.root_id));
        assert_eq!(bodies(&db, scanned.readme), vec!["First note"]);

        // A row created after the cancelled decision must produce new facts;
        // it cannot ride on the earlier decision.
        db.comment_add(scanned.readme, "Second note", "user", "user")
            .unwrap();
        let mut approved_facts = None;
        db.roots_remove_from_list_authorized(scanned.root_id, |facts| {
            approved_facts = Some(facts.clone());
            Ok(())
        })
        .unwrap();
        let approved_facts = approved_facts.expect("fresh authorization facts");
        assert_eq!(approved_facts.summary.notes_and_comments, 2);
        assert_ne!(
            approved_facts.content_digest,
            cancelled_facts.content_digest
        );
        assert_eq!(table_count(&db, "comment"), 0);
        assert!(db
            .roots_list()
            .unwrap()
            .iter()
            .all(|root| root.id != scanned.root_id));
    }

    #[cfg(windows)]
    #[test]
    fn authorized_delete_prompts_without_writer_lock_and_rechecks_before_commit() {
        let dir = tempdir().unwrap();
        let db = Db::open(dir.path().join("catalog.db")).unwrap();
        let project_dir = dir.path().join("project");
        fs::create_dir_all(&project_dir).unwrap();
        let scanned = add_and_scan(&db, &project_dir);
        db.comment_add(scanned.readme, "Approved note", "user", "user")
            .unwrap();

        let competing_writer = db.clone();
        let error = db
            .roots_remove_from_list_authorized(scanned.root_id, |facts| {
                assert_eq!(facts.summary.notes_and_comments, 1);
                competing_writer
                    .comment_add(
                        scanned.readme,
                        "Created while the native prompt was open",
                        "user",
                        "user",
                    )
                    .expect("native confirmation must not hold SQLite's writer");
                Ok(())
            })
            .expect_err("changed facts must invalidate the prior confirmation")
            .to_string();
        assert!(
            error.contains("changed after the Windows question"),
            "{error}"
        );
        assert_eq!(table_count(&db, "comment"), 2);
        assert!(db
            .roots_list()
            .unwrap()
            .iter()
            .any(|root| root.id == scanned.root_id));
    }

    #[cfg(windows)]
    #[test]
    fn authorized_alias_delete_rechecks_native_identity_after_the_prompt() {
        let outer = tempdir().unwrap();
        let db = Db::open(outer.path().join("catalog.db")).unwrap();
        let actual = outer.path().join("PromptAlias");
        fs::create_dir(&actual).unwrap();
        let first = add_and_scan(&db, &actual);
        db.comment_add(
            first.readme,
            "kept from the original object",
            "user",
            "user",
        )
        .unwrap();
        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();

        let alias = outer.path().join("promptalias");
        if !alias.is_dir()
            || live_folder_identity(actual.to_string_lossy().as_ref())
                != live_folder_identity(alias.to_string_lossy().as_ref())
        {
            eprintln!("skipped: this volume does not provide an ordinary case alias");
            return;
        }
        let root = db.roots_add(alias.to_string_lossy().as_ref()).unwrap();
        assert_eq!(table_count(&db, "kept_comment"), 1);
        let moved = outer.path().join("moved-original");
        let error = db
            .roots_remove_from_list_authorized(root.id, |facts| {
                assert_eq!(facts.summary.notes_and_comments, 1);
                fs::rename(&actual, &moved).unwrap();
                fs::create_dir(&actual).unwrap();
                Ok(())
            })
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("changed after the Windows question"),
            "{error}"
        );
        assert_eq!(table_count(&db, "kept_comment"), 1);
        assert!(db
            .roots_list()
            .unwrap()
            .iter()
            .any(|entry| entry.id == root.id));
    }

    #[test]
    fn kept_notes_never_show_up_under_another_project() {
        let db = Db::open_memory().unwrap();
        let outer = tempdir().unwrap();
        let inner_dir = outer.path().join("inner");
        let sibling_dir = outer.path().join("inner-copy");
        fs::create_dir_all(&inner_dir).unwrap();
        fs::create_dir_all(&sibling_dir).unwrap();

        let inner = add_and_scan(&db, &inner_dir);
        db.comment_add(inner.project_id, "Inner project note", "user", "user")
            .unwrap();
        db.comment_add(inner.readme, "Inner README note", "user", "user")
            .unwrap();
        db.roots_remove_from_list(inner.root_id, RemovedProjectNotes::Keep)
            .unwrap();

        // A different folder with the same files, the folder around it, and a
        // temporary look at the same folder all stay empty.
        let sibling = add_and_scan(&db, &sibling_dir);
        assert!(bodies(&db, sibling.project_id).is_empty());
        assert!(bodies(&db, sibling.readme).is_empty());

        let outer_path = outer.path().to_string_lossy().to_string();
        let outer_root = db.roots_add(&outer_path).unwrap();
        let outer_project = db.project_id_for_root_path(&outer_path).unwrap().unwrap();
        let readme_path = inner_dir.join("README.md");
        db.load_scanned_root(&outer_path, &[file(&readme_path, "inner/README.md")], None)
            .unwrap();
        assert!(bodies(&db, outer_project).is_empty());
        let outer_readme: i64 = db
            .with_read_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT node_id FROM nav_item WHERE project_id = ?1 AND path = 'inner/README.md'",
                    params![outer_project],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert!(bodies(&db, outer_readme).is_empty());
        db.roots_remove_from_list(outer_root.id, RemovedProjectNotes::Delete)
            .unwrap();

        let look = db.roots_add_adhoc(&inner.path).unwrap();
        let look_project = db.project_id_for_root_path(&inner.path).unwrap().unwrap();
        db.load_scanned_root(
            &inner.path,
            &[file(&inner_dir.join("README.md"), "README.md")],
            None,
        )
        .unwrap();
        assert!(bodies(&db, look_project).is_empty());
        // Closing the temporary look keeps them for the real project.
        db.roots_unregister(look.id).unwrap();
        assert_eq!(table_count(&db, "kept_comment"), 2);

        let back = add_and_scan(&db, &inner_dir);
        assert_eq!(bodies(&db, back.project_id), vec!["Inner project note"]);
        assert_eq!(bodies(&db, back.readme), vec!["Inner README note"]);
        assert!(bodies(&db, sibling.readme).is_empty());
    }

    #[test]
    fn a_shared_item_keeps_the_notes_of_the_project_that_stays() {
        let db = Db::open_memory().unwrap();
        let stamp = now();
        db.with_writer(|conn| {
            conn.execute(
                "INSERT INTO node(id, kind, path, name, attributes, first_seen_at, last_seen_at, present)
                 VALUES(910010, 'project', 'C:\\alpha', 'alpha', '{}', ?1, ?1, 1),
                       (910020, 'project', 'C:\\beta', 'beta', '{}', ?1, ?1, 1),
                       (910030, 'file', 'C:\\shared\\README.md', 'README.md', '{}', ?1, ?1, 1)",
                params![stamp],
            )?;
            conn.execute(
                "INSERT INTO nav_item(project_id, node_id, path, display_path, display_name, item_kind, priority, sort_key)
                 VALUES(910010, 910030, 'shared/README.md', 'shared/README.md', 'README.md', 'file', 0, 'README.md'),
                       (910020, 910030, 'shared/README.md', 'shared/README.md', 'README.md', 'file', 0, 'README.md')",
                [],
            )?;
            conn.execute(
                "INSERT INTO comment(node_id, project_id, body, author, source, created_at, updated_at)
                 VALUES(910030, 910010, 'Filed under alpha', 'user', 'user', ?1, ?1),
                       (910030, 910020, 'Filed under beta', 'user', 'user', ?1, ?1)",
                params![stamp],
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            db.project_removal_summary(910010)
                .unwrap()
                .notes_and_comments,
            1
        );

        db.project_remove_from_list(910010, RemovedProjectNotes::Keep)
            .unwrap();
        // Beta's note stays on the shared file; alpha's note is kept for alpha.
        assert_eq!(bodies(&db, 910030), vec!["Filed under beta"]);
        let kept: (String, String) = db
            .with_read_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT folder_key, item_path FROM kept_comment",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(kept.0, folder_key("C:\\alpha"));
        assert_eq!(kept.1, "shared/README.md");
    }

    #[test]
    fn item_path_inside_matches_the_list_form_and_refuses_other_folders() {
        assert_eq!(
            item_path_inside(r"C:\Work\App", r"C:\Work\App\src\main.rs").as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            item_path_inside(r"C:\Work\App\", r"\\?\C:\Work\App\README.md").as_deref(),
            Some("README.md")
        );
        assert_eq!(item_path_inside(r"C:\Work\App", r"C:\Work\App"), None);
        assert_eq!(
            item_path_inside(r"C:\Work\App", r"C:\Work\Apple\a.rs"),
            None
        );
        assert_eq!(item_path_inside(r"C:\Work\App", r"D:\Other\a.rs"), None);
        assert_eq!(item_path_inside(r"C:\work\app", r"C:\Work\App\a.rs"), None);
    }

    #[test]
    fn keep_keeps_a_comment_whose_file_left_the_list_and_counts_it() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let first = add_and_scan(&db, dir.path());
        db.comment_add(first.main, "Check the entry point", "user", "user")
            .unwrap();
        // A later scan no longer lists src/main.rs (the file left the folder).
        // The comment is still there, filed under the project.
        db.with_writer(|conn| {
            conn.execute(
                "DELETE FROM nav_item WHERE project_id = ?1 AND node_id = ?2",
                params![first.project_id, first.main],
            )?;
            conn.execute(
                "UPDATE comment SET project_id = ?1 WHERE node_id = ?2",
                params![first.project_id, first.main],
            )?;
            Ok(())
        })
        .unwrap();
        let summary = db.project_removal_summary(first.project_id).unwrap();
        assert_eq!(summary.notes_and_comments, 1);
        assert_eq!(summary.unkeepable_notes, 0);

        db.roots_remove_from_list(first.root_id, RemovedProjectNotes::Keep)
            .unwrap();
        let kept: String = db
            .with_read_conn(|conn| {
                Ok(conn.query_row("SELECT item_path FROM kept_comment", [], |row| row.get(0))?)
            })
            .unwrap();
        assert_eq!(kept, "src/main.rs");

        // When the folder is added again and the file is listed again, the
        // comment comes back on it.
        let second = add_and_scan(&db, dir.path());
        assert_eq!(bodies(&db, second.main), vec!["Check the entry point"]);
        assert_eq!(table_count(&db, "kept_comment"), 0);
    }

    #[test]
    fn a_comment_outside_the_project_folder_is_counted_as_erased_either_way() {
        let db = Db::open_memory().unwrap();
        let stamp = now();
        db.with_writer(|conn| {
            conn.execute(
                "INSERT INTO node(id, kind, path, name, attributes, first_seen_at, last_seen_at, present)
                 VALUES(910110, 'project', 'C:\\alpha', 'alpha', '{\"source\":\"scan\"}', ?1, ?1, 1),
                       (910130, 'file', 'C:\\elsewhere\\notes.md', 'notes.md', '{}', ?1, ?1, 1)",
                params![stamp],
            )?;
            conn.execute(
                "INSERT INTO comment(node_id, project_id, body, author, source, created_at, updated_at)
                 VALUES(910130, 910110, 'Filed under alpha', 'user', 'user', ?1, ?1)",
                params![stamp],
            )?;
            Ok(())
        })
        .unwrap();
        let summary = db.project_removal_summary(910110).unwrap();
        assert_eq!(summary.notes_and_comments, 0);
        assert_eq!(summary.unkeepable_notes, 1);
    }

    #[test]
    fn the_summary_reports_review_history_that_is_erased_either_way() {
        let db = Db::open_memory().unwrap();
        let dir = tempdir().unwrap();
        let scanned = add_and_scan(&db, dir.path());
        assert!(
            !db.project_removal_summary(scanned.project_id)
                .unwrap()
                .review_history
        );
        db.with_writer(|conn| {
            conn.execute(
                "INSERT INTO project_review_checkpoint(project_id, reviewed_at, session_cutoff_ms)
                 VALUES(?1, ?2, 0)",
                params![scanned.project_id, now()],
            )?;
            Ok(())
        })
        .unwrap();
        let summary = db.project_removal_summary(scanned.project_id).unwrap();
        assert!(summary.review_history);
        assert_eq!(summary.notes_and_comments, 0);
        assert!(!summary.example_project);

        // An example project's folder can't be added again, so the summary
        // says so and the confirmation doesn't offer to keep its notes.
        let example: i64 = db
            .with_read_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT id FROM node WHERE kind = 'project'
                       AND COALESCE(json_extract(attributes, '$.source'), 'fixture') = 'fixture'
                     ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert!(db.project_removal_summary(example).unwrap().example_project);
        assert_eq!(
            db.project_removal_summary(987_654).unwrap(),
            ProjectRemovalSummary::default()
        );
    }
}
