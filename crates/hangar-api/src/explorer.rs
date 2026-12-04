//! Explorer: every folder on the PC's drives, with its size and whether it holds
//! a project (owner decisions, 20 Nov 2026).
//!
//! - Reads names, sizes and dates only. Never a file's contents, never a link or
//!   junction, never a network drive.
//! - A drive measurement runs in the background at low priority and writes small
//!   batches, so it never blocks opening files or moving around the tree.
//! - Only folder totals are kept: big folders, each drive's first level and the
//!   folders on the way to a project. Opening a folder never measures anything:
//!   a folder without a stored size shows as not measured yet until the person
//!   measures it (25 Nov 2026). Files outside projects are never stored.
//! - Colors: a project's root, a folder that holds a project, a folder that looks
//!   like a project but isn't added, and the rest.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use hangar_db::{ExplorerDriveSummary, ExplorerFolderSize};
use hangar_fs::disk_usage::{
    list_folder, local_drives, measure_tree, FolderTotals, ListedKind, MeasureCounters,
    MeasureOptions,
};
use serde::Serialize;

use crate::{to_message, AppState};

/// A folder at least this big keeps its total after a measurement.
const KEEP_BYTES: u64 = 100 * 1024 * 1024;
/// A folder with at least this many files keeps its total (small but slow to count).
const KEEP_FILES: u64 = 5_000;
/// Rows written per short transaction while measuring.
const STORE_BATCH: usize = 400;
/// Most folders of one listing checked for "looks like a project" (a few
/// stats each); the rest of a very large folder gets no mark.
const LOOKS_LIKE_CHECKED: usize = 200;
/// Most entries one listing returns; the rest are summed up in one line.
const MAX_ENTRIES: usize = 3_000;
/// Measured less than this long ago: an automatic measurement skips the drive.
const AUTO_FRESH_FOR: chrono::Duration = chrono::Duration::minutes(30);
/// Threads per level for the first two levels of a measurement.
const MEASURE_WORKERS: usize = 4;
/// What makes a folder look like a project that isn't added yet.
const PROJECT_MARKERS: &[&str] = &[
    ".git",
    "AGENTS.md",
    "CLAUDE.md",
    ".claude",
    ".cursor",
    "package.json",
    "Cargo.toml",
    "pyproject.toml",
    "go.mod",
];
/// Folders whose subfolders are tools' own files, never projects.
const NOT_PROJECT_PARENTS: &[&str] = &[
    "node_modules",
    ".git",
    "site-packages",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
    "target",
    ".cargo",
    ".rustup",
    ".npm",
    ".nuget",
    "appdata",
    "$recycle.bin",
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
];

/// One drive letter, what Windows says about it and what the last measurement found.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerDrive {
    /// `C:`
    pub letter: String,
    pub path: String,
    pub label: String,
    pub file_system: String,
    /// `internal`, `external` (USB/SD disk) or `removable`.
    pub connection: String,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub measured_at: Option<String>,
    pub measured_bytes: Option<u64>,
    pub measured_files: Option<u64>,
    pub measure_complete: bool,
    pub measuring: Option<ExplorerMeasureProgress>,
}

/// A measurement running, or the last one that ended in this session.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerMeasureProgress {
    pub drive: String,
    /// The folder being measured (a drive's root, or one folder for Rescan sizes).
    pub path: String,
    /// `running`, `completed`, `stopped` or `failed`.
    pub state: String,
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub elapsed_ms: u64,
    pub message: Option<String>,
}

/// One entry of a folder listing.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerEntry {
    pub name: String,
    pub path: String,
    /// `folder`, `file` or `link` (a link or junction: shown, never followed).
    pub kind: String,
    pub bytes: Option<u64>,
    pub files: Option<u64>,
    pub folders: Option<u64>,
    pub newest_ms: Option<i64>,
    /// `measured` (kept from a measurement), `file` (a file's own size) or
    /// `unknown` (not measured yet). A listing never measures.
    pub size_source: String,
    /// `project`, `containsProject`, `looksLikeProject` or `none`.
    pub mark: String,
    pub project_id: Option<i64>,
}

