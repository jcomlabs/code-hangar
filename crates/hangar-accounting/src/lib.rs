//! Recoverable-space accounting that feeds the **preview-only** Operation Plan.
//!
//! Classifies assets reachable from a target as owned / shared / orphaned-on-
//! removal and computes `recoverable_bytes`, deduplicating hardlink groups by
//! `(volume_id, inode_key)` and **excluding** sensitive, protected, externally
//! shared, and reparse-point (symlink/junction) entries. Read-only: nothing is
//! moved or deleted — these numbers only describe what a future backup,
//! quarantine/move, or delete operation could recover.
use hangar_core::{RecoverableBytes, RecoverableSummary, SharedAsset, SharedAssetRef};
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
pub enum AccountingError {
    Sqlite(rusqlite::Error),
    Cancelled,
}

impl From<rusqlite::Error> for AccountingError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

pub type AccountingCalcResult<T> = Result<T, AccountingError>;

#[derive(Debug, Clone)]
pub struct AccountingCandidate {
    pub nav_id: i64,
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub display_name: String,
    pub item_kind: String,
    pub size_apparent: u64,
    pub physical_bytes: u64,
    pub identity_key: String,
    pub link_count: Option<u64>,
    pub is_sensitive: bool,
    pub protected_level: Option<String>,
    pub is_reparse: bool,
    /// Scanner classification for a reparse/cloud-backed entry. Cloud Files are
    /// mutation blockers even when their bytes are fully materialized locally;
    /// `include_protected` must never turn them into unlink candidates.
    pub reparse_kind: Option<String>,
    pub partial: bool,
}

#[derive(Debug, Clone)]
pub struct AccountingResult {
    pub summary: RecoverableSummary,
    /// `summary` without the files elsewhere that only the target links to.
    pub target_only_summary: RecoverableSummary,
    /// True only when every present project's Markdown and workflow evidence is
    /// membership-aware and ready. Empty relationship lists are not evidence of
    /// absence when this is false.
    pub relationship_evidence_complete: bool,
    pub target_project_id: i64,
    pub target_node_ids: HashSet<i64>,
    /// Exact navigation memberships covered by the target. A physical node may
    /// legitimately belong to more than one project, so relationship consumers
    /// must not reconstruct this set by joining on `node_id`.
    pub target_nav_ids: HashSet<i64>,
    pub candidates: Vec<AccountingCandidate>,
    pub recoverable_node_ids: HashSet<i64>,
    /// Locally owned nodes after shared-cache, cross-project reference and external-hardlink
    /// checks, but before sensitive/protected/reparse exclusions. Mutation may use this only
    /// after an explicit protected-content opt-in; preview byte totals remain conservative.
    pub mutation_owned_node_ids: HashSet<i64>,
    pub shared_assets: Vec<SharedAsset>,
    /// The files counted in `orphaned_on_removal`, at most `ORPHANED_FILES_LISTED`.
    pub orphaned_files: Vec<hangar_core::OrphanedFile>,
}

#[derive(Debug, Clone)]
struct TargetScope {
    node_id: i64,
    project_id: i64,
    path: String,
    kind: String,
    nav_id: Option<i64>,
}

#[derive(Debug, Clone)]
struct ProjectRef {
    project_id: i64,
    project_name: String,
    source_count: u64,
}

#[derive(Debug, Clone)]
struct OwnershipFacts {
    refs: Vec<ProjectRef>,
    has_external_ref: bool,
    external_hardlink: bool,
    shared_cache: bool,
}

/// Up to this many files, the links and hard links of each one are looked up through the
/// indexes. Above it, one pass over the whole list is quicker.
const LOOK_UP_EACH_UP_TO: usize = 25_000;

#[cfg(test)]
thread_local! {
    static TEST_LOOK_UP_EACH_UP_TO: std::cell::Cell<usize> = const { std::cell::Cell::new(LOOK_UP_EACH_UP_TO) };
}

pub fn project_recoverable_summary(
    conn: &Connection,
    project_id: i64,
) -> rusqlite::Result<RecoverableSummary> {
    recoverable_for_target(conn, project_id).map(|result| result.summary)
}

pub fn node_recoverable_summary(
    conn: &Connection,
    node_id: i64,
) -> rusqlite::Result<RecoverableSummary> {
    recoverable_for_target(conn, node_id).map(|result| result.summary)
}

/// The summary of an item or a project alone, without the files elsewhere that only it links
/// to: neither their size nor how many of them are private, protected or shared.
pub fn target_only_recoverable_summary(
    conn: &Connection,
    target_node_id: i64,
) -> rusqlite::Result<RecoverableSummary> {
    recoverable_for_target(conn, target_node_id).map(|result| result.target_only_summary)
}

pub fn recoverable_for_target(
    conn: &Connection,
    target_node_id: i64,
) -> rusqlite::Result<AccountingResult> {
    recoverable_for_target_checked(conn, target_node_id, None).map_err(accounting_error_to_sqlite)
}

pub fn recoverable_for_target_cancellable(
    conn: &Connection,
    target_node_id: i64,
    cancel: &AtomicBool,
) -> AccountingCalcResult<AccountingResult> {
    recoverable_for_target_checked(conn, target_node_id, Some(cancel))
}

