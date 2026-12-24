//! The cleanup check (Operation Plan) and its Risk Report — **read-only**.
//!
//! An Operation Plan describes what a backup, a move to a recovery folder or a
//! delete of some files or a whole project would do: what it holds, what else uses
//! it, what is private and how much space it would free.
//!
//! Nothing here executes anything: no file is backed up, moved, or deleted, and
//! no plan is persisted. The only write this crate performs is
//! [`export_risk_report`], which serializes a report to a path the user chose.
use chrono::Utc;
use hangar_accounting::{
    recoverable_for_target, recoverable_for_target_cancellable, AccountingCandidate,
    AccountingError, AccountingResult,
};
use hangar_core::{
    ConfidenceSummary, DanglingAfter, GitWarning, OperationPlan, OperationPlanItem,
    OperationPlanTarget, ProtectedHit, RecoverableBytes, RiskReport, RiskTier, RiskTierCount,
    SensitiveFileRef, SharedAsset,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

const COMPACT_ITEM_THRESHOLD: usize = 250;
const MAX_VISIBLE_ITEMS: usize = 500;

#[derive(Debug, Error)]
pub enum PlanError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cancelled")]
    Cancelled,
    #[error("report export error: {0}")]
    Io(#[from] std::io::Error),
    #[error("report serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Code Hangar can't run a cleanup check on this item because its place in the project doesn't add up ({0}). Nothing changed. Re-scan the project, then try again.")]
    UnsafeTarget(String),
}

pub type PlanResult<T> = Result<T, PlanError>;

/// Build a **preview-only** Operation Plan for `target_node_id` (a project or
/// file/folder). The plan estimates the future backup / quarantine-move / delete
/// actions that could free space or reorganize the target, classified by risk
/// tier, with recoverable bytes, shared assets, dangling references, and
/// sensitive/protected hits. It executes nothing and persists nothing.
pub fn build_operation_plan(
    conn: &Connection,
    target_node_id: i64,
    action_label: &str,
) -> PlanResult<OperationPlan> {
    build_operation_plan_checked(conn, target_node_id, action_label, None).map(|(plan, _)| plan)
}

/// [`build_operation_plan`], and the files it was worked out from: a change that has just
/// checked the plan's fingerprint acts on exactly those files, not on a second reading.
pub fn build_operation_plan_and_accounting(
    conn: &Connection,
    target_node_id: i64,
    action_label: &str,
) -> PlanResult<(OperationPlan, AccountingResult)> {
    build_operation_plan_checked(conn, target_node_id, action_label, None)
}

pub fn build_operation_plan_with_cancel(
    conn: &Connection,
    target_node_id: i64,
    action_label: &str,
    cancel: &AtomicBool,
) -> PlanResult<OperationPlan> {
    build_operation_plan_checked(conn, target_node_id, action_label, Some(cancel))
        .map(|(plan, _)| plan)
}

fn build_operation_plan_checked(
    conn: &Connection,
    target_node_id: i64,
    action_label: &str,
    cancel: Option<&AtomicBool>,
) -> PlanResult<(OperationPlan, AccountingResult)> {
    check_cancelled(cancel)?;
    let accounting = match cancel {
        Some(cancel) => recoverable_for_target_cancellable(conn, target_node_id, cancel)
            .map_err(map_accounting_error)?,
        None => recoverable_for_target(conn, target_node_id)?,
    };
    check_cancelled(cancel)?;
    let target = load_target(conn, target_node_id, accounting.target_project_id)?;
    let partial_footprint = accounting.summary.partial_footprint;
    let relationship_evidence_complete = accounting.relationship_evidence_complete;
    check_cancelled(cancel)?;
    let items = build_items(
        &target,
        action_label,
        &accounting.candidates,
        &accounting.recoverable_node_ids,
        &accounting.summary.recoverable_bytes,
        partial_footprint,
        cancel,
    )?;
    let sensitive_files = sensitive_files(&accounting.candidates, cancel)?;
    let protected_hits = protected_hits(&accounting.candidates, cancel)?;
    let (dangling_after, dangling_truncated) = dangling_after(
        conn,
        accounting.target_project_id,
        &accounting.target_nav_ids,
        &accounting.target_node_ids,
        cancel,
    )?;
    check_cancelled(cancel)?;
    let git_warnings = git_warnings(conn, accounting.target_project_id)?;
    let confidence_summary =
        confidence_summary(&items, &accounting.shared_assets, &dangling_after, cancel)?;
    let fingerprint = target_fingerprint(
        FingerprintEvidence {
            target: &target,
            action_label,
            accounting: &accounting,
            items: &items,
            dangling_after: &dangling_after,
            sensitive_files: &sensitive_files,
            protected_hits: &protected_hits,
            git_warnings: &git_warnings,
            dangling_truncated,
        },
        cancel,
    )?;

    let mutation_scope = mutation_scope(&accounting);
    let orphaned_files = accounting.orphaned_files.clone();
    let plan = OperationPlan {
        mutation_scope,
        plan_id: format!("preview-{target_node_id}-{}", Utc::now().timestamp_millis()),
        schema: "operation_plan/1".to_string(),
        created_at: Utc::now().to_rfc3339(),
        target,
        action_label: action_label.to_string(),
        items,
        recoverable_bytes: accounting.summary.recoverable_bytes.clone(),
        shared_assets: accounting.shared_assets.clone(),
        dangling_after,
        sensitive_files,
        protected_hits,
        git_warnings,
        confidence_summary,
        recommended_action:
            "This is a report, not a to-do list. Before you decide, look at files shared with other projects, private or protected files, and folders that weren't fully scanned."
                .to_string(),
        read_only_preview: true,
        plan_stale: false,
        partial_footprint,
        relationship_evidence_complete,
        dangling_truncated,
        external_services_unaffected: true,
        target_fingerprint: fingerprint,
        orphaned_files,
    };
    Ok((plan, accounting))
}

fn mutation_scope(accounting: &hangar_accounting::AccountingResult) -> hangar_core::MutationScope {
    let mut scope = hangar_core::MutationScope::default();
    let mut seen = std::collections::HashSet::new();
    for candidate in &accounting.candidates {
        if !seen.insert(candidate.node_id) {
            continue;
        }
        let protected = candidate.is_sensitive || candidate.protected_level.is_some();
        let owned = accounting
            .mutation_owned_node_ids
            .contains(&candidate.node_id);
        if candidate.item_kind == "file"
            && !candidate.is_reparse
            && (accounting.recoverable_node_ids.contains(&candidate.node_id)
                || (protected && owned))
        {
            if protected {
                scope.protected_file_count += 1;
                scope.protected_file_bytes = scope
                    .protected_file_bytes
                    .saturating_add(candidate.size_apparent);
            } else {
                scope.file_count += 1;
                scope.file_bytes = scope.file_bytes.saturating_add(candidate.size_apparent);
            }
        } else if candidate.item_kind == "file"
            || candidate.is_reparse
            || (candidate.item_kind == "directory"
                && hangar_protect::is_heavy_or_protected_container_path(&candidate.path))
        {
            scope.retained_count += 1;
            if scope.retained_paths.len() < 20 {
                scope.retained_paths.push(candidate.path.clone());
            }
            // Why it stays, so the screen can say the true reason.
            let cloud = matches!(
                candidate.reparse_kind.as_deref(),
                Some("cloud_local" | "cloud_placeholder")
            );
            if candidate.is_reparse && !cloud {
                scope.link_count += 1;
            } else if candidate.item_kind == "directory"
                && !candidate.is_reparse
                && hangar_protect::is_heavy_or_protected_container_path(&candidate.path)
            {
                scope.unlisted_folder_count += 1;
                if scope.unlisted_folder_paths.len() < 20 {
                    scope.unlisted_folder_paths.push(candidate.path.clone());
                }
            }
        }
    }
    scope
}

/// Project an [`OperationPlan`] into a read-only Risk Report (tier roll-ups,
/// recoverable bytes with caveats, shared/dangling/sensitive/protected/git
/// sections). Preview only — reads local evidence and runs no disk action.
pub fn build_risk_report(plan: &OperationPlan) -> RiskReport {
    let caveats = report_caveats(plan);
    RiskReport {
        schema: "risk_report/1".to_string(),
        generated_at: Utc::now().to_rfc3339(),
        target: plan.target.clone(),
        action_label: plan.action_label.clone(),
        read_only_preview: true,
        external_services_unaffected: true,
        recoverable_bytes: plan.recoverable_bytes.clone(),
        risk_counts: risk_counts(&plan.items),
        shared_assets: plan.shared_assets.clone(),
        dangling_after: plan.dangling_after.clone(),
        relationship_evidence_complete: plan.relationship_evidence_complete,
        dangling_truncated: plan.dangling_truncated,
        sensitive_files: plan.sensitive_files.clone(),
        protected_hits: plan.protected_hits.clone(),
        git_warnings: plan.git_warnings.clone(),
        confidence_summary: plan.confidence_summary.clone(),
        recommended_action: plan.recommended_action.clone(),
        caveats,
    }
}

pub fn build_risk_report_for_target(
    conn: &Connection,
    target_node_id: i64,
    action_label: &str,
) -> PlanResult<RiskReport> {
    let plan = build_operation_plan(conn, target_node_id, action_label)?;
    Ok(build_risk_report(&plan))
}

fn map_accounting_error(error: AccountingError) -> PlanError {
    match error {
        AccountingError::Sqlite(error) => PlanError::Sqlite(error),
        AccountingError::Cancelled => PlanError::Cancelled,
    }
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> PlanResult<()> {
    if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        Err(PlanError::Cancelled)
    } else {
        Ok(())
    }
}

fn load_target(
    conn: &Connection,
    target_node_id: i64,
    fallback_project_id: i64,
) -> PlanResult<OperationPlanTarget> {
    let target = conn
        .query_row(
            "SELECT n.id, COALESCE(ni.project_id, CASE WHEN n.kind = 'project' THEN n.id ELSE ?2 END),
                    COALESCE(ni.item_kind, n.kind),
                    COALESCE(n.path, n.name, ''), ni.path,
                    COALESCE(project.path, ''),
                    COALESCE(ni.display_name, n.name, n.path, '')
             FROM node n
             LEFT JOIN nav_item ni ON ni.node_id = n.id AND ni.project_id = ?2
             LEFT JOIN node project
               ON project.id = COALESCE(ni.project_id, CASE WHEN n.kind = 'project' THEN n.id ELSE ?2 END)
              AND project.kind = 'project'
             WHERE n.id = ?1
             ORDER BY ni.id
             LIMIT 1",
            params![target_node_id, fallback_project_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((node_id, project_id, kind, node_path, nav_path, project_path, display_name)) = target
    else {
        return Err(PlanError::Sqlite(rusqlite::Error::QueryReturnedNoRows));
    };
    let path = if kind == "project" {
        require_absolute_target_path(&node_path)?
    } else {
        let relative = nav_path.ok_or_else(|| {
            PlanError::UnsafeTarget(format!(
                "node {node_id} has no membership in project {project_id}"
            ))
        })?;
        let joined = join_project_member_path(&project_path, &relative)?;
        if looks_absolute_local_path(&node_path) && !target_paths_agree(&node_path, &joined) {
            return Err(PlanError::UnsafeTarget(format!(
                "node {node_id} path does not match its project membership"
            )));
        }
        joined
    };
    Ok(OperationPlanTarget {
        node_id,
        project_id,
        kind,
        path,
        display_name,
    })
}

fn join_project_member_path(project_path: &str, relative: &str) -> PlanResult<String> {
    let root = require_absolute_target_path(project_path)?;
    let normalized_relative = relative.replace('\\', "/");
    if normalized_relative.is_empty()
        || normalized_relative.starts_with('/')
        || normalized_relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == ".." || part.contains(':'))
    {
        return Err(PlanError::UnsafeTarget(format!(
            "project member path is not a safe relative path: {relative}"
        )));
    }
    if root.starts_with("fixture://") {
        return Ok(format!(
            "{}/{}",
            root.trim_end_matches(['/', '\\']),
            normalized_relative
        ));
    }
    let separator = if root.contains('\\') { '\\' } else { '/' };
    Ok(format!(
        "{}{}{}",
        root.trim_end_matches(['/', '\\']),
        separator,
        if separator == '\\' {
            normalized_relative.replace('/', "\\")
        } else {
            normalized_relative
        }
    ))
}

fn require_absolute_target_path(path: &str) -> PlanResult<String> {
    if path.starts_with("fixture://") || looks_absolute_local_path(path) {
        Ok(path.to_string())
    } else {
        Err(PlanError::UnsafeTarget(format!(
            "target path is not absolute: {path}"
        )))
    }
}

fn looks_absolute_local_path(path: &str) -> bool {
    Path::new(path).is_absolute()
        || path.as_bytes().get(0..3).is_some_and(|prefix| {
            prefix[0].is_ascii_alphabetic()
                && prefix[1] == b':'
                && matches!(prefix[2], b'/' | b'\\')
        })
}

fn normalize_target_path_exact(path: &str) -> String {
    let normalized = path.replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows)
        && normalized.len() >= 2
        && normalized.as_bytes()[0].is_ascii_alphabetic()
        && normalized.as_bytes()[1] == b':'
    {
        format!(
            "{}{}",
            normalized[..1].to_ascii_uppercase(),
            &normalized[1..]
        )
    } else {
        normalized
    }
}

/// An absolute node path and its project-membership path are the same
/// authority only when their exact normalized spelling agrees or Windows can
/// prove that both names currently open the same local, non-reparse object.
/// Case folding alone is unsafe in an NTFS directory with case sensitivity
/// enabled because `README.md` and `readme.md` can be distinct files.
fn target_paths_agree(node_path: &str, joined: &str) -> bool {
    if normalize_target_path_exact(node_path) == normalize_target_path_exact(joined) {
        return true;
    }
    let node = Path::new(node_path);
    let member = Path::new(joined);
    if !hangar_fs::local_metadata_probe_allowed(node)
        || !hangar_fs::local_metadata_probe_allowed(member)
    {
        return false;
    }
    let (Ok(node_identity), Ok(member_identity)) = (
        hangar_fs::validate_local_content_path(node),
        hangar_fs::validate_local_content_path(member),
    ) else {
        return false;
    };
    matches!(
        (
            node_identity.volume_id.as_deref(),
            node_identity.inode_key.as_deref(),
            member_identity.volume_id.as_deref(),
            member_identity.inode_key.as_deref(),
        ),
        (Some(node_volume), Some(node_file), Some(member_volume), Some(member_file))
            if node_volume == member_volume && node_file == member_file
    )
}

fn build_items(
    target: &OperationPlanTarget,
    action_label: &str,
    candidates: &[AccountingCandidate],
    recoverable_node_ids: &std::collections::HashSet<i64>,
    recoverable_bytes: &RecoverableBytes,
    partial: bool,
    cancel: Option<&AtomicBool>,
) -> PlanResult<Vec<OperationPlanItem>> {
    check_cancelled(cancel)?;
    if target.kind == "project"
        || target.kind == "directory"
        || candidates.len() > COMPACT_ITEM_THRESHOLD
    {
        let mut size_apparent = 0_u64;
        let mut any_sensitive = false;
        let mut any_protected: Option<&str> = None;
        let mut any_shared = false;
        for (index, candidate) in candidates.iter().enumerate() {
            if index % 4096 == 0 {
                check_cancelled(cancel)?;
            }
            size_apparent = size_apparent.saturating_add(candidate.size_apparent);
            any_sensitive |= candidate.is_sensitive;
            if any_protected.is_none() {
                any_protected = candidate.protected_level.as_deref();
            }
            if !recoverable_node_ids.contains(&candidate.node_id) {
                any_shared = true;
            }
        }
        return Ok(vec![OperationPlanItem {
            node_id: Some(target.node_id),
            path: target.path.clone(),
            display_name: target.display_name.clone(),
            item_kind: "recursive_dir".to_string(),
            action_label: action_label.to_string(),
            risk: classify_path(
                &target.path,
                &target.kind,
                any_sensitive,
                any_protected,
                any_shared,
                true,
            ),
            confidence: if partial { "Low" } else { "Medium" }.to_string(),
            size_apparent,
            physical_bytes: Some(recoverable_bytes.total),
            hardlink_group: None,
            frees_space: recoverable_bytes.total > 0,
            recursive_dir: true,
            child_count: candidates.len() as u64,
            partial,
        }]);
    }

    let mut items = Vec::new();
    for (index, candidate) in candidates.iter().take(MAX_VISIBLE_ITEMS).enumerate() {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        let frees_space = recoverable_node_ids.contains(&candidate.node_id);
        items.push(OperationPlanItem {
            node_id: Some(candidate.node_id),
            path: candidate.path.clone(),
            display_name: candidate.display_name.clone(),
            item_kind: candidate.item_kind.clone(),
            action_label: action_label.to_string(),
            risk: classify_path(
                &candidate.path,
                &candidate.item_kind,
                candidate.is_sensitive,
                candidate.protected_level.as_deref(),
                !frees_space,
                false,
            ),
            confidence: confidence_for_candidate(candidate, frees_space),
            size_apparent: candidate.size_apparent,
            physical_bytes: frees_space.then_some(candidate.physical_bytes),
            hardlink_group: candidate
                .identity_key
                .starts_with("inode:")
                .then(|| candidate.identity_key.clone()),
            frees_space,
            recursive_dir: false,
            child_count: 0,
            partial: candidate.partial,
        });
    }
    Ok(items)
}

fn classify_path(
    path: &str,
    item_kind: &str,
    is_sensitive: bool,
    protected_level: Option<&str>,
    shared_or_external: bool,
    recursive_dir: bool,
) -> RiskTier {
    let lower = path.replace('\\', "/").to_lowercase();
    if is_sensitive
        || protected_level.is_some()
        || lower.contains("/.ssh/")
        || lower.ends_with("/.ssh")
        || lower.contains("/windows/")
        || lower.contains("/appdata/")
    {
        return RiskTier::Black;
    }
    if shared_or_external
        || lower.contains("/models/")
        || lower.contains("/huggingface/")
        || lower.contains("/ollama/")
        || lower.ends_with(".gguf")
        || lower.ends_with(".safetensors")
        || lower.ends_with(".ckpt")
        || lower.ends_with(".onnx")
        || lower.ends_with(".pt")
        || lower.ends_with(".pth")
    {
        return RiskTier::Red;
    }
    if lower.contains("/prompts/")
        || lower.contains("/workflows/")
        || lower.contains("/datasets/")
        || lower.ends_with(".db")
        || lower.ends_with(".sqlite")
        || lower.ends_with(".sqlite3")
        || lower.ends_with(".jsonl")
        || lower.ends_with(".parquet")
        || lower.ends_with(".notes")
    {
        return RiskTier::Orange;
    }
    if lower.contains("/node_modules/")
        || lower.contains("/.venv/")
        || lower.contains("/venv/")
        || lower.contains("/target/")
        || lower.contains("/__pycache__/")
    {
        return RiskTier::Yellow;
    }
    if lower.contains("/.cache/")
        || lower.contains("/dist/")
        || lower.contains("/build/")
        || lower.contains("/tmp/")
        || lower.contains("/temp/")
        || lower.contains("/logs/")
        || lower.ends_with(".log")
    {
        return RiskTier::Green;
    }
    if recursive_dir || item_kind == "directory" {
        RiskTier::Yellow
    } else {
        RiskTier::Orange
    }
}

fn confidence_for_candidate(candidate: &AccountingCandidate, frees_space: bool) -> String {
    if candidate.partial {
        "Low".to_string()
    } else if !frees_space {
        "Medium".to_string()
    } else {
        "High".to_string()
    }
}

fn sensitive_files(
    candidates: &[AccountingCandidate],
    cancel: Option<&AtomicBool>,
) -> PlanResult<Vec<SensitiveFileRef>> {
    let mut files = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if index % 4096 == 0 {
            check_cancelled(cancel)?;
        }
        if candidate.is_sensitive {
            files.push(SensitiveFileRef {
                node_id: Some(candidate.node_id),
                path: candidate.path.clone(),
                signature: "Private file name or protected location".to_string(),
            });
        }
    }
    Ok(files)
}