/// One folder's contents, biggest first.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerListing {
    pub path: String,
    pub parent: Option<String>,
    pub total_bytes: Option<u64>,
    pub mark: String,
    pub project_id: Option<i64>,
    pub entries: Vec<ExplorerEntry>,
    /// Entries left out past the limit, and how much they hold.
    pub more_count: u64,
    pub more_bytes: u64,
    /// Subfolders whose size wasn't measured yet (live measuring ran out of time,
    /// or the drive was never measured).
    pub unknown_count: u64,
    pub drive_measured: bool,
}

struct MeasureJob {
    drive: String,
    path: String,
    state: String,
    counters: Arc<MeasureCounters>,
    cancel: Arc<AtomicBool>,
    started: Instant,
    ended: Option<Instant>,
    message: Option<String>,
}

/// The drive measurements of this session: one per drive at a time.
#[derive(Clone, Default)]
pub(crate) struct ExplorerJobs {
    jobs: Arc<Mutex<HashMap<String, MeasureJob>>>,
}

impl ExplorerJobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, MeasureJob>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn progress(job: &MeasureJob) -> ExplorerMeasureProgress {
        let end = job.ended.unwrap_or_else(Instant::now);
        ExplorerMeasureProgress {
            drive: job.drive.clone(),
            path: job.path.clone(),
            state: job.state.clone(),
            files: job.counters.files.load(Ordering::Relaxed),
            folders: job.counters.folders.load(Ordering::Relaxed),
            bytes: job.counters.bytes.load(Ordering::Relaxed),
            elapsed_ms: end.duration_since(job.started).as_millis() as u64,
            message: job.message.clone(),
        }
    }

    fn running(&self, drive: &str) -> bool {
        self.lock()
            .get(drive)
            .is_some_and(|job| job.state == "running")
    }

    fn finish(&self, drive: &str, state: &str, message: Option<String>) {
        if let Some(job) = self.lock().get_mut(drive) {
            job.state = state.to_string();
            job.message = message;
            job.ended = Some(Instant::now());
        }
    }
}

/// The folder's lower-case path with backslashes and no trailing separator
/// (`c:` for a drive's root): how folder totals are stored.
pub(crate) fn path_key(path: &str) -> String {
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('/', "\\");
    path.trim_end_matches('\\').to_lowercase()
}

fn parent_key(key: &str) -> String {
    key.rsplit_once('\\')
        .map(|(parent, _)| parent.to_string())
        .unwrap_or_default()
}

fn drive_of_key(key: &str) -> String {
    key.split('\\').next().unwrap_or_default().to_string()
}

/// `C:\Users\user\Docs` → `C:` (upper case). `None` for anything that isn't a plain
/// local drive-letter path (UNC, device and relative paths).
fn drive_letter(path: &str) -> Option<String> {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.len() > 2 && bytes[2] != b'\\' && bytes[2] != b'/' {
            return None;
        }
        Some(format!("{}:", char::from(bytes[0].to_ascii_uppercase())))
    } else {
        None
    }
}

/// `C:` → `C:\`
fn drive_root(drive: &str) -> PathBuf {
    PathBuf::from(format!("{drive}\\"))
}

/// A folder the Explorer may list or measure: on a local drive letter, there, a
/// real folder (not a link or junction), and never under a network mapping.
fn checked_folder(path: &str) -> Result<(String, PathBuf), String> {
    let drive = drive_letter(path).ok_or_else(|| {
        "Explorer shows folders on this PC's drives only (C:, D:…). Nothing was read.".to_string()
    })?;
    let clean = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('/', "\\");
    let folder = if clean.len() <= 3 {
        drive_root(&drive)
    } else {
        PathBuf::from(clean.trim_end_matches('\\'))
    };
    if folder
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err("That folder path isn't a plain path. Nothing was read.".into());
    }
    if !hangar_fs::local_metadata_probe_allowed(&folder) {
        return Err(format!(
            "{drive} is a network drive. Explorer reads only this PC's own drives."
        ));
    }
    let metadata = std::fs::symlink_metadata(&folder)
        .map_err(|_| format!("{} isn't there any more.", folder.display()))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "{} is a link to another folder. Explorer doesn't follow links.",
            folder.display()
        ));
    }
    if !metadata.is_dir() {
        return Err(format!("{} isn't a folder.", folder.display()));
    }
    Ok((drive, folder))
}

