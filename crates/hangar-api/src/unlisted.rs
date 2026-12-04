//! Review & clean › Delete: folders the scan keeps as one item (owner
//! decision of 2026-09-26: "tudo deve poder ser apagável, desde que
//! devidamente assinalado e avisado", everything must be deletable, as long
//! as it is clearly marked and warned).
//!
//! The scanner records node_modules, target, .venv, .git and the like as one
//! sized item and never lists inside them (hangar-fs, `is_build_dependency_dir_name`).
//! When the person ticks them in the Delete dialog, the delete check lists
//! them now, on demand, and every file inside joins the checked list with the
//! same one-by-one reading as any other file:
//!
//! - nothing is followed: a link (junction, symbolic link, other reparse
//!   point) or a cloud-synced entry found inside is kept and listed like any
//!   other link, so the link hold (link_hold.rs) sees it; each folder is
//!   checked again right before and right after it is listed (still a plain
//!   folder, still the same one), so a folder swapped for a link meanwhile is
//!   never listed through;
//! - private and `.ssh` files stay; a `.git` folder's files stay unless the
//!   person ticked the Git folders themselves (their own tick, off by
//!   default); a `.ssh` folder is never listed;
//! - a shared cache used by other programs (`.cache`, npm's and pip's caches,
//!   the pnpm store, Cargo's registry, uv's cache, Go's module cache:
//!   [`is_inside_cache_folder`]) has its own tick: unticked it stays whole, named as the shared cache it is,
//!   and every file found inside one stays as shared; ticked, it is listed
//!   like any other ticked folder and its files are checked one by one. The
//!   programs that use it download those files again when they need them;
//! - a folder that holds another project Code Hangar lists, or lies inside
//!   one, stays whole: its files are that project's too. The other roots are
//!   compared as text and by folder identity (volume and file id), so a root
//!   written through a junction or another spelling still counts;
//! - a folder with its own Git history anywhere inside (a `.git` folder or
//!   `.git` file, such as a project cloned there by hand, maybe with edits
//!   never committed) keeps the ticked folder whole;
//! - settings written by hand, which no tool rebuilds, stay even when their
//!   folder is ticked: Cargo's per-project `.cargo/config.toml` and
//!   `.cargo/config` ([`is_hand_written_config`]);
//! - a folder Code Hangar can't read completely stays as one item, and
//!   nothing in it is deleted;
//! - every ticked folder is walked first, counting as it lists; above
//!   [`MAX_LISTED_FILES`] files or [`MAX_LISTED_BYTES`], or after
//!   [`MAX_WALKED_ENTRIES`] entries, the check is refused in plain words
//!   before any file is read. The sizes read while checking are counted
//!   against the same limit again. So is a listing that would add more
//!   files than one delete takes ([`hangar_mutation::REVIEW_DELETE_MAX_OBJECTS`],
//!   when the caller passes what is left of it).
//!
//! The delete check, and the backup of "Back up, then delete", list these
//! folders without Code Hangar's list open and with the file-action lock held
//! only for reading ([`list_watched`], from delete_flow.rs): they report each
//! step (listing, then reading each file) to a [`MutationWatcher`] and stop at
//! the next entry or file when the person presses Stop. Everything gathered
//! is then dropped. Memory stays bounded by the limits above: paths, sizes and
//! hashes, never contents.
//!
//! delete_flow_scan_tests.rs checks a 3,000-file node_modules this way in the
//! normal test lanes; the same test at 60,000 files is ignored there and run
//! on demand for timings (`perf_a_60000_file_node_modules`, see its doc).
//!
//! Nothing here writes anything.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hangar_mutation::{
    FileStamp, KeptReason, MutationPhase, MutationStep, MutationWatcher, SilentWatcher,
};

use crate::{
    is_cloud_reparse_kind, ConcreteMutationItem, DeleteUnlistedFolder, PlanItems, PlanKeptItem,
    UnlistedInclude,
};

/// At most this many files are listed from these folders in one check.
pub(crate) const MAX_LISTED_FILES: u64 = 500_000;
/// At most this many bytes of files are listed from these folders in one
/// check (each is read to check it).
pub(crate) const MAX_LISTED_BYTES: u64 = 50 * 1024 * 1024 * 1024;
/// At most this many entries (files, folders and links) are walked, so a
/// folder of empty sub-folders can't keep the check running either.
pub(crate) const MAX_WALKED_ENTRIES: u64 = 1_000_000;
/// How often, at most, a running listing reports where it is.
const REPORT_EVERY: Duration = Duration::from_millis(50);

/// `DeleteUnlistedFolder::kept_whole`: a shared cache used by other programs.
pub(crate) const KEPT_SHARED_CACHE: &str = "sharedCache";
/// `DeleteUnlistedFolder::kept_whole`: it holds another project Code Hangar
/// lists, or lies inside one.
pub(crate) const KEPT_OTHER_PROJECT: &str = "otherProject";
/// `DeleteUnlistedFolder::kept_whole`: a folder inside it has its own Git
/// history (a `.git` folder or file), such as a project cloned there by hand.
pub(crate) const KEPT_GIT_REPO: &str = "gitRepo";

/// Folder identity: (volume, file id).
type FolderId = (String, String);

/// Other listed projects' roots that can keep a ticked folder whole, as
/// comparison keys ([`folder_key`]) and as folder identities. Either match
/// keeps it whole.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct OtherRoots {
    pub keys: Vec<String>,
    pub identities: HashSet<FolderId>,
    /// At least one listed root could not be proved to be a direct-local,
    /// non-link folder. Its target is unknowable without following it, so a
    /// destructive listing must conservatively keep every ticked folder.
    pub opaque: bool,
    /// Every other project's root as listed, sorted: where a root with a new
    /// identity really is ([`ListedFrom::overlapped_by`]), and any change to
    /// them reads as a change.
    pub paths: Vec<String>,
}

/// A test hook run with the folder about to be listed.
#[cfg(test)]
pub(crate) type ListingHook = Option<Box<dyn FnMut(&Path)>>;
/// A test hook run once, between the walk and the reading.
#[cfg(test)]
pub(crate) type AfterWalkHook = Option<Box<dyn FnMut()>>;
/// A test hook run before each file is read, with how many were read before it.
#[cfg(test)]
pub(crate) type ReadingHook = Option<Box<dyn FnMut(u64)>>;

#[cfg(test)]
thread_local! {
    /// A lower file limit for one test thread, so a test can reach it with a few files.
    pub(crate) static TEST_MAX_LISTED_FILES: std::cell::Cell<Option<u64>> =
        const { std::cell::Cell::new(None) };
    /// A lower byte limit for one test thread.
    pub(crate) static TEST_MAX_LISTED_BYTES: std::cell::Cell<Option<u64>> =
        const { std::cell::Cell::new(None) };
    /// A lower entry limit for one test thread.
    pub(crate) static TEST_MAX_WALKED_ENTRIES: std::cell::Cell<Option<u64>> =
        const { std::cell::Cell::new(None) };
    /// How many files this test thread read one by one to check them.
    pub(crate) static TEST_INSPECTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Runs before each folder below a ticked folder is listed.
    pub(crate) static TEST_BEFORE_LISTING: std::cell::RefCell<ListingHook> =
        const { std::cell::RefCell::new(None) };
    /// Runs once every ticked folder was walked, before any file is read.
    pub(crate) static TEST_AFTER_WALK: std::cell::RefCell<AfterWalkHook> =
        const { std::cell::RefCell::new(None) };
    /// Runs before each file found is read (not before those kept by their path).
    pub(crate) static TEST_BEFORE_READING: std::cell::RefCell<ReadingHook> =
        const { std::cell::RefCell::new(None) };
}

fn max_listed_files() -> u64 {
    #[cfg(test)]
    if let Some(limit) = TEST_MAX_LISTED_FILES.with(std::cell::Cell::get) {
        return limit;
    }
    MAX_LISTED_FILES
}

fn max_listed_bytes() -> u64 {
    #[cfg(test)]
    if let Some(limit) = TEST_MAX_LISTED_BYTES.with(std::cell::Cell::get) {
        return limit;
    }
    MAX_LISTED_BYTES
}

fn max_walked_entries() -> u64 {
    #[cfg(test)]
    if let Some(limit) = TEST_MAX_WALKED_ENTRIES.with(std::cell::Cell::get) {
        return limit;
    }
    MAX_WALKED_ENTRIES
}

/// What kind of folder the scan kept as one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderKind {
    /// Package, build and tool folders: tools usually rebuild them.
    Rebuildable,
    /// A `.git` folder: the project's history. No tool rebuilds it.
    Git,
    /// `.ssh`: keys. Never listed or deleted.
    Never,
}

impl FolderKind {
    pub(crate) fn of(relative: &str) -> Self {
        let parts: Vec<String> = relative
            .split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        if parts.iter().any(|part| part == ".ssh") {
            FolderKind::Never
        } else if parts.last().map(String::as_str) == Some(".git") {
            FolderKind::Git
        } else {
            FolderKind::Rebuildable
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            FolderKind::Rebuildable => "rebuildable",
            FolderKind::Git => "git",
            FolderKind::Never => "never",
        }
    }

    fn included(self, include: UnlistedInclude) -> bool {
        match self {
            FolderKind::Rebuildable => include.rebuildable,
            FolderKind::Git => include.git,
            FolderKind::Never => false,
        }
    }
}

/// One folder of a cleanup check that the scan keeps as one item.
#[derive(Debug, Clone)]
pub(crate) struct UnlistedFolder {
    /// Project-relative, `/` separators, as the scan named it.
    pub relative: String,
    pub path: PathBuf,
    pub scanned_bytes: Option<u64>,
}

/// What listing the ticked folders added to a check.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    pub items: Vec<ConcreteMutationItem>,
    pub kept: Vec<PlanKeptItem>,
    pub links: Vec<PlanKeptItem>,
    pub facts: Vec<DeleteUnlistedFolder>,
}

/// The line a check stopped by the person answers with. Nothing it gathered
/// is kept, and nothing was deleted.
pub(crate) const STOPPED: &str = "Stopped. Nothing was checked or deleted.";

/// Which limit a listing went over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    /// More than [`MAX_LISTED_FILES`] files.
    Files,
    /// More than [`MAX_LISTED_BYTES`] of files, found or read while checking.
    Bytes,
    /// More than [`MAX_WALKED_ENTRIES`] files, folders and links.
    Entries,
}

/// The ticked folders hold more than one check lists at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TooBig {
    /// Project-relative, `\` separators: the folders that were being listed.
    pub folders: Vec<String>,
    pub limit: Limit,
}

