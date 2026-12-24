mod git_snapshot;
mod project_paths;
mod review_memory;
use hangar_core::{
    ExportResult, ProjectReviewCheckpoint, ReviewLedgerEntry, SessionChangeCoverage,
    SessionChangeSet, SessionFileReality,
};
use std::collections::{HashMap, HashSet};
#[cfg(windows)]
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use project_paths::ProjectPaths;
use review_memory::Remembering;
pub(crate) use review_memory::ReviewMemory;

const GIT_OUTPUT_CAP: usize = 4 * 1024 * 1024;
const REALITY_READ_CAP: u64 = 2 * 1024 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(8);

struct BoundedCommandOutput {
    text: String,
    truncated: bool,
}

/// Native, backend-derived facts for one "Mark as reviewed" decision.
///
/// The renderer supplies only the project id.  In particular, it never chooses
/// the time boundary, the set of undated conversations, or either Git value.
/// The desktop binds this entire value to a one-use Windows confirmation and
/// asks this module to derive it again immediately before the database write.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReviewNativeFacts {
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    pub project_volume_id: String,
    pub project_inode_key: String,
    pub session_cutoff_ms: i64,
    pub session_cutoff_utc: String,
    pub session_count: u64,
    pub dated_session_count: u64,
    pub future_dated_session_count: u64,
    pub undated_session_count: u64,
    pub undated_session_fingerprint: Option<String>,
    pub session_inventory_digest: String,
    pub session_source_state_digest: String,
    pub inventory_complete: bool,
    pub git_fingerprint: String,
    pub git_head: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewSessionFact<'a> {
    source_kind: &'a str,
    path: &'a str,
    modified_ms: Option<i64>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewSourceFact<'a> {
    source_kind: &'a str,
    path: &'a str,
    exists: bool,
    scan_limited: bool,
    conversations_may_be_missing: bool,
    // Not whether the scan ran out of time: that depends on how warm the disk is,
    // so the read after the Windows question could differ from the one before it.
}

pub(crate) fn project_session_change_set(
    state: &super::AppState,
    project_id: i64,
    path: String,
) -> Result<SessionChangeSet, String> {
    read_project_session_change_set(state, project_id, path, true)
}

fn read_project_session_change_set(
    state: &super::AppState,
    project_id: i64,
    path: String,
    retain: bool,
) -> Result<SessionChangeSet, String> {
    let paths = ProjectPaths::new(&project_root(state, project_id)?);
    let earlier = retain.then(|| remembering(state, paths.root())).flatten();
    let prepared = prepare_project_session_change_set(&paths, &path, earlier.as_ref())?;
    if retain {
        save_ledger_copies(
            state,
            project_id,
            &[LedgerCopy::of_conversation(&path, &prepared, &paths)],
        )?
        .remove(0)
        .map_err(super::to_message)?;
    }
    Ok(prepared.change_set)
}

fn project_root(state: &super::AppState, project_id: i64) -> Result<PathBuf, String> {
    state
        .db()?
        .project_get(project_id)
        .map_err(super::to_message)?
        .map(|project| PathBuf::from(project.path))
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())
}

/// What earlier readings of this project may tell the What changed screen. Nothing for an AI
/// app: its answers are read from the files each time, as every review mark and Windows
/// question is.
fn remembering<'a>(state: &'a super::AppState, root: &Path) -> Option<Remembering<'a>> {
    (!hangar_core::answering_ai_app()).then(|| state.review_memory.reading(root))
}

/// One conversation's changes, read and checked against the project folder, not yet saved.
struct PreparedSessionChangeSet {
    change_set: SessionChangeSet,
    modified_ms: Option<i64>,
}

/// Read one conversation's changes and check them against the project folder. Saves
/// nothing, so several conversations can be read at once.
fn prepare_project_session_change_set(
    paths: &ProjectPaths,
    path: &str,
    earlier: Option<&Remembering<'_>>,
) -> Result<PreparedSessionChangeSet, String> {
    let (canonical, fragment) = super::resolve_allowed_session_file(path)?;
    // Durations only (no paths): see `build_project_recap`.
    let timing = std::env::var_os("CODEHANGAR_TIMING").is_some();
    let parse_started = Instant::now();
    let mut change_set = if let Some(composer_id) = fragment
        .as_deref()
        .and_then(|value| value.strip_prefix("cursor-ide-chat="))
    {
        super::session_changes::build_cursor_change_set(
            path.to_string(),
            hangar_discovery::cursor_ide_chat_changes(&canonical, composer_id)?,
        )
    } else if fragment.is_some()
        || canonical.extension().and_then(|value| value.to_str()) != Some("jsonl")
    {
        super::session_changes::unsupported_change_set(path.to_string())
    } else {
        // Cursor's chats above share one database file, so one chat's file says nothing about
        // that chat alone and they are read every time.
        let read =
            || super::session_changes::build_session_change_set(&canonical, path.to_string());
        match earlier {
            Some(earlier) => earlier.conversation(path, &canonical, read)?,
            None => read()?,
        }
    };
    let parse = parse_started.elapsed();
    let reconcile_started = Instant::now();
    reconcile_change_set(&mut change_set, paths);
    if timing {
        eprintln!(
            "recap:   parse {parse:?} ({} files, {} edits) reconcile {:?}",
            change_set.files.len(),
            change_set.edit_count,
            reconcile_started.elapsed()
        );
    }
    let modified_ms = fs::metadata(&canonical)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(system_time_ms);
    Ok(PreparedSessionChangeSet {
        change_set,
        modified_ms,
    })
}

/// [`prepare_project_session_change_set`] for each conversation, in order, on up to four
/// threads.
fn prepare_project_session_change_sets(
    paths: &ProjectPaths,
    conversations: &[String],
    earlier: Option<&Remembering<'_>>,
) -> Vec<Result<PreparedSessionChangeSet, String>> {
    map_in_order(conversations, 4, |conversation| {
        prepare_project_session_change_set(paths, conversation, earlier)
    })
    .into_iter()
    .map(|answer| answer.unwrap_or_else(|| Err("This conversation couldn't be read.".to_string())))
    .collect()
}

/// `work` for each item on up to `threads` threads, the answers in the items' order. Each
/// thread takes the next item when it is done with one, because a few items can take most of
/// the time. `None` for an item whose work panicked.
pub(crate) fn map_in_order<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    if items.len() < 2 || threads < 2 {
        return items.iter().map(|item| Some(work(item))).collect();
    }
    let next = AtomicUsize::new(0);
    let take_turns = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                return done;
            };
            done.push((index, catch_unwind(AssertUnwindSafe(|| work(item))).ok()));
        }
    };
    let mut answers = items.iter().map(|_| None).collect::<Vec<_>>();
    thread::scope(|scope| {
        let workers = (0..threads.min(items.len()))
            .map(|_| scope.spawn(take_turns))
            .collect::<Vec<_>>();
        for worker in workers {
            for (index, answer) in worker.join().unwrap_or_default() {
                answers[index] = answer;
            }
        }
    });
    answers
}

pub(crate) fn project_git_change_set(
    state: &super::AppState,
    project_id: i64,
) -> Result<SessionChangeSet, String> {
    let paths = ProjectPaths::new(&project_root(state, project_id)?);
    let earlier = remembering(state, paths.root());
    let change_set = read_project_git_change_set(state, project_id, &paths, earlier.as_ref())?;
    save_ledger_copies(
        state,
        project_id,
        &[LedgerCopy::of_git(&change_set, &paths)],
    )?
    .remove(0)
    .map_err(super::to_message)?;
    Ok(change_set)
}

/// One source of a reading as Saved from earlier reviews keeps it.
struct LedgerCopy {
    source_ref: String,
    modified_ms: Option<i64>,
    change_set: SessionChangeSet,
    from_git: bool,
}

impl LedgerCopy {
    fn of_conversation(
        path: &str,
        prepared: &PreparedSessionChangeSet,
        paths: &ProjectPaths,
    ) -> Self {
        Self {
            source_ref: path.to_string(),
            modified_ms: prepared.modified_ms,
            change_set: ledger_safe_change_set(&prepared.change_set, paths),
            from_git: false,
        }
    }

    fn of_git(change_set: &SessionChangeSet, paths: &ProjectPaths) -> Self {
        let mut change_set = ledger_safe_change_set(change_set, paths);
        note_other_names(&mut change_set, paths);
        Self {
            source_ref: format!("git:{}", paths.root().to_string_lossy()),
            modified_ms: system_time_ms(SystemTime::now()),
            change_set,
            from_git: true,
        }
    }
}

/// Save the copies of one reading together, with one answer for each, in order.
fn save_ledger_copies(
    state: &super::AppState,
    project_id: i64,
    copies: &[LedgerCopy],
) -> Result<Vec<hangar_db::DbResult<i64>>, String> {
    let evidence = copies
        .iter()
        .map(|copy| hangar_db::ReviewEvidence {
            source_ref: &copy.source_ref,
            source_modified_ms: copy.modified_ms,
            change_set: &copy.change_set,
            always_now: copy.from_git,
        })
        .collect::<Vec<_>>();
    Ok(state.db()?.store_review_evidence_all(project_id, &evidence))
}

/// Current index/working-tree evidence for correction review. Unlike Recap it
/// neither includes commit history nor retains a ledger entry merely because a
/// user opened a review dialog.
#[cfg(feature = "mutation")]
pub(crate) fn current_project_git_change_set(
    state: &super::AppState,
    project_id: i64,
) -> Result<SessionChangeSet, String> {
    let project = state
        .db()?
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    read_git_change_set_to_confirm(Path::new(&project.path))
}

/// The current Git changes for something the person confirms in a Windows question: a review
/// mark, or an edit. They are read before the question and again after Yes, so a stopped clock
/// bounds them by the file cap only, never by how fast Git answers, and both reads see the same
/// files. Nothing an earlier reading remembered is used: every file is read.
fn read_git_change_set_to_confirm(root: &Path) -> Result<SessionChangeSet, String> {
    let started = Instant::now();
    read_git_change_set(&ProjectPaths::new(root), None, || started, None)
}

/// The Git changes since the last review mark. Saves nothing.
fn read_project_git_change_set(
    state: &super::AppState,
    project_id: i64,
    paths: &ProjectPaths,
    earlier: Option<&Remembering<'_>>,
) -> Result<SessionChangeSet, String> {
    let checkpoint = state
        .db()?
        .project_review_checkpoint(project_id)
        .map_err(super::to_message)?;
    let mut change_set = read_git_change_set(
        paths,
        checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.git_head.as_deref()),
        Instant::now,
        earlier,
    )?;
    reconcile_git_change_set(&mut change_set);
    Ok(change_set)
}

pub(crate) fn project_review_checkpoint(
    state: &super::AppState,
    project_id: i64,
) -> Result<Option<ProjectReviewCheckpoint>, String> {
    state
        .db()?
        .project_review_checkpoint(project_id)
        .map_err(super::to_message)
}

pub(crate) fn project_review_checkpoints(
    state: &super::AppState,
) -> Result<Vec<ProjectReviewCheckpoint>, String> {
    state
        .db()?
        .project_review_checkpoints()
        .map_err(super::to_message)
}

pub(crate) fn project_review_native_facts(
    state: &super::AppState,
    project_id: i64,
) -> Result<ProjectReviewNativeFacts, String> {
    let cutoff = system_time_ms(SystemTime::now()).ok_or_else(|| {
        "Windows could not provide a valid current time, so the review mark was not prepared."
            .to_string()
    })?;
    project_review_native_facts_at(state, project_id, cutoff)
}

/// Rebuild the exact review facts and persist only that rebuilt value.  The
/// callback is the desktop's one-use native authorization check; it runs after
/// the second inventory/Git read and immediately before the single transactional
/// checkpoint upsert.
pub(crate) fn mark_project_reviewed_authorized(
    state: &super::AppState,
    project_id: i64,
    session_cutoff_ms: i64,
    authorize: impl FnOnce(&ProjectReviewNativeFacts) -> Result<(), String>,
) -> Result<ProjectReviewCheckpoint, String> {
    validate_backend_review_cutoff(session_cutoff_ms, system_time_ms(SystemTime::now()))?;
    let current = project_review_native_facts_at(state, project_id, session_cutoff_ms)?;
    authorize(&current)?;
    let fingerprint =
        validate_undated_session_fingerprint(current.undated_session_fingerprint.as_deref())?;
    state
        .db()?
        .set_project_review_checkpoint(
            current.project_id,
            current.session_cutoff_ms,
            fingerprint,
            Some(&current.git_fingerprint),
            current.git_head.as_deref(),
        )
        .map_err(super::to_message)
}

fn project_review_native_facts_at(
    state: &super::AppState,
    project_id: i64,
    session_cutoff_ms: i64,
) -> Result<ProjectReviewNativeFacts, String> {
    validate_backend_review_cutoff(session_cutoff_ms, system_time_ms(SystemTime::now()))?;
    let project = state
        .db()?
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    let root = hangar_fs::validate_local_scan_root(Path::new(&project.path)).map_err(|_| {
        "The project folder no longer has a direct local identity, so it was not marked as reviewed."
            .to_string()
    })?;
    let project_identity = hangar_fs::inspect_path_identity(&root);
    if project_identity.inaccessible || project_identity.is_symlink || project_identity.is_reparse {
        return Err(
            "The project folder no longer has a plain local identity, so it was not marked as reviewed."
                .to_string(),
        );
    }
    let project_volume_id = project_identity.volume_id.ok_or_else(|| {
        "Windows did not provide the project folder's volume identity, so it was not marked as reviewed."
            .to_string()
    })?;
    let project_inode_key = project_identity.inode_key.ok_or_else(|| {
        "Windows did not provide the project folder's file identity, so it was not marked as reviewed."
            .to_string()
    })?;

    // Include agent conversations as well as ordinary chats. A checkpoint must
    // cover the same broad local inventory that the Review inbox can display. It
    // always reads its own: a mark never rests on a list that was asked for earlier.
    let report = super::project_discovery_report_scoped(
        state,
        // Only the conversations are used, so no other found folder is measured.
        Some(1),
        Some(5_000),
        Some(true),
        Some(true),
        Some(false),
        hangar_discovery::discover_session_inventory,
    )?;
    let inventory_complete = report.sessions.len() as u64 == report.total_sessions
        && !report
            .searched_locations
            .iter()
            .any(|source| source.conversations_may_be_missing);
    if !inventory_complete {
        return Err(
            "Code Hangar could not read the complete bounded conversation inventory, so it did not create a review mark. Refresh the conversation list and try again."
                .to_string(),
        );
    }

    let mut sessions = Vec::new();
    for session in &report.sessions {
        let claims_project = session.linked_registered_project_ids.contains(&project_id);
        let exact_project_link = session
            .linked_project_paths
            .iter()
            .any(|path| super::local_path_is_within(Path::new(path), &root));
        if claims_project && !exact_project_link {
            return Err(
                "A conversation's project link no longer matches this folder's native identity, so nothing was marked as reviewed. Refresh the conversation list and try again."
                    .to_string(),
            );
        }
        if exact_project_link {
            sessions.push(session);
        }
    }
    sessions.sort_by(|left, right| {
        left.source_kind
            .cmp(&right.source_kind)
            .then(left.path.cmp(&right.path))
            .then(left.modified_ms.cmp(&right.modified_ms))
    });
    let session_facts = sessions
        .iter()
        .map(|session| ReviewSessionFact {
            source_kind: &session.source_kind,
            path: &session.path,
            modified_ms: session.modified_ms,
        })
        .collect::<Vec<_>>();
    let session_inventory_digest = digest_serializable(&session_facts)?;
    let mut source_facts = report
        .searched_locations
        .iter()
        .map(|source| ReviewSourceFact {
            source_kind: &source.source_kind,
            path: &source.path,
            exists: source.exists,
            scan_limited: source.scan_limited,
            conversations_may_be_missing: source.conversations_may_be_missing,
        })
        .collect::<Vec<_>>();
    source_facts.sort_by(|left, right| {
        left.source_kind
            .cmp(right.source_kind)
            .then(left.path.cmp(right.path))
    });
    let session_source_state_digest = digest_serializable(&source_facts)?;

    let undated = sessions
        .iter()
        .copied()
        .filter(|session| session.modified_ms.is_none())
        .collect::<Vec<_>>();
    let undated_session_fingerprint = undated_session_fingerprint(&undated);
    let dated_session_count = sessions
        .iter()
        .filter(|session| {
            session
                .modified_ms
                .is_some_and(|modified| modified <= session_cutoff_ms)
        })
        .count() as u64;
    let future_dated_session_count = sessions
        .iter()
        .filter(|session| {
            session
                .modified_ms
                .is_some_and(|modified| modified > session_cutoff_ms)
        })
        .count() as u64;

    let head_before = read_git_head(&root);
    let git_change_set = match read_git_change_set_to_confirm(&root) {
        Ok(set) => set,
        // No Git program on this PC: the mark still covers the conversations, and Git's
        // part is recorded as unreadable. Without this, Mark as reviewed would never work on a PC
        // without Git and would say "Couldn't load these changes".
        Err(error) if error == NO_GIT_PROGRAM => no_git_program_change_set(&root),
        Err(error) => return Err(error),
    };
    let head_after = read_git_head(&root);
    if head_before != head_after {
        return Err(
            "Git HEAD changed while Code Hangar was preparing the review mark. Review the updated state and try again."
                .to_string(),
        );
    }
    let git_fingerprint = digest_serializable(&git_change_set)?;
    let session_cutoff_utc = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(
        session_cutoff_ms,
    )
    .ok_or_else(|| {
        "Windows provided a review time outside the supported range, so nothing was marked as reviewed."
            .to_string()
    })?
    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    Ok(ProjectReviewNativeFacts {
        project_id,
        project_name: project.name,
        project_path: root.to_string_lossy().into_owned(),
        project_volume_id,
        project_inode_key,
        session_cutoff_ms,
        session_cutoff_utc,
        session_count: sessions.len() as u64,
        dated_session_count,
        future_dated_session_count,
        undated_session_count: undated.len() as u64,
        undated_session_fingerprint,
        session_inventory_digest,
        session_source_state_digest,
        inventory_complete,
        git_fingerprint,
        git_head: head_after,
    })
}