fn protected_hits(
    candidates: &[AccountingCandidate],
    cancel: Option<&AtomicBool>,
) -> PlanResult<Vec<ProtectedHit>> {
    let mut hits = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if index % 4096 == 0 {
            check_cancelled(cancel)?;
        }
        if let Some(level) = candidate.protected_level.as_ref() {
            hits.push(ProtectedHit {
                node_id: Some(candidate.node_id),
                path: candidate.path.clone(),
                level: level.clone(),
            });
        }
    }
    Ok(hits)
}

/// Returns the dependents that would be left dangling, plus a `truncated` flag set when either
/// query hit its per-query row cap (so more dependents than listed may exist).
fn dangling_after(
    conn: &Connection,
    project_id: i64,
    target_nav_ids: &std::collections::HashSet<i64>,
    target_node_ids: &std::collections::HashSet<i64>,
    cancel: Option<&AtomicBool>,
) -> PlanResult<(Vec<DanglingAfter>, bool)> {
    check_cancelled(cancel)?;
    if target_nav_ids.is_empty() || target_node_ids.is_empty() {
        return Ok((Vec::new(), false));
    }
    // The name of the project being removed — used to label local broken references.
    let target_project_name: Option<String> = conn
        .query_row(
            "SELECT name FROM node WHERE id = ?1",
            params![project_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten();
    // Query 1: local relationship issues inside the target.
    // Drive from `relationship_issue` (typically tiny even in multi-million-file projects)
    // or probe `idx_relationship_issue_source_nav` directly for small targets; never scan
    // all `nav_item` rows or spill an unbounded SQL `ORDER BY` temp B-tree into RAM.
    let mut local_candidates = Vec::<(String, String, i64, i64, String, String)>::new();
    let local_sql_tail = "AND EXISTS (
             SELECT 1
             FROM relationship_index_state state
             WHERE state.project_id = ni.project_id
               AND state.schema_version = 2
               AND state.state = 'ready'
               AND state.family = CASE
                 WHEN ri.kind IN (
                   'missing_model_reference', 'ambiguous_model_reference',
                   'workflow_parse_error', 'workflow_unparsed'
                 ) THEN 'workflow'
                 ELSE 'markdown'
               END
           )";
    if target_nav_ids.len() <= 2_000 {
        let mut sorted_nav_ids: Vec<i64> = target_nav_ids.iter().copied().collect();
        sorted_nav_ids.sort_unstable();
        for chunk in sorted_nav_ids.chunks(500) {
            check_cancelled(cancel)?;
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            // CROSS JOIN here too: the issues of these files first, then their rows.
            let sql = format!(
                "SELECT ri.source_nav_id, ni.node_id, COALESCE(ni.path, ''),
                        ri.target, ri.confidence, ri.kind
                 FROM relationship_issue ri
                 CROSS JOIN nav_item ni ON ni.id = ri.source_nav_id
                 WHERE ri.source_nav_id IN ({placeholders})
                   AND ni.project_id = ?
                   {local_sql_tail}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut bind: Vec<rusqlite::types::Value> =
                chunk.iter().copied().map(Into::into).collect();
            bind.push(project_id.into());
            let rows = stmt.query_map(rusqlite::params_from_iter(bind), |row| {
                Ok((
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(5)?,
                ))
            })?;
            for row in rows {
                local_candidates.push(row?);
            }
        }
    } else {
        // Whole-project / large-subtree: drive from `relationship_issue` (CROSS JOIN forces
        // SQLite not to scan millions of `nav_item` rows).
        let sql = format!(
            "SELECT ri.source_nav_id, ni.node_id, COALESCE(ni.path, ''),
                    ri.target, ri.confidence, ri.kind
             FROM relationship_issue ri
             CROSS JOIN nav_item ni ON ni.id = ri.source_nav_id
             WHERE ni.project_id = ?1
               {local_sql_tail}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![project_id], |row| {
            Ok((
                row.get::<_, String>(4)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        for (index, row) in rows.enumerate() {
            if index % 512 == 0 {
                check_cancelled(cancel)?;
            }
            let item = row?;
            if target_nav_ids.contains(&item.2) {
                local_candidates.push(item);
            }
        }
    }
    local_candidates.sort_by(|a, b| (&a.0, &a.1, a.2).cmp(&(&b.0, &b.1, b.2)));
    let raw_local = local_candidates.len().min(200);
    let mut truncated = local_candidates.len() >= 200;
    let mut issues = Vec::new();
    let mut seen_memberships = std::collections::HashSet::new();
    for (confidence, missing_path, source_nav_id, referrer_node_id, path, kind) in
        local_candidates.into_iter().take(200)
    {
        if seen_memberships.insert((source_nav_id, missing_path.clone())) {
            issues.push(DanglingAfter {
                referrer_node_id,
                path,
                missing_path,
                confidence,
                project_id: Some(project_id),
                project_name: target_project_name.clone(),
                dependency_kind: kind,
                cross_project: false,
            });
        }
    }
    let _ = raw_local;

    // Forward dangling impact: removing a file that something outside the target
    // links to leaves that link broken.
    check_cancelled(cancel)?;
    let mut hydrate_edge = conn.prepare(
        "SELECT wf.node_id, wf.path,
                COALESCE(NULLIF(md.path, ''), NULLIF(target.path, ''), ?5, ''),
                CASE WHEN wf.project_id <> ?1 THEN 1 ELSE 0 END,
                wf.project_id, pn.name
         FROM nav_item wf
         JOIN node target ON target.id = ?3
         LEFT JOIN nav_item md
           ON md.id = ?4 AND md.node_id = ?3
         LEFT JOIN node pn ON pn.id = wf.project_id
         WHERE wf.id = ?2
           AND EXISTS (
             SELECT 1
             FROM relationship_index_state state
             WHERE state.project_id = wf.project_id
               AND state.family = CASE WHEN ?6 = 'markdown_links_to'
                                       THEN 'markdown' ELSE 'workflow' END
               AND state.state = 'ready'
               AND (?6 = 'markdown_links_to' OR state.schema_version = 2)
           )",
    )?;
    type RawDanglingEdge = (i64, i64, Option<i64>, String, String, String);
    let mut raw_edges = 0usize;
    let hydrate_batch = |hydrate_edge: &mut rusqlite::Statement<'_>,
                         batch: &[RawDanglingEdge],
                         raw_edges: &mut usize,
                         seen_memberships: &mut std::collections::HashSet<(i64, String)>,
                         issues: &mut Vec<DanglingAfter>|
     -> PlanResult<()> {
        for (
            index,
            (source_nav_id, target_node_id, matched_nav_id, confidence, evidence, edge_kind),
        ) in batch.iter().enumerate()
        {
            if index % 256 == 0 {
                check_cancelled(cancel)?;
            }
            let Some((
                referrer_node_id,
                path,
                missing_path,
                cross_flag,
                ref_project_id,
                ref_project_name,
            )) = hydrate_edge
                .query_row(
                    params![
                        project_id,
                        source_nav_id,
                        target_node_id,
                        matched_nav_id,
                        evidence,
                        edge_kind
                    ],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, Option<i64>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                        ))
                    },
                )
                .optional()?
            else {
                continue;
            };
            *raw_edges += 1;
            let issue = DanglingAfter {
                referrer_node_id,
                path,
                missing_path,
                confidence: confidence.clone(),
                project_id: ref_project_id,
                project_name: ref_project_name,
                dependency_kind: if edge_kind == "markdown_links_to" {
                    "markdown_link".to_string()
                } else {
                    "workflow".to_string()
                },
                cross_project: cross_flag != 0,
            };
            if seen_memberships.insert((*source_nav_id, issue.missing_path.clone())) {
                issues.push(issue);
            }
            if *raw_edges >= 200 {
                break;
            }
        }
        Ok(())
    };

    if target_node_ids.len() <= 2_000 {
        let mut sorted_node_ids: Vec<i64> = target_node_ids.iter().copied().collect();
        sorted_node_ids.sort_unstable();
        let mut chunk_edges = Vec::<RawDanglingEdge>::new();
        for chunk in sorted_node_ids.chunks(500) {
            check_cancelled(cancel)?;
            chunk_edges.clear();
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT e.source_nav_id, e.target_node_id, e.matched_target_nav_id,
                        e.confidence, COALESCE(e.evidence, ''), e.kind
                 FROM edge e
                 WHERE e.target_node_id IN ({placeholders})
                   AND e.kind IN ('workflow_references_model', 'markdown_links_to')
                 ORDER BY e.source_nav_id, e.target_node_id"
            );
            {
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                })?;
                for row in rows {
                    let edge = row?;
                    if !target_nav_ids.contains(&edge.0) {
                        chunk_edges.push(edge);
                    }
                }
            }
            hydrate_batch(
                &mut hydrate_edge,
                &chunk_edges,
                &mut raw_edges,
                &mut seen_memberships,
                &mut issues,
            )?;
            if raw_edges >= 200 {
                break;
            }
        }
    } else {
        // Large target: keyset-paginate `edge` by PK `e.id` in bounded pages with ZERO
        // joins, filter against `target_node_ids`/`target_nav_ids` in Rust first, hydrate
        // each bounded page after releasing the page cursor, and stop once 200 ready edges
        // are confirmed.
        const EDGE_PAGE_SIZE: usize = 1024;
        let mut page_stmt = conn.prepare(
            "SELECT e.id, e.source_nav_id, e.target_node_id, e.matched_target_nav_id,
                    e.confidence, COALESCE(e.evidence, ''), e.kind
             FROM edge e
             WHERE e.id > ?1
               AND e.kind IN ('workflow_references_model', 'markdown_links_to')
             ORDER BY e.id
             LIMIT 1024",
        )?;
        let mut last_edge_id = i64::MIN;
        let mut page_matches = Vec::<RawDanglingEdge>::new();
        loop {
            check_cancelled(cancel)?;
            page_matches.clear();
            let mut fetched = 0usize;
            {
                let rows = page_stmt.query_map(params![last_edge_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                    ))
                })?;
                for row in rows {
                    let (
                        edge_id,
                        source_nav_id,
                        target_node_id,
                        matched_nav_id,
                        confidence,
                        evidence,
                        kind,
                    ) = row?;
                    fetched += 1;
                    last_edge_id = edge_id;
                    if target_node_ids.contains(&target_node_id)
                        && !target_nav_ids.contains(&source_nav_id)
                    {
                        page_matches.push((
                            source_nav_id,
                            target_node_id,
                            matched_nav_id,
                            confidence,
                            evidence,
                            kind,
                        ));
                    }
                }
            }
            hydrate_batch(
                &mut hydrate_edge,
                &page_matches,
                &mut raw_edges,
                &mut seen_memberships,
                &mut issues,
            )?;
            if raw_edges >= 200 || fetched < EDGE_PAGE_SIZE {
                break;
            }
        }
    }
    truncated = truncated || raw_edges >= 200;
    Ok((issues, truncated))
}