/// "node_modules" or "node_modules and 2 more folders", with the verb and
/// pronoun that go with it.
fn named_folders(folders: &[String]) -> (String, &'static str, &'static str) {
    let named = match folders {
        [] => "The folders you included".to_string(),
        [one] => one.clone(),
        [first, rest @ ..] => format!(
            "{first} and {} more {}",
            rest.len(),
            if rest.len() == 1 { "folder" } else { "folders" }
        ),
    };
    if folders.len() == 1 {
        (named, "holds", "it")
    } else {
        (named, "hold", "them")
    }
}

impl TooBig {
    pub(crate) fn message(&self) -> String {
        let (named, verb, them) = named_folders(&self.folders);
        let what = match self.limit {
            Limit::Files => format!(
                "more than {} files, which is more than Code Hangar checks one by one at once",
                crate::format_count(max_listed_files())
            ),
            Limit::Bytes => format!(
                "more than {} GB of files, which is more than Code Hangar checks one by one at once",
                MAX_LISTED_BYTES / (1024 * 1024 * 1024)
            ),
            Limit::Entries => format!(
                "more than {} files and folders, which is more than Code Hangar lists at once",
                crate::format_count(max_walked_entries())
            ),
        };
        format!(
            "{named} {verb} {what}. Nothing was deleted. Untick {them}, or delete a smaller folder first."
        )
    }
}

/// How many more files one delete can take (what the check's own files
/// leave of it), and the most one delete takes at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeleteRoom {
    pub left: u64,
    pub most: u64,
}

/// With the ticked folders, the list would hold more files than one delete
/// takes. Found before any file is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TooMany {
    /// Project-relative, `\` separators: the folders that were listed.
    pub folders: Vec<String>,
    /// The most files one delete takes.
    pub most: u64,
}

impl TooMany {
    pub(crate) fn message(&self) -> String {
        let (named, _, them) = named_folders(&self.folders);
        format!(
            "With {named} included, this list would have more than {} files, which is more than Code Hangar deletes at once. Nothing was deleted. Untick {them}, or delete a smaller folder first.",
            crate::format_count(self.most)
        )
    }
}

/// Why listing the ticked folders gave no list. Nothing gathered is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListError {
    TooBig(TooBig),
    TooMany(TooMany),
    /// The person pressed Stop.
    Stopped,
}

impl ListError {
    pub(crate) fn message(&self) -> String {
        match self {
            ListError::TooBig(too_big) => too_big.message(),
            ListError::TooMany(too_many) => too_many.message(),
            ListError::Stopped => STOPPED.to_string(),
        }
    }
}

#[derive(Default)]
struct Budget {
    files: u64,
    bytes: u64,
    entries: u64,
}

impl Budget {
    fn exceeded(&self) -> Option<Limit> {
        if self.files > max_listed_files() {
            Some(Limit::Files)
        } else if self.bytes > max_listed_bytes() {
            Some(Limit::Bytes)
        } else if self.entries > max_walked_entries() {
            Some(Limit::Entries)
        } else {
            None
        }
    }
}

/// Reports where a listing is to its watcher: at most every
/// [`REPORT_EVERY`], and always when `force` is set (a new folder, a new
/// phase, the end).
struct Progress<'a> {
    watcher: &'a dyn MutationWatcher,
    last: Option<Instant>,
}

impl<'a> Progress<'a> {
    fn new(watcher: &'a dyn MutationWatcher) -> Self {
        Self {
            watcher,
            last: None,
        }
    }

    /// The person pressed Stop.
    fn stopped(&self) -> bool {
        self.watcher.cancelled()
    }

    fn report(&mut self, force: bool, step: impl FnOnce() -> MutationStep) {
        let now = Instant::now();
        if !force
            && self
                .last
                .is_some_and(|last| now.duration_since(last) < REPORT_EVERY)
        {
            return;
        }
        self.last = Some(now);
        self.watcher.step(&step());
    }
}

/// A folder's contents as listed now, nothing followed.
#[derive(Default)]
struct Walked {
    /// (path, project-relative with `/`, bytes, why it stays by its path
    /// alone: then it is never read)
    files: Vec<(PathBuf, String, u64, Option<KeptReason>)>,
    /// (path, project-relative with `/`, Link or CloudOnly)
    links: Vec<(PathBuf, String, KeptReason)>,
}

enum WalkError {
    /// Something inside couldn't be read: the folder stays as one item.
    Unreadable,
    TooBig(Limit),
    /// A folder inside is another listed project's root (by identity).
    OtherProject,
    /// A folder inside has its own Git history.
    GitRepo,
    /// The person pressed Stop.
    Stopped,
}

/// An entry is a link or cloud-synced entry (any reparse point): kept, never
/// followed. `Some(reason)` for one.
fn link_reason(path: &Path, metadata: &std::fs::Metadata) -> Option<KeptReason> {
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || metadata.file_type().is_symlink()
    };
    #[cfg(not(windows))]
    let reparse = metadata.file_type().is_symlink();
    if !reparse {
        return None;
    }
    let identity = hangar_fs::inspect_path_identity(path);
    Some(if is_cloud_reparse_kind(identity.reparse_kind.as_deref()) {
        KeptReason::CloudOnly
    } else {
        KeptReason::Link
    })
}

/// The identity (volume, file id) of `path` when it is a plain folder read
/// without following anything; `None` for anything else.
fn folder_identity(path: &Path) -> Option<FolderId> {
    if !hangar_fs::local_metadata_probe_allowed(path) {
        return None;
    }
    hangar_fs::validate_local_scan_root(path).ok()?;
    let identity = hangar_fs::inspect_path_identity(path);
    if identity.inaccessible || identity.is_reparse || identity.is_symlink {
        return None;
    }
    Some((identity.volume_id?, identity.inode_key?))
}

/// The folder identity of another project's root. A root that is itself a
/// link is deliberately opaque: following it could contact a UNC, mapped or
/// cloud target before consent. Reads direct-local metadata only; `None` when
/// the exact folder cannot be proved safely.
pub(crate) fn root_identity(path: &Path) -> Option<FolderId> {
    if !hangar_fs::local_metadata_probe_allowed(path) {
        return None;
    }
    hangar_fs::validate_local_scan_root(path).ok()?;
    let identity = hangar_fs::inspect_path_identity(path);
    if identity.inaccessible || identity.is_reparse || identity.is_symlink {
        return None;
    }
    Some((identity.volume_id?, identity.inode_key?))
}

/// The other projects' `roots` (paths as listed) that can keep a ticked
/// folder of the project at `own_root` whole: as text, only those strictly
/// inside it ([`roots_inside_project`]); by identity, every root except the
/// project's own root and the folders above it (as written and as
/// resolved), which hold every folder of the project and say nothing about
/// any one of them.
pub(crate) fn other_roots(own_root: Option<&str>, roots: &[String]) -> OtherRoots {
    let own_root = own_root.filter(|root| !root.trim().is_empty());
    let mut keys = roots_inside_project(
        own_root.map(folder_key).as_deref(),
        roots.iter().map(|root| folder_key(root)).collect(),
    );
    keys.sort();
    let mut paths = roots.to_vec();
    paths.sort();
    let mut above: HashSet<FolderId> = HashSet::new();
    if let Some(own_root) = own_root {
        let written = PathBuf::from(own_root);
        above.extend(written.ancestors().filter_map(root_identity));
    }
    let mut opaque = false;
    let identities = roots
        .iter()
        .filter_map(|root| match root_identity(Path::new(root)) {
            Some(identity) => Some(identity),
            None => {
                opaque = true;
                None
            }
        })
        .filter(|identity| !above.contains(identity))
        .collect();
    OtherRoots {
        keys,
        identities,
        opaque,
        paths,
    }
}

/// The ticked folders whose files joined a reviewed list, and the other
/// projects' roots its check read, so confirm and start can tell whether a
/// project added to Code Hangar's list since then would keep one of those
/// folders whole.
#[derive(Debug, Clone)]
pub(crate) struct ListedFrom {
    pub project_id: i64,
    pub other_roots: OtherRoots,
    /// Each ticked folder whose files joined the list.
    pub folders: Vec<PathBuf>,
}

impl ListedFrom {
    /// What a check took files from: each folder of `pending` its report
    /// (`facts`) says it listed. `None` when it listed none.
    pub(crate) fn of(pending: &Pending, facts: &[DeleteUnlistedFolder]) -> Option<Self> {
        let folders: Vec<PathBuf> = pending
            .folders
            .iter()
            .filter(|folder| {
                let shown = folder.relative.replace('/', "\\");
                facts.iter().any(|fact| fact.included && fact.path == shown)
            })
            .map(|folder| folder.path.clone())
            .collect();
        (!folders.is_empty()).then(|| Self {
            project_id: pending.project_id,
            other_roots: pending.other_roots.clone(),
            folders,
        })
    }

    /// A root in `now` that the check didn't read holds one of the folders,
    /// is one, or lies inside one, as text or by folder identity, the way the
    /// listing tells: the listing would keep that folder whole now. A root
    /// gone since changes nothing. A folder that can't be read now counts as
    /// overlapped when any root is new (it can't be told apart).
    pub(crate) fn overlapped_by(&self, now: &OtherRoots) -> bool {
        let before = &self.other_roots;
        if *now == *before {
            return false;
        }
        if now.opaque {
            return true;
        }
        let keys: Vec<String> = now
            .keys
            .iter()
            .filter(|key| !before.keys.contains(key))
            .cloned()
            .collect();
        let identities: HashSet<FolderId> = now
            .identities
            .difference(&before.identities)
            .cloned()
            .collect();
        // Where each root with a new identity really is (a link or another
        // spelling resolved), to find one inside a folder.
        let real: Vec<PathBuf> = if identities.is_empty() {
            Vec::new()
        } else {
            now.paths
                .iter()
                .filter(|root| {
                    root_identity(Path::new(root))
                        .is_some_and(|identity| identities.contains(&identity))
                })
                .map(PathBuf::from)
                .collect()
        };
        self.folders.iter().any(|folder| {
            if overlaps_another_project(folder, &keys)
                || inside_another_project(folder, &identities)
            {
                return true;
            }
            if identities.is_empty() {
                return false;
            }
            let Some(identity) = folder_identity(folder) else {
                return true;
            };
            identities.contains(&identity)
                || real.iter().any(|root| {
                    root.ancestors()
                        .filter_map(folder_identity)
                        .any(|above| above == identity)
                })
        })
    }
}