fn digest_serializable(value: &impl serde::Serialize) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|_| {
        "Code Hangar could not bind the exact local review facts. Nothing was marked as reviewed."
            .to_string()
    })?;
    Ok(format!("blake3:{}", blake3::hash(&bytes).to_hex()))
}

fn validate_backend_review_cutoff(cutoff: i64, now: Option<i64>) -> Result<(), String> {
    let Some(now) = now else {
        return Err(
            "Windows could not provide a valid current time, so nothing was marked as reviewed."
                .to_string(),
        );
    };
    if cutoff < 0 || cutoff > now {
        return Err(
            "The review boundary is in the future or otherwise invalid. Nothing was marked as reviewed."
                .to_string(),
        );
    }
    Ok(())
}

fn undated_session_fingerprint(
    sessions: &[&hangar_core::SessionDiscoveryCandidate],
) -> Option<String> {
    if sessions.is_empty() {
        return None;
    }
    let mut identities = sessions
        .iter()
        .map(|session| {
            format!(
                "{}:{}",
                session.source_kind.trim().to_lowercase(),
                session.path.replace('/', "\\")
            )
        })
        .collect::<Vec<_>>();
    // JavaScript's default string sort compares UTF-16 code units. Match it so
    // paths outside the BMP produce the same backend and renderer checkpoint.
    identities.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    let hash = |seed: u32| {
        let mut hash = seed;
        for identity in &identities {
            // Match JavaScript's charCodeAt/FNV implementation, including
            // surrogate pairs for paths outside the BMP.
            for code_unit in identity.encode_utf16() {
                hash ^= u32::from(code_unit);
                hash = hash.wrapping_mul(0x0100_0193);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x0100_0193);
        }
        format!("{hash:08x}")
    };
    Some(format!(
        "v2:{}:{}:{}",
        identities.len(),
        hash(0x811c_9dc5),
        hash(0x9e37_79b9)
    ))
}

fn validate_undated_session_fingerprint(value: Option<&str>) -> Result<Option<&str>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let mut parts = value.split(':');
    let version = parts.next();
    let count = parts.next();
    let primary = parts.next();
    let secondary = parts.next();
    let valid_hash = |part: Option<&str>| {
        part.is_some_and(|part| {
            part.len() == 8 && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    };
    let valid_count = count.is_some_and(|count| {
        !count.is_empty()
            && count.len() <= 10
            && count.bytes().all(|byte| byte.is_ascii_digit())
            && count.parse::<u32>().is_ok_and(|count| count > 0)
    });
    if !matches!(version, Some("v1" | "v2"))
        || !valid_count
        || !valid_hash(primary)
        || !valid_hash(secondary)
        || parts.next().is_some()
    {
        return Err("The undated-session checkpoint fingerprint is malformed.".to_string());
    }
    Ok(Some(value))
}

pub(crate) fn project_review_ledger(
    state: &super::AppState,
    project_id: i64,
    limit: usize,
) -> Result<Vec<ReviewLedgerEntry>, String> {
    state
        .db()?
        .project_review_ledger(project_id, limit)
        .map_err(super::to_message)
}

pub(crate) fn project_recap(
    state: &super::AppState,
    project_id: i64,
    session_paths: Vec<String>,
) -> Result<SessionChangeSet, String> {
    build_project_recap(state, project_id, session_paths, true)
}

pub(crate) fn project_review_receipt_export(
    state: &super::AppState,
    project_id: i64,
    session_paths: Vec<String>,
    scope: String,
    path: String,
) -> Result<ExportResult, String> {
    let (scope_label, scope_note) = match scope.as_str() {
        // An AI app's summary leaves the saved changes out (see `build_project_recap`).
        "since" if hangar_core::answering_ai_app() => (
            "Since you last marked as reviewed",
            "The chosen AI conversations that are newer than your last review mark, plus current Git changes. An AI app made this summary, so changes saved from earlier reviews aren't in it.",
        ),
        "all" if hangar_core::answering_ai_app() => (
            "All chosen AI conversations",
            "All the chosen AI conversations, plus current Git changes. Git history still starts from your last review mark, if you have one. An AI app made this summary, so changes saved from earlier reviews aren't in it.",
        ),
        "since" => (
            "Since you last marked as reviewed",
            "The chosen AI conversations that are newer than your last review mark, plus current Git changes and changes saved from earlier reviews that came after it.",
        ),
        "all" => (
            "All chosen AI conversations",
            "All the AI conversations you chose, plus current Git changes. Git history and saved changes still start from your last review mark, if you have one.",
        ),
        _ => return Err("Choose what the summary covers first.".to_string()),
    };
    if path.trim().is_empty() {
        return Err("Choose where to save the summary.".to_string());
    }

    let selected_session_count = session_paths
        .iter()
        .map(|value| session_reference_key(value))
        .collect::<HashSet<_>>()
        .len()
        .min(30);
    let checkpoint = project_review_checkpoint(state, project_id)?;
    let recap = build_project_recap(state, project_id, session_paths, false)?;
    let generated_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let html = build_review_receipt_html(
        &recap,
        scope_label,
        scope_note,
        selected_session_count,
        checkpoint.is_some(),
        &generated_at,
    );
    crate::safe_export::write_new_local_export(&path, html.as_bytes(), "review summary")
}

fn build_review_receipt_html(
    recap: &SessionChangeSet,
    scope_label: &str,
    scope_note: &str,
    selected_session_count: usize,
    has_checkpoint: bool,
    generated_at: &str,
) -> String {
    let mut applied = 0u64;
    let mut reverted = 0u64;
    let mut drifted = 0u64;
    let mut missing = 0u64;
    let mut unverified = 0u64;
    for file in &recap.files {
        match file.reality.as_ref().map(|reality| reality.status.as_str()) {
            Some("applied") => applied += 1,
            Some("reverted") => reverted += 1,
            Some("drifted") => drifted += 1,
            Some("file_missing") => missing += 1,
            _ => unverified += 1,
        }
    }

    let coverage_label = escape_html(&recap.coverage.label);
    let coverage_note = escape_html(&recap.coverage.note);
    let scope_label = escape_html(scope_label);
    let scope_note = escape_html(scope_note);
    let generated_at = escape_html(generated_at);
    let parser_note = if recap.redacted_count == 0 && recap.omitted_records == 0 {
        "No secrets were hidden and no records were skipped. That doesn't prove the list is complete.".to_string()
    } else {
        format!(
            "{} {} hidden and {} {} skipped or couldn't be read.",
            recap.redacted_count,
            if recap.redacted_count == 1 {
                "secret value was"
            } else {
                "secret values were"
            },
            recap.omitted_records,
            if recap.omitted_records == 1 {
                "record was"
            } else {
                "records were"
            }
        )
    };

    let mut html = String::with_capacity(7_000);
    write!(
        html,
        r#"<!doctype html>
<html lang="en" data-receipt-schema="code-hangar/review-receipt/v1">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Code Hangar review summary</title>
<style>
:root{{color-scheme:light dark;font-family:Inter,Segoe UI,system-ui,sans-serif;background:#f4f7f6;color:#17211f}}*{{box-sizing:border-box}}body{{margin:0;padding:32px 18px;background:#f4f7f6;color:#17211f}}main{{width:min(860px,100%);margin:auto;background:#fff;border:1px solid #cfdad6;border-radius:8px;overflow:hidden}}header{{padding:26px 28px 22px;border-bottom:3px solid #16766d}}.brand{{margin:0 0 16px;color:#16766d;font-size:13px;font-weight:800;text-transform:uppercase}}h1{{margin:0;font-size:30px;letter-spacing:0}}.lead{{max-width:680px;margin:8px 0 0;color:#53645f;line-height:1.55}}.badge{{display:inline-block;margin-top:16px;padding:5px 8px;border:1px solid #9abdb7;border-radius:5px;background:#e8f5f2;color:#0e5d55;font-size:12px;font-weight:750}}section{{padding:22px 28px;border-bottom:1px solid #dce4e1}}h2{{margin:0 0 12px;font-size:17px}}.grid{{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:8px}}.metric{{padding:12px;border:1px solid #dce4e1;border-radius:6px;background:#f8faf9}}.metric strong{{display:block;font-size:23px}}.metric span{{display:block;margin-top:3px;color:#60706b;font-size:11px}}dl{{display:grid;grid-template-columns:170px minmax(0,1fr);gap:9px 14px;margin:0}}dt{{color:#60706b;font-size:12px;font-weight:700}}dd{{margin:0;font-size:13px;line-height:1.45}}.states{{display:grid;grid-template-columns:repeat(5,minmax(0,1fr));gap:7px}}.state{{padding:9px;border-left:3px solid #9abdb7;background:#f8faf9}}.state strong,.state span{{display:block}}.state span{{margin-top:2px;color:#60706b;font-size:10px}}.unknowns{{padding:12px;border:1px solid #e2b35f;border-radius:6px;background:#fff8e8;color:#694b17;line-height:1.5}}footer{{padding:18px 28px;color:#60706b;font-size:11px;line-height:1.5}}@media(max-width:640px){{body{{padding:0}}main{{border:0;border-radius:0}}header,section,footer{{padding-left:18px;padding-right:18px}}.grid{{grid-template-columns:repeat(2,minmax(0,1fr))}}.states{{grid-template-columns:repeat(2,minmax(0,1fr))}}dl{{grid-template-columns:1fr}}}}@media(prefers-color-scheme:dark){{:root,body{{background:#101513;color:#edf4f1}}main{{background:#171e1b;border-color:#35423e}}.lead,dt,.metric span,.state span,footer{{color:#aebdb8}}section{{border-color:#35423e}}.metric,.state{{background:#1d2723;border-color:#35423e}}.badge{{background:#153a35;color:#bce9e2}}.unknowns{{background:#342b17;color:#f0d79d;border-color:#8d6d2d}}}}</style>
</head>
<body><main>
<header><p class="brand">Code Hangar</p><h1>Review summary</h1><p class="lead">A summary of the changes Code Hangar could see when you saved this file. It holds counts only.</p><span class="badge">Leaves out the project name, paths, file names, prompts, conversations and code</span></header>
<section><h2>What was reviewed</h2><dl><dt>Saved at (UTC)</dt><dd>{generated_at}</dd><dt>Covers</dt><dd>{scope_label}</dd><dt>What's included</dt><dd>{scope_note}</dd><dt>Earlier review mark</dt><dd>{}</dd><dt>AI conversations chosen</dt><dd>{selected_session_count} (at most 30 are read)</dd></dl></section>
<section><h2>Recorded changes</h2><div class="grid"><div class="metric"><strong>{}</strong><span>files represented</span></div><div class="metric"><strong>{}</strong><span>recorded edits</span></div><div class="metric"><strong>+{}</strong><span>lines added</span></div><div class="metric"><strong>-{}</strong><span>lines removed</span></div></div></section>
<section><h2>Sources</h2><dl><dt>Status</dt><dd>{coverage_label}</dd><dt>What Code Hangar could read</dt><dd>{coverage_note}</dd><dt>Hidden or skipped</dt><dd>{}</dd></dl></section>
<section><h2>Each file now</h2><div class="states"><div class="state"><strong>{applied}</strong><span>still in the file</span></div><div class="state"><strong>{reverted}</strong><span>looks undone</span></div><div class="state"><strong>{drifted}</strong><span>changed again since</span></div><div class="state"><strong>{missing}</strong><span>file is gone</span></div><div class="state"><strong>{unverified}</strong><span>couldn't check</span></div></div></section>
<section><h2>What this summary leaves out</h2><div class="unknowns">It contains no prompts, conversation text, code changes, file names, project name or paths. It counts only what Code Hangar could read, and it doesn't certify that the code is secure or correct.</div></section>
<footer>Made on this PC by Code Hangar. Nothing was sent anywhere to create it.</footer>
</main></body></html>"#,
        if has_checkpoint { "Yes" } else { "No" },
        recap.files.len(),
        recap.edit_count,
        recap.added_lines,
        recap.removed_lines,
        escape_html(&parser_note),
    )
    .expect("writing receipt HTML into a String cannot fail");
    html
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            character if character.is_control() && !matches!(character, '\n' | '\r' | '\t') => {}
            character => escaped.push(character),
        }
    }
    escaped
}

#[cfg(feature = "agent_automation")]
pub(crate) fn project_recap_for_ai(
    state: &super::AppState,
    project_id: i64,
    session_paths: Vec<String>,
    source_mode: &str,
) -> Result<(SessionChangeSet, PathBuf), String> {
    let project_root = project_root(state, project_id)?;
    let paths = ProjectPaths::new(&project_root);
    let recap = match source_mode {
        "combined" => build_project_recap(state, project_id, session_paths, false)?,
        "git" => read_project_git_change_set(state, project_id, &paths, None)?,
        "session" => {
            if session_paths.len() != 1 {
                return Err("Choose exactly one AI conversation to explain.".to_string());
            }
            read_project_session_change_set(state, project_id, session_paths[0].clone(), false)?
        }
        _ => return Err("Code Hangar can't explain that part of What changed.".to_string()),
    };
    let mut safe = ledger_safe_change_set(&recap, &paths);
    // The person's own AI reads what the person can; an AI app doesn't get the text of a file
    // that may also be in a project it wasn't given.
    if hangar_core::answering_ai_app() {
        crate::ai_client_surface::withhold_text_from_app(&mut safe, &project_root);
    }
    Ok((safe, project_root))
}

/// Key one local conversation reference without granting authority by letter
/// case. Existing backing files use their native volume/file identity. Missing
/// paths retain their exact normalized spelling. A store fragment is part of
/// the conversation identity even when several conversations share one file.
fn session_reference_key(reference: &str) -> String {
    let (backing, fragment) = reference
        .rsplit_once('#')
        .map_or((reference, None), |(backing, fragment)| {
            (backing, Some(fragment))
        });
    let mut key = crate::comparable_local_path(Path::new(backing));
    if let Some(fragment) = fragment {
        key.push('#');
        key.push_str(fragment);
    }
    key
}

fn review_source_ref_key(source_ref: &str) -> String {
    source_ref.strip_prefix("git:").map_or_else(
        || format!("session:{}", session_reference_key(source_ref)),
        |path| format!("git:{}", crate::comparable_local_path(Path::new(path))),
    )
}

/// Resolve a recorded project path through the same local containment gate
/// used for reconciliation. Native aliases of one existing file collapse;
/// case-distinct NTFS siblings and missing paths remain distinct.
fn recap_file_key(paths: &ProjectPaths, recorded: &str) -> String {
    let Some((path, identity)) = paths.check(recorded) else {
        return format!("unresolved:{}", hangar_core::normalize_path(recorded));
    };
    let object = identity.and_then(|entry| crate::DirectLocalObjectIdentity::of(&path, entry));
    format!("authorized:{}", crate::comparable_path_key(&path, object))
}

/// `retain_current` is for the What changed screen: what it reads is saved for later reviews,
/// and files that didn't change since an earlier reading aren't read again. Without it nothing
/// is saved and everything is read.
fn build_project_recap(
    state: &super::AppState,
    project_id: i64,
    session_paths: Vec<String>,
    retain_current: bool,
) -> Result<SessionChangeSet, String> {
    let project = state
        .db()?
        .project_get(project_id)
        .map_err(super::to_message)?
        .ok_or_else(|| "That project is no longer in Code Hangar.".to_string())?;
    let requested_count = session_paths.len();
    let mut seen_paths = HashSet::new();
    let bounded_paths = session_paths
        .into_iter()
        .filter(|path| seen_paths.insert(session_reference_key(path)))
        .take(30)
        .collect::<Vec<_>>();
    let capped = requested_count > bounded_paths.len();
    let mut sources = Vec::new();
    let mut failed_sources = 0u64;
    // Durations only (no paths) on stderr when CODEHANGAR_TIMING is set, because a project
    // with many conversations can take minutes here.
    let timing = std::env::var_os("CODEHANGAR_TIMING").is_some();
    let started = Instant::now();
    // Read on several threads, then saved together at the end: each save opens a new
    // encrypted connection.
    let mut copies = Vec::new();
    let project_paths = ProjectPaths::new(Path::new(&project.path));
    let earlier = retain_current
        .then(|| remembering(state, project_paths.root()))
        .flatten();
    let prepared =
        prepare_project_session_change_sets(&project_paths, &bounded_paths, earlier.as_ref());
    for (path, prepared) in bounded_paths.iter().zip(prepared) {
        match prepared {
            Ok(prepared) => {
                if retain_current {
                    copies.push(LedgerCopy::of_conversation(path, &prepared, &project_paths));
                }
                sources.push(("session", prepared.change_set));
            }
            Err(_) => failed_sources += 1,
        }
    }
    let git_started = Instant::now();
    match read_project_git_change_set(state, project_id, &project_paths, earlier.as_ref()) {
        Ok(change_set) => {
            if retain_current {
                copies.push(LedgerCopy::of_git(&change_set, &project_paths));
            }
            sources.push(("git", change_set));
        }
        Err(_) => failed_sources += 1,
    }
    if timing {
        eprintln!(
            "recap: git in {:?}; sessions+git {:?}",
            git_started.elapsed(),
            started.elapsed()
        );
    }
    if retain_current {
        let saving = Instant::now();
        // One answer per source: a source whose copy can't be kept counts as one that
        // couldn't be read.
        let mut saved = save_ledger_copies(state, project_id, &copies)?.into_iter();
        drop(copies);
        sources.retain(|_| {
            let kept = saved.next().is_some_and(|saved| saved.is_ok());
            failed_sources += u64::from(!kept);
            kept
        });
        if timing {
            eprintln!("recap: saved in {:?}", saving.elapsed());
        }
    }
    let current_source_count = sources.len();
    let current_coverage_levels = sources
        .iter()
        .map(|(_, source)| source.coverage.level.clone())
        .collect::<Vec<_>>();
    let current_refs = bounded_paths
        .iter()
        .map(|path| review_source_ref_key(path))
        .chain(std::iter::once(review_source_ref_key(&format!(
            "git:{}",
            project.path
        ))))
        .collect::<HashSet<_>>();
    let checkpoint = state
        .db()?
        .project_review_checkpoint(project_id)
        .map_err(super::to_message)?;
    // An AI app gets the current changes and the conversations it named, each checked as its own.
    // The saved ones can be of a conversation it may not read.
    let ledger = match project_review_ledger(state, project_id, 100) {
        _ if hangar_core::answering_ai_app() => Vec::new(),
        Ok(ledger) => ledger,
        Err(_) => {
            // A retained ledger must pass its hash-chain checks before contributing evidence.
            // Leave an invalid historical source out without hiding current Git/session evidence.
            failed_sources += 1;
            Vec::new()
        }
    };
    let mut retained_count = 0usize;
    let mut retained_has_evidence = false;
    for entry in ledger {
        if current_refs.contains(&review_source_ref_key(&entry.source_ref)) {
            continue;
        }
        if !ledger_entry_is_after_checkpoint(entry.source_modified_ms, checkpoint.as_ref()) {
            continue;
        }
        let mut retained = entry.change_set;
        retained_has_evidence |= retained.coverage.level != "none" || !retained.files.is_empty();
        for file in &mut retained.files {
            for edit in &mut file.edits {
                edit.provenance = Some(format!(
                    "Saved from an earlier review · seen {}",
                    entry.observed_at
                ));
                edit.confidence = Some("retained".to_string());
                edit.reality = Some(reality(
                    "unverified",
                    "Saved from an earlier review",
                    "This edit was saved from an earlier review and wasn't checked again.",
                ));
            }
            file.reality = Some(reality(
                "unverified",
                "Saved from an earlier review",
                "This state was saved from an earlier review. Open the file to check it against the project now.",
            ));
        }
        retained_count += 1;
        sources.push(("ledger", retained));
    }

    let coverage = combined_coverage(
        current_coverage_levels.iter().map(String::as_str),
        failed_sources > 0 || capped,
        retained_has_evidence,
    );
    let mut combined = SessionChangeSet {
        path: format!("project:{project_id}"),
        source_kind: "All sources".to_string(),
        coverage,
        files: Vec::new(),
        edit_count: 0,
        added_lines: 0,
        removed_lines: 0,
        redacted_count: 0,
        parsed_records: 0,
        omitted_records: failed_sources,
    };
    // Each file's key resolves a path on disk, so it is computed once per incoming file and
    // looked up, never recomputed for every file already merged: with many incoming files
    // that pairwise recomputation was minutes of filesystem calls.
    let mut merged_index: HashMap<String, usize> = HashMap::new();
    let merge_started = Instant::now();
    for (kind, mut source) in sources {
        combined.redacted_count += source.redacted_count;
        combined.parsed_records += source.parsed_records;
        combined.omitted_records += source.omitted_records;
        for mut file in source.files.drain(..) {
            for edit in &mut file.edits {
                edit.source = format!("{} · {}", source.source_kind, edit.source);
                if edit.provenance.is_none() {
                    edit.provenance = Some(match kind {
                        "git" => "Git changes now".to_string(),
                        "ledger" => "Saved from an earlier review".to_string(),
                        _ => "Recorded in an AI conversation".to_string(),
                    });
                }
            }
            let file_key = recap_file_key(&project_paths, &file.path);
            if let Some(&index) = merged_index.get(&file_key) {
                let existing = &mut combined.files[index];
                existing.added_lines += file.added_lines;
                existing.removed_lines += file.removed_lines;
                existing.edits.extend(file.edits);
                if existing.reality.as_ref().map(|value| value.status.as_str())
                    != file.reality.as_ref().map(|value| value.status.as_str())
                {
                    existing.reality = Some(reality(
                        "unverified",
                        "Sources disagree",
                        "The sources say different things about this file now. Open the file before you draw a conclusion.",
                    ));
                }
            } else {
                merged_index.insert(file_key, combined.files.len());
                combined.files.push(file);
            }
        }
    }
    if timing {
        eprintln!("recap: merge in {:?}", merge_started.elapsed());
    }
    combined.edit_count = combined
        .files
        .iter()
        .map(|file| file.edits.len() as u64)
        .sum();
    if timing {
        let encoded = serde_json::to_vec(&combined)
            .map(|bytes| bytes.len())
            .unwrap_or(0);
        eprintln!(
            "recap: combined {} files, {} edits, {} JSON bytes; total {:?}",
            combined.files.len(),
            combined.edit_count,
            encoded,
            started.elapsed()
        );
    }
    combined.added_lines = combined.files.iter().map(|file| file.added_lines).sum();
    combined.removed_lines = combined.files.iter().map(|file| file.removed_lines).sum();
    let coverage_reason = combined.coverage.note.clone();
    let saved = if hangar_core::answering_ai_app() {
        ". Changes saved from earlier reviews aren't given to an AI app, so there may be more; the person sees them in What changed.".to_string()
    } else {
        format!(
            " and {retained_count} saved review{}. Changes saved from earlier reviews are marked as such.",
            if retained_count == 1 { "" } else { "s" }
        )
    };
    combined.coverage.note = format!(
        "Read {current_source_count} source{} (AI conversations and Git){saved} {coverage_reason}{}{}",
        if current_source_count == 1 { "" } else { "s" },
        if failed_sources > 0 {
            format!(" {failed_sources} source{} couldn't be read.", if failed_sources == 1 { "" } else { "s" })
        } else {
            String::new()
        },
        if capped { " Only the 30 most recent AI conversations were read." } else { "" }
    );
    Ok(combined)
}

fn ledger_entry_is_after_checkpoint(
    source_modified_ms: Option<i64>,
    checkpoint: Option<&ProjectReviewCheckpoint>,
) -> bool {
    let Some(checkpoint) = checkpoint else {
        return true;
    };
    source_modified_ms.is_some_and(|modified_ms| modified_ms > checkpoint.session_cutoff_ms)
}

fn combined_coverage<'a>(
    current_levels: impl IntoIterator<Item = &'a str>,
    has_source_gap: bool,
    has_retained_evidence: bool,
) -> SessionChangeCoverage {
    let mut source_count = 0usize;
    let mut saw_none = false;
    let mut saw_partial = false;
    let mut saw_direct = false;
    let mut saw_full = false;
    for level in current_levels {
        source_count += 1;
        match level {
            "none" => saw_none = true,
            "partial" => saw_partial = true,
            "direct" | "direct_edits" => saw_direct = true,
            "full" => saw_full = true,
            _ => saw_partial = true,
        }
    }

    let has_current_evidence = saw_partial || saw_direct || saw_full;
    if !has_current_evidence && !has_retained_evidence && !has_source_gap {
        return SessionChangeCoverage {
            level: "none".to_string(),
            label: "No recorded changes found".to_string(),
            note: if source_count == 0 {
                "None of the sources could be read, and there were no changes saved from earlier reviews."
                    .to_string()
            } else {
                "The sources were read, but none of them recorded changes to files.".to_string()
            },
        };
    }

    if has_source_gap || saw_none || saw_partial || has_retained_evidence {
        return SessionChangeCoverage {
            level: "partial".to_string(),
            label: "Some sources couldn't be read".to_string(),
            note: "This list may be missing changes: some sources couldn't be read, only keep recent history, or were saved from an earlier review and not checked again. Use it as a guide, not a full history."
                .to_string(),
        };
    }

    if saw_direct {
        return SessionChangeCoverage {
            level: "direct_edits".to_string(),
            label: "Direct edits only".to_string(),
            note: "All sources were read, but at least one only records direct file edits, so changes made through other tools may be missing."
                .to_string(),
        };
    }

    SessionChangeCoverage {
        level: "full".to_string(),
        label: "All sources read".to_string(),
        note:
            "All sources were read and reported everything they record, within their size limits."
                .to_string(),
    }
}