fn git_warnings(conn: &Connection, project_id: i64) -> rusqlite::Result<Vec<GitWarning>> {
    let has_git = conn
        .query_row(
            "SELECT 1 FROM git_repo WHERE project_id = ?1 LIMIT 1",
            params![project_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if has_git {
        Ok(vec![GitWarning {
            project_id,
            message: "This project uses Git. Check it for uncommitted changes in your Git tool before you back up or move it.".to_string(),
            confidence: "Medium".to_string(),
        }])
    } else {
        Ok(Vec::new())
    }
}

fn confidence_summary(
    items: &[OperationPlanItem],
    shared_assets: &[SharedAsset],
    dangling_after: &[DanglingAfter],
    cancel: Option<&AtomicBool>,
) -> PlanResult<ConfidenceSummary> {
    let mut summary = ConfidenceSummary::default();
    for (index, confidence) in items
        .iter()
        .map(|item| item.confidence.as_str())
        .chain(shared_assets.iter().map(|item| item.confidence.as_str()))
        .chain(dangling_after.iter().map(|item| item.confidence.as_str()))
        .enumerate()
    {
        if index % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        match confidence {
            "High" => summary.high += 1,
            "Medium" => summary.medium += 1,
            "Low" => summary.low += 1,
            _ => summary.unknown += 1,
        }
    }
    Ok(summary)
}

struct FingerprintEvidence<'a> {
    target: &'a OperationPlanTarget,
    action_label: &'a str,
    accounting: &'a AccountingResult,
    items: &'a [OperationPlanItem],
    dangling_after: &'a [DanglingAfter],
    sensitive_files: &'a [SensitiveFileRef],
    protected_hits: &'a [ProtectedHit],
    git_warnings: &'a [GitWarning],
    dangling_truncated: bool,
}

struct Blake3Writer<'a>(&'a mut blake3::Hasher);