fn recoverable_for_target_checked(
    conn: &Connection,
    target_node_id: i64,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<AccountingResult> {
    check_cancelled(cancel)?;
    let scope = load_scope(conn, target_node_id)?;
    check_cancelled(cancel)?;
    let candidates = load_candidates(conn, &scope, cancel)?;
    let target_node_ids = candidates
        .iter()
        .map(|candidate| candidate.node_id)
        .collect::<HashSet<_>>();
    let target_nav_ids = candidates
        .iter()
        .map(|candidate| candidate.nav_id)
        .collect::<HashSet<_>>();
    check_cancelled(cancel)?;
    let relationships_complete = relationship_index_complete(conn)?;
    let identity_counts =
        candidates
            .iter()
            .fold(HashMap::<&str, u64>::new(), |mut acc, candidate| {
                *acc.entry(candidate.identity_key.as_str()).or_default() += 1;
                acc
            });
    let referrers_by_node = referrer_projects_by_node(conn, &target_node_ids, cancel)?;
    check_cancelled(cancel)?;
    let external_refs_by_identity = external_identity_refs_by_key(
        conn,
        &target_node_ids,
        &identity_counts,
        scope.project_id,
        cancel,
    )?;

    let mut ownership_facts = Vec::with_capacity(candidates.len());
    for (index, candidate) in candidates.iter().enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        let mut refs = referrers_by_node
            .get(&candidate.node_id)
            .cloned()
            .unwrap_or_default();
        if let Some(external_refs) = external_refs_by_identity.get(&candidate.identity_key) {
            merge_project_refs(&mut refs, external_refs);
        }
        ownership_facts.push(OwnershipFacts {
            has_external_ref: refs
                .iter()
                .any(|project| project.project_id != scope.project_id),
            external_hardlink: candidate
                .link_count
                .is_some_and(|links| links > identity_counts[candidate.identity_key.as_str()]),
            shared_cache: is_within_shared_cache(&candidate.path),
            refs,
        });
    }
    let mutation_blocked_node_ids = candidates
        .iter()
        .zip(&ownership_facts)
        .filter_map(|(candidate, facts)| {
            (!relationships_complete
                || facts.shared_cache
                || facts.has_external_ref
                || facts.external_hardlink
                || is_cloud_file(candidate))
            .then_some(candidate.node_id)
        })
        .collect::<HashSet<_>>();
    let recoverable_blocked_node_ids = candidates
        .iter()
        .filter_map(|candidate| {
            (candidate.is_sensitive
                || candidate.protected_level.is_some()
                || candidate.is_reparse
                || is_cloud_file(candidate)
                || mutation_blocked_node_ids.contains(&candidate.node_id))
            .then_some(candidate.node_id)
        })
        .collect::<HashSet<_>>();

    let mut seen_owned = HashSet::<&str>::new();
    let mut seen_orphaned = HashSet::<String>::new();
    let mut recoverable_node_ids = HashSet::new();
    let mutation_owned_node_ids = candidates
        .iter()
        .map(|candidate| candidate.node_id)
        .filter(|node_id| !mutation_blocked_node_ids.contains(node_id))
        .collect::<HashSet<_>>();
    let mut owned = 0_u64;
    let mut orphaned_on_removal = 0_u64;
    let mut shared_count = 0_u64;
    let mut protected_count = 0_u64;
    let mut sensitive_count = 0_u64;
    let mut partial_footprint = false;
    let mut shared_assets = Vec::new();

    for (index, (candidate, facts)) in candidates.iter().zip(&ownership_facts).enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        partial_footprint |= candidate.partial;
        // Machine-wide shared caches (HuggingFace/Ollama/pip/npm/torch/uv/...) belong to
        // the tool, not this project. Their bytes must never be counted as recoverable
        // or proposed for deletion just because a project/scan-root happens to
        // contain the cache subtree. Mirrors hangar-graph::cache_category_is_shared_by_default.
        // Preserve conservative preview accounting: protected bytes and links stay out of
        // recoverable totals. The separate owned set above lets an explicitly confirmed
        // mutation include them without bypassing ownership/shared-cache checks.
        if candidate.is_sensitive {
            sensitive_count += 1;
            continue;
        }
        if candidate.protected_level.is_some() || candidate.is_reparse || is_cloud_file(candidate) {
            protected_count += 1;
            continue;
        }
        if facts.shared_cache {
            shared_count += 1;
            continue;
        }

        // Absence of an edge is ownership evidence only after every live project
        // has completed both membership-aware relationship families. Pending,
        // failed, missing, or legacy provenance is unknown and therefore cannot
        // authorize a future mutation or inflate recoverable bytes.
        if !relationships_complete {
            partial_footprint = true;
            continue;
        }

        if recoverable_blocked_node_ids.contains(&candidate.node_id)
            && !mutation_blocked_node_ids.contains(&candidate.node_id)
        {
            // Another exact membership of this same physical node is protected.
            // Keep it eligible only for the explicit protected mutation path.
            continue;
        }

        if mutation_blocked_node_ids.contains(&candidate.node_id) {
            shared_count += 1;
            if facts.has_external_ref || facts.external_hardlink {
                shared_assets.push(shared_asset_for_candidate(candidate, facts.refs.clone()));
            }
            continue;
        }

        if seen_owned.insert(candidate.identity_key.as_str()) {
            owned = owned.saturating_add(candidate.physical_bytes);
        }
        recoverable_node_ids.insert(candidate.node_id);
    }

    let target_only_summary = RecoverableSummary {
        target_node_id: scope.node_id,
        project_id: scope.project_id,
        target_path: scope.path.clone(),
        target_kind: scope.kind.clone(),
        recoverable_bytes: RecoverableBytes {
            owned,
            orphaned_on_removal: 0,
            total: owned,
            partial: partial_footprint,
        },
        shared_count,
        protected_count,
        sensitive_count,
        partial_footprint,
    };

    let orphaned = if relationships_complete {
        orphaned_assets_on_removal(conn, &scope, &target_nav_ids, &target_node_ids, cancel)?
    } else {
        Vec::new()
    };
    let mut orphaned_files = Vec::new();
    for (index, orphan) in orphaned.into_iter().enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        if orphan.is_sensitive {
            sensitive_count += 1;
            continue;
        }
        if orphan.protected_level.is_some() || orphan.is_reparse || is_cloud_file(&orphan) {
            protected_count += 1;
            continue;
        }
        if is_within_shared_cache(&orphan.path) {
            shared_count += 1;
            continue;
        }
        // Mirror the owned loop's external-hardlink guard: an orphan that is ALSO hardlinked
        // outside the in-scope reference set keeps its inode alive even after the target is
        // removed, so its bytes are not actually reclaimable — count it as shared, not freed.
        let external_hardlink = orphan.link_count.is_some_and(|links| {
            links
                > identity_counts
                    .get(orphan.identity_key.as_str())
                    .copied()
                    .unwrap_or(1)
        });
        if external_hardlink {
            shared_count += 1;
            continue;
        }
        if seen_owned.contains(orphan.identity_key.as_str())
            || !seen_orphaned.insert(orphan.identity_key)
        {
            continue;
        }
        orphaned_on_removal = orphaned_on_removal.saturating_add(orphan.physical_bytes);
        if orphaned_files.len() < hangar_core::ORPHANED_FILES_LISTED {
            orphaned_files.push(hangar_core::OrphanedFile {
                node_id: orphan.node_id,
                project_id: orphan.project_id,
                path: orphan.path.clone(),
                display_name: orphan.display_name.clone(),
                bytes: orphan.physical_bytes,
            });
        }
    }

    Ok(AccountingResult {
        summary: RecoverableSummary {
            target_node_id: scope.node_id,
            project_id: scope.project_id,
            target_path: scope.path,
            target_kind: scope.kind,
            recoverable_bytes: RecoverableBytes {
                owned,
                orphaned_on_removal,
                total: owned.saturating_add(orphaned_on_removal),
                partial: partial_footprint,
            },
            shared_count,
            protected_count,
            sensitive_count,
            partial_footprint,
        },
        target_only_summary,
        relationship_evidence_complete: relationships_complete,
        target_project_id: scope.project_id,
        target_node_ids,
        target_nav_ids,
        candidates,
        recoverable_node_ids,
        mutation_owned_node_ids,
        shared_assets,
        orphaned_files,
    })
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> AccountingCalcResult<()> {
    if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        Err(AccountingError::Cancelled)
    } else {
        Ok(())
    }
}

fn accounting_error_to_sqlite(error: AccountingError) -> rusqlite::Error {
    match error {
        AccountingError::Sqlite(error) => error,
        AccountingError::Cancelled => rusqlite::Error::InvalidQuery,
    }
}

fn is_cloud_file(candidate: &AccountingCandidate) -> bool {
    matches!(
        candidate.reparse_kind.as_deref(),
        Some("cloud_local" | "cloud_placeholder")
    )
}