/// `folder` lies inside another project's root, by folder identity.
fn inside_another_project(folder: &Path, identities: &HashSet<FolderId>) -> bool {
    !identities.is_empty()
        && folder
            .ancestors()
            .skip(1)
            .filter_map(folder_identity)
            .any(|identity| identities.contains(&identity))
}

/// A file inside a ticked folder that someone wrote by hand and no tool
/// rebuilds: Cargo's per-project settings (`.cargo/config.toml`, and the
/// older `.cargo/config`). It stays even when its folder is ticked.
pub(crate) fn is_hand_written_config(relative: &str) -> bool {
    let parts: Vec<String> = relative
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    match parts.as_slice() {
        [.., folder, name] => {
            folder == ".cargo" && matches!(name.as_str(), "config" | "config.toml")
        }
        _ => false,
    }
}

/// List `root` (project-relative `relative`) without following anything.
/// A root that is gone lists as empty. The budget is counted as each entry
/// is read, so a huge folder is refused while it is being listed. A folder
/// that is another project's root (`other_roots`, by identity), or one with
/// its own Git history, stops the listing: the ticked folder stays whole.
/// `shown` is the ticked folder as the dialog names it, for the progress
/// line; Stop is read at every entry.
fn walk(
    root: &Path,
    relative: &str,
    shown: &str,
    include: UnlistedInclude,
    budget: &mut Budget,
    other_roots: &HashSet<FolderId>,
    progress: &mut Progress<'_>,
) -> Result<Walked, WalkError> {
    if !hangar_fs::local_metadata_probe_allowed(root) {
        return Err(WalkError::Unreadable);
    }
    let parent = root.parent().ok_or(WalkError::Unreadable)?;
    let _entry_parent_chain =
        hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(parent)
            .map_err(|_| WalkError::Unreadable)?;
    match std::fs::symlink_metadata(root) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Walked::default()),
        Err(_) => return Err(WalkError::Unreadable),
    }
    hangar_fs::validate_local_scan_root(root).map_err(|_| WalkError::Unreadable)?;
    // The folder itself must still be a plain folder: a link there now is
    // never followed.
    let root_identity = folder_identity(root).ok_or(WalkError::Unreadable)?;
    if other_roots.contains(&root_identity) {
        return Err(WalkError::OtherProject);
    }
    let mut walked = Walked::default();
    let mut folders = vec![(
        root.to_path_buf(),
        relative.trim_end_matches('/').to_string(),
        root_identity,
    )];
    while let Some((folder, folder_relative, identity)) = folders.pop() {
        let _folder_chain =
            hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(&folder)
                .map_err(|_| WalkError::Unreadable)?;
        #[cfg(test)]
        TEST_BEFORE_LISTING.with(|hook| {
            if let Some(hook) = hook.borrow_mut().as_mut() {
                hook(&folder);
            }
        });
        if progress.stopped() {
            return Err(WalkError::Stopped);
        }
        // Still the same plain folder it was when its parent was listed: a
        // folder swapped for a link (or another folder) since is never listed.
        if folder_identity(&folder).as_ref() != Some(&identity) {
            return Err(WalkError::Unreadable);
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&folder).map_err(|_| WalkError::Unreadable)? {
            budget.entries += 1;
            if let Some(limit) = budget.exceeded() {
                return Err(WalkError::TooBig(limit));
            }
            if progress.stopped() {
                return Err(WalkError::Stopped);
            }
            let entry = entry.map_err(|_| WalkError::Unreadable)?;
            // The entry's own data, never its target's: a directory entry's
            // metadata doesn't follow a link, on Windows or elsewhere.
            let metadata = entry.metadata().map_err(|_| WalkError::Unreadable)?;
            let name = entry.file_name().to_string_lossy().to_string();
            // Its own Git history (a folder, or a file naming one elsewhere):
            // a project someone may have edited, which no tool rebuilds.
            if name.eq_ignore_ascii_case(".git") {
                return Err(WalkError::GitRepo);
            }
            entries.push((entry.path(), name, metadata));
        }
        // And still the same folder once listed.
        if folder_identity(&folder).as_ref() != Some(&identity) {
            return Err(WalkError::Unreadable);
        }
        entries.sort_by(|left, right| left.1.cmp(&right.1));
        for (path, name, metadata) in entries {
            let entry_relative = format!("{folder_relative}/{name}");
            if let Some(reason) = link_reason(&path, &metadata) {
                walked.links.push((path, entry_relative, reason));
            } else if metadata.is_dir() {
                let identity = folder_identity(&path).ok_or(WalkError::Unreadable)?;
                if other_roots.contains(&identity) {
                    return Err(WalkError::OtherProject);
                }
                folders.push((path, entry_relative, identity));
            } else if metadata.is_file() {
                budget.files += 1;
                budget.bytes = budget.bytes.saturating_add(metadata.len());
                if let Some(limit) = budget.exceeded() {
                    return Err(WalkError::TooBig(limit));
                }
                let by_path = kept_by_path(&path, &entry_relative, include);
                walked
                    .files
                    .push((path, entry_relative, metadata.len(), by_path));
                progress.report(false, || MutationStep {
                    phase: MutationPhase::List,
                    done_items: budget.files,
                    total_items: 0,
                    done_bytes: budget.bytes,
                    total_bytes: 0,
                    current: shown.to_string(),
                });
            } else {
                return Err(WalkError::Unreadable);
            }
        }
    }
    Ok(walked)
}

/// One listed file: the delete may take it, or it stays and why.
enum Checked {
    Item(ConcreteMutationItem),
    Kept(KeptReason),
}

/// Why a file found in a ticked folder stays by its path alone, before
/// anything reads it; `None` when it must be read to tell.
fn kept_by_path(path: &Path, relative: &str, include: UnlistedInclude) -> Option<KeptReason> {
    let text = path.to_string_lossy();
    // `.ssh` always stays; a private file unless private files were ticked; a
    // Git folder's files (also one found inside a package folder) unless the
    // Git folders were ticked; any other protected file unless protected files were.
    if let Some(reason) = crate::delete_flow::kept_by_kind(&text, include) {
        return Some(reason);
    }
    // A shared cache used by other programs (node_modules\.cache and the
    // like) has its own tick: unticked, a file
    // found inside one stays as shared; ticked, it is checked like any other
    // file. Only cache-folder names count here: a package named transformers
    // or torch is the project's own.
    if is_inside_cache_folder(relative) && !include.caches {
        return Some(KeptReason::Shared);
    }
    // Settings written by hand: no tool rebuilds them. Protected unless ticked.
    if is_hand_written_config(relative) && !include.protected {
        return Some(KeptReason::Protected);
    }
    None
}

/// Read one file its path doesn't keep: identity, size, time and BLAKE3
/// through one no-follow handle, or, for counts only, its size and time.
fn check_file(
    path: &Path,
    relative: &str,
    bytes: u64,
    inspect: bool,
) -> Result<Checked, WalkError> {
    if !hangar_fs::local_metadata_probe_allowed(path) {
        return Err(WalkError::Unreadable);
    }
    hangar_mutation::validate_local_mutation_path(path).map_err(|_| WalkError::Unreadable)?;
    if !inspect {
        // Counts only (before "Back up, then delete" makes its backup): the
        // full check reads every file.
        let file = hangar_fs::open_local_file_no_recall(path).map_err(|_| WalkError::Unreadable)?;
        let metadata = file.metadata().map_err(|_| WalkError::Unreadable)?;
        if !metadata.is_file() {
            return Err(WalkError::Unreadable);
        }
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|since| i64::try_from(since.as_secs()).ok());
        return Ok(Checked::Item(ConcreteMutationItem {
            source: path.to_path_buf(),
            relative: relative.to_string(),
            expected_source_stamp: FileStamp {
                volume_id: String::new(),
                file_id: String::new(),
                bytes,
                modified_unix_seconds: modified,
            },
            expected_source_hash: String::new(),
            has_extra_data: false,
        }));
    }
    #[cfg(test)]
    TEST_INSPECTED.with(|count| count.set(count.get() + 1));
    match hangar_mutation::inspect_review_delete_file(path) {
        Ok(facts) if facts.link_count > 1 => Ok(Checked::Kept(KeptReason::MultiName)),
        Ok(facts) => {
            let has_extra_data = facts.has_extra_data();
            Ok(Checked::Item(ConcreteMutationItem {
                source: path.to_path_buf(),
                relative: relative.to_string(),
                expected_source_stamp: facts.stamp,
                expected_source_hash: facts.blake3,
                has_extra_data,
            }))
        }
        Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) => {
            Ok(Checked::Kept(KeptReason::InUse))
        }
        Err(_) => Err(WalkError::Unreadable),
    }
}

