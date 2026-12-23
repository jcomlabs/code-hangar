//! "Restore all" for one Recovery group, across every page.
//!
//! Recovery lists the recovery folder's files 80 at a time, so one project's
//! files can span several pages. This read-only query lists every file of one
//! group that is still in the recovery folder, so the single confirmation can
//! state the real total. It changes nothing: the app still restores each file
//! through `mutation_restore_start`, one at a time, each with its own fresh
//! one-use permission, and that restore never overwrites a file that's there.

use hangar_core::MutationStoredEntry;
use hangar_db::DbError;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use super::{to_message, AppState};

/// The most files one list returns. A bigger group is restored in parts, and
/// `truncated` tells the app to say so.
pub const RESTORABLE_ENTRIES_LIMIT: usize = 100_000;

/// Bounds the exclusion list the app sends (one path per nested project folder).
const MAX_EXCLUDE_ROOTS: usize = 10_000;
/// Native proof retains one no-delete-share handle per path component. Beyond
/// this bound Restore all stays exact-only instead of letting a renderer call
/// exhaust the desktop process's handle table.
const MAX_NATIVE_AUTHORITY_ROOTS: usize = 256;

/// Which Recovery group to list. The app builds it from the same rules that
/// group the Recovery page, so the list matches the group the person clicked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RestorableEntriesScope {
    /// Files whose original path is `root` or inside it, except files inside
    /// `exclude_roots` (project folders nested inside it, which Recovery lists
    /// as their own groups).
    #[serde(rename_all = "camelCase")]
    Folder {
        root: String,
        #[serde(default)]
        exclude_roots: Vec<String>,
    },
    /// Files moved by one past action (`operation_id` null: files with no
    /// recorded action), except files inside `exclude_roots`.
    #[serde(rename_all = "camelCase")]
    Action {
        #[serde(default)]
        operation_id: Option<i64>,
        #[serde(default)]
        exclude_roots: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutationRestorableEntries {
    /// Files still in the recovery folder, newest first (the order Recovery
    /// lists them in). At most [`RESTORABLE_ENTRIES_LIMIT`].
    pub entries: Vec<MutationStoredEntry>,
    /// Every matching file, including any left out of `entries`.
    pub total: u64,
    /// True when `entries` holds fewer files than `total`.
    pub truncated: bool,
}

/// Read-only. Lists every file of one Recovery group that can still be
/// restored (status `quarantined`), on every page.
pub fn mutation_restorable_entries(
    state: &AppState,
    scope: RestorableEntriesScope,
) -> Result<MutationRestorableEntries, String> {
    let filter = RestorableFilter::new(&scope)?;
    state
        .db()?
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|err| DbError::FileRead(err.to_string()))?;
            list_restorable_entries(conn, &filter, RESTORABLE_ENTRIES_LIMIT)
        })
        .map_err(to_message)
}

struct RestorableFilter {
    /// `Some(id)` keeps one past action's files; `Some(None)` keeps files with
    /// no recorded action; `None` doesn't filter by action.
    operation: Option<Option<i64>>,
    root: Option<DirectoryAuthority>,
    exclude_roots: Vec<DirectoryAuthority>,
}

impl RestorableFilter {
    fn new(scope: &RestorableEntriesScope) -> Result<Self, String> {
        let (operation, root, exclude_roots) = match scope {
            RestorableEntriesScope::Folder {
                root,
                exclude_roots,
            } => {
                let root = normalize_recovery_path(root);
                if root.trim().is_empty() {
                    return Err("Code Hangar needs the project's folder to list its files. Nothing changed. Press Refresh in Recovery, then try Restore all again.".to_string());
                }
                (None, Some(root), exclude_roots)
            }
            RestorableEntriesScope::Action {
                operation_id,
                exclude_roots,
            } => (Some(*operation_id), None, exclude_roots),
        };
        if exclude_roots.len() > MAX_EXCLUDE_ROOTS {
            return Err("Too many project folders to tell this group apart. Nothing changed. Restore the files one at a time instead.".to_string());
        }
        let exclude_roots = exclude_roots
            .iter()
            .map(|path| normalize_recovery_path(path))
            .filter(|path| !path.trim().is_empty())
            .collect::<Vec<_>>();
        let allow_native =
            exclude_roots.len() + usize::from(root.is_some()) <= MAX_NATIVE_AUTHORITY_ROOTS;
        let root = root.map(|path| DirectoryAuthority::new(path, allow_native));
        let exclude_roots = exclude_roots
            .into_iter()
            .map(|path| DirectoryAuthority::new(path, allow_native))
            .collect();
        let mut filter = Self {
            operation,
            root,
            exclude_roots,
        };
        filter.disable_ambiguous_native_aliases();
        Ok(filter)
    }