fn load_scope(conn: &Connection, target_node_id: i64) -> rusqlite::Result<TargetScope> {
    let node = conn
        .query_row(
            "SELECT id, kind, COALESCE(path, name, ''), COALESCE(name, path, '')
             FROM node
             WHERE id = ?1",
            params![target_node_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;

    if node.1 == "project" {
        return Ok(TargetScope {
            node_id: node.0,
            project_id: node.0,
            path: node.2,
            kind: node.1,
            nav_id: None,
        });
    }

    conn.query_row(
        "SELECT id, project_id, path, item_kind
         FROM nav_item
         WHERE node_id = ?1
         ORDER BY id
         LIMIT 1",
        params![target_node_id],
        |row| {
            Ok(TargetScope {
                node_id: target_node_id,
                project_id: row.get(1)?,
                path: row.get(2)?,
                kind: row.get(3)?,
                nav_id: Some(row.get(0)?),
            })
        },
    )
}

/// Whether a candidate path falls inside a machine-wide, tool-owned shared cache.
/// Works on the file/dir path itself (unlike `hangar_graph::cache_category`, which
/// classifies the cache *directory* node) so that the blobs *inside* the cache are
/// also excluded from a single project's recoverable bytes. The marker set
/// mirrors `hangar_graph::cache_category_is_shared_by_default`.
pub fn is_within_shared_cache(path: &str) -> bool {
    let normalized = format!(
        "/{}",
        path.replace('\\', "/")
            .trim_start_matches('/')
            .to_ascii_lowercase()
    );
    [
        // `/huggingface/` (not just `/huggingface/hub`) so a cache relocated via
        // HF_HOME/HF_HUB_CACHE — whose datasets/, assets/, modules/ sit beside hub/ —
        // is also excluded, matching hangar_graph::cache_category's `/huggingface` rule.
        "/huggingface/",
        "/.cache/transformers",
        "/transformers/",
        "/ollama/models/",
        "/.ollama/models/",
        "/.cache/torch",
        "/torch/hub",
        "/torch_extensions/",
        "/.cache/pip",
        "/pip/cache/",
        "/.cache/uv",
        "/uv/cache/",
        "/npm-cache/",
        "/.npm/",
        // Non-`.cache` machine-wide content stores (the `/.cache/` catch-all below already covers
        // tool caches that live under ~/.cache, e.g. yarn/poetry/deno/bun/go-build).
        "/.cargo/registry/",
        "/.cargo/git/",
        "/go/pkg/mod/",
        "/.pnpm-store/",
        "/pnpm/store/",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
        // The scanner collapses a `.cache` directory into a SINGLE node (size measured, children
        // not indexed), so the per-tool markers above (e.g. `/.cache/pip`) no longer match the
        // node path `…/.cache`. A `.cache` directory is regenerable and routinely holds
        // machine-wide shared caches (HF, pip, torch, uv, …); conservatively treat the whole thing
        // as shared so it is never attributed as one project's recoverable bytes (Gate-2).
        || normalized.ends_with("/.cache")
        || normalized.contains("/.cache/")
}

fn load_candidates(
    conn: &Connection,
    scope: &TargetScope,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<Vec<AccountingCandidate>> {
    check_cancelled(cancel)?;
    let (own_rows, of) = match scope.nav_id {
        Some(nav_id) => (
            "SELECT id FROM nav_item WHERE id = ?1
             UNION ALL
             SELECT child.id
             FROM nav_item child
             JOIN mine parent ON child.parent_nav_id = parent.id",
            nav_id,
        ),
        None => (
            "SELECT id FROM nav_item WHERE project_id = ?1",
            scope.project_id,
        ),
    };
    // The ids first and in order: reading the rows in the order they are stored, not in the
    // order of an index, is several times quicker on a large project.
    let mut stmt = conn.prepare(&format!(
        "WITH RECURSIVE mine(id) AS ({own_rows}),
         in_order(id) AS MATERIALIZED (SELECT id FROM mine ORDER BY id)
         SELECT ni.id, ni.node_id, ni.project_id, ni.path, ni.display_name, ni.item_kind,
                ni.is_sensitive, ni.protected_level, ni.fully_scanned, ni.scan_error,
                ni.aggregate_bytes_partial, COALESCE(n.size_apparent, 0),
                n.size_allocated, n.volume_id, n.inode_key, n.link_count,
                n.is_reparse, n.reparse_kind
         FROM in_order
         CROSS JOIN nav_item ni ON ni.id = in_order.id
         CROSS JOIN node n ON n.id = ni.node_id
         WHERE ni.node_id IS NOT NULL
           AND n.present = 1"
    ))?;
    let rows = stmt.query_map(params![of], candidate_from_row)?;
    let mut candidates = collect_candidates(rows, cancel)?;
    // A project's files come shortest path first, those of a folder in the order they were
    // added to the list. The plan keeps the first paths, so the order is part of the answer.
    match scope.nav_id {
        Some(_) => candidates.sort_unstable_by_key(|candidate| candidate.nav_id),
        None => candidates
            .sort_by_cached_key(|candidate| (candidate.path.chars().count(), candidate.nav_id)),
    }
    Ok(candidates)
}

fn candidate_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AccountingCandidate> {
    let nav_id = row.get::<_, i64>(0)?;
    let node_id = row.get::<_, i64>(1)?;
    let size_apparent = row.get::<_, i64>(11)?.max(0) as u64;
    let size_allocated = row
        .get::<_, Option<i64>>(12)?
        .map(|value| value.max(0) as u64);
    let volume_id = row.get::<_, Option<String>>(13)?;
    let inode_key = row.get::<_, Option<String>>(14)?;
    Ok(AccountingCandidate {
        nav_id,
        node_id,
        project_id: row.get(2)?,
        path: row.get(3)?,
        display_name: row.get(4)?,
        item_kind: row.get(5)?,
        is_sensitive: row.get::<_, i64>(6)? == 1,
        protected_level: row.get(7)?,
        partial: row.get::<_, i64>(8)? == 0
            || row.get::<_, Option<String>>(9)?.is_some()
            || row.get::<_, i64>(10)? == 1,
        size_apparent,
        physical_bytes: size_allocated.unwrap_or(size_apparent),
        identity_key: physical_identity_key(
            nav_id,
            node_id,
            volume_id.as_deref(),
            inode_key.as_deref(),
        ),
        link_count: row
            .get::<_, Option<i64>>(15)?
            .map(|value| value.max(0) as u64),
        is_reparse: row.get::<_, i64>(16)? == 1,
        reparse_kind: row.get(17)?,
    })
}

fn collect_candidates<F>(
    rows: rusqlite::MappedRows<'_, F>,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<Vec<AccountingCandidate>>
where
    F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<AccountingCandidate>,
{
    let mut values = Vec::new();
    for (index, row) in rows.enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        values.push(row?);
    }
    Ok(values)
}

fn physical_identity_key(
    nav_id: i64,
    node_id: i64,
    volume_id: Option<&str>,
    inode_key: Option<&str>,
) -> String {
    match (volume_id, inode_key) {
        (Some(volume_id), Some(inode_key)) if !volume_id.is_empty() && !inode_key.is_empty() => {
            format!("inode:{volume_id}:{inode_key}")
        }
        _ => format!("node:{node_id}:nav:{nav_id}"),
    }
}

/// Every present project's link families are built, and the one-time pass that reads
/// HTML links in existing Markdown again has finished: until it has, a file shown
/// only by an `<img>` in another project's document may look owned when it is shared.
fn relationship_index_complete(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (
           SELECT 1 FROM setting
           WHERE key = 'maintenance.markdown_html_links.v1' AND value = 'complete'
         ) AND NOT EXISTS (
           SELECT 1
           FROM node project
           WHERE project.kind = 'project'
             AND project.present = 1
             AND 2 <> (
               SELECT COUNT(DISTINCT state.family)
               FROM relationship_index_state state
               WHERE state.project_id = project.id
                 AND state.schema_version = 2
                 AND state.state = 'ready'
                 AND state.family IN ('markdown', 'workflow')
             )
         )",
        [],
        |row| row.get::<_, i64>(0).map(|ready| ready == 1),
    )
}

fn referrer_projects(
    conn: &Connection,
    node_id: i64,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<Vec<ProjectRef>> {
    check_cancelled(cancel)?;
    let mut stmt = conn.prepare(
        "SELECT src_nav.project_id, COALESCE(project.name, src_nav.project_id),
                COUNT(DISTINCT e.source_nav_id)
         FROM edge e
         JOIN nav_item src_nav ON src_nav.id = e.source_nav_id
         JOIN node project ON project.id = src_nav.project_id
         WHERE e.target_node_id = ?1
           AND e.kind IN ('markdown_links_to', 'workflow_references_model', 'depends_on', 'referenced_by', 'stored_in', 'configured_in', 'generated_by')
         GROUP BY src_nav.project_id, project.name",
    )?;
    let rows = stmt.query_map(params![node_id], |row| {
        Ok(ProjectRef {
            project_id: row.get(0)?,
            project_name: row.get(1)?,
            source_count: row.get::<_, i64>(2)?.max(0) as u64,
        })
    })?;
    let mut refs = Vec::new();
    for (index, row) in rows.enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        refs.push(row?);
    }
    Ok(refs)
}

fn referrer_projects_by_node(
    conn: &Connection,
    target_node_ids: &HashSet<i64>,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<HashMap<i64, Vec<ProjectRef>>> {
    check_cancelled(cancel)?;
    let asked = ids_to_look_up(target_node_ids);
    let from = if asked.is_some() {
        "json_each(?1) mine CROSS JOIN edge e ON e.target_node_id = mine.value"
    } else {
        "edge e NOT INDEXED"
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT e.target_node_id, src_nav.project_id,
                COALESCE(project.name, src_nav.project_id),
                COUNT(DISTINCT e.source_nav_id)
         FROM {from}
         CROSS JOIN nav_item src_nav ON src_nav.id = e.source_nav_id
         CROSS JOIN node project ON project.id = src_nav.project_id
         WHERE e.kind IN ('markdown_links_to', 'workflow_references_model', 'depends_on', 'referenced_by', 'stored_in', 'configured_in', 'generated_by')
         GROUP BY e.target_node_id, src_nav.project_id, project.name"
    ))?;
    let rows = stmt.query_map(params_from_iter(asked), |row| {
        Ok((
            row.get::<_, i64>(0)?,
            ProjectRef {
                project_id: row.get(1)?,
                project_name: row.get(2)?,
                source_count: row.get::<_, i64>(3)?.max(0) as u64,
            },
        ))
    })?;
    let mut by_node = HashMap::<i64, Vec<ProjectRef>>::new();
    for (index, row) in rows.enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        let (node_id, project_ref) = row?;
        by_node.entry(node_id).or_default().push(project_ref);
    }
    Ok(by_node)
}

/// The node ids of a small target as a list one statement looks up; `None` for a large one,
/// where the statement reads the whole table once instead.
fn ids_to_look_up(ids: &HashSet<i64>) -> Option<String> {
    #[cfg(not(test))]
    let limit = LOOK_UP_EACH_UP_TO;
    #[cfg(test)]
    let limit = TEST_LOOK_UP_EACH_UP_TO.get();
    (ids.len() <= limit).then(|| {
        let ids = ids.iter().map(i64::to_string).collect::<Vec<_>>();
        format!("[{}]", ids.join(","))
    })
}

/// The other projects that hold the same file object (volume and file id) as one of the
/// target's files. Another project can only do that through a second node with that identity
/// or through a second membership of the same node, and an index answers both: the shared
/// file objects are found without reading every file of every other project.
fn external_identity_refs_by_key(
    conn: &Connection,
    target_node_ids: &HashSet<i64>,
    identity_counts: &HashMap<&str, u64>,
    target_project_id: i64,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<HashMap<String, Vec<ProjectRef>>> {
    check_cancelled(cancel)?;
    if identity_counts.keys().all(|key| !key.starts_with("inode:")) {
        return Ok(HashMap::new());
    }
    let asked = ids_to_look_up(target_node_ids);
    let shared = if asked.is_some() {
        // Each file object once: a target can hold thousands of names of the same one.
        "SELECT same.id
         FROM (SELECT DISTINCT own.volume_id, own.inode_key
               FROM json_each(?2) mine
               CROSS JOIN node own ON own.id = mine.value) held
         CROSS JOIN node same
           ON same.volume_id = held.volume_id AND same.inode_key = held.inode_key"
    } else {
        "SELECT same.id
         FROM (SELECT volume_id, inode_key FROM node
               WHERE volume_id IS NOT NULL AND inode_key IS NOT NULL
               GROUP BY volume_id, inode_key HAVING COUNT(*) > 1) twice
         CROSS JOIN node same
           ON same.volume_id = twice.volume_id AND same.inode_key = twice.inode_key
         UNION
         SELECT node_id FROM nav_item
         WHERE node_id IS NOT NULL
         GROUP BY node_id HAVING COUNT(*) > 1"
    };
    let mut stmt = conn.prepare(&format!(
        "WITH shared(id) AS ({shared})
         SELECT other_node.volume_id, other_node.inode_key, other.project_id, COALESCE(project.name, other.project_id)
         FROM shared
         CROSS JOIN node other_node ON other_node.id = shared.id
         CROSS JOIN nav_item other ON other.node_id = other_node.id
         CROSS JOIN node project ON project.id = other.project_id
         WHERE other_node.volume_id IS NOT NULL
           AND other_node.inode_key IS NOT NULL
           AND other.project_id <> ?1
         ORDER BY other.id"
    ))?;
    let bound = std::iter::once(Value::from(target_project_id)).chain(asked.map(Value::from));
    let rows = stmt.query_map(params_from_iter(bound), |row| {
        let volume_id = row.get::<_, String>(0)?;
        let inode_key = row.get::<_, String>(1)?;
        Ok((
            format!("inode:{volume_id}:{inode_key}"),
            ProjectRef {
                project_id: row.get(2)?,
                project_name: row.get(3)?,
                source_count: 1,
            },
        ))
    })?;
    let mut refs_by_key = HashMap::<String, Vec<ProjectRef>>::new();
    for (index, row) in rows.enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        let (identity_key, project_ref) = row?;
        if identity_counts.contains_key(identity_key.as_str()) {
            let refs = refs_by_key.entry(identity_key).or_default();
            if refs
                .iter()
                .all(|existing| existing.project_id != project_ref.project_id)
            {
                refs.push(project_ref);
            }
        }
    }
    Ok(refs_by_key)
}

fn merge_project_refs(refs: &mut Vec<ProjectRef>, additional: &[ProjectRef]) {
    for project_ref in additional {
        if refs
            .iter()
            .all(|existing| existing.project_id != project_ref.project_id)
        {
            refs.push(project_ref.clone());
        }
    }
}

fn shared_asset_for_candidate(
    candidate: &AccountingCandidate,
    refs: Vec<ProjectRef>,
) -> SharedAsset {
    let confidence = if refs.iter().any(|project| project.source_count > 1) {
        "High"
    } else {
        "Medium"
    };
    SharedAsset {
        node_id: candidate.node_id,
        path: candidate.path.clone(),
        display_name: candidate.display_name.clone(),
        physical_bytes: Some(candidate.physical_bytes),
        referenced_by: refs
            .into_iter()
            .map(|project| SharedAssetRef {
                project_id: project.project_id,
                project_name: project.project_name,
            })
            .collect(),
        confidence: confidence.to_string(),
    }
}

fn orphaned_assets_on_removal(
    conn: &Connection,
    scope: &TargetScope,
    target_nav_ids: &HashSet<i64>,
    target_node_ids: &HashSet<i64>,
    cancel: Option<&AtomicBool>,
) -> AccountingCalcResult<Vec<AccountingCandidate>> {
    check_cancelled(cancel)?;
    if target_nav_ids.is_empty() || target_node_ids.is_empty() {
        return Ok(Vec::new());
    }
    let asked = ids_to_look_up(target_nav_ids);
    let from = if asked.is_some() {
        "json_each(?2) mine
         CROSS JOIN nav_item src_nav ON src_nav.id = mine.value
         CROSS JOIN edge e ON e.source_nav_id = src_nav.id"
    } else {
        "edge e NOT INDEXED
         CROSS JOIN nav_item src_nav ON src_nav.id = e.source_nav_id"
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT e.source_nav_id, dst_nav.id, dst_nav.node_id, dst_nav.project_id, dst_nav.path,
                dst_nav.display_name, dst_nav.item_kind, dst_nav.is_sensitive,
                dst_nav.protected_level, dst_nav.fully_scanned, dst_nav.scan_error,
                dst_nav.aggregate_bytes_partial, COALESCE(dst_node.size_apparent, 0),
                dst_node.size_allocated, dst_node.volume_id, dst_node.inode_key,
                dst_node.link_count, dst_node.is_reparse, dst_node.reparse_kind
         FROM {from}
         CROSS JOIN node dst_node ON dst_node.id = e.target_node_id
         CROSS JOIN nav_item dst_nav
           ON dst_nav.id = COALESCE(
                e.matched_target_nav_id,
                (
                  SELECT candidate.id
                  FROM nav_item candidate
                  WHERE candidate.node_id = e.target_node_id
                  ORDER BY CASE WHEN candidate.project_id = ?1 THEN 0 ELSE 1 END,
                           candidate.id
                  LIMIT 1
                )
              )
          AND dst_nav.node_id = e.target_node_id
         WHERE src_nav.project_id = ?1
           AND dst_nav.node_id IS NOT NULL
           AND dst_node.present = 1
           AND dst_nav.project_id <> ?1
           AND e.kind IN ('markdown_links_to', 'workflow_references_model', 'depends_on', 'referenced_by', 'stored_in', 'configured_in', 'generated_by')
         ORDER BY length(src_nav.path), src_nav.id, e.kind, e.id"
    ))?;
    let bound = std::iter::once(Value::from(scope.project_id)).chain(asked.map(Value::from));
    let rows = stmt.query_map(params_from_iter(bound), |row| {
        let nav_id = row.get::<_, i64>(1)?;
        let node_id = row.get::<_, i64>(2)?;
        let size_apparent = row.get::<_, i64>(12)?.max(0) as u64;
        let size_allocated = row
            .get::<_, Option<i64>>(13)?
            .map(|value| value.max(0) as u64);
        let volume_id = row.get::<_, Option<String>>(14)?;
        let inode_key = row.get::<_, Option<String>>(15)?;
        Ok((
            row.get::<_, i64>(0)?,
            AccountingCandidate {
                nav_id,
                node_id,
                project_id: row.get(3)?,
                path: row.get(4)?,
                display_name: row.get(5)?,
                item_kind: row.get(6)?,
                is_sensitive: row.get::<_, i64>(7)? == 1,
                protected_level: row.get(8)?,
                partial: row.get::<_, i64>(9)? == 0
                    || row.get::<_, Option<String>>(10)?.is_some()
                    || row.get::<_, i64>(11)? == 1,
                size_apparent,
                physical_bytes: size_allocated.unwrap_or(size_apparent),
                identity_key: physical_identity_key(
                    nav_id,
                    node_id,
                    volume_id.as_deref(),
                    inode_key.as_deref(),
                ),
                link_count: row
                    .get::<_, Option<i64>>(16)?
                    .map(|value| value.max(0) as u64),
                is_reparse: row.get::<_, i64>(17)? == 1,
                reparse_kind: row.get(18)?,
            },
        ))
    })?;
    let mut seen = HashSet::new();
    let mut values = Vec::new();
    for (index, row) in rows.enumerate() {
        if index % 512 == 0 {
            check_cancelled(cancel)?;
        }
        let (source_nav_id, candidate) = row?;
        if !target_nav_ids.contains(&source_nav_id)
            || !seen.insert((source_nav_id, candidate.nav_id))
        {
            continue;
        }
        let refs = referrer_projects(conn, candidate.node_id, cancel)?;
        if refs
            .iter()
            .all(|project| project.project_id == scope.project_id)
            && !target_node_ids.contains(&candidate.node_id)
        {
            values.push(candidate);
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE node (
              id INTEGER PRIMARY KEY,
              kind TEXT NOT NULL,
              path TEXT,
              name TEXT,
              protected_level TEXT,
              volume_id TEXT,
              inode_key TEXT,
              link_count INTEGER,
              is_reparse INTEGER NOT NULL DEFAULT 0,
              reparse_kind TEXT,
              size_apparent INTEGER,
              size_allocated INTEGER,
              present INTEGER NOT NULL DEFAULT 1
            );
            CREATE TABLE nav_item (
              id INTEGER PRIMARY KEY,
              project_id INTEGER NOT NULL,
              node_id INTEGER,
              parent_nav_id INTEGER,
              path TEXT NOT NULL,
              display_name TEXT NOT NULL,
              item_kind TEXT NOT NULL,
              is_sensitive INTEGER NOT NULL DEFAULT 0,
              protected_level TEXT,
              fully_scanned INTEGER NOT NULL DEFAULT 1,
              scan_error TEXT,
              aggregate_bytes_partial INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE edge (
              id INTEGER PRIMARY KEY,
              source_nav_id INTEGER NOT NULL,
              target_node_id INTEGER NOT NULL,
              matched_target_nav_id INTEGER,
              kind TEXT NOT NULL,
              confidence TEXT NOT NULL,
              evidence TEXT,
              UNIQUE(source_nav_id, target_node_id, kind)
            );
            CREATE TABLE relationship_index_state (
              project_id INTEGER NOT NULL,
              family TEXT NOT NULL,
              schema_version INTEGER NOT NULL,
              state TEXT NOT NULL,
              built_at TEXT,
              error TEXT,
              PRIMARY KEY(project_id, family)
            );
            CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO setting(key, value)
            VALUES('maintenance.markdown_html_links.v1', 'complete');
            CREATE TRIGGER test_project_relationship_state
            AFTER INSERT ON node
            WHEN NEW.kind = 'project'
            BEGIN
              INSERT INTO relationship_index_state(project_id, family, schema_version, state)
              VALUES(NEW.id, 'markdown', 2, 'ready');
              INSERT INTO relationship_index_state(project_id, family, schema_version, state)
              VALUES(NEW.id, 'workflow', 2, 'ready');
            END;
            ",
        )
        .unwrap();
        conn
    }

    fn insert_project(conn: &Connection, id: i64, name: &str) {
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(?1, 'project', ?2, ?2, 1)",
            params![id, name],
        )
        .unwrap();
    }

    fn insert_file(
        conn: &Connection,
        nav_id: i64,
        node_id: i64,
        project_id: i64,
        path: &str,
        size: i64,
        inode: &str,
    ) {
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(?1, 'file', ?2, ?2, 'vol', ?3, 1, ?4, ?4, 1)",
            params![node_id, path, inode, size],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(?1, ?2, ?3, ?4, ?4, 'file')",
            params![nav_id, project_id, node_id, path],
        )
        .unwrap();
    }

    #[test]
    fn hardlinks_count_once() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "a.bin", 50, "same");
        insert_file(&conn, 11, 101, 1, "b.bin", 50, "same");

        let summary = project_recoverable_summary(&conn, 1).unwrap();
        assert_eq!(summary.recoverable_bytes.owned, 50);
    }

    /// While the one-time HTML-links pass hasn't finished, link evidence is not
    /// complete, so nothing counts as space you could free yet.
    #[test]
    fn nothing_is_recoverable_while_the_html_links_pass_is_unfinished() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "logo.png", 50, "logo");
        for pending in ["after:12", "pending"] {
            conn.execute(
                "UPDATE setting SET value = ?1 WHERE key = 'maintenance.markdown_html_links.v1'",
                [pending],
            )
            .unwrap();
            let summary = project_recoverable_summary(&conn, 1).unwrap();
            assert_eq!(summary.recoverable_bytes.owned, 0, "{pending}");
            assert!(summary.partial_footprint, "{pending}");
        }
        conn.execute(
            "UPDATE setting SET value = 'complete' WHERE key = 'maintenance.markdown_html_links.v1'",
            [],
        )
        .unwrap();
        assert_eq!(
            project_recoverable_summary(&conn, 1)
                .unwrap()
                .recoverable_bytes
                .owned,
            50
        );
    }

    #[test]
    fn external_hardlink_is_not_recoverable() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "a.bin", 50, "same");
        conn.execute("UPDATE node SET link_count = 2 WHERE id = 100", [])
            .unwrap();

        let summary = project_recoverable_summary(&conn, 1).unwrap();
        assert_eq!(summary.recoverable_bytes.total, 0);
        assert_eq!(summary.shared_count, 1);
    }

    #[test]
    fn protected_and_sensitive_are_excluded() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, ".env", 50, "secret");
        conn.execute(
            "UPDATE nav_item SET is_sensitive = 1, protected_level = 'no_preview' WHERE node_id = 100",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        assert_eq!(result.summary.recoverable_bytes.total, 0);
        assert_eq!(result.summary.sensitive_count, 1);
        assert!(!result.recoverable_node_ids.contains(&100));
        assert!(result.mutation_owned_node_ids.contains(&100));
    }

    #[test]
    fn externally_shared_sensitive_file_is_not_mutation_owned() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_project(&conn, 2, "two");
        insert_file(&conn, 10, 100, 1, ".env", 50, "secret");
        insert_file(&conn, 20, 200, 2, "ref.md", 10, "ref");
        conn.execute(
            "UPDATE nav_item SET is_sensitive = 1, protected_level = 'no_preview' WHERE node_id = 100",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
             VALUES(20, 100, 10, 'markdown_links_to', 'High')",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        assert_eq!(result.summary.sensitive_count, 1);
        assert!(!result.recoverable_node_ids.contains(&100));
        assert!(!result.mutation_owned_node_ids.contains(&100));
    }

    #[test]
    fn shared_machine_wide_cache_is_not_recoverable() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "build/output.bin", 4096, "out");
        // A HuggingFace cache blob that happens to live under the project/scan-root.
        insert_file(
            &conn,
            11,
            101,
            1,
            ".cache/huggingface/hub/models--org--m/blobs/abc",
            9_000_000,
            "hfblob",
        );

        let summary = project_recoverable_summary(&conn, 1).unwrap();
        // Only the build artifact is recoverable; the shared cache blob is excluded so
        // it is neither counted as recoverable nor proposed for deletion.
        assert_eq!(summary.recoverable_bytes.owned, 4096);
        assert!(
            summary.shared_count >= 1,
            "the cache blob must be counted as shared, not owned"
        );
    }

    #[test]
    fn shared_cache_marker_covers_relocated_and_default_caches() {
        // Default + HF_HOME-relocated HuggingFace (datasets/ sibling of hub/), plus the
        // other machine-wide tool caches — all excluded from a project's recoverable bytes.
        assert!(is_within_shared_cache(
            ".cache/huggingface/hub/models--o--m/blobs/abc"
        ));
        assert!(is_within_shared_cache(
            "D:/models/huggingface/datasets/foo/data.bin"
        ));
        assert!(is_within_shared_cache(
            "home/.ollama/models/blobs/sha256-abc"
        ));
        assert!(is_within_shared_cache("x/.cache/pip/wheels/ab/cd/whl"));
        assert!(is_within_shared_cache(
            "x/.cache/torch/hub/checkpoints/m.pth"
        ));
        // Non-.cache machine-wide content stores.
        assert!(is_within_shared_cache(
            "C:/Users/me/.cargo/registry/cache/crate-1.0.crate"
        ));
        assert!(is_within_shared_cache(
            "home/go/pkg/mod/github.com/x/y@v1/f.go"
        ));
        assert!(is_within_shared_cache(
            "C:/Users/me/.local/share/pnpm/store/v3/files/00/abc"
        ));
        // A normal project tree is not a machine-wide shared cache.
        assert!(!is_within_shared_cache("my-project/src/main.rs"));
        assert!(!is_within_shared_cache("my-project/dist/bundle.js"));
    }

    /// The files counted as "elsewhere that only this uses" are also listed by
    /// name, with their own project, so each can be cleaned from there.
    #[test]
    fn files_elsewhere_are_listed_with_their_own_project() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_project(&conn, 2, "two");
        insert_file(&conn, 10, 100, 1, "target.md", 50, "target");
        insert_file(&conn, 20, 200, 2, "asset.bin", 90, "asset");
        conn.execute(
            "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
             VALUES(10, 200, 20, 'markdown_links_to', 'High')",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 100).unwrap();
        let orphaned = result.summary.recoverable_bytes.orphaned_on_removal;
        assert_eq!(result.orphaned_files.len(), usize::from(orphaned > 0));
        if let Some(file) = result.orphaned_files.first() {
            assert_eq!(file.node_id, 200);
            assert_eq!(file.project_id, 2);
            assert_eq!(file.bytes, orphaned);
        }
        assert!(
            orphaned > 0,
            "the asset only target.md links to counts elsewhere"
        );
    }

    #[test]
    fn looking_up_each_file_and_one_pass_over_the_list_give_the_same_answer() {
        let conn = test_conn();
        for (id, name) in [(1, "one"), (2, "two"), (3, "three")] {
            insert_project(&conn, id, name);
        }
        insert_file(&conn, 10, 100, 1, "docs/target.md", 50, "target");
        insert_file(&conn, 11, 101, 1, "hard-linked.bin", 60, "hard");
        insert_file(&conn, 12, 102, 1, "listed-twice.bin", 70, "twice");
        insert_file(&conn, 13, 103, 1, "café-menü.bin", 80, "linked");
        insert_file(&conn, 14, 104, 1, "a.md", 90, "own");
        insert_file(&conn, 15, 105, 1, "hard-linked-too.bin", 60, "hard");
        // The same file object under another name in two other projects.
        insert_file(&conn, 30, 300, 3, "copy.bin", 60, "hard");
        insert_file(&conn, 20, 200, 2, "copy.bin", 60, "hard");
        // The same listed file in another project.
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(21, 2, 102, 'listed-twice.bin', 'listed-twice.bin', 'file')",
            [],
        )
        .unwrap();
        insert_file(&conn, 22, 202, 2, "reader.md", 5, "reader");
        insert_file(&conn, 23, 203, 2, "only-one-uses-it.bin", 95, "asset");
        insert_file(&conn, 24, 204, 2, "also-only-one.bin", 96, "asset-2");
        insert_file(&conn, 25, 205, 2, "private.env", 97, "asset-3");
        conn.execute("UPDATE nav_item SET is_sensitive = 1 WHERE id = 25", [])
            .unwrap();
        for (source, target, matched, kind) in [
            (22, 103, 13, "markdown_links_to"),
            (10, 203, 23, "markdown_links_to"),
            (14, 204, 24, "markdown_links_to"),
            (10, 204, 24, "markdown_links_to"),
            (14, 103, 13, "markdown_links_to"),
            // One document, one file, two kinds of link.
            (14, 205, 25, "markdown_links_to"),
            (14, 205, 25, "depends_on"),
        ] {
            conn.execute(
                "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
                 VALUES(?1, ?2, ?3, ?4, 'High')",
                params![source, target, matched, kind],
            )
            .unwrap();
        }

        let answer = |target: i64, limit: usize| {
            TEST_LOOK_UP_EACH_UP_TO.set(limit);
            let result = recoverable_for_target(&conn, target).unwrap();
            TEST_LOOK_UP_EACH_UP_TO.set(LOOK_UP_EACH_UP_TO);
            let mut owned = result.mutation_owned_node_ids.iter().collect::<Vec<_>>();
            owned.sort_unstable();
            (
                format!("{:?}", result.summary),
                format!("{:?}", result.candidates),
                format!("{:?}", result.shared_assets),
                format!("{:?}", result.orphaned_files),
                format!("{owned:?}"),
            )
        };
        for target in [1, 2, 3, 100, 101, 102, 103, 104, 105, 200, 203, 300] {
            assert_eq!(answer(target, 25_000), answer(target, 0), "target {target}");
        }

        // And the answer is the right one: the hard link, the file listed twice and the file
        // another project links to stay; what only this project links to is counted elsewhere.
        let result = recoverable_for_target(&conn, 1).unwrap();
        assert_eq!(
            result.recoverable_node_ids,
            HashSet::from([100, 104]),
            "only what no other project holds or links to"
        );
        assert_eq!(result.summary.sensitive_count, 1, "counted once");
        assert_eq!(
            result
                .candidates
                .iter()
                .map(|candidate| candidate.nav_id)
                .collect::<Vec<_>>(),
            vec![14, 13, 10, 11, 12, 15],
            "shortest path first, counted in letters"
        );
        let shared = result
            .shared_assets
            .iter()
            .map(|asset| {
                let projects = asset.referenced_by.iter().map(|by| by.project_id);
                (asset.node_id, projects.collect::<Vec<_>>())
            })
            .collect::<HashMap<_, _>>();
        assert_eq!(shared[&101], vec![2, 3], "in the order they were listed");
        assert_eq!(shared[&105], vec![2, 3]);
        assert_eq!(shared[&102], vec![2]);
        assert_eq!(shared[&103], vec![1, 2]);
        assert_eq!(
            result
                .orphaned_files
                .iter()
                .map(|file| file.node_id)
                .collect::<Vec<_>>(),
            vec![204, 203],
            "in the order of the documents that link to them"
        );
    }

    /// How many steps SQLite takes for one cleanup check, to the nearest hundred: the same on
    /// every PC, unlike a time.
    fn steps_of_a_check(conn: &Connection, target: i64) -> u64 {
        let hundreds = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let counted = std::sync::Arc::clone(&hundreds);
        conn.progress_handler(
            100,
            Some(move || {
                counted.fetch_add(1, Ordering::Relaxed);
                false
            }),
        )
        .unwrap();
        recoverable_for_target(conn, target).unwrap();
        conn.progress_handler(0, None::<fn() -> bool>).unwrap();
        hundreds.load(Ordering::Relaxed) * 100
    }

    #[test]
    fn a_small_check_does_not_read_the_rest_of_the_list() {
        let conn = test_conn();
        // The indexes the app's list has for these tables.
        conn.execute_batch(
            "CREATE INDEX idx_node_kind ON node(kind);
             CREATE INDEX idx_node_inode ON node(volume_id, inode_key);
             CREATE INDEX idx_nav_project_path_length ON nav_item(project_id, length(path));
             CREATE INDEX idx_nav_parent ON nav_item(parent_nav_id);
             CREATE INDEX idx_nav_node ON nav_item(node_id);
             CREATE INDEX idx_edge_source_nav ON edge(source_nav_id, kind);
             CREATE INDEX idx_edge_target_node ON edge(target_node_id, kind);",
        )
        .unwrap();
        for (id, name) in [(1, "small"), (2, "large"), (3, "one object, many names")] {
            insert_project(&conn, id, name);
        }
        insert_file(&conn, 10, 100, 1, "a.md", 50, "own");
        insert_file(&conn, 11, 101, 1, "b.md", 50, "own-too");
        conn.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
             INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent)
             SELECT 100000 + i, 'file', 'f' || i, 'f' || i, 'vol', 'large-' || i, 1, 1 FROM n;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent)
             SELECT 200000 + i, 'file', 'g' || i, 'g' || i, 'vol', 'same', 2000, 1 FROM n;
             INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             SELECT id, CASE WHEN id < 200000 THEN 2 ELSE 3 END, id, path, name, 'file'
             FROM node WHERE id > 100000;
             INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
             SELECT id, id + 1, id + 1, 'markdown_links_to', 'High'
             FROM nav_item WHERE id BETWEEN 100001 AND 119999;",
        )
        .unwrap();

        for (target, most) in [
            // A project of two files, one of them, and a file of the large project.
            (1, 2_000),
            (100, 2_000),
            (100_500, 2_000),
            // 2,000 names of one file object are looked up once, not once per name.
            (3, 300_000),
        ] {
            let steps = steps_of_a_check(&conn, target);
            assert!(steps <= most, "target {target}: {steps} steps");
        }
    }

    #[test]
    fn scoped_node_summary_does_not_use_whole_project_links() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_project(&conn, 2, "two");
        insert_file(&conn, 10, 100, 1, "target.md", 50, "target");
        insert_file(&conn, 11, 101, 1, "other.md", 50, "other");
        insert_file(&conn, 20, 200, 2, "asset.bin", 90, "asset");
        conn.execute(
            "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
             VALUES(11, 200, 20, 'markdown_links_to', 'High')",
            [],
        )
        .unwrap();

        let summary = node_recoverable_summary(&conn, 100).unwrap();
        assert_eq!(summary.recoverable_bytes.orphaned_on_removal, 0);
        assert_eq!(summary.recoverable_bytes.total, 50);
    }

    #[test]
    fn asset_referenced_by_another_project_is_shared_not_recoverable() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_project(&conn, 2, "two");
        insert_file(&conn, 10, 100, 1, "owned.bin", 40, "owned");
        insert_file(&conn, 11, 101, 1, "shared.bin", 60, "shared");
        insert_file(&conn, 20, 200, 2, "ref.md", 10, "ref");
        // A file in project two references project one's shared.bin.
        conn.execute(
            "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
             VALUES(20, 101, 11, 'markdown_links_to', 'High')",
            [],
        )
        .unwrap();

        let summary = project_recoverable_summary(&conn, 1).unwrap();
        assert_eq!(summary.recoverable_bytes.owned, 40); // only owned.bin
        assert_eq!(summary.recoverable_bytes.total, 40);
        assert_eq!(summary.shared_count, 1);
        // Invariant: recoverable never exceeds owned + orphaned-on-removal.
        assert!(
            summary.recoverable_bytes.total
                <= summary.recoverable_bytes.owned + summary.recoverable_bytes.orphaned_on_removal
        );
    }

    #[test]
    fn shared_source_node_is_attributed_only_to_the_exact_source_membership() {
        let conn = test_conn();
        insert_project(&conn, 1, "Project A");
        insert_project(&conn, 2, "Project B");
        insert_file(&conn, 10, 100, 1, "a/asset.bin", 60, "asset");
        insert_file(&conn, 21, 200, 2, "shared/ref.md", 10, "ref");
        // The same physical source is also visible in A, but the indexed edge was
        // produced specifically by B's membership (nav 21).
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(20, 1, 200, 'shared/ref.md', 'ref.md', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id, kind, confidence)
             VALUES(21, 100, 10, 'markdown_links_to', 'High')",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        let shared = result
            .shared_assets
            .iter()
            .find(|asset| asset.node_id == 100)
            .expect("B's exact membership must keep A's asset shared");
        let projects = shared
            .referenced_by
            .iter()
            .map(|reference| reference.project_id)
            .collect::<Vec<_>>();
        assert_eq!(projects, vec![2]);
        assert!(!result.mutation_owned_node_ids.contains(&100));
        assert!(!result.recoverable_node_ids.contains(&100));
    }

    #[test]
    fn missing_relationship_freshness_fails_closed_for_ownership() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "owned.bin", 50, "owned");
        conn.execute(
            "DELETE FROM relationship_index_state
             WHERE project_id = 1 AND family = 'workflow'",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        assert!(result.mutation_owned_node_ids.is_empty());
        assert!(result.recoverable_node_ids.is_empty());
        assert_eq!(result.summary.recoverable_bytes.total, 0);
        assert!(result.summary.partial_footprint);
    }

    #[test]
    fn mutation_ownership_is_order_independent_and_any_unsafe_membership_wins() {
        for (normal_nav_id, cache_nav_id) in [(10, 11), (11, 10)] {
            let conn = test_conn();
            insert_project(&conn, 1, "one");
            insert_file(
                &conn,
                normal_nav_id,
                100,
                1,
                "project/output.bin",
                50,
                "shared-node",
            );
            conn.execute(
                "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
                 VALUES(?1, 1, 100, '.cache/output.bin', 'output.bin', 'file')",
                params![cache_nav_id],
            )
            .unwrap();

            let result = recoverable_for_target(&conn, 1).unwrap();
            assert!(!result.mutation_owned_node_ids.contains(&100));
            assert!(!result.recoverable_node_ids.contains(&100));
        }
    }

    #[test]
    fn protected_membership_blocks_unconfirmed_recoverable_path_in_any_order() {
        for (normal_nav_id, protected_nav_id) in [(10, 11), (11, 10)] {
            let conn = test_conn();
            insert_project(&conn, 1, "one");
            insert_file(
                &conn,
                normal_nav_id,
                100,
                1,
                "project/secret.bin",
                50,
                "protected-node",
            );
            conn.execute(
                "INSERT INTO nav_item(
                   id, project_id, node_id, path, display_name, item_kind, protected_level
                 ) VALUES(?1, 1, 100, 'protected/secret.bin', 'secret.bin', 'file', 'no_preview')",
                params![protected_nav_id],
            )
            .unwrap();

            let result = recoverable_for_target(&conn, 1).unwrap();
            assert!(!result.recoverable_node_ids.contains(&100));
            assert!(result.mutation_owned_node_ids.contains(&100));
        }
    }

    #[test]
    fn reparse_points_are_excluded_from_recoverable() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "junction", 1000, "j");
        conn.execute("UPDATE node SET is_reparse = 1 WHERE id = 100", [])
            .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        assert_eq!(result.summary.recoverable_bytes.total, 0);
        assert_eq!(result.summary.protected_count, 1);
        assert!(!result.recoverable_node_ids.contains(&100));
        assert!(result.mutation_owned_node_ids.contains(&100));
    }

    #[test]
    fn cloud_placeholders_are_excluded_from_recoverable() {
        // An online-only OneDrive/Dropbox placeholder has is_reparse=0 but
        // reparse_kind='cloud_placeholder' and metadata.len()=full logical size. It must NEVER
        // be counted as recoverable owned bytes (inflated reclaim) nor proposed for deletion
        // (which would hydrate/egress or destroy the local handle to cloud data).
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "model.safetensors", 5_000_000_000, "ph");
        conn.execute(
            "UPDATE node SET reparse_kind = 'cloud_placeholder' WHERE id = 100",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        assert_eq!(
            result.summary.recoverable_bytes.total, 0,
            "a cloud placeholder must never be recoverable or proposed for deletion"
        );
        assert!(result
            .candidates
            .iter()
            .any(|candidate| candidate.node_id == 100
                && candidate.reparse_kind.as_deref() == Some("cloud_placeholder")));
        assert!(!result.recoverable_node_ids.contains(&100));
        assert!(!result.mutation_owned_node_ids.contains(&100));
    }

    #[test]
    fn materialized_cloud_reparse_is_never_mutation_owned() {
        // A fully materialized Cloud File still carries a Cloud Files reparse tag.
        // It is readable without recall, but deleting its local path can propagate to
        // the cloud provider. The protected-content opt-in must not own or unlink it.
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        insert_file(&conn, 10, 100, 1, "local-model.bin", 4096, "cloud");
        conn.execute(
            "UPDATE node SET is_reparse = 1, reparse_kind = 'cloud_local' WHERE id = 100",
            [],
        )
        .unwrap();

        let result = recoverable_for_target(&conn, 1).unwrap();
        assert_eq!(result.summary.recoverable_bytes.total, 0);
        assert_eq!(result.summary.protected_count, 1);
        assert!(!result.recoverable_node_ids.contains(&100));
        assert!(!result.mutation_owned_node_ids.contains(&100));
        let candidate = result
            .candidates
            .iter()
            .find(|candidate| candidate.node_id == 100)
            .expect("cloud-local node remains visible as a blocking candidate");
        assert!(candidate.is_reparse);
        assert_eq!(candidate.reparse_kind.as_deref(), Some("cloud_local"));
    }

    #[test]
    fn recoverable_target_honors_cancel_token() {
        let conn = test_conn();
        insert_project(&conn, 1, "one");
        let cancel = AtomicBool::new(true);

        let result = recoverable_for_target_cancellable(&conn, 1, &cancel);

        assert!(matches!(result, Err(AccountingError::Cancelled)));
    }
}