fn read_git_change_set(
    paths: &ProjectPaths,
    reviewed_head: Option<&str>,
    now: impl Fn() -> Instant + Sync,
    earlier: Option<&Remembering<'_>>,
) -> Result<SessionChangeSet, String> {
    let root = paths.root();
    #[cfg(windows)]
    checked_git_root(root)?;
    if !root.is_dir() || !checked_git_marker(root)? {
        return Ok(SessionChangeSet {
            path: format!("git:{}", root.to_string_lossy()),
            source_kind: "Local Git".to_string(),
            coverage: hangar_core::SessionChangeCoverage {
                level: "none".to_string(),
                label: "No Git in this project".to_string(),
                note: "This project has no Git folder, so there are no Git changes to show."
                    .to_string(),
            },
            files: Vec::new(),
            edit_count: 0,
            added_lines: 0,
            removed_lines: 0,
            redacted_count: 0,
            parsed_records: 0,
            omitted_records: 0,
        });
    }
    git_snapshot::read(paths, reviewed_head, now, earlier)
}

/// The error when this PC has no usable Git program. It says what to do: Git changes need
/// Git for Windows installed.
pub(crate) const NO_GIT_PROGRAM: &str = "Git changes need Git, and Git isn't installed on this PC. Install Git for Windows (git-scm.com), then try again. Everything else works without it.";

/// Git's part of a review mark when this PC has no Git program: nothing could be read.
fn no_git_program_change_set(root: &Path) -> SessionChangeSet {
    SessionChangeSet {
        path: format!("git:{}", root.to_string_lossy()),
        source_kind: "Local Git".to_string(),
        coverage: hangar_core::SessionChangeCoverage {
            level: "none".to_string(),
            label: "Git isn't installed".to_string(),
            note: "Git isn't installed on this PC, so Git changes weren't read. Install Git for Windows to see them."
                .to_string(),
        },
        files: Vec::new(),
        edit_count: 0,
        added_lines: 0,
        removed_lines: 0,
        redacted_count: 0,
        parsed_records: 0,
        omitted_records: 0,
    }
}

fn read_git_head(root: &Path) -> Option<String> {
    let session = git_session(root).ok()?;
    read_git_head_in(&session, root)
}

fn read_git_head_in(session: &GitSession, root: &Path) -> Option<String> {
    #[cfg(windows)]
    checked_git_root(root).ok()?;
    if !root.is_dir() || !checked_git_marker(root).ok()? {
        return None;
    }
    let output = run_git_in(session, root, &["rev-parse", "--verify", "HEAD"]).ok()?;
    let head = output.text.trim();
    valid_git_oid(head).then(|| head.to_ascii_lowercase())
}

/// Check the stored project spelling before even probing `.git`. A drive can be remapped or a
/// registered folder replaced after the last project scan; `is_dir` and `exists` would follow it.
#[cfg(windows)]
fn checked_git_root(root: &Path) -> Result<(), String> {
    crate::validate_external_local_drive(root)?;
    hangar_fs::validate_local_scan_root(root).map_err(|_| {
        "Local Git inspection needs a direct local project folder without links or cloud placeholders."
            .to_string()
    })?;
    Ok(())
}

/// Git can follow `gitdir:`, `commondir`, config includes and object alternates even for a
/// read-only subcommand. Check those named indirections before starting it. Linked worktrees
/// remain supported when their common Git directory is a direct local folder.
#[cfg(all(windows, test))]
fn checked_git_metadata(root: &Path) -> Result<(), String> {
    let home = safe_git_home()?;
    checked_git_metadata_with_home(root, &home)
}

#[cfg(all(windows, test))]
fn checked_git_metadata_with_home(root: &Path, home: &Path) -> Result<(), String> {
    checked_git_root(root)?;
    if !checked_git_marker(root)? {
        return Err("Local Git inspection found no .git entry in this project.".to_string());
    }
    let marker = root.join(".git");
    let marker_metadata = fs::symlink_metadata(&marker)
        .map_err(|_| "Local Git inspection couldn't inspect .git again.".to_string())?;
    let git_dir = if marker_metadata.is_dir() {
        checked_git_directory(&marker)?
    } else if marker_metadata.is_file() {
        let pointer = git_text_file(&marker, 4096)?.ok_or_else(|| {
            "Local Git inspection couldn't read this worktree's .git file.".to_string()
        })?;
        let target = pointer
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("gitdir: ")
            .ok_or_else(|| "Local Git inspection found an invalid .git pointer.".to_string())?;
        checked_git_indirect_directory(root, target)?
    } else {
        return Err("Local Git inspection found an unsupported .git entry.".to_string());
    };
    let common_dir = match git_text_file(&git_dir.join("commondir"), 4096)? {
        Some(pointer) => checked_git_indirect_directory(&git_dir, pointer.trim())?,
        None => git_dir.clone(),
    };
    let mut configs = HashSet::new();
    for config in [common_dir.join("config"), git_dir.join("config.worktree")] {
        checked_git_config(&config, home, 0, &mut configs, &mut HashSet::new())?;
    }
    let mut visited = HashSet::new();
    checked_git_objects(&common_dir.join("objects"), 0, &mut visited)
}

#[cfg(windows)]
fn checked_git_directory(path: &Path) -> Result<PathBuf, String> {
    crate::validate_external_local_drive(path)?;
    hangar_fs::validate_local_scan_root(path).map_err(|_| {
        "Local Git inspection won't read a linked, remote or online-only Git directory.".to_string()
    })?;
    crate::standalone_doc::plain_spelling(path.to_path_buf())
        .map_err(|_| "Local Git inspection found an unusual Git directory spelling.".to_string())
}

/// Resolve `..` by spelling alone. Git's legitimate `commondir` in a linked worktree is `../..`;
/// resolution must finish on a direct local drive before any filesystem probe.
#[cfg(windows)]
fn checked_git_indirect_directory(base: &Path, text: &str) -> Result<PathBuf, String> {
    let resolved = lexical_git_indirection(base, text)?;
    checked_git_directory(&resolved)
}

#[cfg(windows)]
fn lexical_git_indirection(base: &Path, text: &str) -> Result<PathBuf, String> {
    if text.is_empty()
        || text.contains(['\0', '\n', '\r'])
        || text.starts_with(r"\\")
        || text.starts_with("//")
    {
        return Err("Local Git inspection found an unsafe Git directory pointer.".to_string());
    }
    let raw = Path::new(text);
    if raw.has_root() && !raw.is_absolute() {
        return Err("Local Git inspection found an unsafe Git directory pointer.".to_string());
    }
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        base.join(raw)
    };
    let mut components = Vec::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if matches!(components.last(), Some(Component::Normal(_))) => {
                components.pop();
            }
            Component::ParentDir => {
                return Err("Local Git inspection found a Git pointer above its drive.".to_string());
            }
            other => components.push(other),
        }
    }
    let resolved: PathBuf = components.iter().map(|part| part.as_os_str()).collect();
    Ok(resolved)
}

#[cfg(windows)]
fn safe_git_home() -> Result<PathBuf, String> {
    for name in ["HOME", "USERPROFILE"] {
        if let Some(raw) = std::env::var_os(name) {
            let path = PathBuf::from(raw);
            if crate::validate_external_local_drive(&path).is_ok()
                && hangar_fs::validate_local_scan_root(&path).is_ok()
            {
                return Ok(path);
            }
        }
    }
    Err("Local Git inspection couldn't verify this PC's home folder.".to_string())
}

#[cfg(all(windows, test))]
fn git_text_file(path: &Path, cap: u64) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Local Git inspection couldn't inspect a Git metadata file.".to_string()),
        Ok(metadata) if !metadata.is_file() => {
            Err("Local Git inspection found an unexpected Git metadata entry.".to_string())
        }
        Ok(_) => hangar_fs::read_local_text_no_recall(path, cap)
            .map(Some)
            .map_err(|_| {
                "Local Git inspection couldn't safely read a Git metadata file.".to_string()
            }),
    }
}

#[cfg(all(windows, test))]
fn checked_git_config(
    config: &Path,
    home: &Path,
    depth: usize,
    visited: &mut HashSet<String>,
    active: &mut HashSet<String>,
) -> Result<(), String> {
    if depth > 8 || visited.len() >= 32 {
        return Err("Local Git inspection found too many included config files.".to_string());
    }
    crate::validate_external_local_drive(config)?;
    hangar_fs::validate_local_content_ancestors(config).map_err(|_| {
        "Local Git inspection won't read a config through a link or online-only folder.".to_string()
    })?;
    let config = crate::standalone_doc::plain_spelling(config.to_path_buf())
        .map_err(|_| "Local Git inspection found an unusual config path.".to_string())?;
    let key = crate::comparable_local_path(&config);
    if active.contains(&key) {
        return Err("Local Git inspection found a cycle of included config files.".to_string());
    }
    if visited.contains(&key) {
        return Ok(());
    }
    let Some(contents) = git_text_file(&config, 1024 * 1024)? else {
        return Ok(());
    };
    active.insert(key.clone());
    for include in git_config_includes(&contents)? {
        let include_path = checked_git_include_path(
            config
                .parent()
                .ok_or_else(|| "Git config has no folder.".to_string())?,
            &include,
            home,
        )?;
        checked_git_config(&include_path, home, depth + 1, visited, active)?;
    }
    active.remove(&key);
    visited.insert(key);
    Ok(())
}