/// Registered projects by folder key, plus every folder on the way to one.
struct ProjectMarks {
    roots: HashMap<String, i64>,
    ancestors: HashSet<String>,
}

impl ProjectMarks {
    fn load(state: &AppState) -> Self {
        let projects = state
            .db()
            .ok()
            .and_then(|db| db.projects_list_lite().ok())
            .unwrap_or_default();
        let mut roots = HashMap::new();
        let mut ancestors = HashSet::new();
        for project in projects {
            let display = crate::display_path_for_path(&project.path);
            if drive_letter(&display).is_none() {
                continue;
            }
            let key = path_key(&display);
            let mut parent = parent_key(&key);
            while !parent.is_empty() {
                ancestors.insert(parent.clone());
                parent = parent_key(&parent);
            }
            roots.insert(key, project.id);
        }
        Self { roots, ancestors }
    }

    fn mark(&self, key: &str) -> (&'static str, Option<i64>) {
        if let Some(id) = self.roots.get(key) {
            ("project", Some(*id))
        } else if self.ancestors.contains(key) {
            ("containsProject", None)
        } else {
            ("none", None)
        }
    }

    fn inside_a_project(&self, key: &str) -> bool {
        let mut parent = parent_key(key);
        while !parent.is_empty() {
            if self.roots.contains_key(&parent) {
                return true;
            }
            parent = parent_key(&parent);
        }
        false
    }
}

fn looks_like_project(folder: &Path) -> bool {
    PROJECT_MARKERS
        .iter()
        .any(|marker| std::fs::symlink_metadata(folder.join(marker)).is_ok())
}

fn under_tool_folder(key: &str) -> bool {
    key.split('\\')
        .skip(1)
        .any(|part| NOT_PROJECT_PARENTS.contains(&part))
}

/// The drives on this PC and what the last measurement of each found.
pub fn explorer_drives(state: &AppState) -> Result<Vec<ExplorerDrive>, String> {
    let summaries: HashMap<String, ExplorerDriveSummary> = state
        .db()?
        .explorer_drive_summaries()
        .map_err(to_message)?
        .into_iter()
        .map(|summary| (summary.drive.clone(), summary))
        .collect();
    let jobs = state.explorer_jobs.lock();
    Ok(local_drives()
        .into_iter()
        .map(|drive| {
            let key = path_key(&drive.letter);
            let summary = summaries.get(&key);
            ExplorerDrive {
                path: format!("{}\\", drive.letter),
                measured_at: summary.map(|s| s.measured_at.clone()),
                measured_bytes: summary.map(|s| s.total_bytes),
                measured_files: summary.map(|s| s.file_count),
                measure_complete: summary.is_some_and(|s| s.complete),
                measuring: jobs.get(&drive.letter).map(ExplorerJobs::progress),
                letter: drive.letter,
                label: drive.label,
                file_system: drive.file_system,
                connection: drive.connection,
                total_bytes: drive.total_bytes,
                free_bytes: drive.free_bytes,
            }
        })
        .collect())
}