/// A path inside a ticked folder — or a folder the scan kept as one item
/// itself — lies in a cache folder other programs share. Only genuine
/// cache-folder names count (`.cache`, npm's cache, the pnpm store, Cargo's
/// registry, pip's and uv's caches, Go's module cache, Ollama's models),
/// never package names: the size accounting's markers
/// (`hangar_accounting::is_within_shared_cache`) also name packages such as
/// `transformers` or `torch/hub`, which inside `site-packages` or
/// `node_modules` are this project's own files.
///
/// The same names decide the folder and the files inside it, so the tick's
/// list and what ticking it lists can never disagree.
pub(crate) fn is_inside_cache_folder(relative: &str) -> bool {
    let normalized = format!(
        "/{}/",
        relative
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase()
    );
    [
        "/.cache/",
        "/npm-cache/",
        "/.npm/",
        "/.pnpm-store/",
        "/pnpm/store/",
        "/.cargo/registry/",
        "/.cargo/git/",
        "/pip/cache/",
        "/uv/cache/",
        "/go/pkg/mod/",
        "/.ollama/models/",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
}

/// Whether this check lists a folder the scan kept as one item: its own
/// kind's tick, except a shared cache other programs use, which has its own
/// tick. `.ssh` is never listed, and `.git`
/// always needs its own tick, even inside a cache folder.
fn listed_this_time(relative: &str, include: UnlistedInclude) -> bool {
    match FolderKind::of(relative) {
        FolderKind::Never => false,
        FolderKind::Git => include.git,
        FolderKind::Rebuildable if is_inside_cache_folder(relative) => include.caches,
        FolderKind::Rebuildable => include.rebuildable,
    }
}

/// A comparison key for folder authority: equivalent Windows presentation
/// prefixes and separators are normalized, while component case is retained.
/// Existing case aliases are related by native identity instead of collapsing
/// distinct names on an NTFS case-sensitive directory.
pub(crate) fn folder_key(path: &str) -> String {
    let replaced = path.replace('/', "\\");
    let mut text = if let Some(rest) = replaced.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        replaced
            .strip_prefix(r"\\?\")
            .unwrap_or(&replaced)
            .to_string()
    };
    while text.len() > 3 && text.ends_with('\\') {
        text.pop();
    }
    if text.as_bytes().get(1) == Some(&b':') {
        let mut bytes = text.into_bytes();
        bytes[0] = bytes[0].to_ascii_uppercase();
        String::from_utf8(bytes).unwrap_or_default()
    } else {
        text
    }
}

/// The other projects' roots (folder keys) that can keep a ticked folder of
/// the project at `project_root` whole: only those strictly inside it. A
/// root at or above it (a listed parent, C:\repo around C:\repo\app) holds
/// every folder of the project and says nothing about any one of them. When
/// the project's own root is unknown, every root counts.
pub(crate) fn roots_inside_project(project_root: Option<&str>, roots: Vec<String>) -> Vec<String> {
    let Some(project_root) = project_root.filter(|root| !root.is_empty()) else {
        return roots;
    };
    let inside = format!("{project_root}\\");
    roots
        .into_iter()
        .filter(|root| root.starts_with(&inside))
        .collect()
}

/// `folder` holds, is, or lies inside one of `other_roots` (folder keys).
fn overlaps_another_project(folder: &Path, other_roots: &[String]) -> bool {
    let key = folder_key(&folder.to_string_lossy());
    other_roots.iter().any(|root| {
        !root.is_empty()
            && (key == *root
                || key.starts_with(&format!("{root}\\"))
                || root.starts_with(&format!("{key}\\")))
    })
}

/// [`list_watched`] with nobody watching and no bound but the listing's own:
/// the backup of "Back up, then delete" and the link question list the
/// ticked folders this way, in one go.
pub(crate) fn list(
    folders: &[UnlistedFolder],
    include: UnlistedInclude,
    inspect: bool,
    other_roots: &OtherRoots,
) -> Result<Listed, ListError> {
    list_watched(folders, include, inspect, other_roots, None, &SilentWatcher)
}

/// List the ticked folders of a cleanup check now. `folders` are every folder
/// of the check the scan keeps as one item; the ones not ticked (and `.ssh`)
/// are only reported, and so are the ones that stay whole (a shared cache, one
/// overlapping another project's root in `other_roots`, as text or by
/// identity, or one holding its own Git history).
/// `inspect` reads each file as the delete check does; without it, only
/// counts. Every ticked folder is walked before any file is read, and when
/// `room` is given, a listing that would add more files than one delete
/// takes is refused then, before any file is read too.
///
/// `watcher` sees the listing ([`MutationPhase::List`]: the ticked folder and
/// the files found so far) and then each file read ([`MutationPhase::Check`]).
/// When it asks to stop, the listing ends at the next entry or file with
/// [`ListError::Stopped`] and everything gathered is dropped.
pub(crate) fn list_watched(
    folders: &[UnlistedFolder],
    include: UnlistedInclude,
    inspect: bool,
    other_roots: &OtherRoots,
    room: Option<DeleteRoom>,
    watcher: &dyn MutationWatcher,
) -> Result<Listed, ListError> {
    let mut listed = Listed::default();
    let mut budget = Budget::default();
    let mut walking: Vec<String> = Vec::new();
    let mut progress = Progress::new(watcher);
    // First: walk every ticked folder, counting as it goes.
    let mut pending: Vec<(usize, Walked)> = Vec::new();
    for folder in folders {
        let kind = FolderKind::of(&folder.relative);
        let mut fact = DeleteUnlistedFolder {
            path: folder.relative.replace('/', "\\"),
            kind: kind.as_str().to_string(),
            scanned_bytes: folder.scanned_bytes,
            included: false,
            unreadable: false,
            files: 0,
            bytes: 0,
            links: 0,
            eligible_files: 0,
            found_bytes: 0,
            inspected: false,
            kept_whole: None,
        };
        let shared_cache = is_inside_cache_folder(&folder.relative);
        if kind.included(include) && shared_cache && !include.caches {
            // Product contract: a shared cache other programs use
            // has its own tick. Unticked, it keeps the promise it had: it
            // stays whole, and is named as the shared cache it is.
            fact.kept_whole = Some(KEPT_SHARED_CACHE.to_string());
        } else if listed_this_time(&folder.relative, include) {
            if other_roots.opaque
                || overlaps_another_project(&folder.path, &other_roots.keys)
                || inside_another_project(&folder.path, &other_roots.identities)
            {
                fact.kept_whole = Some(KEPT_OTHER_PROJECT.to_string());
            } else {
                walking.push(fact.path.clone());
                progress.report(true, || MutationStep {
                    phase: MutationPhase::List,
                    done_items: budget.files,
                    total_items: 0,
                    done_bytes: budget.bytes,
                    total_bytes: 0,
                    current: fact.path.clone(),
                });
                match walk(
                    &folder.path,
                    &folder.relative,
                    &fact.path,
                    include,
                    &mut budget,
                    &other_roots.identities,
                    &mut progress,
                ) {
                    Ok(walked) => pending.push((listed.facts.len(), walked)),
                    Err(WalkError::Stopped) => return Err(ListError::Stopped),
                    Err(WalkError::TooBig(limit)) => {
                        return Err(ListError::TooBig(TooBig {
                            folders: walking,
                            limit,
                        }))
                    }
                    Err(WalkError::Unreadable) => fact.unreadable = true,
                    Err(WalkError::OtherProject) => {
                        walking.pop();
                        fact.kept_whole = Some(KEPT_OTHER_PROJECT.to_string());
                    }
                    Err(WalkError::GitRepo) => {
                        walking.pop();
                        fact.kept_whole = Some(KEPT_GIT_REPO.to_string());
                    }
                }
            }
        }
        listed.facts.push(fact);
    }
    #[cfg(test)]
    TEST_AFTER_WALK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
    // The files to read: every file found that its path alone doesn't keep.
    let to_read = |walked: &Walked| {
        walked
            .files
            .iter()
            .filter(|(_, _, _, by_path)| by_path.is_none())
            .fold((0u64, 0u64), |(count, bytes), (_, _, size, _)| {
                (count + 1, bytes.saturating_add(*size))
            })
    };
    let (total, total_bytes) = pending
        .iter()
        .map(|(_, walked)| to_read(walked))
        .fold((0u64, 0u64), |(count, bytes), (more, more_bytes)| {
            (count + more, bytes.saturating_add(more_bytes))
        });
    // Each of them could join the list: more than one delete takes is refused
    // now, before any file is read.
    if let Some(room) = room {
        if total > room.left {
            return Err(ListError::TooMany(TooMany {
                folders: walking,
                most: room.most,
            }));
        }
    }
    // Then: check each file found, counting the sizes read against the same
    // limit (a file can grow between the walk and its reading).
    let step = |done: u64, done_bytes: u64, current: String| MutationStep {
        phase: MutationPhase::Check,
        done_items: done,
        total_items: total,
        done_bytes,
        total_bytes,
        current,
    };
    progress.report(true, || step(0, 0, String::new()));
    let (mut done, mut done_bytes) = (0u64, 0u64);
    let mut checked_bytes = 0u64;
    for (index, walked) in pending {
        let fact = &mut listed.facts[index];
        let (folder_total, folder_bytes) = to_read(&walked);
        let (done_before, done_bytes_before) = (done, done_bytes);
        let Walked { files, links } = walked;
        let found = files.len() as u64;
        let found_bytes = files
            .iter()
            .fold(0u64, |total, (_, _, bytes, _)| total.saturating_add(*bytes));
        let mut items = Vec::new();
        let mut kept = Vec::new();
        let mut unreadable = false;
        for (path, relative, bytes, by_path) in files {
            if let Some(reason) = by_path {
                kept.push(PlanKeptItem {
                    source: path,
                    relative,
                    reason,
                });
                continue;
            }
            if progress.stopped() {
                return Err(ListError::Stopped);
            }
            #[cfg(test)]
            TEST_BEFORE_READING.with(|hook| {
                if let Some(hook) = hook.borrow_mut().as_mut() {
                    hook(done);
                }
            });
            progress.report(false, || step(done, done_bytes, relative.clone()));
            match check_file(&path, &relative, bytes, inspect) {
                Ok(Checked::Item(item)) => {
                    checked_bytes = checked_bytes.saturating_add(item.expected_source_stamp.bytes);
                    if checked_bytes > max_listed_bytes() {
                        return Err(ListError::TooBig(TooBig {
                            folders: walking,
                            limit: Limit::Bytes,
                        }));
                    }
                    fact.bytes = fact.bytes.saturating_add(item.expected_source_stamp.bytes);
                    items.push(item);
                }
                Ok(Checked::Kept(reason)) => kept.push(PlanKeptItem {
                    source: path,
                    relative,
                    reason,
                }),
                Err(_) => {
                    unreadable = true;
                    break;
                }
            }
            done += 1;
            done_bytes = done_bytes.saturating_add(bytes);
        }
        if unreadable {
            // Nothing in a folder Code Hangar couldn't read completely is
            // deleted; the rest of it is never read.
            (done, done_bytes) = (
                done_before + folder_total,
                done_bytes_before.saturating_add(folder_bytes),
            );
            fact.bytes = 0;
            fact.unreadable = true;
            continue;
        }
        fact.included = true;
        fact.inspected = inspect;
        fact.files = found;
        fact.found_bytes = found_bytes;
        fact.eligible_files = items.len() as u64;
        fact.links = links.len() as u64;
        listed.items.extend(items);
        listed.kept.extend(kept);
        listed.links.extend(
            links
                .into_iter()
                .map(|(source, relative, reason)| PlanKeptItem {
                    source,
                    relative,
                    reason,
                }),
        );
    }
    if progress.stopped() {
        return Err(ListError::Stopped);
    }
    progress.report(true, || step(total, total_bytes, String::new()));
    Ok(listed)
}

/// What listing the folders the scan keeps as one item needs, gathered while
/// Code Hangar's list is open ([`crate::concrete_items_before_unlisted`]), so
/// the listing itself can run once it is closed again.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pending {
    /// The project the check is about.
    pub project_id: i64,
    /// Every such folder of the check, ticked or not.
    pub folders: Vec<UnlistedFolder>,
    /// Other listed projects' roots that keep a ticked folder whole. Read
    /// only when a folder is ticked.
    pub other_roots: OtherRoots,
    /// The objects (`inode:<volume>:<file id>`) of the check's files that
    /// stay as shared: a file found in a ticked folder that is one of them
    /// stays shared too.
    pub shared_identities: HashSet<String>,
    /// Code Hangar's own backups and held recovery copies: a file found in a
    /// ticked folder at or below one of them stays (`codeHangarCopy`).
    pub held: hangar_mutation::HeldCopyRoots,
}