#[cfg(windows)]
fn checked_git_include_path(base: &Path, value: &str, home: &Path) -> Result<PathBuf, String> {
    if value.starts_with("%(")
        || (value.starts_with('~') && !value.starts_with("~/") && !value.starts_with(r"~\"))
    {
        return Err("Local Git inspection found an ambiguous config include path.".to_string());
    }
    let path = if value.starts_with("~/") || value.starts_with(r"~\") {
        lexical_git_indirection(home, &value[2..])?
    } else {
        lexical_git_indirection(base, value)?
    };
    crate::validate_external_local_drive(&path)?;
    hangar_fs::validate_local_content_ancestors(&path).map_err(|_| {
        "Local Git inspection won't include a config through a link or online-only folder."
            .to_string()
    })?;
    crate::standalone_doc::plain_spelling(path)
        .map_err(|_| "Local Git inspection found an unusual config include path.".to_string())
}

/// Parse only the path key in Git's include/includeIf sections. Unsupported quoting or
/// continuations fail closed; accepting a different spelling from Git would be unsafe.
#[cfg(windows)]
fn git_config_includes(contents: &str) -> Result<Vec<String>, String> {
    // Git skips a byte-order mark; the first section would go unseen here.
    if contents.starts_with('\u{feff}') {
        return Err("Local Git inspection found an ambiguous config section.".to_string());
    }
    let mut in_include = false;
    let mut includes = Vec::new();
    for line in contents.lines() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        // Git joins this line with the next one, which would then be read here as a section
        // or a key of its own.
        if line.bytes().rev().take_while(|byte| *byte == b'\\').count() % 2 == 1 {
            return Err("Local Git inspection found a config line that continues.".to_string());
        }
        if let Some(header) = line.strip_prefix('[') {
            let end = header.find(']').ok_or_else(|| {
                "Local Git inspection found an ambiguous config section.".to_string()
            })?;
            let name = header[..end].trim().to_ascii_lowercase();
            in_include = name.starts_with("include");
            let rest = header[end + 1..].trim_start();
            if !rest.is_empty() && !rest.starts_with(['#', ';']) {
                return Err("Local Git inspection found an ambiguous config section.".to_string());
            }
            continue;
        }
        if !in_include {
            continue;
        }
        let (key, raw_value) = line
            .split_once('=')
            .ok_or_else(|| "Local Git inspection found an ambiguous config include.".to_string())?;
        if key.trim().eq_ignore_ascii_case("path") {
            includes.push(git_config_include_value(raw_value)?);
        }
    }
    Ok(includes)
}

#[cfg(windows)]
fn git_config_include_value(raw: &str) -> Result<String, String> {
    let raw = raw.trim_start();
    let value = if let Some(quoted) = raw.strip_prefix('"') {
        let mut result = String::new();
        let mut chars = quoted.char_indices();
        let end = loop {
            let (index, character) = chars.next().ok_or_else(|| {
                "Local Git inspection found an ambiguous quoted include.".to_string()
            })?;
            match character {
                '"' => break index + 1,
                '\\' => match chars.next().map(|(_, escaped)| escaped) {
                    Some('"') => result.push('"'),
                    Some('\\') => result.push('\\'),
                    _ => {
                        return Err(
                            "Local Git inspection found an ambiguous include escape.".to_string()
                        );
                    }
                },
                other => result.push(other),
            }
        };
        let trailing = quoted[end..].trim_start();
        if !trailing.is_empty() && !trailing.starts_with(['#', ';']) {
            return Err("Local Git inspection found an ambiguous quoted include.".to_string());
        }
        result
    } else {
        let unquoted = raw.split(['#', ';']).next().unwrap_or("").trim_end();
        if unquoted.contains(['"', '\\']) {
            return Err("Local Git inspection found an ambiguous include escape.".to_string());
        }
        unquoted.to_string()
    };
    if value.is_empty() || value.contains(['\0', '\n', '\r']) {
        return Err("Local Git inspection found an empty or multiline include.".to_string());
    }
    Ok(value)
}

#[cfg(all(windows, test))]
fn checked_git_objects(
    objects: &Path,
    depth: usize,
    visited: &mut HashSet<String>,
) -> Result<(), String> {
    if depth > 4 {
        return Err("Local Git inspection found too many levels of object alternates.".to_string());
    }
    let objects = checked_git_directory(objects)?;
    if !visited.insert(crate::comparable_local_path(&objects)) {
        return Ok(());
    }
    for child in [objects.join("info"), objects.join("pack")] {
        match fs::symlink_metadata(&child) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                return Err("Local Git inspection couldn't inspect an object folder.".to_string());
            }
            Ok(_) => {
                checked_git_directory(&child)?;
            }
        }
    }
    if let Some(alternates) = git_text_file(&objects.join("info").join("alternates"), 64 * 1024)? {
        for alternate in alternates
            .lines()
            .map(|line| line.trim_end_matches('\r'))
            .filter(|line| !line.is_empty())
        {
            let other = checked_git_indirect_directory(&objects, alternate)?;
            checked_git_objects(&other, depth + 1, visited)?;
        }
    }
    Ok(())
}

/// One path Git may dereference while serving a read-only inspection. The
/// handle is opened without delete sharing; metadata/config/program files also
/// omit write sharing. The path identity is rechecked immediately before and
/// after every Git child, while these handles remain alive.
#[cfg(windows)]
struct PinnedGitEntry {
    path: PathBuf,
    volume_id: String,
    inode_key: String,
    directory: bool,
    handle: fs::File,
}

#[cfg(windows)]
impl PinnedGitEntry {
    fn verify(&self) -> Result<(), String> {
        crate::validate_external_local_drive(&self.path).map_err(|_| git_path_changed())?;
        let identity = hangar_fs::inspect_path_identity(&self.path);
        if identity.inaccessible
            || identity.is_reparse
            || identity.volume_id.as_deref() != Some(self.volume_id.as_str())
            || identity.inode_key.as_deref() != Some(self.inode_key.as_str())
            || !self
                .handle
                .metadata()
                .is_ok_and(|metadata| metadata.is_dir() == self.directory)
        {
            return Err(git_path_changed());
        }
        Ok(())
    }
}

#[cfg(windows)]
fn git_path_changed() -> String {
    "Local Git inspection stopped because a Git path changed or could no longer be pinned safely."
        .to_string()
}

#[cfg(windows)]
fn pin_git_entry(path: &Path, directory: bool) -> Result<PinnedGitEntry, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT,
    };

    crate::validate_external_local_drive(path).map_err(|_| git_path_changed())?;
    let identity = if directory {
        hangar_fs::validate_local_scan_root(path).map(|_| hangar_fs::inspect_path_identity(path))
    } else {
        hangar_fs::validate_local_content_path(path)
    }
    .map_err(|_| git_path_changed())?;
    let (Some(volume_id), Some(inode_key)) =
        (identity.volume_id.clone(), identity.inode_key.clone())
    else {
        return Err(git_path_changed());
    };
    if identity.inaccessible || identity.is_reparse {
        return Err(git_path_changed());
    }

    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_TRAVERSE: u32 = 0x0000_0020;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_OPEN_NO_RECALL: u32 = 0x0010_0000;
    let mut options = fs::OpenOptions::new();
    if directory {
        options
            .access_mode(FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_OPEN_NO_RECALL,
            );
    } else {
        options
            .access_mode(GENERIC_READ | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            // Existing or new writers cannot coexist with this handle. This
            // freezes the exact config/pointer/alternate/program bytes while
            // Git is starting and running.
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
    }
    let handle = options.open(path).map_err(|_| git_path_changed())?;
    let mut opened = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: File owns a valid handle and `opened` is a writable fixed-size
    // structure for GetFileInformationByHandle.
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle() as _, &mut opened) } == 0 {
        return Err(git_path_changed());
    }
    let opened_inode = ((opened.nFileIndexHigh as u64) << 32) | opened.nFileIndexLow as u64;
    if opened.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (opened.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        || opened.dwVolumeSerialNumber.to_string() != volume_id
        || opened_inode.to_string() != inode_key
    {
        return Err(git_path_changed());
    }
    let entry = PinnedGitEntry {
        path: path.to_path_buf(),
        volume_id,
        inode_key,
        directory,
        handle,
    };
    entry.verify()?;
    Ok(entry)
}

#[cfg(windows)]
fn pinned_git_text_file(
    path: &Path,
    cap: u64,
    pins: &mut Vec<PinnedGitEntry>,
) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(git_path_changed()),
        Ok(metadata) if !metadata.is_file() || metadata.len() > cap => {
            return Err("Local Git inspection found an unsupported Git metadata file.".to_string())
        }
        Ok(_) => {}
    }
    if let Some(parent) = path.parent() {
        pins.push(pin_git_entry(parent, true)?);
    }
    let mut pin = pin_git_entry(path, false)?;
    let mut bytes = Vec::new();
    pin.handle
        .read_to_end(&mut bytes)
        .map_err(|_| "Local Git inspection couldn't read pinned Git metadata.".to_string())?;
    pin.handle
        .seek(SeekFrom::Start(0))
        .map_err(|_| "Local Git inspection couldn't reset pinned Git metadata.".to_string())?;
    let text = String::from_utf8(bytes)
        .map_err(|_| "Local Git inspection found non-text Git metadata.".to_string())?;
    pins.push(pin);
    Ok(Some(text))
}

#[cfg(windows)]
fn pin_optional_git_file(
    path: &Path,
    cap: u64,
    pins: &mut Vec<PinnedGitEntry>,
) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(git_path_changed()),
        Ok(metadata) if !metadata.is_file() || metadata.len() > cap => {
            return Err("Local Git inspection found an unsupported Git file.".to_string())
        }
        Ok(_) => {}
    }
    if let Some(parent) = path.parent() {
        pins.push(pin_git_entry(parent, true)?);
    }
    pins.push(pin_git_entry(path, false)?);
    Ok(true)
}

#[cfg(windows)]
fn pinned_git_directory(path: &Path, pins: &mut Vec<PinnedGitEntry>) -> Result<PathBuf, String> {
    let path = checked_git_directory(path)?;
    pins.push(pin_git_entry(&path, true)?);
    Ok(path)
}

#[cfg(windows)]
fn pin_git_config_tree(
    config: &Path,
    home: &Path,
    depth: usize,
    visited: &mut HashSet<String>,
    active: &mut HashSet<String>,
    pins: &mut Vec<PinnedGitEntry>,
) -> Result<(), String> {
    if depth > 8 || visited.len() >= 32 {
        return Err("Local Git inspection found too many included config files.".to_string());
    }
    crate::validate_external_local_drive(config)?;
    let config = crate::standalone_doc::plain_spelling(config.to_path_buf())
        .map_err(|_| "Local Git inspection found an unusual config path.".to_string())?;
    let key = crate::comparable_local_path(&config);
    if active.contains(&key) {
        return Err("Local Git inspection found a cycle of included config files.".to_string());
    }
    if visited.contains(&key) {
        return Ok(());
    }
    let Some(contents) = pinned_git_text_file(&config, 1024 * 1024, pins)? else {
        return Ok(());
    };
    active.insert(key.clone());
    for include in git_config_includes(&contents)? {
        let include_path = checked_git_include_path(
            config
                .parent()
                .ok_or_else(|| "Git config has no folder.".to_string())?,
            &include,
            home,
        )?;
        pin_git_config_tree(&include_path, home, depth + 1, visited, active, pins)?;
    }
    active.remove(&key);
    visited.insert(key);
    Ok(())
}

#[cfg(windows)]
fn pin_git_pack_files(pack: &Path, pins: &mut Vec<PinnedGitEntry>) -> Result<(), String> {
    let entries = fs::read_dir(pack)
        .map_err(|_| "Local Git inspection couldn't inspect the object pack folder.".to_string())?;
    let mut count = 0usize;
    for entry in entries {
        let entry = entry.map_err(|_| {
            "Local Git inspection couldn't inspect an object pack entry.".to_string()
        })?;
        count += 1;
        if count > 4096 {
            return Err("Local Git inspection found too many object pack files.".to_string());
        }
        let file_type = entry.file_type().map_err(|_| {
            "Local Git inspection couldn't inspect an object pack entry.".to_string()
        })?;
        if !file_type.is_file() || file_type.is_symlink() {
            return Err(
                "Local Git inspection found a linked or unusual object pack entry.".to_string(),
            );
        }
        pins.push(pin_git_entry(&entry.path(), false)?);
    }
    Ok(())
}

#[cfg(windows)]
fn pin_git_objects_tree(
    objects: &Path,
    depth: usize,
    visited: &mut HashSet<String>,
    pins: &mut Vec<PinnedGitEntry>,
) -> Result<(), String> {
    if depth > 4 {
        return Err("Local Git inspection found too many levels of object alternates.".to_string());
    }
    let objects = pinned_git_directory(objects, pins)?;
    if !visited.insert(crate::comparable_local_path(&objects)) {
        return Ok(());
    }

    // A loose-object fanout, info or pack directory is itself a possible
    // junction boundary. Validate and pin every existing child directory; the
    // bounded top level normally contains at most 258 entries.
    let mut entries = 0usize;
    for entry in fs::read_dir(&objects)
        .map_err(|_| "Local Git inspection couldn't enumerate the object store.".to_string())?
    {
        let entry = entry
            .map_err(|_| "Local Git inspection couldn't enumerate the object store.".to_string())?;
        entries += 1;
        if entries > 1024 {
            return Err("Local Git inspection found an unusually broad object store.".to_string());
        }
        let kind = entry
            .file_type()
            .map_err(|_| "Local Git inspection couldn't inspect an object entry.".to_string())?;
        if kind.is_symlink() {
            return Err("Local Git inspection found a linked object entry.".to_string());
        }
        if kind.is_dir() {
            let child = pinned_git_directory(&entry.path(), pins)?;
            if child.file_name() == Some(OsStr::new("pack")) {
                pin_git_pack_files(&child, pins)?;
            }
        } else if !kind.is_file() {
            return Err("Local Git inspection found an unusual object entry.".to_string());
        }
    }

    if let Some(alternates) =
        pinned_git_text_file(&objects.join("info").join("alternates"), 64 * 1024, pins)?
    {
        for alternate in alternates
            .lines()
            .map(|line| line.trim_end_matches('\r'))
            .filter(|line| !line.is_empty())
        {
            let other = checked_git_indirect_directory(&objects, alternate)?;
            pin_git_objects_tree(&other, depth + 1, visited, pins)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
struct PinnedGitMetadata {
    pins: Vec<PinnedGitEntry>,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

#[cfg(windows)]
fn pin_git_metadata(root: &Path, home: &Path) -> Result<PinnedGitMetadata, String> {
    let mut pins = Vec::new();
    pins.push(pin_git_entry(root, true)?);
    pins.push(pin_git_entry(home, true)?);
    let marker = root.join(".git");
    let marker_metadata = fs::symlink_metadata(&marker)
        .map_err(|_| "Local Git inspection couldn't inspect .git again.".to_string())?;
    let git_dir = if marker_metadata.is_dir() {
        pinned_git_directory(&marker, &mut pins)?
    } else if marker_metadata.is_file() {
        let pointer = pinned_git_text_file(&marker, 4096, &mut pins)?.ok_or_else(|| {
            "Local Git inspection couldn't read this worktree's .git file.".to_string()
        })?;
        let target = pointer
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("gitdir: ")
            .ok_or_else(|| "Local Git inspection found an invalid .git pointer.".to_string())?;
        let resolved = lexical_git_indirection(root, target)?;
        pinned_git_directory(&resolved, &mut pins)?
    } else {
        return Err("Local Git inspection found an unsupported .git entry.".to_string());
    };
    let common_dir = match pinned_git_text_file(&git_dir.join("commondir"), 4096, &mut pins)? {
        Some(pointer) => {
            let resolved = lexical_git_indirection(&git_dir, pointer.trim())?;
            pinned_git_directory(&resolved, &mut pins)?
        }
        None => git_dir.clone(),
    };
    let mut configs = HashSet::new();
    for config in [common_dir.join("config"), git_dir.join("config.worktree")] {
        pin_git_config_tree(
            &config,
            home,
            0,
            &mut configs,
            &mut HashSet::new(),
            &mut pins,
        )?;
    }
    let mut objects = HashSet::new();
    pin_git_objects_tree(&common_dir.join("objects"), 0, &mut objects, &mut pins)?;

    // Pin the mutable files that select the index and current revision when
    // present. Missing optional files remain absent from the manifest; every
    // Git command gets a fresh complete preflight.
    let _ = pin_optional_git_file(&git_dir.join("index"), 512 * 1024 * 1024, &mut pins)?;
    for head_file in [git_dir.join("HEAD"), common_dir.join("HEAD")] {
        if let Some(head) = pinned_git_text_file(&head_file, 4096, &mut pins)? {
            if let Some(reference) = head.trim().strip_prefix("ref: ") {
                let reference_path = Path::new(reference);
                if reference_path.is_absolute()
                    || reference_path
                        .components()
                        .any(|component| !matches!(component, Component::Normal(_)))
                {
                    return Err("Local Git inspection found an unsafe HEAD reference.".to_string());
                }
                let _ =
                    pinned_git_text_file(&common_dir.join(reference_path), 1024 * 1024, &mut pins)?;
            }
        }
    }
    let _ = pinned_git_text_file(&common_dir.join("packed-refs"), 64 * 1024 * 1024, &mut pins)?;
    // Smaller files Git also opens by name: a link in their place would lead it elsewhere.
    for (name, cap) in [
        ("info/exclude", 4 * 1024 * 1024),
        ("info/attributes", 4 * 1024 * 1024),
        ("info/grafts", 4 * 1024 * 1024),
        ("shallow", 64 * 1024 * 1024),
        ("objects/info/commit-graph", 2 * 1024 * 1024 * 1024),
    ] {
        let _ = pin_optional_git_file(&common_dir.join(name), cap, &mut pins)?;
    }
    // The split commit graph is a folder of its own, and a split index names its other half
    // by its hash: both are found by looking, so what is there now is what gets held.
    let commit_graphs = common_dir.join("objects/info/commit-graphs");
    if fs::symlink_metadata(&commit_graphs).is_ok() {
        pins.push(pin_git_entry(&commit_graphs, true)?);
        for name in git_names_in(&commit_graphs)? {
            let _ = pin_optional_git_file(
                &commit_graphs.join(name),
                2 * 1024 * 1024 * 1024,
                &mut pins,
            )?;
        }
    }
    for name in git_names_in(&git_dir)? {
        if name.to_string_lossy().starts_with("sharedindex.") {
            let _ = pin_optional_git_file(&git_dir.join(name), 512 * 1024 * 1024, &mut pins)?;
        }
    }
    Ok(PinnedGitMetadata {
        pins,
        git_dir,
        common_dir,
    })
}

/// The names in one of Git's own folders (already held, so it is a real local folder).
fn git_names_in(folder: &Path) -> Result<Vec<std::ffi::OsString>, String> {
    const MOST: usize = 10_000;
    let unreadable = |_| "Local Git inspection couldn't list a Git folder.".to_string();
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).map_err(unreadable)? {
        if names.len() >= MOST {
            return Err("Local Git inspection found a Git folder with too many files.".to_string());
        }
        names.push(entry.map_err(unreadable)?.file_name());
    }
    Ok(names)
}

fn checked_git_marker(root: &Path) -> Result<bool, String> {
    let marker = root.join(".git");
    match fs::symlink_metadata(&marker) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "Local Git inspection couldn't check .git ({error})."
        )),
        Ok(_) => hangar_fs::validate_local_content_path(&marker)
            .map(|_| true)
            .map_err(|_| {
                "Local Git inspection won't open a linked or online-only .git location.".to_string()
            }),
    }
}