/// One folder's contents with sizes and marks, biggest first. Read-only.
pub fn explorer_list(state: &AppState, path: String) -> Result<ExplorerListing, String> {
    let (drive, folder) = checked_folder(&path)?;
    let folder_key = path_key(&folder.to_string_lossy());
    let db = state.db()?;
    let stored: HashMap<String, ExplorerFolderSize> = db
        .explorer_child_sizes(&folder_key)
        .map_err(to_message)?
        .into_iter()
        .map(|size| (size.path_key.clone(), size))
        .collect();
    let own = db.explorer_folder_size(&folder_key).map_err(to_message)?;
    let drive_measured = db
        .explorer_drive_summaries()
        .map_err(to_message)?
        .iter()
        .any(|summary| summary.drive == path_key(&drive));
    let marks = ProjectMarks::load(state);
    let listed = list_folder(&folder)
        .map_err(|error| format!("Code Hangar couldn't open {} ({error}).", folder.display()))?;
    let check_looks_like = !marks.inside_a_project(&folder_key)
        && !marks.roots.contains_key(&folder_key)
        && !under_tool_folder(&format!("{folder_key}\\x"));
    // Opening a folder never measures anything (W2.4): a folder with no stored
    // size shows as not measured yet, and "Measure sizes here" starts a
    // background measurement the person can stop. The "looks like a project"
    // mark costs a few stats per folder, so only the first folders get it.
    let mut looks_checked = 0usize;

    let mut entries = Vec::with_capacity(listed.len());
    let mut unknown_count = 0u64;
    for item in listed {
        let display = item.path.to_string_lossy().into_owned();
        let key = path_key(&display);
        let (mark, project_id) = marks.mark(&key);
        let mut entry = ExplorerEntry {
            name: item.name,
            path: display,
            kind: match item.kind {
                ListedKind::File => "file",
                ListedKind::Folder => "folder",
                ListedKind::Link => "link",
            }
            .to_string(),
            bytes: None,
            files: None,
            folders: None,
            newest_ms: item.modified_ms,
            size_source: "unknown".to_string(),
            mark: mark.to_string(),
            project_id,
        };
        match item.kind {
            ListedKind::File => {
                entry.bytes = Some(item.bytes);
                entry.size_source = "file".to_string();
                entry.mark = "none".to_string();
                entry.project_id = None;
            }
            ListedKind::Link => {
                entry.mark = "none".to_string();
                entry.project_id = None;
            }
            ListedKind::Folder => {
                if let Some(size) = stored.get(&key) {
                    entry.bytes = Some(size.total_bytes);
                    entry.files = Some(size.file_count);
                    entry.folders = Some(size.folder_count);
                    entry.newest_ms = size.newest_ms;
                    entry.size_source = "measured".to_string();
                }
                if entry.bytes.is_none() {
                    unknown_count += 1;
                }
                if entry.mark == "none" && check_looks_like && !under_tool_folder(&key) {
                    looks_checked += 1;
                    if looks_checked <= LOOKS_LIKE_CHECKED && looks_like_project(&item.path) {
                        entry.mark = "looksLikeProject".to_string();
                    }
                }
            }
        }
        entries.push(entry);
    }

    entries.sort_by(|a, b| match (a.bytes, b.bytes) {
        (Some(x), Some(y)) => y.cmp(&x).then_with(|| a.name.cmp(&b.name)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });
    let summed: Option<u64> = entries
        .iter()
        .filter(|entry| entry.kind != "link")
        .try_fold(0u64, |sum, entry| entry.bytes.map(|bytes| sum + bytes));
    let (more_count, more_bytes) = if entries.len() > MAX_ENTRIES {
        let rest = entries.split_off(MAX_ENTRIES);
        (
            rest.len() as u64,
            rest.iter().filter_map(|entry| entry.bytes).sum(),
        )
    } else {
        (0, 0)
    };
    let (mark, project_id) = marks.mark(&folder_key);
    let folder_display = folder.to_string_lossy().into_owned();
    let parent = folder
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned());
    Ok(ExplorerListing {
        path: folder_display,
        parent,
        total_bytes: summed.or(own.map(|size| size.total_bytes)),
        mark: mark.to_string(),
        project_id,
        entries,
        more_count,
        more_bytes,
        unknown_count,
        drive_measured,
    })
}