impl std::io::Write for Blake3Writer<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Fields ordered in the exact legacy `serde_json::json!` insertion order used by
/// production builds (which unify `serde_json/preserve_order` via `hangar-api`),
/// serialized directly via `serde_json::to_writer` so the hash is feature-independent
/// and byte-for-byte identical to shipped production builds without allocating a
/// `serde_json::Value` per candidate.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FingerprintCandidate<'a> {
    project_id: i64,
    nav_id: i64,
    node_id: i64,
    path: &'a str,
    display_name: &'a str,
    kind: &'a str,
    apparent_bytes: u64,
    physical_bytes: u64,
    identity: &'a str,
    link_count: Option<u64>,
    sensitive: bool,
    protected_level: Option<&'a str>,
    reparse: bool,
    reparse_kind: Option<&'a str>,
    partial: bool,
    recoverable: bool,
    mutation_owned: bool,
}

fn write_sorted_serialized<T: serde::Serialize>(
    hasher: &mut blake3::Hasher,
    values: &[T],
) -> PlanResult<()> {
    let mut encoded = values
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()?;
    encoded.sort();
    hasher.update(b"[");
    for (index, item) in encoded.iter().enumerate() {
        if index > 0 {
            hasher.update(b",");
        }
        hasher.update(item.as_bytes());
    }
    hasher.update(b"]");
    Ok(())
}

fn target_fingerprint(
    evidence: FingerprintEvidence<'_>,
    cancel: Option<&AtomicBool>,
) -> PlanResult<String> {
    let FingerprintEvidence {
        target,
        action_label,
        accounting,
        items,
        dangling_after,
        sensitive_files,
        protected_hits,
        git_warnings,
        dangling_truncated,
    } = evidence;
    let mut ordered_candidates = accounting.candidates.iter().collect::<Vec<_>>();
    ordered_candidates.sort_by(|left, right| {
        (
            left.project_id,
            left.nav_id,
            left.node_id,
            left.path.as_str(),
        )
            .cmp(&(
                right.project_id,
                right.nav_id,
                right.node_id,
                right.path.as_str(),
            ))
    });

    let mut recoverable_node_ids = accounting
        .recoverable_node_ids
        .iter()
        .copied()
        .collect::<Vec<_>>();
    recoverable_node_ids.sort_unstable();
    let mut mutation_owned_node_ids = accounting
        .mutation_owned_node_ids
        .iter()
        .copied()
        .collect::<Vec<_>>();
    mutation_owned_node_ids.sort_unstable();

    // Stream the exact JSON object (in legacy insertion order, matching production builds
    // with `serde_json/preserve_order`) straight into BLAKE3, independent of Cargo feature
    // unification and without allocating a `Vec<serde_json::Value>` for millions of items.
    let mut hasher = blake3::Hasher::new();
    fn write_field(hasher: &mut blake3::Hasher, first: bool, key: &str) {
        if !first {
            hasher.update(b",");
        }
        hasher.update(b"\"");
        hasher.update(key.as_bytes());
        hasher.update(b"\":");
    }

    hasher.update(b"{");
    write_field(&mut hasher, true, "schema");
    serde_json::to_writer(
        Blake3Writer(&mut hasher),
        "operation-plan-target-fingerprint/2",
    )?;

    write_field(&mut hasher, false, "target");
    serde_json::to_writer(Blake3Writer(&mut hasher), target)?;

    write_field(&mut hasher, false, "actionLabel");
    serde_json::to_writer(Blake3Writer(&mut hasher), action_label)?;

    write_field(&mut hasher, false, "candidates");
    // Collected into large pieces first: hashing each quote and comma by itself takes seconds
    // on a large project. The bytes hashed are the same.
    let mut rows = std::io::BufWriter::with_capacity(64 * 1024, Blake3Writer(&mut hasher));
    rows.write_all(b"[")?;
    for (index, candidate) in ordered_candidates.into_iter().enumerate() {
        if index % 4096 == 0 {
            check_cancelled(cancel)?;
        }
        if index > 0 {
            rows.write_all(b",")?;
        }
        let row = FingerprintCandidate {
            project_id: candidate.project_id,
            nav_id: candidate.nav_id,
            node_id: candidate.node_id,
            path: &candidate.path,
            display_name: &candidate.display_name,
            kind: &candidate.item_kind,
            apparent_bytes: candidate.size_apparent,
            physical_bytes: candidate.physical_bytes,
            identity: &candidate.identity_key,
            link_count: candidate.link_count,
            sensitive: candidate.is_sensitive,
            protected_level: candidate.protected_level.as_deref(),
            reparse: candidate.is_reparse,
            reparse_kind: candidate.reparse_kind.as_deref(),
            partial: candidate.partial,
            recoverable: accounting.recoverable_node_ids.contains(&candidate.node_id),
            mutation_owned: accounting
                .mutation_owned_node_ids
                .contains(&candidate.node_id),
        };
        serde_json::to_writer(&mut rows, &row)?;
    }
    rows.write_all(b"]")?;
    rows.flush()?;
    drop(rows);

    write_field(&mut hasher, false, "recoverableNodeIds");
    serde_json::to_writer(Blake3Writer(&mut hasher), &recoverable_node_ids)?;

    write_field(&mut hasher, false, "mutationOwnedNodeIds");
    serde_json::to_writer(Blake3Writer(&mut hasher), &mutation_owned_node_ids)?;

    write_field(&mut hasher, false, "items");
    write_sorted_serialized(&mut hasher, items)?;

    write_field(&mut hasher, false, "recoverableBytes");
    serde_json::to_writer(
        Blake3Writer(&mut hasher),
        &accounting.summary.recoverable_bytes,
    )?;

    write_field(&mut hasher, false, "partialFootprint");
    serde_json::to_writer(
        Blake3Writer(&mut hasher),
        &accounting.summary.partial_footprint,
    )?;

    write_field(&mut hasher, false, "relationshipEvidenceComplete");
    serde_json::to_writer(
        Blake3Writer(&mut hasher),
        &accounting.relationship_evidence_complete,
    )?;

    write_field(&mut hasher, false, "sharedAssets");
    write_sorted_serialized(&mut hasher, &accounting.shared_assets)?;

    write_field(&mut hasher, false, "danglingAfter");
    write_sorted_serialized(&mut hasher, dangling_after)?;

    write_field(&mut hasher, false, "danglingTruncated");
    serde_json::to_writer(Blake3Writer(&mut hasher), &dangling_truncated)?;

    write_field(&mut hasher, false, "sensitiveFiles");
    write_sorted_serialized(&mut hasher, sensitive_files)?;

    write_field(&mut hasher, false, "protectedHits");
    write_sorted_serialized(&mut hasher, protected_hits)?;

    write_field(&mut hasher, false, "gitWarnings");
    write_sorted_serialized(&mut hasher, git_warnings)?;

    hasher.update(b"}");
    Ok(format!("v2:{}", hasher.finalize().to_hex()))
}