/// Git inspection is read-only only when the program being started really is Git. A bare
/// `git` name lets Windows search the current directory and inherited PATH, either of which
/// can point inside the project being inspected. Keep the executable and the PATH passed to
/// it outside that project and on direct, non-reparse local paths.
#[cfg(windows)]
fn safe_git_search_folder(folder: &Path, project_root: &Path) -> Option<PathBuf> {
    if !folder.is_absolute()
        || folder.as_os_str().to_string_lossy().contains('"')
        || crate::validate_external_local_drive(folder).is_err()
        || hangar_fs::validate_local_scan_root(folder).is_err()
    {
        return None;
    }
    let plain = crate::standalone_doc::plain_spelling(folder.to_path_buf()).ok()?;
    if crate::local_path_is_within(&plain, project_root) {
        return None;
    }
    let project_identity = hangar_fs::inspect_path_identity(project_root);
    if let (Some(volume_id), Some(inode_key)) = (
        project_identity.volume_id.as_ref(),
        project_identity.inode_key.as_ref(),
    ) {
        if plain.ancestors().any(|ancestor| {
            let identity = hangar_fs::inspect_path_identity(ancestor);
            identity.volume_id.as_ref() == Some(volume_id)
                && identity.inode_key.as_ref() == Some(inode_key)
        }) {
            return None;
        }
    }
    Some(plain)
}

#[cfg(windows)]
fn safe_git_search_folders(project_root: &Path, path: Option<&OsStr>) -> Vec<PathBuf> {
    let mut candidates = path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    // A normal Git for Windows installation remains usable even when this app was started
    // before its installer updated PATH. Environment values are filtered like PATH entries.
    for variable in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Some(base) = std::env::var_os(variable) {
            candidates.push(PathBuf::from(&base).join("Git").join("cmd"));
            candidates.push(PathBuf::from(base).join("Git").join("bin"));
        }
    }
    let mut folders = Vec::new();
    let mut seen = HashSet::new();
    for candidate in candidates {
        if let Some(folder) = safe_git_search_folder(&candidate, project_root) {
            if seen.insert(crate::comparable_local_path(&folder)) {
                folders.push(folder);
            }
        }
    }
    folders
}

#[cfg(windows)]
fn verified_git_executable(folders: &[PathBuf]) -> Option<PathBuf> {
    folders
        .iter()
        .map(|folder| folder.join("git.exe"))
        .find(|candidate| {
            hangar_fs::validate_local_content_path(candidate).is_ok()
                && fs::symlink_metadata(candidate).is_ok_and(|metadata| metadata.is_file())
        })
}

#[cfg(windows)]
struct SafeGitProgram {
    executable: PathBuf,
    path: OsString,
    home: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    pins: Vec<PinnedGitEntry>,
}

#[cfg(windows)]
impl SafeGitProgram {
    fn verify(&self) -> Result<(), String> {
        for pin in &self.pins {
            pin.verify()?;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn safe_git_program(project_root: &Path) -> Result<SafeGitProgram, String> {
    let home = safe_git_home()?;
    let metadata = pin_git_metadata(project_root, &home)?;
    let mut pins = metadata.pins;
    let folders = safe_git_search_folders(project_root, std::env::var_os("PATH").as_deref());
    let executable = verified_git_executable(&folders).ok_or_else(|| NO_GIT_PROGRAM.to_string())?;
    let executable_folder = executable.parent().ok_or_else(|| {
        "Git changes couldn't be read: Git has no installation folder.".to_string()
    })?;
    pins.push(pin_git_entry(executable_folder, true)?);
    pins.push(pin_git_entry(&executable, false)?);
    // These commands are internal Git plumbing and need no helper from the
    // inherited PATH. Keep only the exact executable directory, which is also
    // pinned, so a second program or DLL search cannot drift into a user or
    // project-controlled PATH entry.
    let path = std::env::join_paths([executable_folder])
        .map_err(|_| "Git changes couldn't be read: the safe PATH is invalid.".to_string())?;
    let program = SafeGitProgram {
        executable,
        path,
        home,
        git_dir: metadata.git_dir,
        common_dir: metadata.common_dir,
        pins,
    };
    program.verify()?;
    Ok(program)
}

fn valid_git_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Standard input for `cat-file --batch`/`--batch-check`: one or more lines, each a
/// valid object id and nothing else. A `<rev>:<path>` line would read any file's
/// history, private and protected ones included, so the runner checks it itself.
fn only_object_ids(input: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(input) else {
        return false;
    };
    let Some(lines) = text.strip_suffix('\n') else {
        return false;
    };
    !lines.is_empty() && lines.split('\n').all(valid_git_oid)
}

fn require_read_only_git_command(args: &[&str], input: Option<&[u8]>) -> Result<(), String> {
    let Some(subcommand) = args.first().copied() else {
        return Err("Local Git inspection refused an empty command.".to_string());
    };
    let allowed = match args {
        // Only the batch reads take standard input, and only object ids.
        ["cat-file", "--batch-check"] | ["cat-file", "--batch"] => {
            input.is_some_and(only_object_ids)
        }
        _ if input.is_some() => false,
        ["rev-parse", "--verify", "HEAD"] => true,
        ["ls-files", "--stage", "-z"] | ["ls-files", "--others", "--exclude-standard", "-z"] => {
            true
        }
        ["ls-tree", "-r", "-z", oid] | ["cat-file", "blob", oid] | ["cat-file", "-s", oid] => {
            valid_git_oid(oid)
        }
        _ => false,
    };
    if allowed {
        return Ok(());
    }
    Err(format!(
        "Local Git inspection refused the non-read-only '{subcommand}' command."
    ))
}

/// Git prepared once for one read: the verified git.exe and the pinned `.git` folders.
/// Preparing takes a moment (the executable and every pin are checked); each command
/// after that only re-verifies the pins before and after it runs, and the
/// pins stay held for the whole read.
struct GitSession {
    #[cfg(windows)]
    program: SafeGitProgram,
}

fn git_session(root: &Path) -> Result<GitSession, String> {
    #[cfg(windows)]
    {
        Ok(GitSession {
            program: safe_git_program(root)?,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        Ok(GitSession {})
    }
}

#[cfg(test)]
fn run_git(root: &Path, args: &[&str]) -> Result<BoundedCommandOutput, String> {
    run_git_in(&git_session(root)?, root, args)
}

fn run_git_in(
    session: &GitSession,
    root: &Path,
    args: &[&str],
) -> Result<BoundedCommandOutput, String> {
    let (bytes, truncated) = run_git_bytes_in(session, root, args, None, GIT_OUTPUT_CAP)?;
    Ok(BoundedCommandOutput {
        text: String::from_utf8(bytes)
            .map_err(|_| "Git's answer wasn't readable text.".to_string())?,
        truncated,
    })
}

/// [`run_git_in`] with raw output bytes, an output cap, and optionally `input` written to
/// Git's standard input (only object ids the caller checked, for `cat-file --batch`).
fn run_git_bytes_in(
    session: &GitSession,
    root: &Path,
    args: &[&str],
    input: Option<Vec<u8>>,
    output_cap: usize,
) -> Result<(Vec<u8>, bool), String> {
    require_read_only_git_command(args, input.as_deref())?;
    #[cfg(not(windows))]
    let _ = session;
    #[cfg(windows)]
    let git_program = &session.program;
    // Reused across commands: prove nothing pinned changed before this one starts.
    #[cfg(windows)]
    git_program.verify()?;
    #[cfg(windows)]
    let mut command = Command::new(&git_program.executable);
    #[cfg(not(windows))]
    let mut command = Command::new("git");
    // Do not inherit a caller's object store, config injection, trace destinations or helpers.
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(name);
        }
    }
    #[cfg(windows)]
    command
        // Load Git and its DLLs with a trusted working directory. Git changes into the
        // project only after it starts, via -C, rather than while Windows creates it.
        .arg("-C")
        .arg(root)
        .current_dir(git_program.executable.parent().ok_or_else(|| {
            "Git changes couldn't be read: Git has no installation folder.".to_string()
        })?)
        // `~/` in repository-local config must mean the same checked home folder during
        // preflight and during Git's own include expansion.
        .env("HOME", &git_program.home)
        .env("PATH", &git_program.path)
        // Bind repository discovery to the exact directories whose handles are
        // already held. A new/replaced `.git` pointer or `commondir` file after
        // preflight cannot redirect this child.
        .env("GIT_DIR", &git_program.git_dir)
        .env("GIT_COMMON_DIR", &git_program.common_dir)
        .env("GIT_WORK_TREE", root);
    #[cfg(not(windows))]
    command.current_dir(root);
    command
        .arg("--no-pager")
        .arg("--work-tree")
        .arg(root)
        // Repository-local config is untrusted input. Disable executable helpers before Git
        // reads the index or working tree.
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "extensions.worktreeConfig=false",
        ])
        .args(args)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_ATTR_SOURCE")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_DIFF_OPTS")
        .env_remove("GIT_EXTERNAL_DIFF")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Git changes couldn't be read ({error})."))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Git's output couldn't be read.".to_string())?;
    // Written on its own thread, so a Git that answers while it still reads never waits
    // on us; closing stdin ends its input.
    let writer = match (input, child.stdin.take()) {
        (Some(input), Some(mut stdin)) => Some(thread::spawn(move || {
            use std::io::Write as _;
            let _ = stdin.write_all(&input);
        })),
        _ => None,
    };
    let reader = thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = [0u8; 16 * 1024];
        let mut truncated = false;
        loop {
            let read = stdout.read(&mut buffer).unwrap_or(0);
            if read == 0 {
                break;
            }
            let remaining = output_cap.saturating_sub(kept.len());
            let copy = read.min(remaining);
            kept.extend_from_slice(&buffer[..copy]);
            truncated |= copy < read;
        }
        (kept, truncated)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("Git status couldn't be read ({error})."))?
        {
            break status;
        }
        if started.elapsed() >= GIT_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            if let Some(writer) = writer {
                let _ = writer.join();
            }
            #[cfg(windows)]
            git_program.verify()?;
            return Err(
                "Git took longer than 8 seconds to answer, so Code Hangar stopped asking."
                    .to_string(),
            );
        }
        // Most commands end within a few tens of milliseconds: look often at first, so a
        // read of many blobs doesn't wait long after each one.
        let pause = if started.elapsed() < Duration::from_millis(200) {
            2
        } else {
            20
        };
        thread::sleep(Duration::from_millis(pause));
    };
    let (bytes, truncated) = reader
        .join()
        .map_err(|_| "Code Hangar stopped reading Git's answer unexpectedly.".to_string())?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    #[cfg(windows)]
    git_program.verify()?;
    if !status.success() {
        return Err("Git couldn't read this project folder.".to_string());
    }
    Ok((bytes, truncated))
}

fn reconcile_git_change_set(change_set: &mut SessionChangeSet) {
    for file in &mut change_set.files {
        let observed = SessionFileReality {
            status: "applied".to_string(),
            label: "In the project folder now".to_string(),
            note: "Read from Git's view of the project folder as it is now.".to_string(),
            observed_ms: system_time_ms(SystemTime::now()),
        };
        for edit in &mut file.edits {
            edit.reality = Some(observed.clone());
        }
        file.reality = Some(observed);
    }
}

fn reconcile_change_set(change_set: &mut SessionChangeSet, paths: &ProjectPaths) {
    for file in &mut change_set.files {
        file.reality = Some(compare_file_change(paths, file));
        // An AI tool may record a file by its full path; inside the project it is shown
        // like every other file, relative to the project.
        if let Some(relative) = project_relative_path(paths.root(), &file.path) {
            file.path = relative;
        }
    }
}

/// `path` relative to `project_root`, with forward slashes, when it is a full path inside
/// it (Windows spelling: either slash, any letter case). `None` otherwise.
fn project_relative_path(project_root: &Path, path: &str) -> Option<String> {
    let normalize = |text: &str| text.replace('/', "\\");
    let candidate = normalize(path);
    if !Path::new(&candidate).is_absolute() {
        return None;
    }
    let root = normalize(&project_root.to_string_lossy());
    let root = root.trim_end_matches('\\');
    let prefix = candidate.get(..root.len())?;
    if !prefix.eq_ignore_ascii_case(root) || candidate.as_bytes().get(root.len()) != Some(&b'\\') {
        return None;
    }
    let rest = candidate[root.len() + 1..].trim_matches('\\');
    (!rest.is_empty()).then(|| rest.replace('\\', "/"))
}

#[cfg(test)]
mod project_relative_path_tests {
    use super::project_relative_path;
    use std::path::Path;

    #[test]
    fn a_full_path_inside_the_project_is_shown_relative() {
        let root = Path::new(r"C:\Users\me\Projects\notes-app");
        assert_eq!(
            project_relative_path(root, r"c:\users\me\projects\notes-app\docs\api.md").as_deref(),
            Some("docs/api.md")
        );
        assert_eq!(
            project_relative_path(root, "C:/Users/me/Projects/notes-app/src/list.ts").as_deref(),
            Some("src/list.ts")
        );
        assert_eq!(project_relative_path(root, "docs/api.md"), None);
        assert_eq!(
            project_relative_path(root, r"C:\Users\me\Projects\notes-app2\x.md"),
            None
        );
        assert_eq!(project_relative_path(root, r"D:\other\x.md"), None);
    }
}

/// Notes in Git changes about to be saved which files have other names (hard links) now: their
/// text was read from the disk. A file that is gone has only what the project's own Git history
/// holds, and a conversation's changes are the conversation's own text, wherever the file is.
fn note_other_names(git_changes: &mut SessionChangeSet, paths: &ProjectPaths) {
    for file in &mut git_changes.files {
        file.had_other_names = paths
            .check(&file.path)
            .and_then(|(_, identity)| identity)
            .is_some_and(|identity| !matches!(identity.link_count, Some(0 | 1)));
    }
}

fn ledger_safe_change_set(change_set: &SessionChangeSet, paths: &ProjectPaths) -> SessionChangeSet {
    let mut safe = change_set.clone();
    let mut excluded_edits = 0u64;
    safe.files.retain(|file| {
        let Some(target) = paths.authorized(&file.path) else {
            excluded_edits += file.edits.len() as u64;
            return false;
        };
        let relative = target.strip_prefix(paths.root()).unwrap_or(&target);
        let relative_text = relative.to_string_lossy();
        let allowed = !hangar_protect::is_sensitive_path(&relative_text)
            && hangar_protect::protected_level_for_path(&relative_text).is_none()
            && !hangar_protect::is_heavy_or_protected_container_path(&relative_text);
        if !allowed {
            excluded_edits += file.edits.len() as u64;
        }
        allowed
    });
    safe.edit_count = safe.files.iter().map(|file| file.edits.len() as u64).sum();
    safe.added_lines = safe.files.iter().map(|file| file.added_lines).sum();
    safe.removed_lines = safe.files.iter().map(|file| file.removed_lines).sum();
    safe.omitted_records = safe.omitted_records.saturating_add(excluded_edits);
    safe
}