/// Measure a whole drive in the background. One per drive at a time.
pub fn explorer_measure_drive(
    state: &AppState,
    drive: String,
) -> Result<ExplorerMeasureProgress, String> {
    let drive = drive_letter(&drive)
        .ok_or_else(|| "Choose one of this PC's drives (C:, D:…).".to_string())?;
    if !local_drives().iter().any(|local| local.letter == drive) {
        return Err(format!(
            "{drive} isn't one of this PC's own drives right now. Nothing was measured."
        ));
    }
    start_measure(state, drive.clone(), drive_root(&drive))
}

/// Re-measure one folder (Rescan sizes) in the background.
pub fn explorer_measure_folder(
    state: &AppState,
    path: String,
) -> Result<ExplorerMeasureProgress, String> {
    let (drive, folder) = checked_folder(&path)?;
    start_measure(state, drive, folder)
}

/// After Find all and Refresh: measure the internal drives that weren't measured in
/// the last half hour (owner decision, 20 Nov 2026: USB and other external disks only
/// with the button). Returns the drives it started.
pub fn explorer_measure_auto(state: &AppState) -> Result<Vec<String>, String> {
    let summaries = state.db()?.explorer_drive_summaries().map_err(to_message)?;
    let now = chrono::Utc::now();
    let mut started = Vec::new();
    for drive in local_drives() {
        if drive.connection != "internal" {
            continue;
        }
        let key = path_key(&drive.letter);
        let fresh = summaries.iter().any(|summary| {
            summary.drive == key
                && summary.complete
                && chrono::DateTime::parse_from_rfc3339(&summary.measured_at)
                    .is_ok_and(|at| now.signed_duration_since(at) < AUTO_FRESH_FOR)
        });
        if fresh || state.explorer_jobs.running(&drive.letter) {
            continue;
        }
        if start_measure(state, drive.letter.clone(), drive_root(&drive.letter)).is_ok() {
            started.push(drive.letter);
        }
    }
    Ok(started)
}

/// Stop a drive's measurement. What it already measured is kept.
pub fn explorer_measure_stop(state: &AppState, drive: String) -> Result<(), String> {
    let drive = drive_letter(&drive).unwrap_or(drive);
    if let Some(job) = state.explorer_jobs.lock().get(&drive) {
        job.cancel.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// The measurements running now, and the last one of each drive in this session.
pub fn explorer_measure_status(state: &AppState) -> Vec<ExplorerMeasureProgress> {
    let mut list: Vec<_> = state
        .explorer_jobs
        .lock()
        .values()
        .map(ExplorerJobs::progress)
        .collect();
    list.sort_by(|a, b| a.drive.cmp(&b.drive));
    list
}

/// Open a folder (or show a file) in File Explorer by its path. Only a real folder
/// or file on this PC's own drives; links and junctions are refused.
pub fn explorer_reveal(path: String) -> Result<(), String> {
    let drive = drive_letter(&path)
        .ok_or_else(|| "Only folders on this PC's drives can be shown.".to_string())?;
    let clean = PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(&path));
    if !hangar_fs::local_metadata_probe_allowed(&clean) {
        return Err(format!("{drive} is a network drive. Nothing was opened."));
    }
    let metadata = std::fs::symlink_metadata(&clean)
        .map_err(|_| format!("{} isn't there any more.", clean.display()))?;
    if metadata.file_type().is_symlink() {
        return Err("That's a link to somewhere else, so Code Hangar doesn't open it.".into());
    }
    crate::reveal_path_external(&clean.to_string_lossy())
}

fn start_measure(
    state: &AppState,
    drive: String,
    root: PathBuf,
) -> Result<ExplorerMeasureProgress, String> {
    let db = state.db()?;
    let counters = Arc::new(MeasureCounters::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = {
        let mut jobs = state.explorer_jobs.lock();
        if jobs.get(&drive).is_some_and(|job| job.state == "running") {
            return Err(format!("{drive} is already being measured."));
        }
        let job = MeasureJob {
            drive: drive.clone(),
            path: root.to_string_lossy().into_owned(),
            state: "running".to_string(),
            counters: Arc::clone(&counters),
            cancel: Arc::clone(&cancel),
            started: Instant::now(),
            ended: None,
            message: None,
        };
        let progress = ExplorerJobs::progress(&job);
        jobs.insert(drive.clone(), job);
        progress
    };
    let marks = ProjectMarks::load(state);
    let jobs = state.explorer_jobs.clone();
    let thread_cancel = Arc::clone(&cancel);
    let handle = std::thread::Builder::new()
        .name(format!("explorer-measure-{drive}"))
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let outcome = run_measure(&db, &drive, &root, &marks, &thread_cancel, &counters);
            match outcome {
                Ok(true) => jobs.finish(&drive, "completed", None),
                Ok(false) => jobs.finish(
                    &drive,
                    "stopped",
                    Some("Stopped. What was measured so far is kept.".into()),
                ),
                Err(message) => jobs.finish(&drive, "failed", Some(message)),
            }
        })
        .map_err(|error| format!("Code Hangar couldn't start measuring ({error})."))?;
    state.background.track_with_stop(cancel, handle);
    Ok(progress)
}