#[cfg(test)]
fn fingerprint_material_hash(material: &serde_json::Value) -> PlanResult<String> {
    let encoded = serde_json::to_vec(material)?;
    Ok(format!("v2:{}", blake3::hash(&encoded).to_hex()))
}

fn risk_counts(items: &[OperationPlanItem]) -> Vec<RiskTierCount> {
    let mut map = HashMap::<String, (RiskTier, u64, u64, bool)>::new();
    for item in items {
        let key = format!("{:?}", item.risk);
        let entry = map.entry(key).or_insert((item.risk.clone(), 0, 0, false));
        entry.1 += 1;
        if let Some(bytes) = item.physical_bytes {
            entry.2 = entry.2.saturating_add(bytes);
            entry.3 = true;
        }
    }
    let order = [
        RiskTier::Green,
        RiskTier::Yellow,
        RiskTier::Orange,
        RiskTier::Red,
        RiskTier::Black,
    ];
    order
        .into_iter()
        .filter_map(|tier| {
            map.remove(&format!("{:?}", tier))
                .map(|(_, count, bytes, has_bytes)| RiskTierCount {
                    tier,
                    count,
                    physical_bytes: has_bytes.then_some(bytes),
                })
        })
        .collect()
}

fn report_caveats(plan: &OperationPlan) -> Vec<String> {
    let mut caveats = vec![
        "Checking changes nothing: no file was touched.".to_string(),
        "Online services are never contacted.".to_string(),
    ];
    if plan.partial_footprint {
        caveats.push(
            "Some folders weren't fully scanned, so some sizes are at least what's shown."
                .to_string(),
        );
    }
    if !plan.relationship_evidence_complete {
        caveats.push(
            "The link check is still running: empty lists of files that would break or shared files don't prove there are none. The space you could free isn't known until it finishes."
                .to_string(),
        );
    }
    if plan.plan_stale {
        caveats.push("Files changed since this cleanup check. Press Check again.".to_string());
    }
    if !plan.shared_assets.is_empty() {
        caveats
            .push("Some files are shared with other projects or tools. Check them yourself before you back up or move anything.".to_string());
    }
    caveats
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
            CREATE TABLE relationship_issue (
              id INTEGER PRIMARY KEY,
              source_nav_id INTEGER NOT NULL,
              kind TEXT NOT NULL,
              confidence TEXT NOT NULL,
              target TEXT NOT NULL,
              evidence TEXT,
              UNIQUE(source_nav_id, kind, target)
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
            CREATE TRIGGER test_project_relationship_state
            AFTER INSERT ON node
            WHEN NEW.kind = 'project'
            BEGIN
              INSERT INTO relationship_index_state(project_id, family, schema_version, state)
              VALUES(NEW.id, 'markdown', 2, 'ready');
              INSERT INTO relationship_index_state(project_id, family, schema_version, state)
              VALUES(NEW.id, 'workflow', 2, 'ready');
            END;
            CREATE TABLE git_repo (
              project_id INTEGER PRIMARY KEY,
              current_branch TEXT,
              head_ref TEXT,
              origin_url TEXT,
              metadata_error TEXT,
              indexed_at TEXT NOT NULL
            );
            -- A plan finishes the one-time HTML-links pass first; here it is done.
            CREATE TABLE setting (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL
            );
            INSERT INTO setting(key, value)
            VALUES('maintenance.markdown_html_links.v1', 'complete');
            ",
        )
        .unwrap();
        conn
    }

    #[test]
    fn plan_is_read_only_preview() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://one', 'one', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'README.md', 'README.md', 'vol', 'readme', 1, 100, 100, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(100, 1, 10, 'README.md', 'README.md', 'file')",
            [],
        )
        .unwrap();

        let plan = build_operation_plan(&conn, 1, "Future cleanup review").unwrap();
        assert!(plan.read_only_preview);
        assert!(plan.external_services_unaffected);
        assert!(plan.relationship_evidence_complete);
        assert_eq!(plan.schema, "operation_plan/1");
        assert_eq!(plan.recoverable_bytes.total, 100);

        let report = build_risk_report(&plan);
        assert!(report.read_only_preview);
        assert!(report.relationship_evidence_complete);
        assert!(report
            .caveats
            .iter()
            .any(|caveat| caveat.contains("Checking changes nothing")));
    }

    #[test]
    fn pending_relationship_evidence_is_explicit_and_fail_closed() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(1, 'project', 'fixture://pending', 'pending', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count,
                              size_apparent, size_allocated, present)
             VALUES(10, 'file', 'README.md', 'README.md', 'vol', 'pending', 1,
                    100, 100, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(100, 1, 10, 'README.md', 'README.md', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE relationship_index_state SET state = 'pending' WHERE project_id = 1",
            [],
        )
        .unwrap();

        let plan = build_operation_plan(&conn, 1, "Future cleanup review").unwrap();
        assert!(!plan.relationship_evidence_complete);
        assert!(plan.partial_footprint);
        assert_eq!(plan.recoverable_bytes.total, 0);
        assert!(plan.dangling_after.is_empty());

        let report = build_risk_report(&plan);
        assert!(!report.relationship_evidence_complete);
        assert!(report
            .caveats
            .iter()
            .any(|caveat| caveat.contains("don't prove there are none")));
    }

    #[test]
    fn removing_a_model_reports_dependent_workflows_as_dangling() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://p', 'p', 1)",
            [],
        )
        .unwrap();
        // The model file being removed.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'models/sd.safetensors', 'sd.safetensors', 'vol', 'model', 1, 4096, 4096, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(110, 1, 10, 'models/sd.safetensors', 'sd.safetensors', 'file')",
            [],
        )
        .unwrap();
        // A workflow that currently resolves to that model.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(20, 'file', 'workflows/wf.json', 'wf.json', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(120, 1, 20, 'workflows/wf.json', 'wf.json', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(id, source_nav_id, target_node_id, matched_target_nav_id, kind, confidence, evidence)
             VALUES(1, 120, 10, 110, 'workflow_references_model', 'High', 'sd.safetensors')",
            [],
        )
        .unwrap();

        let plan = build_operation_plan(&conn, 10, "Future cleanup review").unwrap();
        assert!(
            plan.dangling_after
                .iter()
                .any(|d| d.referrer_node_id == 20 && d.missing_path == "models/sd.safetensors"),
            "removing the model must report the dependent workflow as dangling: {:?}",
            plan.dangling_after
        );
        // And the workflow must surface in the Risk Report.
        let report = build_risk_report(&plan);
        assert!(report
            .dangling_after
            .iter()
            .any(|d| d.referrer_node_id == 20));
    }

    #[test]
    fn dangling_after_handles_target_sets_larger_than_the_sql_variable_limit() {
        // Regression: the forward-dangling query used to bind the target node-id set TWICE as
        // inline placeholders for both physical targets and source memberships. A project has
        // thousands of node ids, so 2×N blew past SQLite's max variable count and "Calculate
        // preview" crashed with "too many SQL variables" on large projects. The set is now staged
        // in a TEMP table, so any size works.
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://p', 'p', 1)",
            [],
        )
        .unwrap();
        // The model being removed, plus a workflow (NOT removed) that resolves to it.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'models/sd.safetensors', 'sd.safetensors', 'vol', 'model', 1, 4096, 4096, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(110, 1, 10, 'models/sd.safetensors', 'sd.safetensors', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(20, 'file', 'workflows/wf.json', 'wf.json', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(120, 1, 20, 'workflows/wf.json', 'wf.json', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(id, source_nav_id, target_node_id, matched_target_nav_id, kind, confidence, evidence)
             VALUES(1, 120, 10, 110, 'workflow_references_model', 'High', 'sd.safetensors')",
            [],
        )
        .unwrap();

        // A target set far larger than SQLite's hard variable cap (32766): the old 2×N binding
        // would exceed it; the temp-table form must not. Includes the model (10) but never the
        // workflow (20), so the un-removed workflow is reported as newly dangling.
        let mut target: std::collections::HashSet<i64> = (1_000..21_000).collect();
        target.insert(10);
        assert!(!target.contains(&20));

        let target_nav = std::collections::HashSet::from([110]);
        let (dangling, _truncated) = dangling_after(&conn, 1, &target_nav, &target, None)
            .expect("dangling_after must handle target sets larger than the SQL variable limit");
        assert!(
            dangling
                .iter()
                .any(|d| d.referrer_node_id == 20 && d.missing_path == "models/sd.safetensors"),
            "the un-removed workflow must be reported as dangling: {dangling:?}"
        );
        // The workflow lives in the same project (1) as the model, so it is NOT cross-project.
        assert!(dangling
            .iter()
            .find(|d| d.referrer_node_id == 20)
            .is_some_and(|d| !d.cross_project));
    }

    #[test]
    fn cross_project_dangling_is_flagged_with_project_and_kind() {
        // A model in project A is referenced by a workflow in a DIFFERENT project B. Removing the
        // model must report B's workflow as dangling AND mark it cross-project (the higher-risk
        // "breaks something the user isn't looking at" case) with B's id/name + the dependency kind.
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://a', 'Project A', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(2, 'project', 'fixture://b', 'Project B', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'a/models/sd.safetensors', 'sd.safetensors', 'vol', 'model', 1, 4096, 4096, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(110, 1, 10, 'a/models/sd.safetensors', 'sd.safetensors', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(20, 'file', 'b/workflows/wf.json', 'wf.json', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(120, 2, 20, 'b/workflows/wf.json', 'wf.json', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(id, source_nav_id, target_node_id, matched_target_nav_id, kind, confidence, evidence)
             VALUES(1, 120, 10, 110, 'workflow_references_model', 'High', 'sd.safetensors')",
            [],
        )
        .unwrap();

        let mut target = std::collections::HashSet::new();
        target.insert(10);
        let target_nav = std::collections::HashSet::from([110]);
        let (dangling, truncated) = dangling_after(&conn, 1, &target_nav, &target, None)
            .expect("dangling_after must succeed");
        assert!(!truncated);
        let hit = dangling
            .iter()
            .find(|d| d.referrer_node_id == 20)
            .expect("the cross-project workflow must be reported as dangling");
        assert!(
            hit.cross_project,
            "a workflow in another project must be flagged cross-project: {hit:?}"
        );
        assert_eq!(hit.project_id, Some(2));
        assert_eq!(hit.project_name.as_deref(), Some("Project B"));
        assert_eq!(hit.dependency_kind, "workflow");
    }

    #[test]
    fn shared_workflow_uses_only_the_exact_indexed_source_membership() {
        // The same physical workflow is registered in A and B, but this edge was
        // indexed from B's exact membership. It must produce one B-attributed
        // impact, not one synthetic row for every membership of the source node.
        let conn = test_conn();
        for (id, name, uri) in [
            (1, "Project A", "fixture://a"),
            (2, "Project B", "fixture://b"),
        ] {
            conn.execute(
                "INSERT INTO node(id, kind, path, name, present) VALUES(?1, 'project', ?2, ?3, 1)",
                rusqlite::params![id, uri, name],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'a/models/sd.safetensors', 'sd.safetensors', 'vol', 'model', 1, 4096, 4096, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(110, 1, 10, 'a/models/sd.safetensors', 'sd.safetensors', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(20, 'file', 'shared/wf.json', 'wf.json', 1)",
            [],
        )
        .unwrap();
        // The SAME physical workflow node is registered under A and B.
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(120, 1, 20, 'shared/wf.json', 'wf.json', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(121, 2, 20, 'shared/wf.json', 'wf.json', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(id, source_nav_id, target_node_id, matched_target_nav_id, kind, confidence, evidence)
             VALUES(1, 121, 10, 110, 'workflow_references_model', 'High', 'sd.safetensors')",
            [],
        )
        .unwrap();

        let mut target = std::collections::HashSet::new();
        target.insert(10);
        let target_nav = std::collections::HashSet::from([110]);
        let (dangling, _truncated) = dangling_after(&conn, 1, &target_nav, &target, None)
            .expect("dangling_after must succeed");
        let hits: Vec<_> = dangling
            .iter()
            .filter(|d| d.referrer_node_id == 20)
            .collect();
        assert_eq!(
            hits.len(),
            1,
            "one indexed membership must produce one entry: {dangling:?}"
        );
        assert!(
            hits[0].cross_project,
            "the exact B membership must be flagged cross-project: {:?}",
            hits[0]
        );
        assert_eq!(hits[0].project_id, Some(2));
        assert_eq!(hits[0].project_name.as_deref(), Some("Project B"));
    }

    #[test]
    fn relationship_issue_does_not_leak_across_shared_source_memberships() {
        let conn = test_conn();
        for (id, name, uri) in [
            (1, "Project A", "fixture://a"),
            (2, "Project B", "fixture://b"),
        ] {
            conn.execute(
                "INSERT INTO node(id, kind, path, name, present) VALUES(?1, 'project', ?2, ?3, 1)",
                rusqlite::params![id, uri, name],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(20, 'file', 'shared/README.md', 'README.md', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(120, 1, 20, 'shared/README.md', 'README.md', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(121, 2, 20, 'shared/README.md', 'README.md', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO relationship_issue(source_nav_id, kind, confidence, target)
             VALUES(121, 'unresolved_markdown_link', 'High', 'missing.md')",
            [],
        )
        .unwrap();

        let target_nodes = std::collections::HashSet::from([20]);
        let a_nav = std::collections::HashSet::from([120]);
        let (a_issues, _) = dangling_after(&conn, 1, &a_nav, &target_nodes, None).unwrap();
        assert!(a_issues.is_empty(), "B's issue must not be attributed to A");

        let b_nav = std::collections::HashSet::from([121]);
        let (b_issues, _) = dangling_after(&conn, 2, &b_nav, &target_nodes, None).unwrap();
        assert_eq!(b_issues.len(), 1);
        assert_eq!(b_issues[0].project_id, Some(2));
        assert_eq!(b_issues[0].path, "shared/README.md");
    }

    #[test]
    fn plan_recognizes_dependency_extent_and_prepares_backup_delete() {
        // End-to-end: a project targeted for "Back up, then delete" whose model is
        // depended on by an EXTERNAL workflow and that holds a secret. The single
        // preview must (a) recognise the dependency extent, (b) prepare the backup+
        // delete action over recoverable bytes, and (c) surface the Protected-Zone
        // secret — all without executing anything.
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://proj', 'proj', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(2, 'project', 'fixture://other', 'other', 1)",
            [],
        )
        .unwrap();
        // Recoverable model owned by the target project.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'proj/models/sdxl.safetensors', 'sdxl.safetensors', 'vol', 'model', 1, 8192, 8192, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(110, 1, 10, 'proj/models/sdxl.safetensors', 'sdxl.safetensors', 'file')",
            [],
        )
        .unwrap();
        // A plain recoverable build artifact.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(40, 'file', 'proj/build/output.bin', 'output.bin', 'vol', 'out', 1, 4096, 4096, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(140, 1, 40, 'proj/build/output.bin', 'output.bin', 'file')",
            [],
        )
        .unwrap();
        // A secret in the target — must be caught before any delete.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(30, 'file', 'proj/.env', '.env', 'vol', 'env', 1, 200, 200, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind, is_sensitive)
             VALUES(130, 1, 30, 'proj/.env', '.env', 'file', 1)",
            [],
        )
        .unwrap();
        // An EXTERNAL workflow (a different project) that depends on the model.
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(20, 'file', 'other/wf.json', 'wf.json', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(220, 2, 20, 'other/wf.json', 'wf.json', 'file')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edge(id, source_nav_id, target_node_id, matched_target_nav_id, kind, confidence, evidence)
             VALUES(1, 220, 10, 110, 'workflow_references_model', 'High', 'sdxl.safetensors')",
            [],
        )
        .unwrap();

        let plan = build_operation_plan(&conn, 1, "Back up, then delete").unwrap();

        // (Gate 1) Nothing runs.
        assert!(plan.read_only_preview);
        assert!(plan.external_services_unaffected);
        // The backup+delete action is prepared over recoverable bytes.
        assert_eq!(plan.action_label, "Back up, then delete");
        assert!(!plan.items.is_empty());
        assert!(plan
            .items
            .iter()
            .all(|item| item.action_label == "Back up, then delete"));
        assert!(
            plan.recoverable_bytes.total >= 4096,
            "recoverable bytes: {:?}",
            plan.recoverable_bytes
        );
        // The extent of dependencies is recognised: the external workflow would dangle.
        assert!(
            plan.dangling_after
                .iter()
                .any(|dangling| dangling.referrer_node_id == 20),
            "must recognise the dependent external workflow: {:?}",
            plan.dangling_after
        );
        // The Protected Zone catches the secret before any delete.
        assert!(
            plan.sensitive_files
                .iter()
                .any(|file| file.path.contains(".env")),
            "must flag the sensitive .env: {:?}",
            plan.sensitive_files
        );

        // The Risk Report projects the same safety signals.
        let report = build_risk_report(&plan);
        assert!(report.read_only_preview);
        assert!(report
            .dangling_after
            .iter()
            .any(|dangling| dangling.referrer_node_id == 20));
        assert!(report
            .sensitive_files
            .iter()
            .any(|file| file.path.contains(".env")));
        assert!(!report.recommended_action.is_empty());
        assert!(
            report
                .risk_counts
                .iter()
                .map(|count| count.count)
                .sum::<u64>()
                >= 1
        );
    }

    #[test]
    fn risk_classifier_assigns_expected_tiers() {
        // Strong/protected/sensitive always Black.
        assert_eq!(
            classify_path("project/.ssh/id_rsa", "file", false, None, false, false),
            RiskTier::Black
        );
        assert_eq!(
            classify_path("app/.env", "file", true, None, false, false),
            RiskTier::Black
        );
        assert_eq!(
            classify_path(
                "app/secret.json",
                "file",
                false,
                Some("no_preview"),
                false,
                false
            ),
            RiskTier::Black
        );
        // Shared or model-like assets are Red.
        assert_eq!(
            classify_path("models/sd.safetensors", "file", false, None, false, false),
            RiskTier::Red
        );
        assert_eq!(
            classify_path("notes/idea.md", "file", false, None, true, false),
            RiskTier::Red
        );
        // Project-specific data is Orange, rebuildable is Yellow, transient is Green.
        assert_eq!(
            classify_path("prompts/system.md", "file", false, None, false, false),
            RiskTier::Orange
        );
        assert_eq!(
            classify_path(
                "app/node_modules/x/index.js",
                "file",
                false,
                None,
                false,
                false
            ),
            RiskTier::Yellow
        );
        assert_eq!(
            classify_path("app/.cache/blob", "file", false, None, false, false),
            RiskTier::Green
        );
        // Fallbacks: unknown file -> Orange, unknown directory -> Yellow.
        assert_eq!(
            classify_path("app/readme.txt", "file", false, None, false, false),
            RiskTier::Orange
        );
        assert_eq!(
            classify_path("app/subdir", "directory", false, None, false, false),
            RiskTier::Yellow
        );
    }

    #[test]
    fn project_target_uses_one_compact_recursive_dir_item() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://p', 'p', 1)",
            [],
        )
        .unwrap();
        for (nav, node, path, inode) in [
            (100, 10, "a.bin", "a"),
            (101, 11, "b.bin", "b"),
            (102, 12, "c.bin", "c"),
        ] {
            conn.execute(
                "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
                 VALUES(?1, 'file', ?2, ?2, 'vol', ?3, 1, 100, 100, 1)",
                params![node, path, inode],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
                 VALUES(?1, 1, ?2, ?3, ?3, 'file')",
                params![nav, node, path],
            )
            .unwrap();
        }

        let plan = build_operation_plan(&conn, 1, "Future backup, move, or delete review").unwrap();
        // A whole project never enumerates per-file: one compact recursive_dir item.
        assert_eq!(plan.items.len(), 1);
        assert!(plan.items[0].recursive_dir);
        assert_eq!(plan.items[0].child_count, 3);
        assert_eq!(plan.recoverable_bytes.total, 300);
    }

    #[test]
    fn fingerprint_is_stable_and_binds_equal_size_relationship_evidence() {
        let original = serde_json::json!({
            "target": 1,
            "candidate": { "path": "README.md", "bytes": 5 },
            "sharedBy": [2]
        });
        let changed_relationship = serde_json::json!({
            "target": 1,
            "candidate": { "path": "README.md", "bytes": 5 },
            "sharedBy": [3]
        });
        assert_eq!(
            fingerprint_material_hash(&original).unwrap(),
            fingerprint_material_hash(&original).unwrap()
        );
        assert_ne!(
            fingerprint_material_hash(&original).unwrap(),
            fingerprint_material_hash(&changed_relationship).unwrap()
        );
    }

    #[test]
    fn directory_target_is_resolved_to_its_absolute_membership_path() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(1, 'project', 'fixture://project', 'project', 1),
                   (10, 'directory', 'docs', 'docs', 1),
                   (11, 'file', 'fixture://project/docs/guide.md', 'guide.md', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, parent_nav_id, path, display_name, item_kind)
             VALUES(100, 1, 10, NULL, 'docs', 'docs', 'directory'),
                   (101, 1, 11, 100, 'docs/guide.md', 'guide.md', 'file')",
            [],
        )
        .unwrap();

        let plan = build_operation_plan(&conn, 10, "Review directory").unwrap();
        assert_eq!(plan.target.project_id, 1);
        assert_eq!(plan.target.path, "fixture://project/docs");
        assert_eq!(plan.items[0].path, "fixture://project/docs");
    }

    #[test]
    fn directory_target_rejects_parent_traversal_membership() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(1, 'project', 'fixture://project', 'project', 1),
                   (10, 'directory', '../outside', 'outside', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(100, 1, 10, '../outside', 'outside', 'directory')",
            [],
        )
        .unwrap();

        let error = build_operation_plan(&conn, 10, "Unsafe directory").unwrap_err();
        assert!(matches!(error, PlanError::UnsafeTarget(_)));
    }

    #[cfg(windows)]
    #[test]
    fn absolute_node_path_rejects_a_case_distinct_ntfs_membership_sibling() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("case-sensitive-project");
        std::fs::create_dir(&project).unwrap();
        let enabled = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&project)
            .arg("enable")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper = project.join("README.md");
        let lower = project.join("readme.md");
        std::fs::write(&upper, b"upper authority").unwrap();
        std::fs::write(&lower, b"lower sibling").unwrap();

        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', ?1, 'project', 1)",
            [project.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(10, 'file', ?1, 'README.md', 1)",
            [upper.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(100, 1, 10, 'readme.md', 'readme.md', 'file')",
            [],
        )
        .unwrap();

        let error = load_target(&conn, 10, 1).unwrap_err();
        assert!(matches!(error, PlanError::UnsafeTarget(_)));
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_ntfs_case_alias_keeps_the_same_plan_target() {
        let temp = tempfile::tempdir().unwrap();
        let actual = temp.path().join("README.md");
        std::fs::write(&actual, b"one object").unwrap();
        let alias = temp.path().join("readme.md");
        assert!(alias.exists());
        assert!(target_paths_agree(
            &alias.to_string_lossy(),
            &actual.to_string_lossy()
        ));
    }

    #[test]
    fn operation_plan_honors_cancel_token() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://one', 'one', 1)",
            [],
        )
        .unwrap();
        let cancel = AtomicBool::new(true);

        let result = build_operation_plan_with_cancel(&conn, 1, "Future cleanup review", &cancel);

        assert!(matches!(result, Err(PlanError::Cancelled)));
    }

    #[test]
    fn streaming_target_fingerprint_matches_legacy_serde_json_value_hash_byte_for_byte() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(1, 'project', 'fixture://parity', 'parity', 1),
                   (2, 'file', 'fixture://parity/a.md', 'a.md', 1),
                   (3, 'file', 'fixture://parity/b.bin', 'b.bin', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE node SET size_apparent = 123, size_allocated = 4096, volume_id = 'vol-1', inode_key = 'ino-2', link_count = 1 WHERE id = 2",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE node SET size_apparent = 456, size_allocated = 4096, volume_id = 'vol-1', inode_key = 'ino-3', link_count = 1 WHERE id = 3",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind, is_sensitive, protected_level)
             VALUES(10, 1, 2, 'a.md', 'a.md', 'file', 0, NULL),
                   (11, 1, 3, 'b.bin', 'b.bin', 'file', 1, 'user')",
            [],
        )
        .unwrap();
        // Enough files for the list to be hashed in several pieces.
        conn.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 100 UNION ALL SELECT i + 1 FROM n WHERE i < 1500)
             INSERT INTO node(id, kind, path, name, size_apparent, present)
             SELECT i, 'file', 'more/' || i || '.md', i || '.md', i, 1 FROM n;
             INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             SELECT id, 1, id, path, name, 'file' FROM node WHERE id >= 100;",
        )
        .unwrap();

        let accounting = recoverable_for_target(&conn, 1).unwrap();
        let target = load_target(&conn, 1, accounting.target_project_id).unwrap();
        let action_label = "Review & clean";
        let items = build_items(
            &target,
            action_label,
            &accounting.candidates,
            &accounting.recoverable_node_ids,
            &accounting.summary.recoverable_bytes,
            accounting.summary.partial_footprint,
            None,
        )
        .unwrap();
        let sens = sensitive_files(&accounting.candidates, None).unwrap();
        let prot = protected_hits(&accounting.candidates, None).unwrap();
        let (dang, dang_trunc) = dangling_after(
            &conn,
            accounting.target_project_id,
            &accounting.target_nav_ids,
            &accounting.target_node_ids,
            None,
        )
        .unwrap();
        let git = git_warnings(&conn, accounting.target_project_id).unwrap();

        let streamed = target_fingerprint(
            FingerprintEvidence {
                target: &target,
                action_label,
                accounting: &accounting,
                items: &items,
                dangling_after: &dang,
                sensitive_files: &sens,
                protected_hits: &prot,
                git_warnings: &git,
                dangling_truncated: dang_trunc,
            },
            None,
        )
        .unwrap();

        let mut ordered = accounting.candidates.iter().collect::<Vec<_>>();
        ordered.sort_by(|l, r| {
            (l.project_id, l.nav_id, l.node_id, l.path.as_str()).cmp(&(
                r.project_id,
                r.nav_id,
                r.node_id,
                r.path.as_str(),
            ))
        });
        let legacy_candidates: Vec<FingerprintCandidate<'_>> = ordered
            .into_iter()
            .map(|c| FingerprintCandidate {
                project_id: c.project_id,
                nav_id: c.nav_id,
                node_id: c.node_id,
                path: &c.path,
                display_name: &c.display_name,
                kind: &c.item_kind,
                apparent_bytes: c.size_apparent,
                physical_bytes: c.physical_bytes,
                identity: &c.identity_key,
                link_count: c.link_count,
                sensitive: c.is_sensitive,
                protected_level: c.protected_level.as_deref(),
                reparse: c.is_reparse,
                reparse_kind: c.reparse_kind.as_deref(),
                partial: c.partial,
                recoverable: accounting.recoverable_node_ids.contains(&c.node_id),
                mutation_owned: accounting.mutation_owned_node_ids.contains(&c.node_id),
            })
            .collect();
        let mut rec_ids: Vec<i64> = accounting.recoverable_node_ids.iter().copied().collect();
        rec_ids.sort_unstable();
        let mut own_ids: Vec<i64> = accounting.mutation_owned_node_ids.iter().copied().collect();
        own_ids.sort_unstable();
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct LegacyMaterial<'a> {
            schema: &'a str,
            target: &'a OperationPlanTarget,
            action_label: &'a str,
            candidates: Vec<FingerprintCandidate<'a>>,
            recoverable_node_ids: Vec<i64>,
            mutation_owned_node_ids: Vec<i64>,
            items: Vec<&'a OperationPlanItem>,
            recoverable_bytes: &'a RecoverableBytes,
            partial_footprint: bool,
            relationship_evidence_complete: bool,
            shared_assets: Vec<&'a SharedAsset>,
            dangling_after: Vec<&'a DanglingAfter>,
            dangling_truncated: bool,
            sensitive_files: Vec<&'a SensitiveFileRef>,
            protected_hits: Vec<&'a ProtectedHit>,
            git_warnings: Vec<&'a GitWarning>,
        }
        fn sorted_refs<T: serde::Serialize>(slice: &[T]) -> Vec<&T> {
            let mut pairs: Vec<(String, &T)> = slice
                .iter()
                .map(|x| (serde_json::to_string(x).unwrap(), x))
                .collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            pairs.into_iter().map(|(_, x)| x).collect()
        }
        let legacy = LegacyMaterial {
            schema: "operation-plan-target-fingerprint/2",
            target: &target,
            action_label,
            candidates: legacy_candidates,
            recoverable_node_ids: rec_ids,
            mutation_owned_node_ids: own_ids,
            items: sorted_refs(&items),
            recoverable_bytes: &accounting.summary.recoverable_bytes,
            partial_footprint: accounting.summary.partial_footprint,
            relationship_evidence_complete: accounting.relationship_evidence_complete,
            shared_assets: sorted_refs(&accounting.shared_assets),
            dangling_after: sorted_refs(&dang),
            dangling_truncated: dang_trunc,
            sensitive_files: sorted_refs(&sens),
            protected_hits: sorted_refs(&prot),
            git_warnings: sorted_refs(&git),
        };
        let expected_bytes = serde_json::to_vec(&legacy).unwrap();
        assert!(expected_bytes.len() > 200_000, "{}", expected_bytes.len());
        let expected_hash = format!("v2:{}", blake3::hash(&expected_bytes).to_hex());
        // Feature-independent across `-p hangar-plan` (preserve_order off) and `--workspace` (preserve_order on).
        assert_eq!(streamed, expected_hash);
    }

    #[test]
    fn a_plan_and_its_files_come_from_one_reading() {
        let conn = test_conn();
        conn.execute_batch(
            "INSERT INTO node(id, kind, path, name, present)
             VALUES(1, 'project', 'fixture://one-reading', 'one-reading', 1),
                   (2, 'file', 'fixture://one-reading/a.md', 'a.md', 1),
                   (3, 'file', 'fixture://one-reading/b.bin', 'b.bin', 1);
             INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind, is_sensitive)
             VALUES(10, 1, 2, 'a.md', 'a.md', 'file', 0),
                   (11, 1, 3, 'b.bin', 'b.bin', 'file', 1);",
        )
        .unwrap();
        let alone = build_operation_plan(&conn, 1, "Review & clean").unwrap();
        let (plan, files) =
            build_operation_plan_and_accounting(&conn, 1, "Review & clean").unwrap();
        assert_eq!(plan.target_fingerprint, alone.target_fingerprint);
        assert_eq!(plan.recoverable_bytes, files.summary.recoverable_bytes);
        assert_eq!(plan.shared_assets, files.shared_assets);
        assert_eq!(
            files.recoverable_node_ids,
            std::collections::HashSet::from([2]),
            "the private file isn't space to free"
        );
        assert_eq!(
            files
                .candidates
                .iter()
                .map(|file| file.nav_id)
                .collect::<Vec<_>>(),
            vec![10, 11]
        );
    }

    #[test]
    fn build_items_recursive_dir_propagates_candidate_risk_flags() {
        let target = OperationPlanTarget {
            node_id: 1,
            project_id: 1,
            kind: "directory".to_string(),
            path: "docs".to_string(),
            display_name: "docs".to_string(),
        };
        let bytes = RecoverableBytes {
            owned: 100,
            orphaned_on_removal: 0,
            total: 100,
            partial: false,
        };
        let mk_candidate =
            |node_id: i64, is_sensitive: bool, protected_level: Option<&str>| AccountingCandidate {
                nav_id: node_id + 100,
                node_id,
                project_id: 1,
                path: format!("docs/file_{node_id}.txt"),
                display_name: format!("file_{node_id}.txt"),
                item_kind: "file".to_string(),
                size_apparent: 100,
                physical_bytes: 100,
                identity_key: format!("node:{node_id}"),
                link_count: Some(1),
                is_sensitive,
                protected_level: protected_level.map(str::to_string),
                is_reparse: false,
                reparse_kind: None,
                partial: false,
            };

        // Sensitive candidate elevates recursive_dir risk to Black.
        let sensitive = vec![mk_candidate(10, true, None)];
        let rec = std::collections::HashSet::from([10]);
        let items = build_items(&target, "delete", &sensitive, &rec, &bytes, false, None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].risk, RiskTier::Black);

        // Protected candidate elevates recursive_dir risk to Black.
        let protected = vec![mk_candidate(11, false, Some("system"))];
        let rec = std::collections::HashSet::from([11]);
        let items = build_items(&target, "delete", &protected, &rec, &bytes, false, None).unwrap();
        assert_eq!(items[0].risk, RiskTier::Black);

        // Non-recoverable (shared/external) candidate elevates recursive_dir risk to Red.
        let shared = vec![mk_candidate(12, false, None)];
        let empty_rec = std::collections::HashSet::new();
        let items =
            build_items(&target, "delete", &shared, &empty_rec, &bytes, false, None).unwrap();
        assert_eq!(items[0].risk, RiskTier::Red);

        // Plain recoverable candidate stays Yellow for a normal directory.
        let plain = vec![mk_candidate(13, false, None)];
        let rec = std::collections::HashSet::from([13]);
        let items = build_items(&target, "delete", &plain, &rec, &bytes, false, None).unwrap();
        assert_eq!(items[0].risk, RiskTier::Yellow);
    }

    #[test]
    fn dangling_after_large_target_paginates_and_stops_at_200_ready_edges() {
        let conn = test_conn();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(1, 'project', 'fixture://a', 'A', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, present) VALUES(2, 'project', 'fixture://b', 'B', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count, size_apparent, size_allocated, present)
             VALUES(10, 'file', 'models/shared.safetensors', 'shared.safetensors', 'vol', 'm10', 1, 4096, 4096, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
             VALUES(110, 1, 10, 'models/shared.safetensors', 'shared.safetensors', 'file')",
            [],
        )
        .unwrap();
        for i in 0..250_i64 {
            let wf_node = 10_000 + i;
            let wf_nav = 20_000 + i;
            conn.execute(
                "INSERT INTO node(id, kind, path, name, present) VALUES(?1, 'file', ?2, ?3, 1)",
                params![wf_node, format!("wf/w_{i}.json"), format!("w_{i}.json")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO nav_item(id, project_id, node_id, path, display_name, item_kind)
                 VALUES(?1, 2, ?2, ?3, ?4, 'file')",
                params![
                    wf_nav,
                    wf_node,
                    format!("wf/w_{i}.json"),
                    format!("w_{i}.json")
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO edge(id, source_nav_id, target_node_id, matched_target_nav_id, kind, confidence, evidence)
                 VALUES(?1, ?2, 10, 110, 'workflow_references_model', 'High', 'shared.safetensors')",
                params![i + 1, wf_nav],
            )
            .unwrap();
        }
        // Trigger the large-target (> 2000 nodes) keyset-paginated path.
        let mut target: std::collections::HashSet<i64> = (100_000..102_500).collect();
        target.insert(10);
        let target_nav = std::collections::HashSet::from([110]);
        let (dangling, truncated) = dangling_after(&conn, 1, &target_nav, &target, None).unwrap();
        assert!(truncated, "250 ready edges must set truncated = true");
        assert_eq!(dangling.len(), 200);
    }
}