fn compare_file_change(
    paths: &ProjectPaths,
    change: &mut hangar_core::SessionFileChange,
) -> SessionFileReality {
    let Some((target, entry)) = paths.check(&change.path) else {
        return set_all_edit_realities(
            change,
            reality(
                "unverified",
                "Couldn't check",
                "Code Hangar can't confirm the recorded path is inside this project, so it didn't check it.",
            ),
        );
    };
    // What the check itself saw. Asking again by path could follow a link put there since.
    let Some(entry) = entry else {
        return set_all_edit_realities(
            change,
            reality(
                "file_missing",
                "File is gone",
                "The file isn't at this path in the project any more.",
            ),
        );
    };
    let relative = target.strip_prefix(paths.root()).unwrap_or(&target);
    let relative_text = relative.to_string_lossy();
    if hangar_protect::is_sensitive_path(&relative_text)
        || hangar_protect::protected_level_for_path(&relative_text).is_some()
    {
        return set_all_edit_realities(
            change,
            reality(
                "unverified",
                "Couldn't check: private file",
                "Code Hangar didn't open this private or protected file to check it.",
            ),
        );
    }
    let Some(size) = entry.size_apparent else {
        return set_all_edit_realities(
            change,
            reality(
                "unverified",
                "Couldn't check",
                "Code Hangar couldn't look at the file as it is now.",
            ),
        );
    };
    if size > REALITY_READ_CAP {
        return set_all_edit_realities(
            change,
            reality(
                "unverified",
                "Couldn't check: too large",
                "The file is too large to check here.",
            ),
        );
    }
    let content = match hangar_fs::read_local_text_no_recall(&target, REALITY_READ_CAP) {
        Ok(content) => content.replace("\r\n", "\n"),
        Err(_) => {
            return set_all_edit_realities(
                change,
                reality(
                    "unverified",
                    "Couldn't check",
                    "The file isn't plain text Code Hangar can read.",
                ),
            )
        }
    };
    let mut statuses = Vec::new();
    for edit in &mut change.edits {
        let observed = compare_edit_content(&content, edit);
        statuses.push(observed.status.clone());
        edit.reality = Some(observed);
    }
    let Some(first) = change.edits.first().and_then(|edit| edit.reality.clone()) else {
        return reality(
            "unverified",
            "Couldn't check",
            "No recorded edits for this file to check.",
        );
    };
    if statuses.iter().all(|status| status == &statuses[0]) {
        first
    } else {
        reality(
            "drifted",
            "Mixed",
            "The recorded edits in this file don't all match the same way. See each edit.",
        )
    }
}