/// Returns Ok(true) when complete, Ok(false) when stopped.
fn run_measure(
    db: &hangar_db::Db,
    drive: &str,
    root: &Path,
    marks: &ProjectMarks,
    cancel: &AtomicBool,
    counters: &MeasureCounters,
) -> Result<bool, String> {
    let drive_key = path_key(drive);
    let root_key = path_key(&root.to_string_lossy());
    let whole_drive = root_key == drive_key;
    let root_depth = root_key.matches('\\').count() as u32;
    let generation = if whole_drive {
        db.explorer_next_generation(&drive_key)
            .map_err(to_message)?
    } else {
        0
    };
    let keep = |path: &Path, depth: u32, totals: &FolderTotals| {
        if totals.bytes >= KEEP_BYTES || totals.files >= KEEP_FILES || depth + root_depth <= 1 {
            return true;
        }
        // "Measure sizes here" on one folder keeps each folder directly in
        // it, so that folder's listing shows every size (a listing no longer
        // measures small folders live).
        if !whole_drive && depth <= 1 {
            return true;
        }
        let key = path_key(&path.to_string_lossy());
        marks.roots.contains_key(&key) || marks.ancestors.contains(&key)
    };
    let options = MeasureOptions {
        keep: &keep,
        cancel,
        workers: MEASURE_WORKERS,
        background_priority: true,
    };
    let pending: Mutex<Vec<ExplorerFolderSize>> = Mutex::new(Vec::new());
    let collected: Mutex<Vec<ExplorerFolderSize>> = Mutex::new(Vec::new());
    let write_error: Mutex<Option<String>> = Mutex::new(None);
    let writer = Mutex::new(());
    let on_folder = |folder: hangar_fs::disk_usage::MeasuredFolder| {
        let key = path_key(&folder.path.to_string_lossy());
        let size = ExplorerFolderSize {
            parent_key: if key == drive_key {
                String::new()
            } else {
                parent_key(&key)
            },
            path_key: key,
            total_bytes: folder.totals.bytes,
            file_count: folder.totals.files,
            folder_count: folder.totals.folders,
            newest_ms: folder.totals.newest_ms,
            skipped_count: folder.totals.skipped,
        };
        if !whole_drive {
            collected
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(size);
            return;
        }
        let batch = {
            let mut pending = pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.push(size);
            if pending.len() < STORE_BATCH {
                return;
            }
            std::mem::take(&mut *pending)
        };
        let _one_writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = db.explorer_store_sizes(&drive_key, generation, &batch) {
            *write_error.lock().unwrap_or_else(PoisonError::into_inner) = Some(to_message(error));
        }
    };
    let totals = measure_tree(root, &options, counters, &on_folder);
    if let Some(error) = write_error
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
    {
        return Err(format!(
            "Code Hangar couldn't save the sizes it measured ({error})."
        ));
    }
    if whole_drive {
        let rest = pending.into_inner().unwrap_or_else(PoisonError::into_inner);
        db.explorer_store_sizes(&drive_key, generation, &rest)
            .map_err(to_message)?;
        let complete = totals.is_some();
        let totals = totals.unwrap_or(FolderTotals {
            bytes: counters.bytes.load(Ordering::Relaxed),
            files: counters.files.load(Ordering::Relaxed),
            folders: counters.folders.load(Ordering::Relaxed),
            newest_ms: None,
            skipped: 0,
        });
        db.explorer_finish_drive(&ExplorerDriveSummary {
            drive: drive_key,
            generation,
            measured_at: chrono::Utc::now().to_rfc3339(),
            total_bytes: totals.bytes,
            file_count: totals.files,
            folder_count: totals.folders,
            skipped_count: totals.skipped,
            complete,
        })
        .map_err(to_message)?;
        return Ok(complete);
    }
    if totals.is_none() {
        return Ok(false);
    }
    let sizes = collected
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let mut ancestors = Vec::new();
    let mut parent = parent_key(&root_key);
    while !parent.is_empty() {
        ancestors.push(parent.clone());
        parent = parent_key(&parent);
    }
    db.explorer_replace_subtree(&drive_of_key(&root_key), &root_key, &ancestors, &sizes)
        .map_err(to_message)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_keys_ignore_case_separators_and_the_long_path_prefix() {
        assert_eq!(path_key(r"C:\Users\Me\"), r"c:\users\me");
        assert_eq!(path_key(r"\\?\C:\Users/Me"), r"c:\users\me");
        assert_eq!(path_key(r"C:\"), "c:");
        assert_eq!(parent_key(r"c:\users\me"), r"c:\users");
        assert_eq!(parent_key("c:"), "");
        assert_eq!(drive_letter(r"d:\x"), Some("D:".into()));
        assert_eq!(drive_letter("C:"), Some("C:".into()));
        assert_eq!(drive_letter(r"\\server\share"), None);
        assert_eq!(drive_letter("C:relative"), None);
    }

    #[test]
    fn only_registered_projects_color_their_root_and_the_folders_above() {
        let marks = ProjectMarks {
            roots: HashMap::from([(r"c:\work\app".to_string(), 7)]),
            ancestors: HashSet::from([r"c:\work".to_string(), "c:".to_string()]),
        };
        assert_eq!(marks.mark(r"c:\work\app"), ("project", Some(7)));
        assert_eq!(marks.mark(r"c:\work"), ("containsProject", None));
        assert_eq!(marks.mark(r"c:\work\other"), ("none", None));
        assert!(marks.inside_a_project(r"c:\work\app\src"));
        assert!(!marks.inside_a_project(r"c:\work\application"));
        assert!(under_tool_folder(r"c:\work\app\node_modules\left-pad"));
        assert!(!under_tool_folder(r"c:\work\app"));
    }

    #[test]
    fn a_listing_shows_sizes_biggest_first_and_marks_what_looks_like_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("big")).unwrap();
        std::fs::write(root.join("big").join("data.bin"), vec![0u8; 5000]).unwrap();
        std::fs::create_dir_all(root.join("repo").join(".git")).unwrap();
        std::fs::write(root.join("note.txt"), b"hi").unwrap();
        let state = AppState::memory().unwrap();
        let listing = explorer_list(&state, root.to_string_lossy().into_owned()).unwrap();
        // Known sizes first (the file), then the folders nothing measured, by name.
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["note.txt", "big", "repo"]);
        assert_eq!(listing.entries[1].bytes, None);
        assert_eq!(listing.entries[1].size_source, "unknown");
        let repo = listing.entries.iter().find(|e| e.name == "repo").unwrap();
        // The test folder may sit under AppData, whose folders are never offered as projects.
        let temp_key = format!(r"{}\x", path_key(&root.to_string_lossy()));
        let expected = if under_tool_folder(&temp_key) {
            "none"
        } else {
            "looksLikeProject"
        };
        assert_eq!(repo.mark, expected);
        assert!(looks_like_project(&root.join("repo")));
        let note = listing
            .entries
            .iter()
            .find(|e| e.name == "note.txt")
            .unwrap();
        assert_eq!(note.kind, "file");
        assert_eq!(listing.total_bytes, None, "two folders aren't measured yet");
        assert_eq!(listing.unknown_count, 2);

        // Once measured (the person's button), the stored size is shown, biggest first.
        let db = state.db().unwrap();
        let marks = ProjectMarks {
            roots: HashMap::new(),
            ancestors: HashSet::new(),
        };
        let drive = drive_letter(&root.to_string_lossy()).unwrap();
        run_measure(
            &db,
            &drive,
            root,
            &marks,
            &AtomicBool::new(false),
            &MeasureCounters::default(),
        )
        .unwrap();
        drop(db);
        let listing = explorer_list(&state, root.to_string_lossy().into_owned()).unwrap();
        let big = listing.entries.iter().find(|e| e.name == "big").unwrap();
        assert_eq!(big.bytes, Some(5000));
        assert_eq!(big.size_source, "measured");
        assert_eq!(listing.entries[0].name, "big");
    }

    /// W2.4: opening a folder never measures anything live. On a tree with no
    /// stored sizes every folder comes back unmeasured, nothing is written to
    /// the size store, and the listing doesn't walk the subfolders.
    #[test]
    fn a_listing_never_measures_and_writes_no_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("area");
        for index in 0..30 {
            let folder = root.join(format!("folder{index:02}"));
            std::fs::create_dir_all(folder.join("deep").join("deeper")).unwrap();
            std::fs::write(
                folder.join("deep").join("deeper").join("f.bin"),
                vec![0u8; 64],
            )
            .unwrap();
        }
        let state = AppState::memory().unwrap();
        let started = Instant::now();
        let listing = explorer_list(&state, root.to_string_lossy().into_owned()).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(listing.entries.len(), 30);
        assert!(listing
            .entries
            .iter()
            .all(|entry| entry.bytes.is_none() && entry.size_source == "unknown"));
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_by_key(|name| name.to_lowercase());
        assert_eq!(names, sorted, "unknown sizes are sorted by name");
        assert_eq!(listing.unknown_count, 30);
        let db = state.db().unwrap();
        let folder_key = path_key(&root.to_string_lossy());
        assert!(db.explorer_child_sizes(&folder_key).unwrap().is_empty());
        assert!(db.explorer_folder_size(&folder_key).unwrap().is_none());
        assert!(db.explorer_drive_summaries().unwrap().is_empty());
    }

    #[test]
    fn measuring_a_folder_keeps_the_totals_and_a_listing_reads_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("area");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a").join("f.bin"), vec![0u8; 700]).unwrap();
        let state = AppState::memory().unwrap();
        let db = state.db().unwrap();
        let marks = ProjectMarks {
            roots: HashMap::new(),
            ancestors: HashSet::new(),
        };
        let drive = drive_letter(&root.to_string_lossy()).unwrap();
        // Nothing stored for this folder yet: the subtree is inserted as measured.
        let done = run_measure(
            &db,
            &drive,
            &root,
            &marks,
            &AtomicBool::new(false),
            &MeasureCounters::default(),
        )
        .unwrap();
        assert!(done);
        let stored = db
            .explorer_folder_size(&path_key(&root.to_string_lossy()))
            .unwrap()
            .unwrap();
        assert_eq!(stored.total_bytes, 700);
        assert_eq!(stored.file_count, 1);
    }

    #[test]
    fn links_network_paths_and_files_are_refused_as_folders() {
        assert!(checked_folder(r"\\server\share\x").is_err());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(checked_folder(&file.to_string_lossy()).is_err());
        assert!(checked_folder(&format!("{}\\..\\x", dir.path().display())).is_err());
    }
}