impl Pending {
    /// A ticked folder is there to be listed, so the check reads the disk
    /// for it (every other folder is only reported).
    pub(crate) fn needs_listing(&self, include: UnlistedInclude) -> bool {
        self.folders
            .iter()
            .any(|folder| listed_this_time(&folder.relative, include))
    }
}

/// Add what listing found to a check's files. Anything the scan did list
/// inside such a folder is already there, by path or by object: a path is
/// never both kept and deleted. A file that is one of the check's shared
/// files (by object) stays as shared.
pub(crate) fn merge(gathered: &mut PlanItems, pending: &Pending, listed: Listed) {
    let key = |source: &Path| crate::link_root_key(&source.to_string_lossy());
    let known: HashSet<crate::LinkRootKey> = gathered
        .items
        .iter()
        .map(|item| key(&item.source))
        .chain(
            gathered
                .kept
                .iter()
                .chain(&gathered.shared)
                .chain(&gathered.links)
                .map(|kept| key(&kept.source)),
        )
        .collect();
    let item_identities: HashSet<String> = gathered
        .items
        .iter()
        .filter_map(crate::stamp_identity_key)
        .collect();
    let new = |source: &Path| !known.contains(&key(source));
    for item in listed.items {
        if !new(&item.source) {
            continue;
        }
        if pending.held.holds(&item.source) {
            gathered.kept.push(PlanKeptItem {
                source: item.source,
                relative: item.relative,
                reason: KeptReason::CodeHangarCopy,
            });
            continue;
        }
        match crate::stamp_identity_key(&item) {
            Some(identity) if pending.shared_identities.contains(&identity) => {
                gathered.kept.push(PlanKeptItem {
                    source: item.source,
                    relative: item.relative,
                    reason: KeptReason::Shared,
                });
            }
            Some(identity) if item_identities.contains(&identity) => {}
            _ => gathered.items.push(item),
        }
    }
    gathered
        .kept
        .extend(listed.kept.into_iter().filter(|item| new(&item.source)));
    gathered
        .links
        .extend(listed.links.into_iter().filter(|item| new(&item.source)));
    gathered.unlisted = listed.facts;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_kinds_and_their_ticks() {
        assert_eq!(FolderKind::of("node_modules"), FolderKind::Rebuildable);
        assert_eq!(FolderKind::of("web/target"), FolderKind::Rebuildable);
        assert_eq!(FolderKind::of(".git"), FolderKind::Git);
        assert_eq!(FolderKind::of("sub\\.GIT"), FolderKind::Git);
        assert_eq!(FolderKind::of("home/.ssh"), FolderKind::Never);
        let none = UnlistedInclude::default();
        let rebuildable = UnlistedInclude {
            rebuildable: true,
            git: false,
            caches: false,
            private: false,
            protected: false,
        };
        let both = UnlistedInclude {
            rebuildable: true,
            git: true,
            caches: false,
            private: false,
            protected: false,
        };
        let caches = UnlistedInclude {
            rebuildable: false,
            git: false,
            caches: true,
            private: false,
            protected: false,
        };
        assert!(!FolderKind::Rebuildable.included(none));
        assert!(FolderKind::Rebuildable.included(rebuildable));
        // Ticking package and build folders never includes the history.
        assert!(!FolderKind::Git.included(rebuildable));
        assert!(FolderKind::Git.included(both));
        assert!(!FolderKind::Never.included(both));
        // Which folders are actually listed: the shared caches have their own
        // tick, and the other ticks never
        // list them; `.ssh` is never listed at all, and `.git` always needs
        // its own tick, even inside a cache folder.
        assert!(!listed_this_time("node_modules", none));
        assert!(listed_this_time("node_modules", rebuildable));
        assert!(!listed_this_time(".cache", none));
        assert!(!listed_this_time(".cache", rebuildable));
        assert!(listed_this_time(".cache", caches));
        assert!(listed_this_time("web/.cache", caches));
        assert!(listed_this_time("node_modules/.cache", caches));
        assert!(!listed_this_time(
            "home/.ssh",
            UnlistedInclude {
                rebuildable: true,
                git: true,
                caches: true,
                private: false,
                protected: false,
            }
        ));
        assert!(listed_this_time(
            "pip/cache/.git",
            UnlistedInclude {
                rebuildable: false,
                git: true,
                caches: true,
                private: false,
                protected: false,
            }
        ));
        assert!(!listed_this_time(
            "pip/cache/.git",
            UnlistedInclude {
                rebuildable: false,
                git: false,
                caches: true,
                private: false,
                protected: false,
            }
        ));
    }

    /// Product contract: 500,000 files,
    /// 1,000,000 files and folders, 50 GB per check, as named constants.
    #[test]
    fn the_limits_are_the_ones_the_owner_approved() {
        assert_eq!(MAX_LISTED_FILES, 500_000);
        assert_eq!(MAX_WALKED_ENTRIES, 1_000_000);
        assert_eq!(MAX_LISTED_BYTES, 50 * 1024 * 1024 * 1024);
    }

    #[test]
    fn a_too_big_folder_is_named_in_plain_words() {
        let one = |limit| TooBig {
            folders: vec!["node_modules".into()],
            limit,
        };
        assert_eq!(
            one(Limit::Files).message(),
            "node_modules holds more than 500,000 files, which is more than Code Hangar checks one by one at once. Nothing was deleted. Untick it, or delete a smaller folder first."
        );
        assert_eq!(
            one(Limit::Bytes).message(),
            "node_modules holds more than 50 GB of files, which is more than Code Hangar checks one by one at once. Nothing was deleted. Untick it, or delete a smaller folder first."
        );
        assert_eq!(
            one(Limit::Entries).message(),
            "node_modules holds more than 1,000,000 files and folders, which is more than Code Hangar lists at once. Nothing was deleted. Untick it, or delete a smaller folder first."
        );
        let three = TooBig {
            folders: vec!["node_modules".into(), "target".into(), ".venv".into()],
            limit: Limit::Files,
        };
        assert!(three
            .message()
            .starts_with("node_modules and 2 more folders hold more than 500,000 files"));
        assert!(three.message().contains("Untick them"));
        let many = TooMany {
            folders: vec!["node_modules".into()],
            most: 262_144,
        };
        assert_eq!(
            ListError::TooMany(many).message(),
            "With node_modules included, this list would have more than 262,144 files, which is more than Code Hangar deletes at once. Nothing was deleted. Untick it, or delete a smaller folder first."
        );
        assert_eq!(
            ListError::Stopped.message(),
            "Stopped. Nothing was checked or deleted."
        );
    }

    fn temp(name: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ch-unlisted-{name}-{nonce}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn listing_reads_every_file_keeps_private_and_git_and_reports_the_rest() {
        let root = temp("list");
        let modules = root.join("node_modules");
        std::fs::create_dir_all(modules.join("pkg")).unwrap();
        std::fs::write(modules.join("pkg").join("index.js"), "x").unwrap();
        std::fs::write(modules.join("pkg").join(".env"), "SECRET=1").unwrap();
        let git = root.join(".git");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::write(git.join("config"), "[core]").unwrap();
        let folders = vec![
            UnlistedFolder {
                relative: "node_modules".into(),
                path: modules.clone(),
                scanned_bytes: Some(10),
            },
            UnlistedFolder {
                relative: ".git".into(),
                path: git.clone(),
                scanned_bytes: None,
            },
        ];
        // Nothing ticked: both reported, nothing listed.
        let none = list(
            &folders,
            UnlistedInclude::default(),
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        assert!(none.items.is_empty() && none.kept.is_empty());
        assert_eq!(none.facts.len(), 2);
        assert!(none.facts.iter().all(|fact| !fact.included));
        // Package folders only: the project's .git stays, and so does .env.
        let packages = list(
            &folders,
            UnlistedInclude {
                rebuildable: true,
                git: false,
                caches: false,
                private: false,
                protected: false,
            },
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        assert_eq!(packages.items.len(), 1);
        assert_eq!(packages.items[0].relative, "node_modules/pkg/index.js");
        assert!(!packages.items[0].expected_source_hash.is_empty());
        let mut reasons: Vec<&str> = packages
            .kept
            .iter()
            .map(|kept| kept.reason.as_str())
            .collect();
        reasons.sort_unstable();
        assert_eq!(reasons, ["private"]);
        assert!(packages.facts[0].included && !packages.facts[1].included);
        // Found (every file) and eligible (what can join the list) apart.
        assert_eq!(packages.facts[0].files, 2);
        assert_eq!(packages.facts[0].found_bytes, 9);
        assert_eq!(packages.facts[0].eligible_files, 1);
        assert_eq!(packages.facts[0].bytes, 1);
        assert!(packages.facts[0].inspected);
        // With the Git tick too: the history's files can go; .env still stays.
        let both = list(
            &folders,
            UnlistedInclude {
                rebuildable: true,
                git: true,
                caches: false,
                private: false,
                protected: false,
            },
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        let mut relatives: Vec<&str> = both
            .items
            .iter()
            .map(|item| item.relative.as_str())
            .collect();
        relatives.sort_unstable();
        assert_eq!(relatives, [".git/config", "node_modules/pkg/index.js"]);
        assert_eq!(both.kept.len(), 1);
        assert_eq!(both.kept[0].reason, KeptReason::Private);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_that_is_gone_lists_as_empty() {
        let root = temp("gone");
        let folders = vec![UnlistedFolder {
            relative: "target".into(),
            path: root.join("target"),
            scanned_bytes: Some(5),
        }];
        let listed = list(
            &folders,
            UnlistedInclude {
                rebuildable: true,
                git: false,
                caches: false,
                private: false,
                protected: false,
            },
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        assert!(listed.facts[0].included);
        assert_eq!(listed.facts[0].files, 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn unc_roots_and_ticked_folders_fail_closed_before_leaf_metadata() {
        let remote = r"\\codehangar.invalid\never-contact\project";
        assert!(root_identity(Path::new(remote)).is_none());
        assert!(folder_identity(Path::new(remote)).is_none());

        let roots = other_roots(Some(r"C:\local\project"), &[remote.to_string()]);
        assert!(roots.opaque);
        assert!(roots.identities.is_empty());

        let listed = list(
            &[UnlistedFolder {
                relative: "target".into(),
                path: PathBuf::from(remote).join("target"),
                scanned_bytes: Some(7),
            }],
            UnlistedInclude {
                rebuildable: true,
                git: false,
                caches: false,
                private: false,
                protected: false,
            },
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        assert!(listed.facts[0].unreadable);
        assert!(!listed.facts[0].included);
        assert!(listed.items.is_empty());
    }

    const PACKAGES: UnlistedInclude = UnlistedInclude {
        rebuildable: true,
        git: false,
        caches: false,
        private: false,
        protected: false,
    };

    fn folder(root: &Path, relative: &str) -> UnlistedFolder {
        UnlistedFolder {
            relative: relative.into(),
            path: root.join(relative.replace('/', "\\")),
            scanned_bytes: None,
        }
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Other projects' roots compared as text only.
    fn by_text(keys: Vec<String>) -> OtherRoots {
        OtherRoots {
            keys,
            ..OtherRoots::default()
        }
    }

    /// Second adversarial pass, F2: a folder inside a ticked folder with its
    /// own Git history (a `.git` folder, or a `.git` file naming one
    /// elsewhere) is a project someone may have edited: the ticked folder
    /// stays whole, whatever the Git tick says, and nothing in it is listed.
    #[test]
    fn a_folder_with_its_own_git_history_keeps_the_ticked_folder_whole() {
        let root = temp("nested-git");
        write(
            &root
                .join(".venv")
                .join("src")
                .join("lib")
                .join(".git")
                .join("HEAD"),
            "ref",
        );
        write(
            &root.join(".venv").join("src").join("lib").join("edited.py"),
            "mine",
        );
        write(
            &root.join("node_modules").join("dep").join(".git"),
            "gitdir: C:/elsewhere",
        );
        write(&root.join("node_modules").join("dep").join("index.js"), "i");
        write(&root.join("target").join("debug").join("app.exe"), "e");
        let folders = vec![
            folder(&root, ".venv"),
            folder(&root, "node_modules"),
            folder(&root, "target"),
        ];
        for include in [
            PACKAGES,
            UnlistedInclude {
                rebuildable: true,
                git: true,
                caches: false,
                private: false,
                protected: false,
            },
        ] {
            let listed = list(&folders, include, true, &OtherRoots::default()).unwrap();
            assert_eq!(listed.facts[0].kept_whole.as_deref(), Some(KEPT_GIT_REPO));
            assert_eq!(listed.facts[1].kept_whole.as_deref(), Some(KEPT_GIT_REPO));
            assert!(!listed.facts[0].included && !listed.facts[1].included);
            assert!(listed.facts[2].included && listed.facts[2].kept_whole.is_none());
            let relatives: Vec<&str> = listed
                .items
                .iter()
                .map(|item| item.relative.as_str())
                .collect();
            assert_eq!(relatives, ["target/debug/app.exe"]);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Second adversarial pass, F3: Cargo's per-project settings are written
    /// by hand and no tool rebuilds them: they stay when .cargo is ticked.
    #[test]
    fn hand_written_cargo_settings_stay_when_their_folder_is_ticked() {
        let root = temp("cargo-config");
        write(&root.join(".cargo").join("config.toml"), "[build]");
        write(&root.join(".cargo").join("config"), "[alias]");
        write(&root.join(".cargo").join("bin").join("tool.exe"), "t");
        let listed = list(
            &[folder(&root, ".cargo")],
            PACKAGES,
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        let relatives: Vec<&str> = listed
            .items
            .iter()
            .map(|item| item.relative.as_str())
            .collect();
        assert_eq!(relatives, [".cargo/bin/tool.exe"]);
        let mut kept: Vec<(&str, KeptReason)> = listed
            .kept
            .iter()
            .map(|item| (item.relative.as_str(), item.reason))
            .collect();
        kept.sort_by(|left, right| left.0.cmp(right.0));
        assert_eq!(
            kept,
            [
                (".cargo/config", KeptReason::Protected),
                (".cargo/config.toml", KeptReason::Protected)
            ]
        );
        assert!(is_hand_written_config("sub\\.CARGO\\Config.toml"));
        assert!(!is_hand_written_config(".cargo/registry/config.toml"));
        assert!(!is_hand_written_config("config.toml"));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Make `link` a junction to `target`.
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// A listed root written through a junction is opaque. Code Hangar does
    /// not follow it to discover where it leads, so every ticked folder stays
    /// whole until that root is registered through a direct-local path.
    #[cfg(windows)]
    #[test]
    fn a_project_root_written_through_a_junction_fails_closed_without_following_it() {
        let root = temp("junction-root");
        let app = root.join("app");
        write(&app.join("node_modules").join("tool").join("index.js"), "i");
        write(&app.join("target").join("debug").join("app.exe"), "e");
        let folders = vec![folder(&app, "node_modules"), folder(&app, "target")];
        let own = app.to_string_lossy().to_string();
        let alias = root.join("alias");
        junction(&alias, &app.join("node_modules"));
        let above = root.join("above");
        junction(&above, &root);

        // Inside node_modules, written through the junction: whole.
        let through = alias.join("tool").to_string_lossy().to_string();
        let roots = other_roots(Some(&own), std::slice::from_ref(&through));
        assert!(roots.keys.is_empty(), "the text says nothing: {roots:?}");
        assert!(roots.opaque);
        let listed = list(&folders, PACKAGES, true, &roots).unwrap();
        assert!(listed.facts.iter().all(|fact| {
            !fact.included && fact.kept_whole.as_deref() == Some(KEPT_OTHER_PROJECT)
        }));
        assert!(listed.items.is_empty());

        // The junction itself names node_modules: whole.
        let roots = other_roots(Some(&own), &[alias.to_string_lossy().to_string()]);
        assert!(roots.opaque);
        let listed = list(&folders, PACKAGES, true, &roots).unwrap();
        assert!(listed.facts.iter().all(|fact| {
            !fact.included && fact.kept_whole.as_deref() == Some(KEPT_OTHER_PROJECT)
        }));

        // A parent junction is equally opaque; no target metadata is read.
        let roots = other_roots(Some(&own), &[above.to_string_lossy().to_string()]);
        assert!(roots.identities.is_empty(), "{roots:?}");
        assert!(roots.opaque);
        let listed = list(&folders, PACKAGES, true, &roots).unwrap();
        assert!(listed.facts.iter().all(|fact| {
            !fact.included && fact.kept_whole.as_deref() == Some(KEPT_OTHER_PROJECT)
        }));

        // A ticked folder inside another project, by identity only: whole.
        let project_through = root.join("app-alias");
        junction(&project_through, &app);
        let tool = app.join("node_modules").join("tool");
        write(&tool.join("node_modules").join("x.js"), "x");
        let roots = other_roots(
            None,
            &[project_through
                .join("node_modules")
                .join("tool")
                .to_string_lossy()
                .to_string()],
        );
        assert!(roots.opaque);
        let listed = list(&[folder(&tool, "node_modules")], PACKAGES, true, &roots).unwrap();
        assert_eq!(
            listed.facts[0].kept_whole.as_deref(),
            Some(KEPT_OTHER_PROJECT)
        );

        for link in [&alias, &above, &project_through] {
            std::fs::remove_dir(link).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A reviewed list remembers only the ticked folders it took files from:
    /// not one kept whole, and not one left unticked.
    #[test]
    fn a_list_remembers_the_folders_it_listed() {
        let root = temp("listed-from-facts");
        write(&root.join("node_modules").join("a.js"), "a");
        write(&root.join("target").join("tool").join(".git"), "gitdir: x");
        write(&root.join(".git").join("config"), "[core]");
        let folders = vec![
            folder(&root, "node_modules"),
            folder(&root, "target"),
            folder(&root, ".git"),
        ];
        let listed = list(&folders, PACKAGES, true, &OtherRoots::default()).unwrap();
        assert_eq!(listed.facts[1].kept_whole.as_deref(), Some(KEPT_GIT_REPO));
        let pending = Pending {
            project_id: 7,
            folders,
            other_roots: by_text(vec![folder_key(&root.join("x").to_string_lossy())]),
            shared_identities: HashSet::new(),
            held: Default::default(),
        };
        let from = ListedFrom::of(&pending, &listed.facts).expect("node_modules was listed");
        assert_eq!(from.project_id, 7);
        assert_eq!(from.folders, [root.join("node_modules")]);
        assert_eq!(from.other_roots, pending.other_roots);
        let none = list(
            &pending.folders,
            UnlistedInclude::default(),
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        assert!(ListedFrom::of(&pending, &none.facts).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Adversarial review of 26 Sep 2026: confirm and start read the other
    /// projects' roots again. A root added since the check overlaps a ticked
    /// folder the list took files from when the listing would keep that
    /// folder whole now: inside it (as text, or written through a junction),
    /// the folder itself, or a folder holding it inside this project. A root
    /// added elsewhere or above the project, or one gone since, changes
    /// nothing.
    #[cfg(windows)]
    #[test]
    fn a_root_added_since_the_check_overlaps_the_folders_it_listed() {
        let root = temp("listed-from-roots");
        let app = root.join("app");
        let modules = app.join("node_modules");
        let web_modules = app.join("packages").join("web").join("node_modules");
        write(&modules.join("tool").join("index.js"), "i");
        write(&web_modules.join("a.js"), "a");
        write(&root.join("elsewhere").join("readme.md"), "e");
        write(&root.join("other").join("readme.md"), "o");
        let own = app.to_string_lossy().to_string();
        let roots_with = |added: &[PathBuf]| {
            let mut roots = vec![root.join("elsewhere").to_string_lossy().to_string()];
            roots.extend(added.iter().map(|path| path.to_string_lossy().to_string()));
            other_roots(Some(&own), &roots)
        };
        let listed = ListedFrom {
            project_id: 1,
            other_roots: roots_with(&[]),
            folders: vec![modules.clone(), web_modules.clone()],
        };
        assert!(!listed.overlapped_by(&roots_with(&[])));
        assert!(
            !listed.overlapped_by(&other_roots(Some(&own), &[])),
            "a root gone since"
        );
        assert!(
            !listed.overlapped_by(&roots_with(&[root.join("other")])),
            "elsewhere"
        );
        assert!(
            !listed.overlapped_by(&roots_with(std::slice::from_ref(&root))),
            "above the project"
        );
        assert!(
            listed.overlapped_by(&roots_with(&[modules.join("tool")])),
            "inside"
        );
        assert!(
            listed.overlapped_by(&roots_with(std::slice::from_ref(&web_modules))),
            "the folder itself"
        );
        assert!(
            listed.overlapped_by(&roots_with(&[app.join("packages").join("web")])),
            "holding it inside the project"
        );
        // Inside it, written through a junction: the text says nothing.
        let alias = root.join("alias");
        junction(&alias, &modules);
        let through = roots_with(&[alias.join("tool")]);
        assert!(through.keys.is_empty(), "{through:?}");
        assert!(listed.overlapped_by(&through), "inside, through a junction");
        std::fs::remove_dir(&alias).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Product contract: a shared cache other programs use is
    /// listed only with its own tick. Unticked it stays whole and is named as
    /// a shared cache (as it always was); ticked it is listed like any other
    /// ticked folder, files and cache sub-folders alike. A cache found inside
    /// another ticked folder stays as shared until that tick is on too.
    #[test]
    fn shared_caches_stay_until_their_own_tick() {
        let root = temp("shared-cache");
        write(&root.join(".cache").join("pip").join("wheel.whl"), "w");
        write(&root.join("node_modules").join("a.js"), "a");
        write(
            &root
                .join("node_modules")
                .join(".cache")
                .join("babel")
                .join("x.json"),
            "x",
        );
        let folders = vec![folder(&root, ".cache"), folder(&root, "node_modules")];
        // Unticked: unchanged. `.cache` stays whole as a shared cache, and the
        // file inside the ticked node_modules that lies in a cache stays shared.
        let unticked = list(&folders, PACKAGES, true, &OtherRoots::default()).unwrap();
        assert_eq!(
            unticked.facts[0].kept_whole.as_deref(),
            Some(KEPT_SHARED_CACHE)
        );
        assert!(!unticked.facts[0].included);
        let relatives: Vec<&str> = unticked
            .items
            .iter()
            .map(|item| item.relative.as_str())
            .collect();
        assert_eq!(relatives, ["node_modules/a.js"]);
        assert_eq!(unticked.kept.len(), 1);
        assert_eq!(unticked.kept[0].reason, KeptReason::Shared);
        assert_eq!(
            unticked.kept[0].relative,
            "node_modules/.cache/babel/x.json"
        );
        // Its own tick: listed like any other ticked folder, and every file
        // inside it is checked like any other file (no longer kept as shared).
        let caches = UnlistedInclude {
            rebuildable: true,
            git: false,
            caches: true,
            private: false,
            protected: false,
        };
        let ticked = list(&folders, caches, true, &OtherRoots::default()).unwrap();
        assert!(ticked.facts[0].included, "{:?}", ticked.facts[0]);
        assert!(ticked.facts[0].kept_whole.is_none());
        assert_eq!(ticked.facts[0].files, 1);
        assert_eq!(ticked.facts[0].eligible_files, 1);
        assert!(ticked.kept.is_empty(), "{:?}", ticked.kept);
        let mut relatives: Vec<&str> = ticked
            .items
            .iter()
            .map(|item| item.relative.as_str())
            .collect();
        relatives.sort_unstable();
        assert_eq!(
            relatives,
            [
                ".cache/pip/wheel.whl",
                "node_modules/.cache/babel/x.json",
                "node_modules/a.js",
            ]
        );
        assert!(ticked
            .items
            .iter()
            .all(|item| !item.expected_source_hash.is_empty()));
        // The caches tick alone lists the cache folder, and nothing else.
        let only_caches = list(
            &folders,
            UnlistedInclude {
                rebuildable: false,
                git: false,
                caches: true,
                private: false,
                protected: false,
            },
            true,
            &OtherRoots::default(),
        )
        .unwrap();
        assert!(only_caches.facts[0].included);
        assert!(!only_caches.facts[1].included);
        let relatives: Vec<&str> = only_caches
            .items
            .iter()
            .map(|item| item.relative.as_str())
            .collect();
        assert_eq!(relatives, [".cache/pip/wheel.whl"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Inside a ticked folder only cache-folder names make a file shared: a
    /// package named transformers, torch or @huggingface is the project's.
    #[test]
    fn packages_named_like_caches_are_the_projects_own() {
        let root = temp("package-names");
        let files = [
            ".venv/Lib/site-packages/transformers/models/bert.py",
            ".venv/Lib/site-packages/torch/hub.py",
            ".venv/Lib/site-packages/torch/hub/readme.txt",
            "node_modules/@xenova/transformers/dist/index.js",
            "node_modules/@huggingface/hub/index.js",
            "node_modules/.cache/babel/x.json",
        ];
        for file in files {
            write(&root.join(file.replace('/', "\\")), "x");
        }
        let folders = vec![folder(&root, ".venv"), folder(&root, "node_modules")];
        let listed = list(&folders, PACKAGES, true, &OtherRoots::default()).unwrap();
        let mut relatives: Vec<&str> = listed
            .items
            .iter()
            .map(|item| item.relative.as_str())
            .collect();
        relatives.sort_unstable();
        assert_eq!(
            relatives,
            [
                ".venv/Lib/site-packages/torch/hub.py",
                ".venv/Lib/site-packages/torch/hub/readme.txt",
                ".venv/Lib/site-packages/transformers/models/bert.py",
                "node_modules/@huggingface/hub/index.js",
                "node_modules/@xenova/transformers/dist/index.js",
            ]
        );
        assert_eq!(listed.kept.len(), 1);
        assert_eq!(listed.kept[0].reason, KeptReason::Shared);
        assert_eq!(listed.kept[0].relative, "node_modules/.cache/babel/x.json");
        // The marker logic is not weakened by the caches tick: every genuine
        // cache-folder name still counts, and the packages the size accounting
        // also names still don't.
        for cache in [
            ".cache",
            "web/.cache",
            "npm-cache/_cacache/a",
            ".npm/_cacache/a",
            ".pnpm-store/v3/a",
            "pnpm/store/v3/a",
            ".cargo/registry/cache/a",
            ".cargo/git/db/a",
            "pip/cache/a",
            "uv/cache/a",
            "go/pkg/mod/a",
            ".ollama/models/a",
        ] {
            assert!(is_inside_cache_folder(cache), "{cache}");
        }
        for own in [
            "x/transformers/a",
            "x/torch/hub/a",
            "x/@huggingface/hub/a",
            "node_modules/react/index.js",
            ".venv/Lib/site-packages/torch/hub.py",
        ] {
            assert!(!is_inside_cache_folder(own), "{own}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// CH-P1-14 (b): a folder that holds another listed project, or lies
    /// inside one, stays whole.
    #[test]
    fn a_folder_overlapping_another_project_stays_whole() {
        let root = temp("other-project");
        write(
            &root.join("node_modules").join("tool").join("index.js"),
            "i",
        );
        write(&root.join("target").join("debug").join("app.exe"), "e");
        let folders = vec![folder(&root, "node_modules"), folder(&root, "target")];
        let inside = folder_key(&root.join("node_modules").join("tool").to_string_lossy());
        let holding = folder_key(&root.to_string_lossy());
        let listed = list(&folders, PACKAGES, true, &by_text(vec![inside])).unwrap();
        assert_eq!(
            listed.facts[0].kept_whole.as_deref(),
            Some(KEPT_OTHER_PROJECT)
        );
        assert!(listed.facts[1].included && listed.facts[1].kept_whole.is_none());
        assert_eq!(listed.items.len(), 1);
        let listed = list(&folders, PACKAGES, true, &by_text(vec![holding])).unwrap();
        assert!(listed.items.is_empty());
        assert!(listed
            .facts
            .iter()
            .all(|fact| fact.kept_whole.as_deref() == Some(KEPT_OTHER_PROJECT)));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A listed parent project (C:\repo while reviewing C:\repo\app) never
    /// keeps app's folders whole; a project inside app's node_modules does.
    #[test]
    fn only_projects_inside_this_one_keep_a_ticked_folder_whole() {
        let root = temp("parent-project");
        let app = root.join("app");
        write(&app.join("node_modules").join("tool").join("index.js"), "i");
        write(&app.join("target").join("debug").join("app.exe"), "e");
        let folders = vec![folder(&app, "node_modules"), folder(&app, "target")];
        let app_key = folder_key(&app.to_string_lossy());
        let parent = folder_key(&root.to_string_lossy());
        let beside = folder_key(&root.join("other").to_string_lossy());
        let inside = folder_key(&app.join("node_modules").join("tool").to_string_lossy());
        // The parent (and the project itself, and a neighbour) say nothing.
        let roots = roots_inside_project(
            Some(&app_key),
            vec![parent.clone(), app_key.clone(), beside.clone()],
        );
        assert!(roots.is_empty(), "{roots:?}");
        let listed = list(&folders, PACKAGES, true, &by_text(roots)).unwrap();
        assert!(listed
            .facts
            .iter()
            .all(|fact| fact.included && fact.kept_whole.is_none()));
        assert_eq!(listed.items.len(), 2);
        // A project inside node_modules still keeps that folder whole.
        let roots = roots_inside_project(Some(&app_key), vec![parent, inside]);
        let listed = list(&folders, PACKAGES, true, &by_text(roots)).unwrap();
        assert_eq!(
            listed.facts[0].kept_whole.as_deref(),
            Some(KEPT_OTHER_PROJECT)
        );
        assert!(listed.facts[1].included && listed.facts[1].kept_whole.is_none());
        assert_eq!(listed.items.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// CH-P2-21: every ticked folder is walked before any file is read, so a
    /// refusal reads nothing.
    #[test]
    fn every_ticked_folder_is_walked_before_any_file_is_read() {
        let root = temp("walk-first");
        write(&root.join("a").join("one.js"), "1");
        for index in 0..6 {
            write(&root.join("b").join(format!("f{index}.js")), "f");
        }
        let folders = vec![folder(&root, "a"), folder(&root, "b")];
        TEST_MAX_LISTED_FILES.with(|limit| limit.set(Some(4)));
        TEST_INSPECTED.with(|count| count.set(0));
        let refused = list(&folders, PACKAGES, true, &OtherRoots::default()).unwrap_err();
        let inspected = TEST_INSPECTED.with(std::cell::Cell::get);
        TEST_MAX_LISTED_FILES.with(|limit| limit.set(None));
        assert_eq!(
            refused,
            ListError::TooBig(TooBig {
                folders: vec!["a".into(), "b".into()],
                limit: Limit::Files,
            })
        );
        assert_eq!(inspected, 0, "no file is read before the refusal");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// CH-P2-21: the sizes read while checking count against the limit too.
    #[test]
    fn a_file_that_grew_after_the_walk_counts_against_the_limit() {
        let root = temp("grew");
        let file = root.join("target").join("big.bin");
        write(&file, "12345");
        let folders = vec![folder(&root, "target")];
        TEST_MAX_LISTED_BYTES.with(|limit| limit.set(Some(10)));
        let grow = file.clone();
        TEST_AFTER_WALK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::write(&grow, "x".repeat(50)).unwrap();
            }))
        });
        let result = list(&folders, PACKAGES, true, &OtherRoots::default());
        TEST_AFTER_WALK.with(|hook| *hook.borrow_mut() = None);
        TEST_MAX_LISTED_BYTES.with(|limit| limit.set(None));
        assert!(
            matches!(
                result,
                Err(ListError::TooBig(TooBig {
                    limit: Limit::Bytes,
                    ..
                }))
            ),
            "50 bytes read is over the 10-byte limit"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Records every step a listing reports; `stop` is its Stop button.
    struct Recorder {
        steps: std::sync::Mutex<Vec<(MutationPhase, u64, u64, String)>>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        stop_at: fn(&MutationStep) -> bool,
    }

    impl Recorder {
        fn new(stop_at: fn(&MutationStep) -> bool) -> Self {
            Self {
                steps: std::sync::Mutex::new(Vec::new()),
                stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                stop_at,
            }
        }

        fn phases(&self) -> Vec<MutationPhase> {
            let mut phases: Vec<MutationPhase> = Vec::new();
            for (phase, ..) in self.steps.lock().unwrap().iter() {
                if phases.last() != Some(phase) {
                    phases.push(*phase);
                }
            }
            phases
        }
    }

    impl MutationWatcher for Recorder {
        fn step(&self, step: &MutationStep) {
            self.steps.lock().unwrap().push((
                step.phase,
                step.done_items,
                step.total_items,
                step.current.clone(),
            ));
            if (self.stop_at)(step) {
                self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }

        fn cancelled(&self) -> bool {
            self.stop.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn never(_: &MutationStep) -> bool {
        false
    }

    /// A tree of `files` small files in `folders` sub-folders of `name`.
    fn tree(root: &Path, name: &str, folders: usize, files: usize) {
        for index in 0..files {
            write(
                &root
                    .join(name)
                    .join(format!("pkg{}", index % folders))
                    .join(format!("f{index}.js")),
                "module.exports = 1;",
            );
        }
    }

    /// Product contract: the listing reports where it is (the
    /// ticked folder and the files found so far, then each file read against
    /// the total) and ends with every file read.
    #[test]
    fn a_listing_reports_the_folder_then_each_file_read() {
        let root = temp("progress");
        tree(&root, "node_modules", 4, 40);
        write(&root.join("node_modules").join(".env"), "SECRET=1");
        let watcher = Recorder::new(never);
        let listed = list_watched(
            &[folder(&root, "node_modules")],
            PACKAGES,
            true,
            &OtherRoots::default(),
            None,
            &watcher,
        )
        .unwrap();
        assert_eq!(listed.items.len(), 40);
        assert_eq!(
            watcher.phases(),
            [MutationPhase::List, MutationPhase::Check]
        );
        let steps = watcher.steps.lock().unwrap().clone();
        assert_eq!(
            steps[0],
            (MutationPhase::List, 0, 0, "node_modules".to_string())
        );
        // The private file stays by its path: it is never read, nor counted to read.
        assert_eq!(
            steps.last().unwrap(),
            &(MutationPhase::Check, 40, 40, String::new())
        );
        assert!(steps
            .iter()
            .filter(|step| step.0 == MutationPhase::Check)
            .all(|step| step.2 == 40 && step.1 <= 40));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Stop while listing: nothing is read and nothing is kept.
    #[test]
    fn stop_while_listing_reads_nothing() {
        let root = temp("stop-listing");
        tree(&root, "node_modules", 3, 12);
        let watcher = Recorder::new(never);
        let stop = watcher.stop.clone();
        TEST_BEFORE_LISTING.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |_: &Path| {
                stop.store(true, std::sync::atomic::Ordering::SeqCst);
            }))
        });
        TEST_INSPECTED.with(|count| count.set(0));
        let result = list_watched(
            &[folder(&root, "node_modules")],
            PACKAGES,
            true,
            &OtherRoots::default(),
            None,
            &watcher,
        );
        TEST_BEFORE_LISTING.with(|hook| *hook.borrow_mut() = None);
        assert_eq!(result.unwrap_err(), ListError::Stopped);
        assert_eq!(TEST_INSPECTED.with(std::cell::Cell::get), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Stop while reading: the files after it are never read, and the
    /// listing gives nothing back.
    #[test]
    fn stop_while_reading_stops_at_the_next_file() {
        let root = temp("stop-reading");
        tree(&root, "node_modules", 2, 20);
        let watcher = Recorder::new(never);
        let stop = watcher.stop.clone();
        TEST_BEFORE_READING.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |read: u64| {
                if read == 5 {
                    stop.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }))
        });
        TEST_INSPECTED.with(|count| count.set(0));
        let result = list_watched(
            &[folder(&root, "node_modules")],
            PACKAGES,
            true,
            &OtherRoots::default(),
            None,
            &watcher,
        );
        TEST_BEFORE_READING.with(|hook| *hook.borrow_mut() = None);
        assert_eq!(result.unwrap_err(), ListError::Stopped);
        // The sixth file was being read when Stop came: nothing after it.
        assert_eq!(TEST_INSPECTED.with(std::cell::Cell::get), 6);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A folder of empty folders reaches the entry limit (files and folders).
    #[test]
    fn the_entry_limit_counts_folders_too() {
        let root = temp("entries");
        for index in 0..8 {
            std::fs::create_dir_all(root.join("target").join(format!("empty{index}"))).unwrap();
        }
        TEST_MAX_WALKED_ENTRIES.with(|limit| limit.set(Some(5)));
        let result = list(
            &[folder(&root, "target")],
            PACKAGES,
            true,
            &OtherRoots::default(),
        );
        let message = result.as_ref().map_err(ListError::message).err();
        TEST_MAX_WALKED_ENTRIES.with(|limit| limit.set(None));
        assert_eq!(
            result.unwrap_err(),
            ListError::TooBig(TooBig {
                folders: vec!["target".into()],
                limit: Limit::Entries,
            })
        );
        assert_eq!(
            message.as_deref(),
            Some("target holds more than 5 files and folders, which is more than Code Hangar lists at once. Nothing was deleted. Untick it, or delete a smaller folder first.")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The bytes found count while listing: refused before any file is read.
    #[test]
    fn the_byte_limit_is_reached_while_listing() {
        let root = temp("bytes");
        write(&root.join("target").join("big.bin"), &"x".repeat(20));
        TEST_MAX_LISTED_BYTES.with(|limit| limit.set(Some(10)));
        TEST_INSPECTED.with(|count| count.set(0));
        let result = list(
            &[folder(&root, "target")],
            PACKAGES,
            true,
            &OtherRoots::default(),
        );
        TEST_MAX_LISTED_BYTES.with(|limit| limit.set(None));
        assert!(matches!(
            result,
            Err(ListError::TooBig(TooBig {
                limit: Limit::Bytes,
                ..
            }))
        ));
        assert_eq!(TEST_INSPECTED.with(std::cell::Cell::get), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// More files than one delete takes is refused once listed, before any
    /// file is read; files kept by their path alone don't count.
    #[test]
    fn more_files_than_one_delete_takes_is_refused_before_reading() {
        let root = temp("too-many");
        tree(&root, "node_modules", 1, 5);
        write(&root.join("node_modules").join(".env"), "SECRET=1");
        let folders = [folder(&root, "node_modules")];
        TEST_INSPECTED.with(|count| count.set(0));
        let refused = list_watched(
            &folders,
            PACKAGES,
            true,
            &OtherRoots::default(),
            Some(DeleteRoom {
                left: 4,
                most: 262_144,
            }),
            &SilentWatcher,
        )
        .unwrap_err();
        assert_eq!(
            refused,
            ListError::TooMany(TooMany {
                folders: vec!["node_modules".into()],
                most: 262_144,
            })
        );
        assert_eq!(TEST_INSPECTED.with(std::cell::Cell::get), 0);
        let fits = list_watched(
            &folders,
            PACKAGES,
            true,
            &OtherRoots::default(),
            Some(DeleteRoom {
                left: 5,
                most: 262_144,
            }),
            &SilentWatcher,
        )
        .unwrap();
        assert_eq!(fits.items.len(), 5);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// CH-P2-20: counts only (before the backup) says so.
    #[test]
    fn counts_only_listing_says_it_read_nothing() {
        let root = temp("counts-only");
        write(&root.join("target").join("a.o"), "a");
        let listed = list(
            &[folder(&root, "target")],
            PACKAGES,
            false,
            &OtherRoots::default(),
        )
        .unwrap();
        assert!(listed.facts[0].included && !listed.facts[0].inspected);
        assert_eq!(listed.facts[0].eligible_files, 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A full ancestor handle chain prevents a listed folder from being
    /// renamed and replaced with a junction during the listing.
    #[cfg(windows)]
    #[test]
    fn a_folder_swap_is_blocked_while_its_ancestor_chain_is_pinned() {
        let root = temp("swapped");
        let project = root.join("project");
        write(&project.join("node_modules").join("pkg").join("a.js"), "a");
        let outside = root.join("outside");
        write(&outside.join("secret.txt"), "must stay");
        let pkg = project.join("node_modules").join("pkg");
        let moved = root.join("moved-away");
        let attempted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let attempted_in_hook = attempted.clone();
        let swap_pkg = pkg.clone();
        TEST_BEFORE_LISTING.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |folder: &Path| {
                if folder == swap_pkg
                    && !attempted_in_hook.swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    let error = std::fs::rename(&swap_pkg, &moved).unwrap_err();
                    assert!(error.raw_os_error().is_some(), "{error}");
                }
            }))
        });
        let listed = list(
            &[folder(&project, "node_modules")],
            PACKAGES,
            true,
            &OtherRoots::default(),
        );
        TEST_BEFORE_LISTING.with(|hook| *hook.borrow_mut() = None);
        let listed = listed.unwrap();
        assert!(attempted.load(std::sync::atomic::Ordering::SeqCst));
        assert!(listed.facts[0].included, "{:?}", listed.facts[0]);
        assert_eq!(listed.items.len(), 1);
        assert!(listed.items[0].source.ends_with("a.js"));
        assert!(!listed
            .items
            .iter()
            .any(|item| item.source.ends_with("secret.txt")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