fn compare_edit_content(
    content: &str,
    edit: &hangar_core::SessionChangeEdit,
) -> SessionFileReality {
    // The recorded edit was masked when it was read (session_changes
    // `mask_hunk_lines`): compare it with the file masked the same way. The
    // masked file text is only compared here and never leaves this function.
    let masked_edit = edit.hunks.iter().any(|hunk| {
        hunk.lines
            .iter()
            .any(|line| line.content.contains(crate::secret_masking::MASK))
    });
    let masked_content;
    let content = if masked_edit {
        masked_content = crate::redact_secrets(content).0;
        masked_content.as_str()
    } else {
        content
    };
    let mut applied = 0usize;
    let mut reverted = 0usize;
    let mut comparable = 0usize;
    // Hunks whose text before and after read the same (only a hidden secret
    // changed): nothing to tell them apart by.
    let mut undecidable = 0usize;
    for hunk in &edit.hunks {
        let after = hunk
            .lines
            .iter()
            .filter(|line| line.kind != "removed" && line.kind != "note")
            .map(|line| line.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let before = hunk
            .lines
            .iter()
            .filter(|line| line.kind != "added" && line.kind != "note")
            .map(|line| line.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if after.trim().is_empty() && before.trim().is_empty() {
            continue;
        }
        comparable += 1;
        if after == before {
            undecidable += 1;
            continue;
        }
        let after_empty = after.trim().is_empty();
        let before_empty = before.trim().is_empty();
        let after_found = !after_empty && content.contains(&after);
        let before_found = !before_empty && content.contains(&before);
        // A recorded edit is one hunk of all the old lines and all the
        // new ones. When one side holds the other (an insertion that keeps
        // its anchor, a deletion that keeps some of the text) finding the
        // larger side says everything, and the smaller is always found with
        // it; when the new side is empty (a pure deletion), only the old side
        // can be looked for.
        if !before_empty && after.contains(&before) {
            if after_found {
                applied += 1;
            } else if before_found {
                reverted += 1;
            }
        } else if after_empty || before.contains(&after) {
            if before_found {
                reverted += 1;
            } else if after_empty || after_found {
                applied += 1;
            }
        } else if after_found && !before_found {
            applied += 1;
        } else if before_found && !after_found {
            reverted += 1;
        }
    }
    if comparable == 0 {
        return reality(
            "unverified",
            "Couldn't check",
            "The conversation records an edit, but not enough of the text before and after it to check it.",
        );
    }
    if undecidable == comparable {
        return reality(
            "unverified",
            "Couldn't check",
            "The only change in this edit is to a secret Code Hangar hides, so the text before and after it reads the same.",
        );
    }
    let decided = comparable - undecidable;
    if applied == decided {
        reality(
            "applied",
            "Still in the file",
            "Where this edit changed the file, it still reads as it did right after the edit, so the edit looks like it's still there.",
        )
    } else if reverted == decided {
        reality(
            "reverted",
            "Looks undone",
            "The old text is back and the new text is gone, so the edit looks undone.",
        )
    } else {
        reality(
            "drifted",
            "Changed again since",
            "The file matches neither the text before this edit nor the text after it, so it changed again since. This is only a comparison, not a suggested fix.",
        )
    }
}

fn set_all_edit_realities(
    change: &mut hangar_core::SessionFileChange,
    observed: SessionFileReality,
) -> SessionFileReality {
    for edit in &mut change.edits {
        edit.reality = Some(observed.clone());
    }
    observed
}

/// Where a recorded path points in the project folder, by its spelling alone.
fn recorded_path_in(root: &Path, recorded: &str) -> Option<PathBuf> {
    let recorded_path = Path::new(recorded);
    // Reject lexical parent traversal before walking native ancestors. Without
    // this check, an absolute `root\\..\\outside` spelling can contain the
    // root as a lexical ancestor while filesystem resolution lands elsewhere.
    if recorded_path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return None;
    }
    if recorded_path.is_absolute() {
        return Some(recorded_path.to_path_buf());
    }
    if recorded_path
        .components()
        .any(|part| matches!(part, Component::RootDir | Component::Prefix(_)))
    {
        return None;
    }
    Some(root.join(recorded_path))
}

/// What is at `path` itself, never what a link in its place leads to. `None` when nothing is.
fn entry_identity(path: &Path) -> Option<hangar_core::FileIdentity> {
    fs::symlink_metadata(path)
        .is_ok()
        .then(|| hangar_fs::inspect_path_identity(path))
}

fn is_plain_entry(identity: &hangar_core::FileIdentity) -> bool {
    !identity.inaccessible && !identity.is_reparse && identity.reparse_kind.is_none()
}

pub(crate) fn authorized_change_path(root: &Path, recorded: &str) -> Option<PathBuf> {
    let candidate = recorded_path_in(root, recorded)?;
    // Bind containment first. This local-only identity walk rejects UNC and
    // mapped-drive probes, so an untrusted recorded path cannot make the later
    // ancestor validation contact a remote filesystem or cold-start WSL.
    if !crate::local_path_is_within(&candidate, root) {
        return None;
    }
    // Check every existing ancestor without following a junction or symlink.
    // Textual case-folding is unsafe because NTFS can distinguish `Foo` from
    // `foo` in a case-sensitive directory.
    hangar_fs::validate_local_content_ancestors(&candidate).ok()?;
    entry_identity(&candidate)
        .is_none_or(|identity| is_plain_entry(&identity))
        .then_some(candidate)
}

fn reality(status: &str, label: &str, note: &str) -> SessionFileReality {
    SessionFileReality {
        status: status.to_string(),
        label: label.to_string(),
        note: note.to_string(),
        observed_ms: system_time_ms(SystemTime::now()),
    }
}

fn system_time_ms(value: SystemTime) -> Option<i64> {
    value
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_core::{SessionChangeEdit, SessionDiffHunk, SessionDiffLine, SessionFileChange};

    fn read_git_now(root: &Path) -> Result<SessionChangeSet, String> {
        read_git_change_set(&ProjectPaths::new(root), None, Instant::now, None)
    }

    #[test]
    fn local_git_runner_accepts_only_the_read_only_subcommands() {
        for args in [
            &[
                "ls-tree",
                "-r",
                "-z",
                "0123456789012345678901234567890123456789",
            ][..],
            &["ls-files", "--stage", "-z"][..],
            &["rev-parse", "--verify", "HEAD"][..],
        ] {
            assert!(
                require_read_only_git_command(args, None).is_ok(),
                "{args:?}"
            );
        }
        for subcommand in [
            "diff", "status", "add", "branch", "checkout", "clean", "commit", "fetch", "merge",
            "pull", "push", "rebase", "remote", "reset", "restore", "switch", "tag",
        ] {
            let error = require_read_only_git_command(&[subcommand], None).unwrap_err();
            assert!(error.contains("non-read-only"), "{subcommand}: {error}");
        }
        assert!(require_read_only_git_command(&[], None).is_err());
    }

    /// The batch reads take only object ids on standard input, checked by the
    /// runner itself; a `<rev>:<path>` line, anything else, or no input is refused, and
    /// no other command takes input.
    #[test]
    fn batch_reads_take_only_object_ids_on_standard_input() {
        let oid = "0123456789012345678901234567890123456789";
        let two = format!("{oid}\n{}\n", "a".repeat(64));
        for args in [
            &["cat-file", "--batch"][..],
            &["cat-file", "--batch-check"][..],
        ] {
            assert!(require_read_only_git_command(args, Some(two.as_bytes())).is_ok());
            for input in [
                "HEAD:secret/.env\n".to_string(),
                format!("{oid}\nHEAD:.env\n"),
                format!("{oid}:.env\n"),
                oid.to_string(),
                format!("{oid}\n\n"),
                format!("{oid} extra\n"),
                "\n".to_string(),
                String::new(),
            ] {
                assert!(
                    require_read_only_git_command(args, Some(input.as_bytes())).is_err(),
                    "{input:?}"
                );
            }
            assert!(require_read_only_git_command(args, None).is_err());
        }
        assert!(require_read_only_git_command(&["cat-file", "blob", oid], Some(b"x\n")).is_err());
        assert!(require_read_only_git_command(
            &["ls-files", "--stage", "-z"],
            Some(two.as_bytes())
        )
        .is_err());
    }

    #[cfg(windows)]
    #[test]
    fn git_program_ignores_relative_and_project_local_path_entries() {
        let project = tempfile::tempdir().unwrap();
        let project_bin = project.path().join("bin");
        fs::create_dir(&project_bin).unwrap();
        fs::write(project_bin.join("git.exe"), b"project shadow").unwrap();
        let safe = tempfile::tempdir().unwrap();
        let safe_git = safe.path().join("git.exe");
        fs::write(&safe_git, b"separate installation fixture").unwrap();
        let path = std::env::join_paths([
            PathBuf::from("."),
            project_bin.clone(),
            safe.path().to_path_buf(),
        ])
        .unwrap();
        let folders = safe_git_search_folders(project.path(), Some(path.as_os_str()));
        assert!(!folders.contains(&project_bin));
        assert!(folders.contains(&safe.path().to_path_buf()));
        assert_eq!(verified_git_executable(&folders), Some(safe_git));
    }

    #[cfg(windows)]
    #[test]
    fn git_worktree_indirections_remain_local_and_bounded() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("project");
        let common = base.path().join("common");
        let git_dir = common.join("worktrees").join("one");
        fs::create_dir(&project).unwrap();
        fs::create_dir_all(common.join("objects").join("info")).unwrap();
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(git_dir.join("commondir"), "../..\n").unwrap();
        fs::write(common.join("config"), "[core]\n\tbare = false\n").unwrap();
        let pointer = format!("gitdir: {}\n", git_dir.display());
        fs::write(project.join(".git"), &pointer).unwrap();
        checked_git_metadata(&project).unwrap();

        fs::write(project.join(".git"), "gitdir: \\\\server\\share\\git\n").unwrap();
        assert!(checked_git_metadata(&project).is_err());
        fs::write(project.join(".git"), &pointer).unwrap();

        let other_objects = base.path().join("other-objects");
        fs::create_dir_all(other_objects.join("info")).unwrap();
        fs::write(
            common.join("objects").join("info").join("alternates"),
            format!("{}\r\n", other_objects.display()),
        )
        .unwrap();
        checked_git_metadata(&project).unwrap();

        fs::write(
            common.join("objects").join("info").join("alternates"),
            "\\\\server\\share\\objects\n",
        )
        .unwrap();
        assert!(checked_git_metadata(&project).is_err());
        fs::remove_file(common.join("objects").join("info").join("alternates")).unwrap();

        fs::write(
            common.join("config"),
            "[include]\n\tpath = \\\\server\\share\\config\n",
        )
        .unwrap();
        assert!(checked_git_metadata(&project).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn git_config_includes_allow_local_files_and_refuse_remote_cycles_and_depth() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config");
        let included = folder.path().join("local extra.cfg");
        fs::write(&included, "[core]\n\tbare = false\n").unwrap();
        fs::write(&config, "[include]\n\tpath = \"local extra.cfg\"\n").unwrap();
        let check = || {
            checked_git_config(
                &config,
                folder.path(),
                0,
                &mut HashSet::new(),
                &mut HashSet::new(),
            )
        };
        check().unwrap();

        fs::write(folder.path().join("home.cfg"), "[core]\n\tbare = false\n").unwrap();
        fs::write(
            &config,
            "[includeIf \"gitdir:C:/unrelated/\"]\n\tpath = ~/home.cfg\n",
        )
        .unwrap();
        check().unwrap();

        fs::write(&config, "[include]\n\tpath = //server/share/config\n").unwrap();
        assert!(check().is_err());

        // Two spellings Git reads as an include and a line-by-line reader would miss.
        for hidden in [
            "\u{feff}[include]\n\tpath = //server/share/config\n",
            "[include]\n\tx = a\\\n[core]\n\tpath = //server/share/config\n",
            "[include]\r\n\tx = a\\\r\n[core]\r\n\tpath = //server/share/config\r\n",
        ] {
            fs::write(&config, hidden).unwrap();
            assert!(check().is_err(), "{hidden:?}");
        }
        fs::write(&config, "[alias]\n\tx = a\\\\\n").unwrap();
        check().unwrap();

        fs::write(&config, "[include]\n\tpath = \"local extra.cfg\"\n").unwrap();
        fs::write(&included, "[include]\n\tpath = config\n").unwrap();
        assert!(check().unwrap_err().contains("cycle"));

        fs::write(&config, "[include]\n\tpath = c0\n").unwrap();
        for index in 0..10 {
            fs::write(
                folder.path().join(format!("c{index}")),
                format!("[include]\n\tpath = c{}\n", index + 1),
            )
            .unwrap();
        }
        fs::write(folder.path().join("c10"), "[core]\n\tbare = false\n").unwrap();
        assert!(check().unwrap_err().contains("too many"));
    }

    #[cfg(windows)]
    #[test]
    fn checked_git_reader_keeps_a_real_checkout_working() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = crate_dir.parent().and_then(Path::parent).unwrap();
        // Source archives need not carry .git; when present this exercises the actual local
        // Git installation and, in a managed worktree, its gitdir/commondir pointers.
        if root.join(".git").exists() {
            checked_git_metadata(root).unwrap();
            let program = safe_git_program(root).unwrap();
            assert!(program.executable.is_absolute());
            assert!(!crate::local_path_is_within(&program.executable, root));
            program.verify().unwrap();
            let head = run_git(root, &["rev-parse", "--verify", "HEAD"]).unwrap();
            assert!(valid_git_oid(head.text.trim()));
        }
    }

    #[cfg(windows)]
    #[test]
    fn git_preflight_pins_root_configs_includes_alternates_and_program_bytes() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        let git_dir = root.path().join(".git");
        let config = git_dir.join("config");
        let included = git_dir.join("code-hangar-test.include");
        let original_config = fs::read_to_string(&config).unwrap();
        fs::write(&included, "[core]\n\tbare = false\n").unwrap();
        fs::write(
            &config,
            format!(
                "{original_config}\n[include]\n\tpath = {}\n",
                included.file_name().unwrap().to_string_lossy()
            ),
        )
        .unwrap();
        let alternates = git_dir.join("objects").join("info").join("alternates");
        fs::create_dir_all(alternates.parent().unwrap()).unwrap();
        fs::write(&alternates, b"").unwrap();

        let lease = safe_git_program(root.path()).unwrap();
        lease.verify().unwrap();
        assert!(fs::write(&config, "[core]\n\tbare = true\n").is_err());
        assert!(fs::write(&included, "changed\n").is_err());
        assert!(fs::write(&alternates, "\\\\server\\share\\objects\n").is_err());
        assert!(fs::rename(&git_dir, root.path().join("moved-git")).is_err());
        let program_copy = root.path().join("git-copy.exe");
        fs::copy(&lease.executable, &program_copy).unwrap();
        let program_pin = pin_git_entry(&program_copy, false).unwrap();
        assert!(fs::remove_file(&program_copy).is_err());
        drop(program_pin);
        fs::remove_file(&program_copy).unwrap();
        drop(lease);

        fs::write(&included, "changed after release\n").unwrap();
        fs::write(&alternates, b"").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn git_preflight_rejects_a_reparse_directory_inside_the_object_store() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        let outside = tempfile::tempdir().unwrap();
        let linked = root.path().join(".git").join("objects").join("aa");
        if std::os::windows::fs::symlink_dir(outside.path(), &linked).is_ok() {
            assert!(safe_git_program(root.path()).is_err());
        }
    }

    /// Git finds these by looking in its folders, so a link among them would lead it to a
    /// place nobody was asked about (a network one, say).
    #[cfg(windows)]
    #[test]
    fn git_preflight_holds_split_indexes_and_refuses_linked_commit_graphs() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        let git_dir = root.path().join(".git");
        let shared = git_dir.join("sharedindex.0123");
        fs::write(&shared, b"DIRC").unwrap();
        let info = git_dir.join("objects").join("info");
        let graphs = info.join("commit-graphs");
        fs::create_dir_all(&graphs).unwrap();
        fs::write(graphs.join("graph-01.graph"), b"CGPH").unwrap();
        let lease = safe_git_program(root.path()).unwrap();
        assert!(fs::write(&shared, b"changed").is_err());
        assert!(fs::write(graphs.join("graph-01.graph"), b"changed").is_err());
        assert!(fs::rename(&graphs, info.join("moved")).is_err());
        drop(lease);

        fs::remove_dir_all(&graphs).unwrap();
        let outside = tempfile::tempdir().unwrap();
        if std::os::windows::fs::symlink_dir(outside.path(), &graphs).is_ok() {
            assert!(safe_git_program(root.path()).is_err());
        }
    }

    pub(super) fn change(path: &str) -> SessionFileChange {
        SessionFileChange {
            path: path.to_string(),
            edits: vec![SessionChangeEdit {
                source: "fixture".to_string(),
                summary: "fixture".to_string(),
                provenance: Some("fixture".to_string()),
                confidence: Some("observed".to_string()),
                reality: None,
                request: None,
                hunks: vec![SessionDiffHunk {
                    header: "@@ -1 +1 @@".to_string(),
                    old_start: Some(1),
                    new_start: Some(1),
                    lines: vec![
                        SessionDiffLine {
                            kind: "removed".to_string(),
                            content: "old".to_string(),
                            old_line: Some(1),
                            new_line: None,
                        },
                        SessionDiffLine {
                            kind: "added".to_string(),
                            content: "new".to_string(),
                            old_line: None,
                            new_line: Some(1),
                        },
                    ],
                }],
                added_lines: 1,
                removed_lines: 1,
            }],
            added_lines: 1,
            removed_lines: 1,
            reality: None,
            had_other_names: false,
        }
    }

    #[test]
    fn comparison_distinguishes_applied_reverted_drifted_and_missing() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("applied.txt"), "new\n").unwrap();
        fs::write(root.path().join("reverted.txt"), "old\n").unwrap();
        fs::write(root.path().join("drifted.txt"), "different\n").unwrap();
        for (path, expected) in [
            ("applied.txt", "applied"),
            ("reverted.txt", "reverted"),
            ("drifted.txt", "drifted"),
            ("missing.txt", "file_missing"),
        ] {
            let mut file = change(path);
            assert_eq!(
                compare_file_change(&ProjectPaths::new(root.path()), &mut file).status,
                expected
            );
            assert_eq!(
                file.edits[0]
                    .reality
                    .as_ref()
                    .map(|value| value.status.as_str()),
                Some(expected)
            );
        }
    }

    /// Through the real recording path: a Claude `Edit` read from a
    /// conversation file becomes one hunk of every old and new line. An
    /// insertion that keeps its anchor, a pure deletion and an edit on a line
    /// holding a hidden key are each "still in the file" while in place.
    #[test]
    fn recorded_edits_still_in_place_read_as_applied() {
        let root = tempfile::tempdir().unwrap();
        let key = "sk-proj-Zq3XyW9vU8tS7rQ6pO5nM4lK3jI2hG1f";
        let edits = [
            ("insert.md", "## Setup", "## Setup\n\nRun npm install."),
            ("delete.md", "Old paragraph to drop.", ""),
            (
                "keyed.md",
                &*format!("OPENAI_API_KEY={key}\nmode = slow"),
                &*format!("OPENAI_API_KEY={key}\nmode = fast"),
            ),
        ]
        .map(|(path, old, new)| (path.to_string(), old.to_string(), new.to_string()));
        let mut jsonl = String::new();
        for (path, old, new) in &edits {
            jsonl.push_str(
                &serde_json::to_string(&serde_json::json!({
                    "type": "assistant",
                    "message": { "content": [{
                        "type": "tool_use",
                        "name": "Edit",
                        "input": { "file_path": path, "old_string": old, "new_string": new }
                    }]}
                }))
                .unwrap(),
            );
            jsonl.push('\n');
        }
        let session = root.path().join("session.jsonl");
        fs::write(&session, &jsonl).unwrap();
        let recorded =
            crate::session_changes::build_session_change_set(&session, "session.jsonl".into())
                .unwrap();
        let file_for = |name: &str| {
            recorded
                .files
                .iter()
                .find(|file| file.path.ends_with(name))
                .cloned()
                .unwrap_or_else(|| panic!("{name} recorded: {recorded:?}"))
        };
        let check = |name: &str, content: &str| {
            fs::write(root.path().join(name), content).unwrap();
            let mut file = file_for(name);
            compare_file_change(&ProjectPaths::new(root.path()), &mut file).status
        };
        // Insertion keeping its anchor.
        assert_eq!(
            check("insert.md", "# Doc\n## Setup\n\nRun npm install.\n"),
            "applied"
        );
        assert_eq!(check("insert.md", "# Doc\n## Setup\nother\n"), "reverted");
        assert_eq!(check("insert.md", "# Doc\nnothing\n"), "drifted");
        // Pure deletion.
        assert_eq!(check("delete.md", "# Doc\nKept.\n"), "applied");
        assert_eq!(
            check("delete.md", "# Doc\nOld paragraph to drop.\n"),
            "reverted"
        );
        // A line with a hidden key: compared masked, never shown.
        let applied = format!("OPENAI_API_KEY={key}\nmode = fast\n");
        let reverted = format!("OPENAI_API_KEY={key}\nmode = slow\n");
        assert_eq!(check("keyed.md", &applied), "applied");
        assert_eq!(check("keyed.md", &reverted), "reverted");
        let mut keyed = file_for("keyed.md");
        compare_file_change(&ProjectPaths::new(root.path()), &mut keyed);
        let shown = serde_json::to_string(&keyed).unwrap();
        assert!(
            !shown.contains("Zq3XyW9vU8tS7rQ6pO5nM4lK3jI2hG1f"),
            "{shown}"
        );
    }

    #[test]
    fn comparison_refuses_paths_outside_the_project() {
        let root = tempfile::tempdir().unwrap();
        let mut file = change("../outside.txt");
        assert_eq!(
            compare_file_change(&ProjectPaths::new(root.path()), &mut file).status,
            "unverified"
        );

        let outside = root.path().parent().unwrap().join(format!(
            "{}-outside-review.txt",
            root.path().file_name().unwrap().to_string_lossy()
        ));
        fs::write(&outside, "outside").unwrap();
        let absolute_traversal = root
            .path()
            .join("..")
            .join(outside.file_name().unwrap())
            .to_string_lossy()
            .into_owned();
        assert!(authorized_change_path(root.path(), &absolute_traversal).is_none());
        fs::remove_file(outside).unwrap();
    }

    /// A long conversation doesn't hold back the ones after it: the other threads take them.
    #[test]
    fn a_thread_that_is_done_takes_the_next_conversation() {
        let items: Vec<usize> = (0..12).collect();
        let done = AtomicUsize::new(0);
        map_in_order(&items, 2, |item| {
            if *item == 0 {
                let started = Instant::now();
                while done.load(Ordering::SeqCst) < 11 {
                    assert!(
                        started.elapsed() < Duration::from_secs(20),
                        "the others are still waiting for the long one"
                    );
                    thread::sleep(Duration::from_millis(1));
                }
            }
            done.fetch_add(1, Ordering::SeqCst);
        })
        .into_iter()
        .for_each(|answer| answer.unwrap());
    }

    /// Conversations are read on several threads and their answers come back in
    /// the order asked, so they are saved and merged exactly as before.
    #[test]
    fn conversations_read_on_several_threads_answer_in_order() {
        let items: Vec<usize> = (0..30).collect();
        let threads = std::sync::Mutex::new(HashSet::new());
        let answers = map_in_order(&items, 4, |item| {
            threads
                .lock()
                .unwrap()
                .insert(format!("{:?}", thread::current().id()));
            thread::sleep(Duration::from_millis(1));
            item * 10
        });
        assert_eq!(
            answers,
            items.iter().map(|item| Some(item * 10)).collect::<Vec<_>>()
        );
        assert_eq!(threads.lock().unwrap().len(), 4);
        // One that panics loses its own answer only, whichever thread it was on.
        let answers = map_in_order(&items, 4, |item| {
            assert_ne!(item % 5, 0, "invented failure");
            *item
        });
        assert_eq!(
            answers,
            items
                .iter()
                .map(|item| (item % 5 != 0).then_some(*item))
                .collect::<Vec<_>>()
        );
        // One item, or one thread: read right here.
        assert_eq!(map_in_order(&[7usize], 4, |item| item + 1), vec![Some(8)]);
    }

    #[test]
    fn recap_keys_preserve_case_for_missing_paths_and_normalize_separators() {
        let root = tempfile::tempdir().unwrap();
        assert_ne!(
            recap_file_key(&ProjectPaths::new(root.path()), "README.md"),
            recap_file_key(&ProjectPaths::new(root.path()), "readme.md")
        );
        assert_eq!(
            recap_file_key(&ProjectPaths::new(root.path()), "src\\app.ts"),
            recap_file_key(&ProjectPaths::new(root.path()), "src/app.ts")
        );
        assert_ne!(
            session_reference_key(r"C:\AI\README.jsonl#chat=1"),
            session_reference_key(r"C:\AI\readme.jsonl#chat=1")
        );
        assert_ne!(
            session_reference_key(r"C:\AI\README.jsonl#chat=1"),
            session_reference_key(r"C:\AI\README.jsonl#chat=2")
        );
    }

    #[cfg(windows)]
    #[test]
    fn real_case_sensitive_ntfs_siblings_keep_distinct_recap_authority() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("case-sensitive-recap");
        fs::create_dir(&project).unwrap();
        let enabled = Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&project)
            .arg("enable")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }

        let upper = project.join("README.md");
        let lower = project.join("readme.md");
        fs::write(&upper, "upper-only").unwrap();
        fs::write(&lower, "lower-only").unwrap();
        if !fs::read_to_string(&upper).is_ok_and(|text| text == "upper-only")
            || !fs::read_to_string(&lower).is_ok_and(|text| text == "lower-only")
        {
            eprintln!("skipped: case-distinct files were not preserved");
            return;
        }

        let upper_key = recap_file_key(&ProjectPaths::new(&project), "README.md");
        let lower_key = recap_file_key(&ProjectPaths::new(&project), "readme.md");
        assert_ne!(upper_key, lower_key);
        assert_ne!(
            crate::comparable_local_path(&upper),
            crate::comparable_local_path(&lower)
        );
        assert_eq!(authorized_change_path(&project, "README.md"), Some(upper));
        assert_eq!(authorized_change_path(&project, "readme.md"), Some(lower));
    }

    #[test]
    fn ledger_copy_excludes_sensitive_and_unauthorized_paths() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("safe.txt"), "new\n").unwrap();
        fs::write(root.path().join(".env"), "SECRET=value\n").unwrap();
        fs::create_dir_all(root.path().join("node_modules/package")).unwrap();
        fs::write(root.path().join("node_modules/package/index.js"), "new\n").unwrap();
        let mut change_set =
            super::super::session_changes::unsupported_change_set("fixture-session".to_string());
        change_set.files = vec![
            change("safe.txt"),
            change(".env"),
            change("../outside.txt"),
            change("node_modules/package/index.js"),
        ];
        change_set.edit_count = 4;
        change_set.added_lines = 4;
        change_set.removed_lines = 4;

        let paths = ProjectPaths::new(root.path());
        let safe = ledger_safe_change_set(&change_set, &paths);
        assert_eq!(safe.files.len(), 1);
        assert_eq!(safe.files[0].path, "safe.txt");
        assert_eq!(safe.edit_count, 1);
        assert_eq!(safe.omitted_records, 3);

        // Saved Git changes keep that the file had another name, which the disk forgets.
        let mut git = safe.clone();
        note_other_names(&mut git, &paths);
        assert!(!git.files[0].had_other_names);
        fs::hard_link(
            root.path().join("safe.txt"),
            root.path().join("other-name.txt"),
        )
        .unwrap();
        note_other_names(&mut git, &paths);
        assert!(git.files[0].had_other_names);
        // A conversation's changes don't: the same ones would be saved, and counted, again.
        assert_eq!(ledger_safe_change_set(&change_set, &paths), safe);
    }

    /// A project with 40 files in Git, scanned into a list of its own.
    #[cfg(windows)]
    fn scanned_git_project(folder: &Path) -> (crate::AppState, i64, i64) {
        let git = |args: &[&str]| {
            let done = Command::new("git")
                .arg("-C")
                .arg(folder)
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "{args:?}: {done:?}");
        };
        for index in 0..40 {
            fs::write(folder.join(format!("f{index:02}.md")), "before\n").unwrap();
        }
        git(&["init", "--quiet"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "first"]);
        let state = crate::AppState::memory().unwrap();
        let root = crate::roots_add(&state, folder.to_string_lossy().into_owned()).unwrap();
        let job = crate::scan_start(&state, Some(vec![root.id]), Some("balanced".into())).unwrap();
        let started = Instant::now();
        while crate::scan_status(&state, job.clone()).unwrap().state == "running" {
            assert!(started.elapsed() < Duration::from_secs(120));
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(state.wait_for_background_work(Duration::from_secs(60)), 0);
        let project = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .unwrap();
        (state, root.id, project)
    }

    /// Opening What changed again reads only the files that changed. Everything a person
    /// confirms, and every answer to an AI app, still reads them all.
    #[cfg(windows)]
    #[test]
    fn only_the_screen_remembers_what_it_read() {
        let folder = tempfile::tempdir().unwrap();
        let (state, root_id, project) = scanned_git_project(folder.path());
        // What was written a moment ago is never remembered.
        thread::sleep(Duration::from_millis(2_500));
        let project_folder = project_root(&state, project).unwrap();
        let files_read = |work: &dyn Fn()| {
            let seen = || git_snapshot::deadline_tests::seen_under(&project_folder).len();
            let before = seen();
            work();
            seen() - before
        };
        let shown = || {
            project_recap(&state, project, Vec::new())
                .unwrap()
                .files
                .into_iter()
                .map(|file| file.path)
                .collect::<Vec<_>>()
        };
        let open = || assert!(shown().is_empty());
        assert_eq!(files_read(&open), 40);
        assert_eq!(files_read(&open), 0);
        assert_eq!(
            files_read(&|| {
                project_git_change_set(&state, project).unwrap();
            }),
            0
        );

        // A review mark and an edit's question.
        assert_eq!(
            files_read(&|| {
                read_git_change_set_to_confirm(&project_folder).unwrap();
            }),
            40
        );
        // A summary to share, or anything else that isn't the screen.
        assert_eq!(
            files_read(&|| {
                build_project_recap(&state, project, Vec::new(), false).unwrap();
            }),
            40
        );
        assert_eq!(
            files_read(&|| {
                let _app = hangar_core::AiCausedQuestions::begin_for_app("Test");
                project_recap(&state, project, Vec::new()).unwrap();
            }),
            40
        );

        // Changed with the same size and its old write time put back.
        let changed = folder.path().join("f07.md");
        let written = fs::metadata(&changed).unwrap().modified().unwrap();
        fs::write(&changed, "after!\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&changed)
            .unwrap()
            .set_modified(written)
            .unwrap();
        assert_eq!(
            files_read(&|| assert_eq!(shown(), ["f07.md"])),
            1,
            "only the changed file is read"
        );

        // The same state of Git isn't saved again by looking at it again.
        let newest_saved = || project_review_ledger(&state, project, 100).unwrap()[0].id;
        let saved = newest_saved();
        assert_eq!(shown(), ["f07.md"]);
        assert_eq!(newest_saved(), saved);

        // Removing the project forgets it.
        assert!(!state.review_memory.is_empty());
        crate::roots_unregister(&state, root_id).unwrap();
        assert!(state.review_memory.is_empty());
    }

    #[test]
    fn combined_coverage_never_promotes_absent_or_partial_sources() {
        let level = |levels: &[&str], has_gap, retained| {
            combined_coverage(levels.iter().copied(), has_gap, retained).level
        };

        assert_eq!(level(&["none"], false, false), "none");
        assert_eq!(level(&["full", "none"], false, false), "partial");
        assert_eq!(level(&["full", "partial"], false, false), "partial");
        assert_eq!(
            level(&["full", "direct_edits"], false, false),
            "direct_edits"
        );
        assert_eq!(level(&["full", "full"], false, false), "full");
        assert_eq!(level(&["full"], true, false), "partial");
        assert_eq!(level(&["full"], false, true), "partial");
    }

    #[test]
    fn retained_ledger_respects_the_review_checkpoint_cutoff() {
        let checkpoint = ProjectReviewCheckpoint {
            project_id: 7,
            reviewed_at: "2026-07-14T08:00:00Z".to_string(),
            session_cutoff_ms: 2_000,
            undated_session_fingerprint: None,
            git_fingerprint: None,
            git_head: None,
        };
        assert!(!ledger_entry_is_after_checkpoint(
            Some(1_999),
            Some(&checkpoint)
        ));
        assert!(!ledger_entry_is_after_checkpoint(
            Some(2_000),
            Some(&checkpoint)
        ));
        assert!(ledger_entry_is_after_checkpoint(
            Some(2_001),
            Some(&checkpoint)
        ));
        assert!(!ledger_entry_is_after_checkpoint(None, Some(&checkpoint)));
        assert!(ledger_entry_is_after_checkpoint(None, None));
    }

    #[test]
    fn undated_session_fingerprint_accepts_only_the_bounded_wire_format() {
        for value in ["v1:2:0123abcd:89abcdef", "v2:2:0123abcd:89abcdef"] {
            assert_eq!(
                validate_undated_session_fingerprint(Some(value)),
                Ok(Some(value))
            );
        }
        assert_eq!(validate_undated_session_fingerprint(None), Ok(None));
        for malformed in [
            "",
            "v1:0:0123abcd:89abcdef",
            "v3:2:0123abcd:89abcdef",
            "v1:2:0123abc:89abcdef",
            "v1:2:0123abcd:89abcdeg",
            "v1:2:0123abcd:89abcdef:extra",
        ] {
            assert!(validate_undated_session_fingerprint(Some(malformed)).is_err());
        }
    }

    #[test]
    fn backend_review_cutoff_rejects_renderer_style_future_values() {
        assert!(validate_backend_review_cutoff(1_000, Some(1_000)).is_ok());
        assert!(validate_backend_review_cutoff(1_001, Some(1_000)).is_err());
        assert!(validate_backend_review_cutoff(i64::MAX, Some(1_000)).is_err());
        assert!(validate_backend_review_cutoff(-1, Some(1_000)).is_err());
        assert!(validate_backend_review_cutoff(0, None).is_err());
    }

    #[test]
    fn backend_undated_fingerprint_matches_the_frontend_wire_format() {
        let session = |source: &str, path: &str| hangar_core::SessionDiscoveryCandidate {
            path: path.to_string(),
            display_name: "Conversation".to_string(),
            source_kind: source.to_string(),
            source_label: "AI tool".to_string(),
            session_kind: "chat".to_string(),
            confidence: "High".to_string(),
            linked_project_paths: Vec::new(),
            linked_registered_project_ids: Vec::new(),
            association: "loose_session".to_string(),
            modified_ms: None,
        };
        let first = session("Codex", r"C:\AI\one.jsonl");
        let second = session("Claude", r"C:\AI\two.jsonl");
        let fingerprint = undated_session_fingerprint(&[&first, &second]).unwrap();
        assert!(fingerprint.starts_with("v2:2:"), "{fingerprint}");
        assert!(validate_undated_session_fingerprint(Some(&fingerprint)).is_ok());
        assert_eq!(
            fingerprint,
            undated_session_fingerprint(&[&second, &first]).unwrap(),
            "inventory order must not change the checkpoint"
        );

        let upper = session("Codex", r"C:\AI\README.jsonl");
        let lower = session("Codex", r"C:\AI\readme.jsonl");
        assert_ne!(
            undated_session_fingerprint(&[&upper]),
            undated_session_fingerprint(&[&lower]),
            "case-distinct NTFS entries must not acknowledge one another"
        );
    }

    #[test]
    fn exact_review_digest_changes_with_session_facts() {
        let before = vec![ReviewSessionFact {
            source_kind: "codex_sessions",
            path: r"C:\AI\one.jsonl",
            modified_ms: Some(100),
        }];
        let changed = vec![ReviewSessionFact {
            source_kind: "codex_sessions",
            path: r"C:\AI\one.jsonl",
            modified_ms: Some(101),
        }];
        assert_ne!(
            digest_serializable(&before).unwrap(),
            digest_serializable(&changed).unwrap()
        );
    }

    #[test]
    fn review_receipt_reports_counts_without_exporting_evidence_content() {
        let mut private_change = change(r"C:\Users\person\secret-project\private.rs");
        private_change.reality = Some(reality(
            "applied",
            "Still in the file",
            "The recorded after-state was observed.",
        ));
        private_change.edits[0].request = Some("API_TOKEN=do-not-export".to_string());
        private_change.edits[0].source = "private transcript body".to_string();
        let recap = SessionChangeSet {
            path: r"project:C:\Users\person\secret-project".to_string(),
            source_kind: "All sources".to_string(),
            coverage: SessionChangeCoverage {
                level: "partial".to_string(),
                label: "Partial <script>alert(1)</script>".to_string(),
                note: "One bounded source was unavailable.".to_string(),
            },
            files: vec![private_change],
            edit_count: 1,
            added_lines: 1,
            removed_lines: 1,
            redacted_count: 2,
            parsed_records: 12,
            omitted_records: 3,
        };

        let html = build_review_receipt_html(
            &recap,
            "Since last review",
            "Bounded local evidence.",
            1,
            true,
            "2026-07-14T10:00:00Z",
        );

        assert!(html.contains("Review summary"));
        assert!(html.contains("files represented"));
        assert!(html.contains("2 secret values were hidden"));
        assert!(html.contains("Partial &lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains(r"C:\Users\person"));
        assert!(!html.contains("private.rs"));
        assert!(!html.contains("API_TOKEN"));
        assert!(!html.contains("private transcript body"));
        assert!(!html.contains("<script>"));
    }

    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("local Git executable");
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn local_git_change_set_includes_commits_since_reviewed_head() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        git(root.path(), &["config", "user.name", "Code Hangar Test"]);
        git(
            root.path(),
            &["config", "user.email", "code-hangar@example.invalid"],
        );
        fs::write(root.path().join("code.txt"), "before\n").unwrap();
        git(root.path(), &["add", "--", "code.txt"]);
        git(root.path(), &["commit", "--quiet", "-m", "baseline"]);
        let baseline = read_git_head(root.path()).expect("baseline HEAD");

        fs::write(root.path().join("code.txt"), "after\n").unwrap();
        git(root.path(), &["add", "--", "code.txt"]);
        git(root.path(), &["commit", "--quiet", "-m", "reviewed change"]);

        let fixed_now = Instant::now();
        let result = read_git_change_set(
            &ProjectPaths::new(root.path()),
            Some(&baseline),
            || fixed_now,
            None,
        )
        .unwrap();
        assert_eq!(result.coverage.level, "full");
        assert!(result.coverage.note.contains("commits since"));
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.files[0].path, "code.txt");
        assert_eq!(
            result.files[0].edits[0].source,
            "Git commits since last review"
        );
        assert!(result.files[0].edits[0]
            .hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .any(|line| line.kind == "added" && line.content == "after"));
    }

    #[test]
    fn local_git_evidence_disables_a_repository_fsmonitor_helper() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        git(root.path(), &["config", "user.name", "Code Hangar Test"]);
        git(
            root.path(),
            &["config", "user.email", "code-hangar@example.invalid"],
        );
        fs::write(root.path().join("tracked.txt"), "baseline\n").unwrap();
        git(root.path(), &["add", "--", "tracked.txt"]);
        git(root.path(), &["commit", "--quiet", "-m", "baseline"]);

        let marker = root.path().join("fsmonitor-was-run");
        let helper = root.path().join("hostile-fsmonitor.sh");
        let marker_path = marker.to_string_lossy().replace('\\', "/");
        fs::write(
            &helper,
            format!("#!/bin/sh\nprintf invoked > \"{marker_path}\"\nexit 1\n"),
        )
        .unwrap();
        let helper_path = helper.to_string_lossy().replace('\\', "/");
        let hostile_command = format!("sh \"{helper_path}\"");
        git(root.path(), &["config", "core.fsmonitor", &hostile_command]);
        fs::write(root.path().join("untracked.txt"), "local\n").unwrap();

        let raw_status = Command::new("git")
            .args(["status", "--porcelain=v1"])
            .current_dir(root.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("raw local Git status");
        assert!(raw_status.success());
        assert!(
            marker.exists(),
            "the hostile fsmonitor fixture was not executable by Git"
        );
        fs::remove_file(&marker).unwrap();

        let result = read_git_now(root.path()).unwrap();
        assert!(result.files.iter().any(|file| file.path == "untracked.txt"));
        assert!(
            !marker.exists(),
            "a project-controlled fsmonitor helper executed during local evidence collection"
        );
    }

    #[test]
    fn git_object_ids_accept_only_full_local_hashes() {
        assert!(valid_git_oid("0123456789012345678901234567890123456789"));
        assert!(valid_git_oid(&"a".repeat(64)));
        assert!(!valid_git_oid("HEAD"));
        assert!(!valid_git_oid("abc123"));
        assert!(!valid_git_oid(&format!("{}..HEAD", "a".repeat(40))));
    }

    #[test]
    fn object_reader_rejects_filter_flags_and_arbitrary_revision_expressions() {
        for args in [
            &["cat-file", "--filters", "HEAD:tracked.txt"][..],
            &["cat-file", "--textconv", "HEAD:tracked.txt"][..],
            &["ls-tree", "-r", "-z", "HEAD:outside"][..],
            &["ls-files", "--with-tree=HEAD"][..],
        ] {
            assert!(require_read_only_git_command(args, None).is_err());
        }
    }

    #[test]
    fn local_git_evidence_never_executes_clean_or_process_filters() {
        for filter in ["clean", "process"] {
            let root = tempfile::tempdir().unwrap();
            git(root.path(), &["init", "--quiet"]);
            git(root.path(), &["config", "user.name", "Code Hangar Test"]);
            git(
                root.path(),
                &["config", "user.email", "test@example.invalid"],
            );
            fs::write(root.path().join("tracked.txt"), "original\n").unwrap();
            git(root.path(), &["add", "tracked.txt"]);
            git(root.path(), &["commit", "--quiet", "-m", "original"]);
            let marker = root.path().join("filter-executed.marker");
            let helper = root.path().join("filter.sh");
            fs::write(
                &helper,
                format!(
                    "#!/bin/sh\nprintf invoked > '{}'\ncat\n",
                    marker.to_string_lossy().replace('\\', "/")
                ),
            )
            .unwrap();
            let command = format!("sh '{}'", helper.to_string_lossy().replace('\\', "/"));
            git(
                root.path(),
                &["config", &format!("filter.hostile.{filter}"), &command],
            );
            git(root.path(), &["config", "filter.hostile.required", "true"]);
            fs::write(
                root.path().join(".gitattributes"),
                "tracked.txt filter=hostile\n",
            )
            .unwrap();
            fs::write(root.path().join("tracked.txt"), "changed locally\n").unwrap();
            let result = read_git_now(root.path()).unwrap();
            assert!(!marker.exists(), "{filter} filter executed");
            assert!(result.files.iter().any(|f| f.path == "tracked.txt"
                && f.edits.iter().any(|e| e
                    .hunks
                    .iter()
                    .any(|h| h.lines.iter().any(|l| l.content == "changed locally")))));
        }
    }

    #[test]
    fn unchanged_files_are_recognised_without_git_and_a_changed_binary_is_not_a_diff() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        git(root.path(), &["config", "user.name", "Code Hangar Test"]);
        git(
            root.path(),
            &["config", "user.email", "test@example.invalid"],
        );
        git(root.path(), &["config", "core.autocrlf", "false"]);
        fs::write(root.path().join("notes.md"), "line one\nline two\n").unwrap();
        fs::write(
            root.path().join("logo.png"),
            [0x89u8, b'P', b'N', b'G', 0, 1, 2],
        )
        .unwrap();
        git(root.path(), &["add", "notes.md", "logo.png"]);
        git(root.path(), &["commit", "--quiet", "-m", "fixture"]);

        // Nothing changed, the text file has Windows line endings now: complete, nothing listed.
        fs::write(root.path().join("notes.md"), "line one\r\nline two\r\n").unwrap();
        let clean = read_git_now(root.path()).unwrap();
        assert!(clean.files.is_empty(), "{:?}", clean.files);
        assert_ne!(clean.coverage.label, "Git changes (not all shown)");

        // A changed binary can't be shown as a diff: the list says it isn't complete.
        fs::write(
            root.path().join("logo.png"),
            [0x89u8, b'P', b'N', b'G', 0, 9, 9],
        )
        .unwrap();
        let binary = read_git_now(root.path()).unwrap();
        assert_eq!(binary.coverage.label, "Git changes (not all shown)");

        // A changed text file is shown.
        fs::write(root.path().join("notes.md"), "line one\nline three\n").unwrap();
        let text = read_git_now(root.path()).unwrap();
        assert!(
            text.files
                .iter()
                .any(|file| file.path.ends_with("notes.md")),
            "{:?}",
            text.files
        );
    }

    /// What is never compared is said for what it is and counted; "more than Code Hangar reads
    /// at once" is kept for that alone.
    #[test]
    fn files_never_compared_are_counted_with_their_own_reason() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        git(folder, &["init", "--quiet"]);
        git(folder, &["config", "user.name", "Code Hangar Test"]);
        git(folder, &["config", "user.email", "test@example.invalid"]);
        git(folder, &["config", "core.autocrlf", "false"]);
        fs::write(folder.join("notes.md"), "one\n").unwrap();
        fs::write(folder.join("shared.md"), "one\n").unwrap();
        fs::write(folder.join("logo.png"), [0x89u8, b'P', 0, 1]).unwrap();
        fs::write(folder.join(".env"), "NAME=value\n").unwrap();
        // An example's name isn't private: it is compared like any other file.
        fs::write(folder.join(".env.example"), "NAME=\n").unwrap();
        git(folder, &["add", "--all"]);
        git(folder, &["commit", "--quiet", "-m", "fixture"]);
        let seen = || {
            let changes = read_git_now(folder).unwrap();
            assert_eq!(changes.coverage.label, "Git changes (not all shown)");
            assert!(
                !changes.coverage.note.contains("more Git changes than"),
                "{}",
                changes.coverage.note
            );
            changes
        };

        // Nothing changed, and one tracked file has a private name.
        let one = seen();
        assert!(one.files.is_empty(), "{:?}", one.files);
        assert!(
            one.coverage.note.contains(
                " Never compared, because its name is private or protected: 1 file. Code Hangar"
            ),
            "{}",
            one.coverage.note
        );

        // The same file twice (tracked and in the last commit) and a new one: two files.
        fs::write(folder.join(".env.local"), "NAME=value\n").unwrap();
        // A name Windows can't have, a link, another repository and a changed picture.
        git(folder, &["config", "core.protectNTFS", "false"]);
        let id = "ce013625030ba8dba906f756967f9e9ca394464a";
        for (mode, name) in [
            ("100644", "q\"uote.md"),
            ("120000", "link"),
            ("160000", "sub"),
        ] {
            git(
                folder,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("{mode},{id},{name}"),
                ],
            );
        }
        fs::write(folder.join("logo.png"), [0x89u8, b'P', 0, 2]).unwrap();
        let note = seen().coverage.note;
        assert!(
            note.contains(" Never compared, because their names are private or protected: 2 files. Never compared, because its name has characters Code Hangar doesn't accept: 1 file. Not compared: 1 symbolic link, 1 submodule, 1 file that is binary, very large or unreadable. Code Hangar"),
            "{note}"
        );

        // A merge conflict: counted, and not shown as if the file had been deleted.
        git(
            folder,
            &["rm", "--quiet", "--cached", "link", "sub", "q\"uote.md"],
        );
        git(folder, &["checkout", "--quiet", "--", "logo.png"]);
        git(folder, &["checkout", "--quiet", "-b", "theirs"]);
        fs::write(folder.join("shared.md"), "theirs\n").unwrap();
        git(folder, &["commit", "--quiet", "-am", "theirs"]);
        git(folder, &["checkout", "--quiet", "-"]);
        fs::write(folder.join("shared.md"), "ours\n").unwrap();
        git(folder, &["commit", "--quiet", "-am", "ours"]);
        let merge = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(["merge", "theirs"])
            .output()
            .unwrap();
        assert!(!merge.status.success(), "{merge:?}");
        fs::write(folder.join("notes.md"), "two\n").unwrap();
        let conflict = seen();
        assert!(
            conflict
                .coverage
                .note
                .contains(" Not compared: 1 file with a merge conflict. Code Hangar"),
            "{}",
            conflict.coverage.note
        );
        let paths: Vec<&str> = conflict
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["notes.md"]);
    }

    #[test]
    fn missing_promisor_blob_never_launches_a_remote_helper() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        git(root.path(), &["config", "user.name", "Code Hangar Test"]);
        git(
            root.path(),
            &["config", "user.email", "test@example.invalid"],
        );
        fs::write(root.path().join("tracked.txt"), "unique promisor fixture\n").unwrap();
        git(root.path(), &["add", "tracked.txt"]);
        git(root.path(), &["commit", "--quiet", "-m", "fixture"]);
        let index = run_git(root.path(), &["ls-files", "--stage", "-z"]).unwrap();
        let oid = index.text.split_whitespace().nth(1).unwrap();
        assert!(valid_git_oid(oid));
        // Only the exact loose object in this newly-created synthetic repository is removed.
        fs::remove_file(
            root.path()
                .join(".git/objects")
                .join(&oid[..2])
                .join(&oid[2..]),
        )
        .unwrap();
        let marker = root.path().join("remote-executed.marker");
        let helper = root.path().join("remote.sh");
        fs::write(
            &helper,
            format!(
                "#!/bin/sh\nprintf invoked > '{}'\nexit 1\n",
                marker.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();
        let endpoint = format!("ext::sh {}", helper.to_string_lossy().replace('\\', "/"));
        git(root.path(), &["config", "remote.origin.url", &endpoint]);
        git(root.path(), &["config", "remote.origin.promisor", "true"]);
        git(root.path(), &["config", "protocol.ext.allow", "always"]);
        // The control run is plain Git as a person would launch it. A sanitized parent (the
        // test run) may export GIT_NO_LAZY_FETCH=1, which would hide the lazy fetch this
        // fixture must prove; the product's own reader sets that guard itself.
        let raw = Command::new("git")
            .args(["cat-file", "blob", oid])
            .env_remove("GIT_NO_LAZY_FETCH")
            .current_dir(root.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!raw.success());
        assert!(marker.exists(), "fixture must actually exercise lazy fetch");
        fs::remove_file(&marker).unwrap();
        assert!(run_git(root.path(), &["cat-file", "blob", oid]).is_err());
        assert!(
            !marker.exists(),
            "local object lookup launched a remote helper"
        );
        // Changed on disk, so the comparison needs the missing blob (an unchanged file is
        // recognised by its blob id and never asks Git for it).
        fs::write(
            root.path().join("tracked.txt"),
            "edited after the fixture\n",
        )
        .unwrap();
        let result = read_git_now(root.path()).unwrap();
        assert_ne!(result.coverage.level, "full");
        assert!(!marker.exists());
    }
}