    fn includes(&self, original_path: &str) -> bool {
        let path = normalize_recovery_path(original_path);
        if let Some(root) = &self.root {
            if !root.contains(&path) {
                return false;
            }
        }
        !self
            .exclude_roots
            .iter()
            .any(|excluded| excluded.contains(&path))
    }

    /// If the renderer supplies two spellings that resolve to the same native
    /// folder, no identity fallback may choose between them. Exact component
    /// spelling remains valid; every alias is fail-closed.
    fn disable_ambiguous_native_aliases(&mut self) {
        let mut counts = HashMap::<NativeDirectoryIdentity, usize>::new();
        if let Some(identity) = self.root.as_ref().and_then(|root| root.identity.clone()) {
            *counts.entry(identity).or_default() += 1;
        }
        for root in &self.exclude_roots {
            if let Some(identity) = root.identity.clone() {
                *counts.entry(identity).or_default() += 1;
            }
        }
        if let Some(root) = &mut self.root {
            if root
                .identity
                .as_ref()
                .is_some_and(|identity| counts.get(identity).copied().unwrap_or_default() != 1)
            {
                root.identity = None;
            }
        }
        for root in &mut self.exclude_roots {
            if root
                .identity
                .as_ref()
                .is_some_and(|identity| counts.get(identity).copied().unwrap_or_default() != 1)
            {
                root.identity = None;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NativeDirectoryIdentity {
    volume_id: String,
    file_id: String,
}

/// One folder boundary supplied for Restore all. The exact, case-preserving
/// spelling is always authoritative. A differently-cased spelling is accepted
/// only while both spellings are pinned and resolve to one unique local native
/// directory identity. Missing legacy roots, links, UNC/mapped paths and
/// ambiguous aliases therefore keep exact-only behavior.
struct DirectoryAuthority {
    exact: String,
    identity: Option<NativeDirectoryIdentity>,
    _exact_ancestor_pins: Vec<File>,
    alias_ancestor_pins: RefCell<HashMap<String, Vec<File>>>,
}

impl DirectoryAuthority {
    fn new(exact: String, allow_native: bool) -> Self {
        let (identity, pins) = allow_native
            .then(|| native_directory_identity_pinned(&exact))
            .flatten()
            .map(|(identity, pins)| (Some(identity), pins))
            .unwrap_or_else(|| (None, Vec::new()));
        Self {
            exact,
            identity,
            _exact_ancestor_pins: pins,
            alias_ancestor_pins: RefCell::new(HashMap::new()),
        }
    }

    fn contains(&self, path: &str) -> bool {
        if path_is_inside(path, &self.exact) {
            return true;
        }
        let Some(expected) = &self.identity else {
            return false;
        };
        let Some(candidate) = directory_at_same_depth(path, &self.exact) else {
            return false;
        };
        if self.alias_ancestor_pins.borrow().contains_key(&candidate) {
            return true;
        }
        let Some((actual, pins)) = native_directory_identity_pinned(&candidate) else {
            return false;
        };
        if &actual != expected {
            return false;
        }
        self.alias_ancestor_pins
            .borrow_mut()
            .insert(candidate, pins);
        true
    }
}

fn native_directory_identity_pinned(path: &str) -> Option<(NativeDirectoryIdentity, Vec<File>)> {
    let path = Path::new(path);
    // The shared helper applies the direct-local lexical/drive gate before any
    // stat/open and pins every ancestor without delete sharing.
    let pins = hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(path).ok()?;
    let identity = hangar_fs::inspect_path_identity(path);
    if !hangar_fs::identity_allows_local_content(&identity)
        || identity.is_reparse
        || identity.inaccessible
    {
        return None;
    }
    Some((
        NativeDirectoryIdentity {
            volume_id: identity.volume_id?,
            file_id: identity.inode_key?,
        },
        pins,
    ))
}

#[cfg(windows)]
fn directory_at_same_depth(path: &str, root: &str) -> Option<String> {
    let depth = Path::new(root).components().count();
    let components = Path::new(path).components().collect::<Vec<_>>();
    if depth == 0 || components.len() < depth {
        return None;
    }
    let mut candidate = PathBuf::new();
    for component in components.into_iter().take(depth) {
        candidate.push(component.as_os_str());
    }
    Some(normalize_recovery_path(&candidate.to_string_lossy()))
}

#[cfg(not(windows))]
fn directory_at_same_depth(_path: &str, _root: &str) -> Option<String> {
    None
}

fn list_restorable_entries(
    conn: &rusqlite::Connection,
    filter: &RestorableFilter,
    limit: usize,
) -> Result<MutationRestorableEntries, DbError> {
    let mut entries = Vec::new();
    let mut total: u64 = 0;
    super::visit_restorable_stored_entries(conn, filter.operation, |entry| {
        if !filter.includes(&entry.original_path) {
            return;
        }
        total += 1;
        if entries.len() < limit {
            entries.push(entry);
        }
    })?;
    let truncated = total > entries.len() as u64;
    Ok(MutationRestorableEntries {
        entries,
        total,
        truncated,
    })
}

/// The same authority key the Recovery page groups by (`normalizeLocalPath` in
/// RecoveryView.tsx): no long-path prefix, backslashes, every component's case
/// preserved. Only the drive letter is normalized because it is a volume alias,
/// not an NTFS component name.
fn normalize_recovery_path(path: &str) -> String {
    let unc_prefix = path
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"));
    let long_prefix = path
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\"));
    let stripped = if unc_prefix {
        format!(r"\\{}", &path[8..])
    } else if long_prefix {
        path[4..].to_string()
    } else {
        path.to_string()
    };
    let mut normalized = stripped.replace('/', "\\");
    if normalized.as_bytes().get(1) == Some(&b':') && normalized.as_bytes()[0].is_ascii_alphabetic()
    {
        normalized.replace_range(..1, &normalized[..1].to_ascii_uppercase());
    }
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized
}

/// `path` is `root` or inside it (both already normalized). Mirrors
/// `pathIsInside` in RecoveryView.tsx.
fn path_is_inside(path: &str, root: &str) -> bool {
    if path == root {
        return true;
    }
    if root.ends_with('\\') {
        return path.starts_with(root);
    }
    path.len() > root.len() && path.starts_with(root) && path.as_bytes()[root.len()] == b'\\'
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::restorable_entry_fixtures::{
        insert_entry, insert_operation, journal_snapshot, move_into_recovery,
    };
    use crate::{mutation_activity_log_page, mutation_restore_start, mutation_token_issue};

    fn folder(root: &str, exclude_roots: &[&str]) -> RestorableEntriesScope {
        RestorableEntriesScope::Folder {
            root: root.to_string(),
            exclude_roots: exclude_roots.iter().map(|path| path.to_string()).collect(),
        }
    }

    #[test]
    fn normalizes_paths_the_way_the_recovery_page_groups_them() {
        assert_eq!(
            normalize_recovery_path(r"\\?\C:\Work\A.txt"),
            r"C:\Work\A.txt"
        );
        assert_eq!(
            normalize_recovery_path(r"\\?\unc\server\share\x"),
            r"\\server\share\x"
        );
        assert_eq!(
            normalize_recovery_path("C:/Work/Sub/b.md"),
            r"C:\Work\Sub\b.md"
        );
        assert!(path_is_inside(r"C:\Work\a.txt", r"C:\Work"));
        assert!(path_is_inside(r"C:\Work", r"C:\Work"));
        assert!(path_is_inside(r"C:\Work\a.txt", r"C:\"));
        assert!(!path_is_inside(r"C:\work\a.txt", r"C:\Work"));
        assert!(!path_is_inside(r"C:\Workshop\a.txt", r"C:\Work"));
        assert!(!path_is_inside(r"C:\Wor", r"C:\Work"));
    }

    #[test]
    fn lists_every_held_file_of_a_project_on_every_page_newest_first() {
        let state = AppState::memory().unwrap();
        insert_operation(&state, 1);
        insert_operation(&state, 2);
        let mut held = Vec::new();
        for index in 0..120 {
            held.push(insert_entry(
                &state,
                Some(1),
                &format!(r"C:\work\payments\src\file-{index}.rs"),
                "quarantined",
            ));
        }
        // The same project, written the other ways Windows paths can arrive.
        let legacy_alias = insert_entry(
            &state,
            Some(2),
            r"\\?\C:\WORK\Payments\README.md",
            "quarantined",
        );
        held.push(insert_entry(
            &state,
            Some(2),
            "C:/work/payments/docs/guide.md",
            "quarantined",
        ));
        // Not restorable any more, a nested project, a look-alike sibling and another project.
        insert_entry(&state, Some(1), r"C:\work\payments\old.txt", "restored");
        insert_entry(
            &state,
            Some(1),
            r"C:\work\payments\gone.txt",
            "permanently_deleted",
        );
        insert_entry(
            &state,
            Some(2),
            r"C:\work\payments\tools\cli\main.rs",
            "quarantined",
        );
        insert_entry(&state, Some(2), r"C:\work\payments-old\x.rs", "quarantined");
        insert_entry(&state, Some(2), r"C:\work\billing\y.rs", "quarantined");

        // Recovery shows one page of 80; the group has more than that.
        let page = mutation_activity_log_page(&state, Some(80), None).unwrap();
        assert_eq!(page.stored_entries.len(), 80);
        assert!(page.stored_entries_next_before_id.is_some());

        let before = journal_snapshot(&state);
        let listed = mutation_restorable_entries(
            &state,
            folder(r"C:\work\payments", &[r"C:\work\payments\tools\cli"]),
        )
        .unwrap();
        assert_eq!(listed.total, 121);
        assert!(!listed.truncated);
        held.sort_unstable_by(|left, right| right.cmp(left));
        assert_eq!(
            listed
                .entries
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            held
        );
        assert!(listed.entries.iter().all(|entry| entry.id != legacy_alias));
        assert!(listed
            .entries
            .iter()
            .all(|entry| entry.status == "quarantined"));
        // Listing is read-only: no row, status or past action changed.
        assert_eq!(journal_snapshot(&state), before);
    }

    #[test]
    fn lists_one_past_action_or_the_files_with_no_recorded_action() {
        let state = AppState::memory().unwrap();
        insert_operation(&state, 7);
        insert_operation(&state, 8);
        let first = insert_entry(&state, Some(7), r"E:\gone\a.txt", "quarantined");
        let second = insert_entry(&state, Some(7), r"E:\gone\b.txt", "quarantined");
        insert_entry(&state, Some(7), r"E:\gone\c.txt", "restored");
        insert_entry(
            &state,
            Some(7),
            r"C:\work\payments\in-a-project.txt",
            "quarantined",
        );
        insert_entry(&state, Some(8), r"E:\gone\other-action.txt", "quarantined");
        let orphan = insert_entry(&state, None, r"F:\loose\z.txt", "quarantined");

        let action = mutation_restorable_entries(
            &state,
            RestorableEntriesScope::Action {
                operation_id: Some(7),
                exclude_roots: vec![r"C:\work\payments".to_string()],
            },
        )
        .unwrap();
        assert_eq!(
            action
                .entries
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            vec![second, first]
        );
        assert_eq!(action.total, 2);

        let unrecorded = mutation_restorable_entries(
            &state,
            RestorableEntriesScope::Action {
                operation_id: None,
                exclude_roots: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            unrecorded
                .entries
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            vec![orphan]
        );
    }

    #[test]
    fn a_group_bigger_than_the_limit_is_cut_short_but_counted_in_full() {
        let state = AppState::memory().unwrap();
        insert_operation(&state, 1);
        for index in 0..5 {
            insert_entry(
                &state,
                Some(1),
                &format!(r"C:\big\f{index}.bin"),
                "quarantined",
            );
        }
        let filter = RestorableFilter::new(&folder(r"C:\big", &[])).unwrap();
        let listed = state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| list_restorable_entries(conn, &filter, 3))
            .unwrap();
        assert_eq!(listed.entries.len(), 3);
        assert_eq!(listed.total, 5);
        assert!(listed.truncated);
    }

    #[test]
    fn refuses_a_folder_scope_without_a_folder() {
        let state = AppState::memory().unwrap();
        let error = mutation_restorable_entries(&state, folder("  ", &[])).unwrap_err();
        assert!(error.contains("Nothing changed"), "{error}");
        let wire: RestorableEntriesScope = serde_json::from_str(
            r#"{"kind":"folder","root":"C:\\work","excludeRoots":["C:\\work\\sub"]}"#,
        )
        .unwrap();
        assert_eq!(wire, folder(r"C:\work", &[r"C:\work\sub"]));
        let wire: RestorableEntriesScope =
            serde_json::from_str(r#"{"kind":"action","operationId":null}"#).unwrap();
        assert_eq!(
            wire,
            RestorableEntriesScope::Action {
                operation_id: None,
                exclude_roots: Vec::new()
            }
        );
    }

    /// The whole flow the app runs: list every held file of a project, then send
    /// each one through the ordinary restore with its own fresh permission. A file
    /// whose place is taken is skipped without overwriting, and it stays listed.
    #[test]
    fn each_listed_file_goes_back_through_the_ordinary_restore_with_its_own_permission() {
        let state = AppState::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let holding = dir.path().join("holding");
        let mut sources = Vec::new();
        for name in ["a.txt", "b.txt", "nested/c.txt"] {
            let source = project.join(name);
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            std::fs::write(&source, format!("body of {name}")).unwrap();
            sources.push((name.to_string(), source));
        }
        assert_eq!(move_into_recovery(&state, &sources, &holding), 3);
        assert!(sources.iter().all(|(_, source)| !source.exists()));
        // Something new now sits where b.txt was.
        let taken = &sources[1].1;
        std::fs::write(taken, "new file the person made").unwrap();

        let scope = folder(&project.to_string_lossy(), &[]);
        let listed = mutation_restorable_entries(&state, scope.clone()).unwrap();
        assert_eq!(listed.total, 3);

        let taken_key = normalize_recovery_path(&taken.to_string_lossy());
        let mut outcomes = Vec::new();
        let mut spent_token = None;
        for entry in &listed.entries {
            if let Some(spent) = spent_token.take() {
                // A permission is used once: the previous file's can't restore this one.
                assert!(mutation_restore_start(&state, entry.id, spent).is_err());
            }
            let token = mutation_token_issue(&state, "enter_mutation_mode".to_string())
                .unwrap()
                .token;
            let summary = mutation_restore_start(&state, entry.id, token.clone()).unwrap();
            spent_token = Some(token);
            outcomes.push((
                normalize_recovery_path(&summary.original_path),
                summary.outcome,
            ));
        }
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| outcome == "restored")
                .count(),
            2
        );
        let conflicts = outcomes
            .iter()
            .filter(|(_, outcome)| outcome == "conflict")
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        assert_eq!(conflicts, vec![taken_key.clone()]);
        assert_eq!(
            std::fs::read_to_string(taken).unwrap(),
            "new file the person made"
        );
        assert_eq!(
            std::fs::read_to_string(&sources[0].1).unwrap(),
            "body of a.txt"
        );
        assert_eq!(
            std::fs::read_to_string(&sources[2].1).unwrap(),
            "body of nested/c.txt"
        );

        // What couldn't go back is still held, and the next list names exactly it.
        let remaining = mutation_restorable_entries(&state, scope).unwrap();
        assert_eq!(remaining.total, 1);
        assert_eq!(
            normalize_recovery_path(&remaining.entries[0].original_path),
            taken_key
        );
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_ntfs_case_alias_requires_one_unique_native_folder() {
        let state = AppState::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("OrdinaryProject");
        let alias = dir.path().join("ordinaryproject");
        let source = project.join("note.txt");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(&source, "ordinary alias body").unwrap();
        let id = move_into_recovery(
            &state,
            &[("note.txt".to_string(), source.clone())],
            &dir.path().join("holding"),
        );
        assert_eq!(id, 1);
        assert!(
            alias.is_dir(),
            "this test needs ordinary case-insensitive NTFS aliases"
        );

        let listed =
            mutation_restorable_entries(&state, folder(&alias.to_string_lossy(), &[])).unwrap();
        assert_eq!(listed.total, 1);
        assert_eq!(listed.entries[0].original_path, source.to_string_lossy());

        // Supplying two spellings for the same native folder is ambiguous.
        // Neither authority may use case-folded fallback.
        let ambiguous = mutation_restorable_entries(
            &state,
            folder(&alias.to_string_lossy(), &[&project.to_string_lossy()]),
        )
        .unwrap();
        assert_eq!(ambiguous.total, 0);
    }

    #[cfg(windows)]
    #[test]
    fn real_case_sensitive_twins_never_share_restore_all_authority() {
        let state = AppState::memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("case-sensitive-restore-all");
        std::fs::create_dir(&parent).unwrap();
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
        std::fs::create_dir(&upper).unwrap();
        std::fs::create_dir(&lower).unwrap();
        let upper_file = upper.join("note.txt");
        let lower_file = lower.join("note.txt");
        std::fs::write(&upper_file, "upper body").unwrap();
        std::fs::write(&lower_file, "lower body").unwrap();
        assert_eq!(
            move_into_recovery(
                &state,
                &[
                    ("upper-note.txt".to_string(), upper_file.clone()),
                    ("lower-note.txt".to_string(), lower_file.clone()),
                ],
                &dir.path().join("holding"),
            ),
            2
        );

        let upper_list =
            mutation_restorable_entries(&state, folder(&upper.to_string_lossy(), &[])).unwrap();
        let lower_list =
            mutation_restorable_entries(&state, folder(&lower.to_string_lossy(), &[])).unwrap();
        assert_eq!(upper_list.total, 1);
        assert_eq!(lower_list.total, 1);
        assert_eq!(
            upper_list.entries[0].original_path,
            upper_file.to_string_lossy()
        );
        assert_eq!(
            lower_list.entries[0].original_path,
            lower_file.to_string_lossy()
        );
        assert_ne!(upper_list.entries[0].id, lower_list.entries[0].id);

        // Execute exactly what Restore all would execute for Foo: foo remains
        // held and absent, while Foo's body returns to its original sibling.
        let token = mutation_token_issue(&state, "enter_mutation_mode".to_string())
            .unwrap()
            .token;
        let restored = mutation_restore_start(&state, upper_list.entries[0].id, token).unwrap();
        assert_eq!(restored.outcome, "restored");
        assert_eq!(std::fs::read_to_string(&upper_file).unwrap(), "upper body");
        assert!(!lower_file.exists());
        let lower_after =
            mutation_restorable_entries(&state, folder(&lower.to_string_lossy(), &[])).unwrap();
        assert_eq!(lower_after.total, 1);
        assert_eq!(
            lower_after.entries[0].original_path,
            lower_file.to_string_lossy()
        );
    }
}
