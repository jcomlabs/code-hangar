//! Code Hangar's own held copies: every backup that wasn't deleted, and the
//! folder holding every file still kept in a recovery folder.
//!
//! These copies are often the only copy left of files deleted or moved
//! earlier. A Review & clean delete (every way it deletes) and a move to a
//! recovery folder must never take them, even when such a folder sits inside
//! the folder being cleaned. Recovery (Delete backup, permanent delete,
//! restore) is the only place they are handled.
//!
//! The roots come only from the journal: a backup stops counting only once
//! its delete is recorded as finished (`backup_deletion.status = 'deleted'`;
//! "Forget this backup", for one whose list of files is gone, records the same
//! and deletes nothing, CV-5),
//! and a held file stops counting only once it is recorded as restored or
//! permanently deleted. A folder that merely looks absent on disk is never
//! dropped. A journal that can't be read is an error, and every caller
//! refuses its action on it.
//!
//! What a backup holds: its whole folder when that folder is outside every
//! project in Code Hangar (nothing of a project can be in it). When its folder
//! is inside a project, is one, or holds one (an older backup made into `D:\`
//! or `C:\ExampleWork`), it holds exactly the copies its list of files names, plus that
//! list: never every project below it (VF-3). Such a list that can't be read
//! keeps the whole folder when the folder is inside a project. When it holds
//! projects (the list was deleted, or its drive is unplugged), it keeps every
//! path in that folder that is outside all of the projects (BV-1): Code Hangar
//! can't tell which of those are the backup's copies, but the projects below
//! it, and everything elsewhere, stay free to check, move, delete and save.
//! Nothing is ever refused as a whole for it. A recovery folder holds its
//! whole `op-N` folder.
//!
//! Matching is by path text, compared without case: a name that differs from
//! a held root only by case is kept too (keeping more is the safe side). The
//! roots are read once per check; each file is then a few set lookups.
//!
//! Every check reads the journal, every list of files it needs (through the
//! same guarded handle a delete uses) and every folder spelling afresh, so a
//! change made by any program (this app, the Connector, Start over) is seen
//! by the next check. Only the work that depends on nothing but a list's
//! exact bytes is remembered for the life of the process (BV-9): the parsed
//! list of copies, keyed by the hash of those bytes, and the copies' keys,
//! reused only while every one of their folders still resolves exactly as
//! when the keys were built (each folder is resolved again on every check,
//! so a link made inside a backup folder is followed at once). A list that
//! can't be read or parsed is never remembered.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};

/// Why the held copies couldn't be read. Every caller refuses its action.
#[derive(Debug)]
pub enum HeldCopiesError {
    /// The journal couldn't be read.
    Journal(rusqlite::Error),
}

impl fmt::Display for HeldCopiesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Journal(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for HeldCopiesError {}

impl From<rusqlite::Error> for HeldCopiesError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Journal(error)
    }
}

/// Code Hangar's backups and recovery copies, as folders held whole and
/// single files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldCopyRoots {
    roots: Vec<PathBuf>,
    /// Keys of the folders held whole.
    keys: BTreeSet<String>,
    /// Keys of single held files: every list of files read, and the copies of
    /// each small listed backup.
    files: BTreeSet<String>,
    /// The copies' keys of each large listed backup, shared with the
    /// remembered list as they are rather than copied on every check (BV-9).
    big_lists: Vec<Arc<BTreeSet<String>>>,
    /// Keys of backup folders around projects whose list can't be read: every
    /// path at or below one is held unless it is at or inside a project (BV-1).
    unlisted: BTreeSet<String>,
    /// The projects' keys (as recorded and as resolved), for `unlisted`.
    projects: Vec<String>,
    /// Other spellings of the folder being checked ([`Self::for_target`]):
    /// a path written under the first is also compared under the second.
    aliases: Vec<(String, String)>,
}

impl HeldCopyRoots {
    /// Read every held root from the journal on `conn`. A journal table that
    /// isn't there (a database no file action ever used) holds nothing; any
    /// other failure is returned, so the caller refuses.
    ///
    /// Every held folder and file is kept under its recorded spelling and
    /// under the one Windows resolves it to (the nearest folder that exists,
    /// resolved through its handle: subst drives, short names, letter case and
    /// mount points come out as one path), so a copy reached under another
    /// spelling still matches (VF-6).
    pub fn read(conn: &Connection) -> Result<Self, HeldCopiesError> {
        Self::read_with(conn, ListMemo::global())
    }

    /// [`Self::read`], remembering parsed lists in `memo` (see the module
    /// notes). The answer is the same with any memo, full or empty.
    pub(crate) fn read_with(conn: &Connection, memo: &ListMemo) -> Result<Self, HeldCopiesError> {
        let started = Instant::now();
        let mut builder = Builder::new(Some(memo));
        let mut projects = Vec::new();
        for project in registered_project_keys(conn)? {
            if let Some(resolved) = builder.resolved_key(Path::new(&project)) {
                if resolved != project {
                    projects.push(resolved);
                }
            }
            projects.push(project);
        }
        builder.held.projects = projects.clone();
        if table_present(conn, "backup")? {
            let sql = if table_present(conn, "backup_deletion")? {
                "SELECT destination, manifest_path FROM backup
                 WHERE id NOT IN (
                   SELECT backup_id FROM backup_deletion WHERE status = 'deleted'
                 )"
            } else {
                "SELECT destination, manifest_path FROM backup"
            };
            let mut statement = conn.prepare(sql)?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (destination, manifest_path) in rows {
                builder.add_backup(&projects, &destination, manifest_path.as_deref())?;
            }
        }
        if table_present(conn, "quarantine_entry")? {
            let mut statement = conn.prepare(
                "SELECT operation_id, quarantine_path FROM quarantine_entry
                 WHERE status NOT IN ('restored', 'permanently_deleted')",
            )?;
            for row in statement.query_map([], |row| {
                Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, String>(1)?))
            })? {
                let (operation_id, path) = row?;
                builder.add_root(holding_folder(operation_id, Path::new(&path)));
            }
        }
        // Only the lists this read used stay remembered: one catalogue per
        // process, so a list whose backup is gone is dropped at once.
        memo.keep_only(&builder.used);
        if std::env::var_os("CODEHANGAR_TIMING").is_some() {
            builder.stats.print(started.elapsed());
        }
        Ok(builder.held)
    }

    /// [`Self::read`] with nothing remembered (the new grouped path, empty
    /// memo). The tests compare it with the memo and both with
    /// `tests::pre_bv9::PreBv9Held`, a verbatim copy of the per-copy read.
    #[cfg(test)]
    pub(crate) fn read_uncached(conn: &Connection) -> Result<Self, HeldCopiesError> {
        Self::read_with(conn, &ListMemo::new())
    }
    /// The same roots, also matching paths written under another spelling of
    /// `target` (the folder a check or move works in): its key as Windows
    /// resolves it. Worked out once per check; each file then costs a text
    /// comparison more.
    pub fn for_target(mut self, target: &Path) -> Self {
        let written = held_key(target);
        if let Some(resolved) = resolved_path_key(target) {
            if !written.is_empty() && resolved != written {
                self.aliases.push((written, resolved));
            }
        }
        self
    }

    /// Held roots given directly (tests, and callers that already read them).
    pub fn from_roots(roots: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut builder = Builder::new(None);
        for root in roots {
            builder.add_root(root);
        }
        builder.held
    }

    /// `key` and, below a [`Self::for_target`] alias, its other spelling.
    fn spellings(&self, key: String) -> Vec<String> {
        let mut spellings = Vec::with_capacity(1 + self.aliases.len());
        for (written, resolved) in &self.aliases {
            if key == *written {
                spellings.push(resolved.clone());
            } else if is_strictly_inside_key(&key, written) {
                spellings.push(format!("{resolved}{}", &key[written.len()..]));
            }
        }
        spellings.push(key);
        spellings
    }

    fn holds_key(&self, key: &str) -> bool {
        self.files.contains(key)
            || self.big_lists.iter().any(|list| list.contains(key))
            || self.keys.contains(key)
            || key
                .char_indices()
                .filter(|(_, ch)| *ch == '\\')
                .any(|(at, _)| at > 0 && self.keys.contains(&key[..at]))
            || self.holds_unlisted(key)
    }

    /// At or below a backup folder whose list is gone, and not at or inside a
    /// project below that folder. A project at or around the folder (a
    /// whole-drive project holding the backup) frees nothing: the copies may be
    /// anywhere in the folder outside the projects nested in it (CV-12).
    fn holds_unlisted(&self, key: &str) -> bool {
        if self.unlisted.is_empty() {
            return false;
        }
        self.unlisted.iter().any(|folder| {
            (key == folder || is_strictly_inside_key(key, folder))
                && !self.projects.iter().any(|project| {
                    is_strictly_inside_key(project, folder)
                        && (key == project || is_strictly_inside_key(key, project))
                })
        })
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
            && self.files.is_empty()
            && self.big_lists.is_empty()
            && self.unlisted.is_empty()
    }

    /// Every folder held whole, as recorded.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// `path` is a held file, a held folder or lies below one.
    pub fn holds(&self, path: &Path) -> bool {
        if self.is_empty() {
            return false;
        }
        let key = held_key(path);
        !key.is_empty()
            && self
                .spellings(key)
                .iter()
                .any(|spelling| self.holds_key(spelling))
    }

    /// `path` is held, or holds a held file or folder.
    pub fn overlaps(&self, path: &Path) -> bool {
        if self.holds(path) {
            return true;
        }
        let key = held_key(path);
        if key.is_empty() {
            return false;
        }
        self.spellings(key).iter().any(|spelling| {
            let prefix = format!("{spelling}\\");
            let starts = |set: &BTreeSet<String>| {
                set.range(prefix.clone()..)
                    .next()
                    .is_some_and(|first| first.starts_with(&prefix))
            };
            starts(&self.keys)
                || starts(&self.files)
                || self.big_lists.iter().any(|list| starts(list))
                || starts(&self.unlisted)
        })
    }
}

/// Large listed backups keep their own shared key set; smaller ones are
/// merged into [`HeldCopyRoots::files`], so many small lists never make each
/// lookup slower.
const SMALL_LIST_KEYS: usize = 1_024;

/// One read in progress.
struct Builder<'m> {
    held: HeldCopyRoots,
    /// Each folder's key as Windows resolves it, worked out once per read
    /// (by folder, so the many copies in one folder cost one look). Never
    /// kept after the read.
    resolved: HashMap<String, Option<String>>,
    /// Where parsed lists are remembered (`None` for [`HeldCopyRoots::from_roots`]).
    memo: Option<&'m ListMemo>,
    /// The remembered lists this read used.
    used: HashSet<ListHash>,
    stats: ReadStats,
}

impl<'m> Builder<'m> {
    fn new(memo: Option<&'m ListMemo>) -> Self {
        Self {
            held: HeldCopyRoots::default(),
            resolved: HashMap::new(),
            memo,
            used: HashSet::new(),
            stats: ReadStats::default(),
        }
    }

    /// One backup: its whole folder, or the copies its list names (see the
    /// module notes).
    fn add_backup(
        &mut self,
        projects: &[String],
        destination: &str,
        manifest_path: Option<&str>,
    ) -> Result<(), HeldCopiesError> {
        let key = held_key(Path::new(destination));
        if key.is_empty() {
            return Ok(());
        }
        let mut spellings = vec![key.clone()];
        if let Some(resolved) = self.resolved_key(Path::new(destination)) {
            if resolved != key {
                spellings.push(resolved);
            }
        }
        let holds_a_project = projects.iter().any(|project| {
            spellings
                .iter()
                .any(|key| is_strictly_inside_key(project, key))
        });
        let in_a_project = projects.iter().any(|project| {
            spellings
                .iter()
                .any(|key| project == key || is_strictly_inside_key(key, project))
        });
        if !holds_a_project && !in_a_project {
            self.add_root(PathBuf::from(destination));
            return Ok(());
        }
        let listed = manifest_path.and_then(|manifest| {
            self.listed_copies(destination, manifest)
                .map(|copies| (manifest, copies))
        });
        match listed {
            Some((manifest, copies)) => {
                self.add_file(Path::new(manifest));
                self.add_listed(&copies);
                Ok(())
            }
            None if holds_a_project => {
                // The list may only be lost (deleted, or its drive unplugged):
                // the backup's copies are somewhere in this folder outside the
                // projects, which stay free.
                for spelling in spellings {
                    self.held.unlisted.insert(spelling);
                }
                Ok(())
            }
            None => {
                self.add_root(PathBuf::from(destination));
                Ok(())
            }
        }
    }

    /// The copies a backup's list names. The list's bytes are read on every
    /// check, exactly as a delete reads them; only their parse is remembered,
    /// by the hash of those bytes. `None` when the list can't be read or
    /// parsed (never remembered, so it is tried again on the next check).
    fn listed_copies(&mut self, destination: &str, manifest: &str) -> Option<Arc<ListedCopies>> {
        let read_started = Instant::now();
        let bytes =
            crate::backup_delete::read_manifest_bytes(Path::new(destination), Path::new(manifest));
        let hash: Option<ListHash> = bytes
            .as_ref()
            .ok()
            .map(|bytes| *blake3::hash(bytes).as_bytes());
        self.stats.list_read += read_started.elapsed();
        let (bytes, hash) = (bytes.ok()?, hash?);
        self.stats.lists_read += 1;
        if let Some(found) = self.memo.and_then(|memo| memo.get(&hash)) {
            self.used.insert(hash);
            return Some(found);
        }
        let parse_started = Instant::now();
        let parsed = crate::backup_delete::manifest_backup_paths_from_bytes(&bytes)
            .ok()
            .map(|copies| Arc::new(ListedCopies::new(copies)));
        self.stats.parse += parse_started.elapsed();
        self.stats.lists_parsed += 1;
        if let Some(memo) = self.memo {
            memo.note_parse();
        }
        let listed = parsed?;
        if let Some(memo) = self.memo {
            memo.insert(hash, Arc::clone(&listed));
            self.used.insert(hash);
        }
        Some(listed)
    }

    /// A listed backup's copies: every copy's folder resolved again now, then
    /// the copies' keys, reused only when every folder resolved as when they
    /// were built.
    fn add_listed(&mut self, listed: &ListedCopies) {
        let resolve_started = Instant::now();
        let mut resolution = Vec::with_capacity(listed.folders.len() + listed.whole.len());
        for folder in &listed.folders {
            resolution.push(self.resolved_folder(&folder.key, &folder.path));
        }
        for copy in &listed.whole {
            resolution.push(resolved_path_key(copy));
        }
        self.stats.resolve += resolve_started.elapsed();
        self.stats.copy_folders += listed.folders.len();
        let keys = listed.keys_for(resolution, &mut self.stats);
        if keys.len() < SMALL_LIST_KEYS {
            self.held.files.extend(keys.iter().cloned());
        } else if !self
            .held
            .big_lists
            .iter()
            .any(|known| Arc::ptr_eq(known, &keys))
        {
            self.held.big_lists.push(keys);
        }
    }

    fn add_root(&mut self, root: PathBuf) {
        let key = held_key(&root);
        if key.is_empty() {
            return;
        }
        if let Some(resolved) = self.resolved_key(&root) {
            self.held.keys.insert(resolved);
        }
        if self.held.keys.insert(key) {
            self.held.roots.push(root);
        }
    }

    fn add_file(&mut self, file: &Path) {
        let key = held_key(file);
        if key.is_empty() {
            return;
        }
        if let Some(resolved) = self.resolved_key(file) {
            self.held.files.insert(resolved);
        }
        self.held.files.insert(key);
    }

    /// `path`'s key as Windows resolves it: its folder resolved (memoised by
    /// folder), then its own name. `None` when nothing of it resolves.
    fn resolved_key(&mut self, path: &Path) -> Option<String> {
        let Some((folder, name)) = folder_and_name(path) else {
            return resolved_path_key(path);
        };
        let resolved = self.resolved_folder(&held_key(folder), folder)?;
        Some(held_key(&Path::new(&resolved).join(name)))
    }

    /// `folder` (whose key is `key`) as Windows resolves it, once per read.
    fn resolved_folder(&mut self, key: &str, folder: &Path) -> Option<String> {
        if let Some(known) = self.resolved.get(key) {
            return known.clone();
        }
        let resolved = resolved_path_key(folder);
        self.resolved.insert(key.to_string(), resolved.clone());
        resolved
    }
}

/// How [`Builder::resolved_key`] resolves `path`: by its folder and its own
/// name, or `None` to resolve it whole (a name that may itself be short).
fn folder_and_name(path: &Path) -> Option<(&Path, &std::ffi::OsStr)> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name))
            if !folder.as_os_str().is_empty() && !name.to_string_lossy().contains('~') =>
        {
            Some((folder, name))
        }
        _ => None,
    }
}

/// The blake3 hash of a list's exact bytes.
type ListHash = [u8; 32];

/// Parsed lists of files, remembered for the life of the process by the hash
/// of their bytes (BV-9). Equal bytes always parse the same, so an entry is
/// right for any list with those bytes, on any disk and any file system.
pub(crate) struct ListMemo {
    lists: Mutex<HashMap<ListHash, Arc<ListedCopies>>>,
    /// Lists parsed through this memo (tests count the misses).
    #[cfg(test)]
    parses: std::sync::atomic::AtomicUsize,
}

impl ListMemo {
    pub(crate) fn new() -> Self {
        Self {
            lists: Mutex::new(HashMap::new()),
            #[cfg(test)]
            parses: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// The one memo [`HeldCopyRoots::read`] uses.
    fn global() -> &'static Self {
        static GLOBAL: OnceLock<ListMemo> = OnceLock::new();
        GLOBAL.get_or_init(Self::new)
    }

    /// A poisoned lock reads as "not remembered": the list is parsed again.
    fn get(&self, hash: &ListHash) -> Option<Arc<ListedCopies>> {
        self.lists.lock().ok()?.get(hash).cloned()
    }

    fn insert(&self, hash: ListHash, listed: Arc<ListedCopies>) {
        if let Ok(mut lists) = self.lists.lock() {
            lists.insert(hash, listed);
        }
    }

    fn keep_only(&self, used: &HashSet<ListHash>) {
        if let Ok(mut lists) = self.lists.lock() {
            lists.retain(|hash, _| used.contains(hash));
        }
    }

    fn note_parse(&self) {
        #[cfg(test)]
        self.parses
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    fn parses(&self) -> usize {
        self.parses.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lists.lock().unwrap().len()
    }
}

/// One parsed list: its copies grouped by folder, in the order the list
/// first names each folder (so the per-read folder cache is filled exactly
/// as when every copy was looked at in turn).
pub(crate) struct ListedCopies {
    /// Each copy's text key.
    text_keys: Vec<String>,
    /// The folders of the copies resolved by folder.
    folders: Vec<CopyFolder>,
    /// The copies resolved whole (see [`folder_and_name`]).
    whole: Vec<PathBuf>,
    /// The keys last built, with the folder resolution they were built from.
    built: Mutex<Option<BuiltKeys>>,
}

struct CopyFolder {
    /// The folder's text key.
    key: String,
    /// The folder as the list first spells it.
    path: PathBuf,
    /// The copies' own names in it.
    names: Vec<OsString>,
}

struct BuiltKeys {
    /// Each folder's resolved key, then each whole copy's.
    resolution: Vec<Option<String>>,
    keys: Arc<BTreeSet<String>>,
}

impl ListedCopies {
    fn new(copies: Vec<String>) -> Self {
        let mut text_keys = Vec::with_capacity(copies.len());
        let mut folders: Vec<CopyFolder> = Vec::new();
        let mut folder_at: HashMap<String, usize> = HashMap::new();
        let mut whole = Vec::new();
        for copy in copies {
            let path = Path::new(&copy);
            let key = held_key(path);
            if key.is_empty() {
                continue;
            }
            match folder_and_name(path) {
                Some((folder, name)) => {
                    let folder_key = held_key(folder);
                    let at = match folder_at.get(&folder_key) {
                        Some(at) => *at,
                        None => {
                            folders.push(CopyFolder {
                                key: folder_key.clone(),
                                path: folder.to_path_buf(),
                                names: Vec::new(),
                            });
                            folder_at.insert(folder_key, folders.len() - 1);
                            folders.len() - 1
                        }
                    };
                    folders[at].names.push(name.to_os_string());
                }
                None => whole.push(path.to_path_buf()),
            }
            text_keys.push(key);
        }
        Self {
            text_keys,
            folders,
            whole,
            built: Mutex::new(None),
        }
    }

    /// The copies' keys under `resolution` (this check's), built again only
    /// when it differs from the one the last keys were built from.
    fn keys_for(
        &self,
        resolution: Vec<Option<String>>,
        stats: &mut ReadStats,
    ) -> Arc<BTreeSet<String>> {
        if let Ok(built) = self.built.lock() {
            if let Some(built) = built
                .as_ref()
                .filter(|built| built.resolution == resolution)
            {
                stats.key_sets_reused += 1;
                return Arc::clone(&built.keys);
            }
        }
        let build_started = Instant::now();
        let keys = Arc::new(self.build_keys(&resolution));
        stats.build += build_started.elapsed();
        stats.key_sets_built += 1;
        if let Ok(mut built) = self.built.lock() {
            *built = Some(BuiltKeys {
                resolution,
                keys: Arc::clone(&keys),
            });
        }
        keys
    }

    /// Every copy's text key, and its key under its folder's resolved key
    /// (or its own, for a copy resolved whole): what adding each copy one by
    /// one gives.
    fn build_keys(&self, resolution: &[Option<String>]) -> BTreeSet<String> {
        let mut keys: BTreeSet<String> = self.text_keys.iter().cloned().collect();
        let (by_folder, whole) = resolution.split_at(self.folders.len().min(resolution.len()));
        for (folder, resolved) in self.folders.iter().zip(by_folder) {
            if let Some(resolved) = resolved {
                let base = Path::new(resolved);
                for name in &folder.names {
                    keys.insert(held_key(&base.join(name)));
                }
            }
        }
        for resolved in whole.iter().flatten() {
            keys.insert(resolved.clone());
        }
        keys
    }
}

/// What one read cost, printed with `CODEHANGAR_TIMING` (counts and
/// durations only, never a path).
#[derive(Default)]
struct ReadStats {
    lists_read: usize,
    lists_parsed: usize,
    copy_folders: usize,
    key_sets_reused: usize,
    key_sets_built: usize,
    list_read: Duration,
    parse: Duration,
    resolve: Duration,
    build: Duration,
}

impl ReadStats {
    fn print(&self, total: Duration) {
        eprintln!(
            "held-copies: read {total:?}; {} lists read+hashed {:?}, {} parsed {:?}; {} copy folders resolved {:?}; key sets {} reused, {} built {:?}",
            self.lists_read,
            self.list_read,
            self.lists_parsed,
            self.parse,
            self.copy_folders,
            self.resolve,
            self.key_sets_reused,
            self.key_sets_built,
            self.build,
        );
    }
}

/// The projects in Code Hangar, as keys. A database without the list (the
/// journal alone, in tests) has none.
fn registered_project_keys(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    if !table_present(conn, "scan_root")? {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare("SELECT path FROM scan_root")?;
    let keys = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|path| held_key(Path::new(&path)))
        .filter(|key| !key.is_empty())
        .collect();
    Ok(keys)
}

/// `key` lies strictly below `folder` (both [`held_key`]s).
fn is_strictly_inside_key(key: &str, folder: &str) -> bool {
    key.len() > folder.len()
        && key.starts_with(folder)
        && (folder.ends_with('\\') || key.as_bytes()[folder.len()] == b'\\')
}

/// The folder a held file sits in for its move: the `op-N` folder the move
/// created for it (`N` is the move's operation id), or the held file itself
/// when no such folder is in its path.
fn holding_folder(operation_id: Option<i64>, held: &Path) -> PathBuf {
    if let Some(id) = operation_id {
        let name = format!("op-{id}");
        if let Some(folder) = held.ancestors().skip(1).find(|ancestor| {
            ancestor
                .file_name()
                .is_some_and(|leaf| leaf.to_string_lossy().eq_ignore_ascii_case(&name))
        }) {
            return folder.to_path_buf();
        }
    }
    held.to_path_buf()
}

fn table_present(conn: &Connection, table: &str) -> rusqlite::Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// `path`'s [`held_key`] as Windows resolves it: the nearest folder of it that
/// exists, resolved through its own handle (`GetFinalPathNameByHandle`: a
/// subst drive, a short name, a mount point or another letter case all come
/// out as the one path of that object), with the rest of the path after it.
/// `None` when nothing of it can be resolved, or for a network path (never
/// opened here). Text keys still match on their own: this only adds a
/// spelling, so a failure here never makes anything less held.
pub fn resolved_path_key(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\") && !text.starts_with(r"\\?\") {
        return None;
    }
    if text.starts_with(r"\\?\UNC\") {
        return None;
    }
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut current = Some(path);
    while let Some(folder) = current {
        if folder.as_os_str().is_empty() {
            break;
        }
        if let Ok(resolved) = std::fs::canonicalize(folder) {
            let resolved_text = resolved.to_string_lossy();
            if resolved_text.starts_with(r"\\?\UNC\") {
                return None;
            }
            let mut full = resolved;
            for name in rest.iter().rev() {
                full.push(name);
            }
            return Some(held_key(&full));
        }
        if let Some(name) = folder.file_name() {
            rest.push(name.to_os_string());
        }
        current = folder.parent();
    }
    None
}

/// One spelling of a local path for comparing held copies: no extended
/// prefix, backslashes, `.` and `..` worked out, trailing dots and spaces
/// dropped from each name as Windows does, no trailing separator, lower case.
/// Text only. The API's "inside or around a project" check uses the same key.
pub fn held_key(path: &Path) -> String {
    let text = path.to_string_lossy().trim().replace('/', "\\");
    let text = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    };
    let (lead, body) = match text.strip_prefix(r"\\") {
        Some(rest) => (r"\\", rest),
        None => ("", text.as_str()),
    };
    let mut names: Vec<&str> = Vec::new();
    for name in body.split('\\') {
        match name {
            "" | "." => {}
            ".." => {
                if names.len() > 1 {
                    names.pop();
                }
            }
            name => names.push(name.trim_end_matches(['.', ' '])),
        }
    }
    format!("{lead}{}", names.join("\\")).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        conn
    }

    fn add_backup(conn: &Connection, id: i64, destination: &str) {
        conn.execute(
            "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
             VALUES(?1, 'standard', ?2, ?3, 1, 1, '2026-01-01T00:00:00Z')",
            params![id, destination, format!(r"{destination}\codehangar-backup-manifest.json")],
        )
        .unwrap();
    }

    fn add_held(conn: &Connection, id: i64, operation_id: i64, held: &str, status: &str) {
        conn.execute(
            "INSERT INTO operation(id, kind, status, plan_json, created_at)
             VALUES(?1, 'quarantine', 'done', '{}', '2026-01-01T00:00:00Z')
             ON CONFLICT(id) DO NOTHING",
            params![operation_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO quarantine_entry(id, operation_id, original_path, quarantine_path, status, manifest_json)
             VALUES(?1, ?2, 'C:\\P\\logs\\a.log', ?3, ?4, '{}')",
            params![id, operation_id, held, status],
        )
        .unwrap();
    }

    #[test]
    fn live_backups_and_held_files_are_roots_until_recorded_gone() {
        let conn = journal();
        add_backup(&conn, 1, r"C:\P\_backup");
        add_backup(&conn, 2, r"C:\P\deleted-backup");
        add_backup(&conn, 3, r"C:\P\partly-deleted");
        conn.execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(2, 'deleted', 't'), (3, 'partial', 't')",
            [],
        )
        .unwrap();
        add_held(&conn, 1, 7, r"C:\P\_rec\op-7\logs\a.log", "quarantined");
        add_held(&conn, 2, 8, r"C:\P\_rec\op-8\logs\b.log", "restored");
        add_held(
            &conn,
            3,
            9,
            r"C:\P\_rec\op-9\c.log",
            "restore_content_mismatch",
        );

        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(held.holds(Path::new(r"C:\P\_backup\old\a.txt")));
        assert!(held.holds(Path::new(r"c:/p/_BACKUP/codehangar-backup-manifest.json")));
        assert!(held.holds(Path::new(r"\\?\C:\P\_backup")));
        assert!(held.holds(Path::new(r"C:\P\partly-deleted\x.txt")));
        assert!(!held.holds(Path::new(r"C:\P\deleted-backup\x.txt")));
        // The whole op-N folder of a held file, not just the file.
        assert!(held.holds(Path::new(r"C:\P\_rec\op-7\other.bin")));
        assert!(!held.holds(Path::new(r"C:\P\_rec\op-8\logs\b.log")));
        assert!(held.holds(Path::new(r"C:\P\_rec\op-9\c.log")));
        // Siblings and look-alike names are not held.
        assert!(!held.holds(Path::new(r"C:\P\_backup2\a.txt")));
        assert!(!held.holds(Path::new(r"C:\P\keep.txt")));
        assert!(!held.holds(Path::new(r"C:\P")));
        // A folder around a held root overlaps it.
        assert!(held.overlaps(Path::new(r"C:\P")));
        assert!(held.overlaps(Path::new(r"C:\P\_rec")));
        assert!(!held.overlaps(Path::new(r"C:\Q")));
        assert!(!held.overlaps(Path::new(r"C:\P\src")));
    }

    #[test]
    fn a_database_without_the_journal_holds_nothing_and_a_broken_one_fails() {
        let empty = Connection::open_in_memory().unwrap();
        assert!(HeldCopyRoots::read(&empty).unwrap().is_empty());

        // A backup table whose rows can't be read is an error, never "none".
        let broken = Connection::open_in_memory().unwrap();
        broken
            .execute_batch("CREATE TABLE backup(id INTEGER PRIMARY KEY, other TEXT);")
            .unwrap();
        assert!(HeldCopyRoots::read(&broken).is_err());
    }

    fn add_project(conn: &Connection, path: &Path) {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS scan_root (
               id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE,
               enabled INTEGER NOT NULL DEFAULT 1, last_scanned_at TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO scan_root(path) VALUES(?1)",
            params![path.to_string_lossy()],
        )
        .unwrap();
    }

    /// A real backup folder with its list of files, as `create_backup` writes
    /// it (only the fields the guard reads matter).
    fn write_backup(destination: &Path, copies: &[&str]) {
        let mut files = Vec::new();
        for copy in copies {
            let path = destination.join(copy);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, copy.as_bytes()).unwrap();
            files.push(serde_json::json!({
                "original_path": format!(r"C:\elsewhere\{copy}"),
                "backup_path": path.to_string_lossy(),
                "bytes": copy.len(),
                "blake3": blake3::hash(copy.as_bytes()).to_hex().to_string(),
            }));
        }
        std::fs::write(
            destination.join(crate::backup::MANIFEST_NAME),
            serde_json::to_vec(&serde_json::json!({ "files": files })).unwrap(),
        )
        .unwrap();
    }

    fn add_backup_at(conn: &Connection, id: i64, destination: &Path) {
        add_backup(conn, id, &destination.to_string_lossy());
    }

    /// VF-3: an older backup made into a folder that holds projects (`C:\ExampleWork`)
    /// holds exactly the copies its list names and that list, never every
    /// project below it. A list that can't be read holds that folder outside
    /// its projects (BV-1); a backup inside a project, or outside every
    /// project, still holds its whole folder.
    #[test]
    fn a_backup_around_projects_holds_only_its_listed_copies() {
        let temp = tempfile::tempdir().unwrap();
        let ai = temp.path().join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(project.join("src")).unwrap();
        write_backup(&ai, &["old/a.txt", "old/deep/b.txt"]);
        let conn = journal();
        add_project(&conn, &project);
        add_backup_at(&conn, 1, &ai);

        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(held.holds(&ai.join("old").join("a.txt")));
        assert!(held.holds(&ai.join("old").join("deep").join("b.txt")));
        assert!(held.holds(&ai.join(crate::backup::MANIFEST_NAME)));
        assert!(!held.holds(&project.join("src").join("main.rs")));
        assert!(!held.holds(&project));
        assert!(!held.holds(&ai.join("old").join("new.txt")));
        assert!(!held.holds(&ai));
        // A folder holding a listed copy overlaps it; the project doesn't.
        assert!(held.overlaps(&ai.join("old")));
        assert!(held.overlaps(&ai));
        assert!(!held.overlaps(&project));
        assert!(held.roots().is_empty());

        // BV-1: the list is deleted. Nothing is refused as a whole: the
        // project below stays free, every other path in the folder is held.
        std::fs::remove_file(ai.join(crate::backup::MANIFEST_NAME)).unwrap();
        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(!held.holds(&project.join("src").join("main.rs")));
        assert!(!held.holds(&project));
        assert!(!held.overlaps(&project));
        assert!(held.holds(&ai.join("old").join("a.txt")));
        assert!(held.holds(&ai.join("stray.txt")));
        assert!(held.holds(&ai));
        assert!(!held.holds(&temp.path().join("elsewhere").join("x.txt")));

        // The same with the whole folder gone (its drive unplugged): paths
        // elsewhere are free, the project is free.
        let gone = temp.path().join("Unplugged");
        let gone_project = gone.join("proj2");
        let conn2 = journal();
        add_project(&conn2, &gone_project);
        add_project(&conn2, &project);
        add_backup_at(&conn2, 9, &gone);
        let held = HeldCopyRoots::read(&conn2).unwrap();
        assert!(!held.holds(&project.join("src").join("main.rs")));
        assert!(!held.overlaps(&project));
        assert!(!held.holds(&gone_project.join("a.txt")));
        assert!(held.holds(&gone.join("old").join("a.txt")));

        // Inside a project with no readable list: the whole folder stays.
        let conn = journal();
        add_project(&conn, &project);
        let inside = project.join("_bk");
        std::fs::create_dir_all(&inside).unwrap();
        add_backup_at(&conn, 2, &inside);
        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(held.holds(&inside.join("anything.txt")));
        assert!(!held.holds(&project.join("src").join("main.rs")));

        // Outside every project: the whole folder, without reading any list.
        let conn = journal();
        add_project(&conn, &project);
        add_backup_at(&conn, 3, &temp.path().join("Backups").join("b1"));
        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(held.holds(&temp.path().join("Backups").join("b1").join("x.txt")));
    }

    /// CV-12: a backup with no readable list in a folder that is itself a
    /// project (a whole-drive project) and holds another project. Its copies
    /// may be anywhere in that folder outside the nested project, so they stay
    /// held; only the nested project is free. A project around the folder
    /// frees nothing either.
    #[test]
    fn an_unlisted_backup_in_a_project_folder_keeps_its_copies_held() {
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().join("Drive");
        let nested = drive.join("proj");
        std::fs::create_dir_all(nested.join("src")).unwrap();
        write_backup(&drive, &["old/a.txt"]);
        std::fs::remove_file(drive.join(crate::backup::MANIFEST_NAME)).unwrap();

        for outer in [drive.clone(), temp.path().to_path_buf()] {
            let conn = journal();
            add_project(&conn, &outer);
            add_project(&conn, &nested);
            add_backup_at(&conn, 1, &drive);
            let held = HeldCopyRoots::read(&conn).unwrap();
            assert!(
                held.holds(&drive.join("old").join("a.txt")),
                "{}",
                outer.display()
            );
            assert!(held.holds(&drive.join("stray.txt")));
            assert!(!held.holds(&nested.join("src").join("main.rs")));
            assert!(!held.holds(&nested));
            assert!(!held.overlaps(&nested));
            assert!(!held.holds(&temp.path().join("elsewhere.txt")));
        }
    }

    /// The text key works out `.`, `..`, trailing dots and spaces the way
    /// Windows does, like the API's "inside or around a project" check.
    #[test]
    fn held_keys_read_a_path_the_way_windows_does() {
        assert_eq!(held_key(Path::new(r"C:\P\_bk.\")), r"c:\p\_bk");
        assert_eq!(held_key(Path::new(r"C:\P\.\x\..\_BK ")), r"c:\p\_bk");
        assert_eq!(held_key(Path::new(r"\\?\C:\P\_bk")), r"c:\p\_bk");
        assert_eq!(held_key(Path::new(r"C:\")), "c:");
        let held = HeldCopyRoots::from_roots([PathBuf::from(r"C:\P\_bk.")]);
        assert!(held.holds(Path::new(r"C:\P\_bk\a.txt")));
    }

    #[cfg(windows)]
    fn short_path(path: &Path) -> Option<PathBuf> {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut buffer = vec![0u16; 32_768];
        // SAFETY: `wide` is NUL-terminated; `buffer` holds its length in units.
        let written =
            unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        if written == 0 || written as usize >= buffer.len() {
            return None;
        }
        buffer.truncate(written as usize);
        let short = PathBuf::from(std::ffi::OsString::from_wide(&buffer));
        (held_key(&short) != held_key(path)).then_some(short)
    }

    /// VF-6 / DI-10: a held copy recorded under one spelling (a `\\?\` row,
    /// a short 8.3 name) matches a path written under another, both ways.
    /// Volumes with 8.3 names turned off have no short name to try.
    #[cfg(windows)]
    #[test]
    fn a_held_copy_matches_under_another_spelling_of_its_folder() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("A long project folder");
        let backup = project.join("Backups made earlier");
        std::fs::create_dir_all(&backup).unwrap();

        // The extended form in the row.
        let conn = journal();
        add_backup(&conn, 1, &format!(r"\\?\{}", backup.to_string_lossy()));
        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(held.holds(&backup.join("a.txt")));

        // Letter case in the row.
        let conn = journal();
        add_backup(&conn, 1, &backup.to_string_lossy().to_uppercase());
        assert!(HeldCopyRoots::read(&conn)
            .unwrap()
            .holds(&backup.join("a.txt")));

        let Some(short_backup) = short_path(&backup) else {
            return;
        };
        // Recorded short, checked long.
        let conn = journal();
        add_backup(&conn, 2, &short_backup.to_string_lossy());
        let held = HeldCopyRoots::read(&conn).unwrap();
        assert!(held.holds(&backup.join("a.txt")), "{short_backup:?}");
        assert!(held.overlaps(&project));

        // Recorded long, checked under the project's short spelling.
        let short_project = short_path(&project).expect("the parent has a short name too");
        let conn = journal();
        add_backup(&conn, 3, &backup.to_string_lossy());
        let held = HeldCopyRoots::read(&conn).unwrap();
        let written_short = short_project.join("Backups made earlier").join("a.txt");
        assert!(!held.holds(&written_short), "text alone can't tell");
        let held = held.for_target(&short_project);
        assert!(held.holds(&written_short));
        assert!(held.overlaps(&short_project));
        assert!(!held.holds(&short_project.join("src").join("main.rs")));
    }

    #[test]
    fn a_held_file_outside_any_op_folder_is_its_own_root() {
        let held =
            HeldCopyRoots::from_roots([holding_folder(Some(4), Path::new(r"D:\hold\loose.bin"))]);
        assert!(held.holds(Path::new(r"D:\hold\loose.bin")));
        assert!(!held.holds(Path::new(r"D:\hold\other.bin")));
        assert!(HeldCopyRoots::from_roots([PathBuf::new()]).is_empty());
    }

    // BV-9: the memo of parsed lists. Every test below uses its own
    // `ListMemo`, so tests running in parallel never share one, and checks
    // its answers against `read_uncached` (a read with nothing remembered) and
    // against `pre_bv9::PreBv9Held` (the per-copy read every check ran before).

    /// The read as it was before BV-9 (HEAD 23be782, `held_copies.rs` 66-356),
    /// copied verbatim as the reference oracle: one `add_file` per listed copy,
    /// each resolved through the per-read folder cache. Two differences, both
    /// outside what BV-9 changed: the type is renamed, and `holds_unlisted` is
    /// today's (CV-12 made its project exemption stricter in the same round,
    /// on purpose). `manifest_backup_paths` (removed with BV-9) was
    /// `read_manifest(..)?.files` mapped to `backup_path`, which is exactly
    /// `read_manifest_bytes` then `manifest_backup_paths_from_bytes`.
    pub(super) mod pre_bv9 {
        use super::super::{
            held_key, holding_folder, is_strictly_inside_key, registered_project_keys,
            resolved_path_key, table_present, HeldCopiesError,
        };
        use rusqlite::Connection;
        use std::collections::BTreeSet;
        use std::path::{Path, PathBuf};

        fn manifest_backup_paths(
            destination: &Path,
            manifest_path: &Path,
        ) -> std::io::Result<Vec<String>> {
            let bytes = crate::backup_delete::read_manifest_bytes(destination, manifest_path)?;
            crate::backup_delete::manifest_backup_paths_from_bytes(&bytes)
        }

        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct PreBv9Held {
            roots: Vec<PathBuf>,
            keys: BTreeSet<String>,
            files: BTreeSet<String>,
            unlisted: BTreeSet<String>,
            projects: Vec<String>,
            aliases: Vec<(String, String)>,
            resolved: std::collections::HashMap<String, Option<String>>,
        }

        impl PreBv9Held {
            pub fn read(conn: &Connection) -> Result<Self, HeldCopiesError> {
                let mut held = Self::default();
                let mut projects = Vec::new();
                for project in registered_project_keys(conn)? {
                    if let Some(resolved) = held.resolved_key(Path::new(&project)) {
                        if resolved != project {
                            projects.push(resolved);
                        }
                    }
                    projects.push(project);
                }
                held.projects = projects.clone();
                if table_present(conn, "backup")? {
                    let sql = if table_present(conn, "backup_deletion")? {
                        "SELECT destination, manifest_path FROM backup
                 WHERE id NOT IN (
                   SELECT backup_id FROM backup_deletion WHERE status = 'deleted'
                 )"
                    } else {
                        "SELECT destination, manifest_path FROM backup"
                    };
                    let mut statement = conn.prepare(sql)?;
                    let rows = statement
                        .query_map([], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    for (destination, manifest_path) in rows {
                        held.add_backup(&projects, &destination, manifest_path.as_deref())?;
                    }
                }
                if table_present(conn, "quarantine_entry")? {
                    let mut statement = conn.prepare(
                        "SELECT operation_id, quarantine_path FROM quarantine_entry
                 WHERE status NOT IN ('restored', 'permanently_deleted')",
                    )?;
                    for row in statement.query_map([], |row| {
                        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, String>(1)?))
                    })? {
                        let (operation_id, path) = row?;
                        held.add_root(holding_folder(operation_id, Path::new(&path)));
                    }
                }
                Ok(held)
            }

            fn add_backup(
                &mut self,
                projects: &[String],
                destination: &str,
                manifest_path: Option<&str>,
            ) -> Result<(), HeldCopiesError> {
                let key = held_key(Path::new(destination));
                if key.is_empty() {
                    return Ok(());
                }
                let mut spellings = vec![key.clone()];
                if let Some(resolved) = self.resolved_key(Path::new(destination)) {
                    if resolved != key {
                        spellings.push(resolved);
                    }
                }
                let holds_a_project = projects.iter().any(|project| {
                    spellings
                        .iter()
                        .any(|key| is_strictly_inside_key(project, key))
                });
                let in_a_project = projects.iter().any(|project| {
                    spellings
                        .iter()
                        .any(|key| project == key || is_strictly_inside_key(key, project))
                });
                if !holds_a_project && !in_a_project {
                    self.add_root(PathBuf::from(destination));
                    return Ok(());
                }
                let listed = manifest_path.and_then(|manifest| {
                    manifest_backup_paths(Path::new(destination), Path::new(manifest))
                        .ok()
                        .map(|copies| (manifest, copies))
                });
                match listed {
                    Some((manifest, copies)) => {
                        self.add_file(Path::new(manifest));
                        for copy in copies {
                            self.add_file(Path::new(&copy));
                        }
                        Ok(())
                    }
                    None if holds_a_project => {
                        for spelling in spellings {
                            self.unlisted.insert(spelling);
                        }
                        Ok(())
                    }
                    None => {
                        self.add_root(PathBuf::from(destination));
                        Ok(())
                    }
                }
            }

            fn add_root(&mut self, root: PathBuf) {
                let key = held_key(&root);
                if key.is_empty() {
                    return;
                }
                if let Some(resolved) = self.resolved_key(&root) {
                    self.keys.insert(resolved);
                }
                if self.keys.insert(key) {
                    self.roots.push(root);
                }
            }

            fn add_file(&mut self, file: &Path) {
                let key = held_key(file);
                if key.is_empty() {
                    return;
                }
                if let Some(resolved) = self.resolved_key(file) {
                    self.files.insert(resolved);
                }
                self.files.insert(key);
            }

            fn resolved_key(&mut self, path: &Path) -> Option<String> {
                let (folder, name) = match (path.parent(), path.file_name()) {
                    (Some(folder), Some(name))
                        if !folder.as_os_str().is_empty()
                            && !name.to_string_lossy().contains('~') =>
                    {
                        (folder, name)
                    }
                    _ => return resolved_path_key(path),
                };
                let folder_key = held_key(folder);
                let resolved = self
                    .resolved
                    .entry(folder_key)
                    .or_insert_with(|| resolved_path_key(folder))
                    .clone()?;
                Some(held_key(&Path::new(&resolved).join(name)))
            }

            pub fn for_target(mut self, target: &Path) -> Self {
                let written = held_key(target);
                if let Some(resolved) = resolved_path_key(target) {
                    if !written.is_empty() && resolved != written {
                        self.aliases.push((written, resolved));
                    }
                }
                self
            }

            fn spellings(&self, key: String) -> Vec<String> {
                let mut spellings = Vec::with_capacity(1 + self.aliases.len());
                for (written, resolved) in &self.aliases {
                    if key == *written {
                        spellings.push(resolved.clone());
                    } else if is_strictly_inside_key(&key, written) {
                        spellings.push(format!("{resolved}{}", &key[written.len()..]));
                    }
                }
                spellings.push(key);
                spellings
            }

            fn holds_key(&self, key: &str) -> bool {
                self.files.contains(key)
                    || self.keys.contains(key)
                    || key
                        .char_indices()
                        .filter(|(_, ch)| *ch == '\\')
                        .any(|(at, _)| at > 0 && self.keys.contains(&key[..at]))
                    || self.holds_unlisted(key)
            }

            /// Today's rule (CV-12), not HEAD's: see the module comment.
            fn holds_unlisted(&self, key: &str) -> bool {
                if self.unlisted.is_empty() {
                    return false;
                }
                self.unlisted.iter().any(|folder| {
                    (key == folder || is_strictly_inside_key(key, folder))
                        && !self.projects.iter().any(|project| {
                            is_strictly_inside_key(project, folder)
                                && (key == project || is_strictly_inside_key(key, project))
                        })
                })
            }

            pub fn is_empty(&self) -> bool {
                self.keys.is_empty() && self.files.is_empty() && self.unlisted.is_empty()
            }

            pub fn roots(&self) -> &[PathBuf] {
                &self.roots
            }

            pub fn holds(&self, path: &Path) -> bool {
                if self.is_empty() {
                    return false;
                }
                let key = held_key(path);
                !key.is_empty()
                    && self
                        .spellings(key)
                        .iter()
                        .any(|spelling| self.holds_key(spelling))
            }

            pub fn overlaps(&self, path: &Path) -> bool {
                if self.holds(path) {
                    return true;
                }
                let key = held_key(path);
                if key.is_empty() {
                    return false;
                }
                self.spellings(key).iter().any(|spelling| {
                    let prefix = format!("{spelling}\\");
                    let starts = |set: &BTreeSet<String>| {
                        set.range(prefix.clone()..)
                            .next()
                            .is_some_and(|first| first.starts_with(&prefix))
                    };
                    starts(&self.keys) || starts(&self.files) || starts(&self.unlisted)
                })
            }
        }
    }

    fn set_modified(path: &Path, time: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    fn modified(path: &Path) -> std::time::SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    /// A list of files naming `copies` as written (any path, nothing created).
    fn write_list(destination: &Path, copies: &[String]) {
        let files: Vec<_> = copies
            .iter()
            .enumerate()
            .map(|(at, copy)| {
                serde_json::json!({
                    "original_path": format!(r"C:\elsewhere\{at}.txt"),
                    "backup_path": copy,
                    "bytes": 1,
                    "blake3": "00",
                })
            })
            .collect();
        std::fs::create_dir_all(destination).unwrap();
        std::fs::write(
            destination.join(crate::backup::MANIFEST_NAME),
            serde_json::to_vec(&serde_json::json!({ "files": files })).unwrap(),
        )
        .unwrap();
    }

    /// The memo's read gives exactly the answers of a read with nothing
    /// remembered (the same structure) and of the pre-BV-9 per-copy read
    /// (`pre_bv9`): the same `holds` and `overlaps` on every probe, with and
    /// without `for_target` on each probe.
    fn assert_same_as_today(
        conn: &Connection,
        memo: &ListMemo,
        probes: &[PathBuf],
    ) -> HeldCopyRoots {
        let remembered = HeldCopyRoots::read_with(conn, memo).unwrap();
        let today = HeldCopyRoots::read_uncached(conn).unwrap();
        assert_eq!(remembered, today);
        let before = pre_bv9::PreBv9Held::read(conn).unwrap();
        assert_eq!(remembered.is_empty(), before.is_empty());
        assert_eq!(remembered.roots(), before.roots());
        for probe in probes {
            assert_eq!(
                remembered.holds(probe),
                before.holds(probe),
                "pre-BV-9 {probe:?}"
            );
            assert_eq!(
                remembered.overlaps(probe),
                before.overlaps(probe),
                "pre-BV-9 {probe:?}"
            );
            let (remembered_target, before_target) = (
                remembered.clone().for_target(probe),
                before.clone().for_target(probe),
            );
            assert_eq!(remembered_target.holds(probe), before_target.holds(probe));
            assert_eq!(
                remembered_target.overlaps(probe),
                before_target.overlaps(probe)
            );
        }
        for probe in probes {
            assert_eq!(remembered.holds(probe), today.holds(probe), "{probe:?}");
            assert_eq!(
                remembered.overlaps(probe),
                today.overlaps(probe),
                "{probe:?}"
            );
            let (remembered_target, today_target) = (
                remembered.clone().for_target(probe),
                today.clone().for_target(probe),
            );
            assert_eq!(remembered_target.holds(probe), today_target.holds(probe));
            assert_eq!(
                remembered_target.overlaps(probe),
                today_target.overlaps(probe)
            );
        }
        remembered
    }

    /// `C:\..\AI` holding a project, with a list of `copies` (as `write_backup`).
    fn listed_backup_around_a_project(
        root: &Path,
        copies: &[&str],
    ) -> (PathBuf, PathBuf, Connection) {
        let ai = root.join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(project.join("src")).unwrap();
        write_backup(&ai, copies);
        let conn = journal();
        add_project(&conn, &project);
        add_backup_at(&conn, 1, &ai);
        (ai, project, conn)
    }

    #[test]
    fn a_second_read_reuses_an_unchanged_list() {
        let temp = tempfile::tempdir().unwrap();
        let (ai, project, conn) =
            listed_backup_around_a_project(temp.path(), &["old/a.txt", "old/deep/b.txt", "c.txt"]);
        let probes = [
            ai.join("old").join("a.txt"),
            ai.join("old").join("deep").join("b.txt"),
            ai.join("c.txt"),
            ai.join("old").join("new.txt"),
            project.join("src").join("main.rs"),
        ];
        let memo = ListMemo::new();
        let first = assert_same_as_today(&conn, &memo, &probes);
        let second = assert_same_as_today(&conn, &memo, &probes);
        assert_eq!(memo.parses(), 1, "the unchanged list is parsed once");
        assert_eq!(first, second);
        assert!(second.holds(&ai.join("old").join("deep").join("b.txt")));
        assert!(!second.holds(&project.join("src").join("main.rs")));
    }

    #[test]
    fn a_changed_list_is_picked_up() {
        let temp = tempfile::tempdir().unwrap();
        let (ai, _project, conn) = listed_backup_around_a_project(temp.path(), &["old/a.txt"]);
        let manifest = ai.join(crate::backup::MANIFEST_NAME);
        let (a, b, c) = (
            ai.join("old").join("a.txt"),
            ai.join("old").join("b.txt"),
            ai.join("old").join("c.txt"),
        );
        let probes = [a.clone(), b.clone(), c.clone()];
        let memo = ListMemo::new();
        assert!(assert_same_as_today(&conn, &memo, &probes).holds(&a));
        let written = modified(&manifest);

        // Rewritten in place at the same size, its time put back.
        let before = std::fs::metadata(&manifest).unwrap().len();
        write_backup(&ai, &["old/b.txt"]);
        assert_eq!(std::fs::metadata(&manifest).unwrap().len(), before);
        set_modified(&manifest, written);
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&b));
        assert!(!held.holds(&a));

        // Deleted, and a new list of the same size made with the old time.
        std::fs::remove_file(&manifest).unwrap();
        write_backup(&ai, &["old/c.txt"]);
        set_modified(&manifest, written);
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&c));
        assert!(!held.holds(&b));
        assert_eq!(memo.parses(), 3);
    }

    /// BV-1 after the memo was filled: no stale "listed" answer remains.
    #[test]
    fn a_deleted_list_turns_into_the_folder_outside_projects() {
        let temp = tempfile::tempdir().unwrap();
        let (ai, project, conn) =
            listed_backup_around_a_project(temp.path(), &["old/a.txt", "old/deep/b.txt"]);
        let memo = ListMemo::new();
        let held = HeldCopyRoots::read_with(&conn, &memo).unwrap();
        assert!(!held.holds(&ai.join("stray.txt")));
        assert_eq!(memo.len(), 1);

        std::fs::remove_file(ai.join(crate::backup::MANIFEST_NAME)).unwrap();
        let probes = [
            project.join("src").join("main.rs"),
            project.clone(),
            ai.join("old").join("a.txt"),
            ai.join("stray.txt"),
            ai.clone(),
            temp.path().join("elsewhere").join("x.txt"),
        ];
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(!held.holds(&project.join("src").join("main.rs")));
        assert!(!held.holds(&project));
        assert!(!held.overlaps(&project));
        assert!(held.holds(&ai.join("old").join("a.txt")));
        assert!(held.holds(&ai.join("stray.txt")));
        assert!(held.holds(&ai));
        assert!(!held.holds(&temp.path().join("elsewhere").join("x.txt")));
        assert_eq!(memo.len(), 0, "a list no longer read is dropped");
    }

    /// Another disk under the same path: the backup folder is moved away and
    /// a twin takes its place whose list has other bytes, the same size and
    /// the same last-write time. Then the first disk comes back.
    #[test]
    fn a_swapped_disk_is_picked_up() {
        let temp = tempfile::tempdir().unwrap();
        let (ai, project, conn) = listed_backup_around_a_project(temp.path(), &["old/a.txt"]);
        let manifest = ai.join(crate::backup::MANIFEST_NAME);
        let (a, b) = (ai.join("old").join("a.txt"), ai.join("old").join("b.txt"));
        let probes = [a.clone(), b.clone(), project.join("src").join("main.rs")];
        let memo = ListMemo::new();
        assert!(assert_same_as_today(&conn, &memo, &probes).holds(&a));
        let written = modified(&manifest);
        let size = std::fs::metadata(&manifest).unwrap().len();

        let away = temp.path().join("first-disk");
        std::fs::rename(&ai, &away).unwrap();
        std::fs::create_dir_all(project.join("src")).unwrap();
        write_backup(&ai, &["old/b.txt"]);
        set_modified(&manifest, written);
        assert_eq!(std::fs::metadata(&manifest).unwrap().len(), size);
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&b), "the twin's copy is held");
        assert!(!held.holds(&a));

        std::fs::remove_dir_all(&ai).unwrap();
        std::fs::rename(&away, &ai).unwrap();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&a));
        assert!(!held.holds(&b));
    }

    /// A real directory junction at `link` pointing at `target`.
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW for test-only mklink
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
    }

    /// The owner's decision on BV-9 (critique finding 2, option b): each
    /// copy's folder is resolved again on every check, so a folder of a
    /// listed backup moved elsewhere and replaced by a junction is followed
    /// at once, although the list itself never changed. And when the
    /// junction goes, the other place is free again, as before BV-9.
    #[cfg(windows)]
    #[test]
    fn a_link_made_inside_a_listed_backup_is_followed_on_the_next_read() {
        let temp = tempfile::tempdir().unwrap();
        let (ai, project, conn) =
            listed_backup_around_a_project(temp.path(), &["old/a.txt", "old/deep/b.txt", "c.txt"]);
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let moved = elsewhere.join("x");
        let probes = [
            ai.join("old").join("a.txt"),
            ai.join("c.txt"),
            moved.join("a.txt"),
            moved.join("deep").join("b.txt"),
            moved.join("other.txt"),
            project.join("src").join("main.rs"),
        ];
        let memo = ListMemo::new();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(!held.holds(&moved.join("a.txt")));

        std::fs::rename(ai.join("old"), &moved).unwrap();
        junction(&ai.join("old"), &moved);
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(
            held.holds(&moved.join("a.txt")),
            "followed through the new junction"
        );
        assert!(held.holds(&moved.join("deep").join("b.txt")));
        assert!(!held.holds(&moved.join("other.txt")));
        assert!(held.holds(&ai.join("c.txt")));
        assert_eq!(memo.parses(), 1, "the list itself was not parsed again");

        std::fs::remove_dir(ai.join("old")).unwrap();
        std::fs::rename(&moved, ai.join("old")).unwrap();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(!held.holds(&moved.join("a.txt")));
        assert!(held.holds(&ai.join("old").join("a.txt")));
    }

    /// Two processes on one catalogue (the app and the Connector), each
    /// with its own memo: each sees the other's new backups, forgotten
    /// backups and replaced lists on its next read.
    #[test]
    fn the_connector_process_sees_this_process_changes_and_back() {
        let temp = tempfile::tempdir().unwrap();
        let catalogue = temp.path().join("catalogue.db");
        let app = Connection::open(&catalogue).unwrap();
        crate::ensure_journal_schema(&app).unwrap();
        let connector = Connection::open(&catalogue).unwrap();
        let ai = temp.path().join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(project.join("src")).unwrap();
        add_project(&app, &project);
        write_backup(&ai, &["old/a.txt"]);
        add_backup_at(&app, 1, &ai);
        let inside = project.join("_bk");
        write_backup(&inside, &["x.txt"]);
        let probes = [
            ai.join("old").join("a.txt"),
            inside.join("x.txt"),
            inside.join("y.txt"),
            project.join("src").join("main.rs"),
        ];
        let (app_memo, connector_memo) = (ListMemo::new(), ListMemo::new());

        let held = assert_same_as_today(&app, &app_memo, &probes);
        assert!(held.holds(&ai.join("old").join("a.txt")));
        assert!(!held.holds(&inside.join("x.txt")));
        // The Connector adds a backup and forgets the first one.
        add_backup_at(&connector, 2, &inside);
        connector
            .execute(
                "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(1, 'deleted', 't')",
                [],
            )
            .unwrap();
        let held = assert_same_as_today(&app, &app_memo, &probes);
        assert!(held.holds(&inside.join("x.txt")));
        assert!(!held.holds(&ai.join("old").join("a.txt")));
        // A replaced list.
        std::fs::remove_file(inside.join(crate::backup::MANIFEST_NAME)).unwrap();
        write_backup(&inside, &["y.txt"]);
        let held = assert_same_as_today(&app, &app_memo, &probes);
        assert!(held.holds(&inside.join("y.txt")));
        assert!(!held.holds(&inside.join("x.txt")));

        // The other way round.
        let held = assert_same_as_today(&connector, &connector_memo, &probes);
        assert!(held.holds(&inside.join("y.txt")));
        app.execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(2, 'deleted', 't')",
            [],
        )
        .unwrap();
        app.execute("DELETE FROM backup_deletion WHERE backup_id = 1", [])
            .unwrap();
        let held = assert_same_as_today(&connector, &connector_memo, &probes);
        assert!(!held.holds(&inside.join("y.txt")));
        assert!(held.holds(&ai.join("old").join("a.txt")));
        std::fs::remove_file(ai.join(crate::backup::MANIFEST_NAME)).unwrap();
        write_backup(&ai, &["old/z.txt"]);
        let held = assert_same_as_today(&connector, &connector_memo, &probes);
        assert!(!held.holds(&ai.join("old").join("a.txt")));
        assert!(held.holds(&ai.join("old").join("z.txt")));
    }

    /// The oracle test: over a scripted sequence of changes, the memo's
    /// answers equal a read with nothing remembered, on every probe. The
    /// lists include a large one (its own shared key set), copies outside
    /// their folder, a name resolved whole, an empty name and a duplicate
    /// spelling of a folder.
    #[test]
    fn a_memo_never_lets_through_what_today_refuses() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let ai = root.join("AI");
        let project = ai.join("proj");
        let second_project = root.join("Second");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::create_dir_all(&second_project).unwrap();
        let mut big: Vec<String> = (0..1_100)
            .map(|at| {
                ai.join("old")
                    .join(format!("d{}", at % 60))
                    .join(format!("f{at}.txt"))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        for folder in 0..60 {
            std::fs::create_dir_all(ai.join("old").join(format!("d{folder}"))).unwrap();
        }
        big.push(
            root.join("outside")
                .join("o.txt")
                .to_string_lossy()
                .into_owned(),
        );
        big.push(
            ai.join("old")
                .join("LONGNA~1.TXT")
                .to_string_lossy()
                .into_owned(),
        );
        big.push(
            ai.join("OLD")
                .join("D1")
                .join("upper.txt")
                .to_string_lossy()
                .into_owned(),
        );
        big.push(String::new());
        write_list(&ai, &big);
        let small = second_project.join("_bk");
        write_backup(&small, &["s.txt", "deep/t.txt"]);

        let conn = journal();
        add_project(&conn, &project);
        add_project(&conn, &second_project);
        add_backup_at(&conn, 1, &ai);
        add_backup_at(&conn, 2, &small);
        add_backup_at(&conn, 3, &root.join("Backups").join("whole"));
        add_held(
            &conn,
            1,
            7,
            &root
                .join("rec")
                .join("op-7")
                .join("a.log")
                .to_string_lossy(),
            "quarantined",
        );

        let probes: Vec<PathBuf> = vec![
            ai.join("old").join("d3").join("f3.txt"),
            ai.join("old").join("d3").join("f4.txt"),
            ai.join("old").join("d59").join("f1099.txt"),
            ai.join("old").join("d3"),
            ai.join("old"),
            ai.clone(),
            ai.join(crate::backup::MANIFEST_NAME),
            ai.join("stray.txt"),
            root.join("outside").join("o.txt"),
            root.join("outside"),
            ai.join("old").join("longna~1.txt"),
            ai.join("old").join("d1").join("upper.txt"),
            project.join("src").join("main.rs"),
            project.clone(),
            small.join("s.txt"),
            small.join("deep").join("t.txt"),
            small.join("other.txt"),
            second_project.clone(),
            root.join("Backups").join("whole").join("x.txt"),
            root.join("rec").join("op-7").join("b.log"),
            root.join("rec"),
            root.join("nothing.txt"),
        ];
        let memo = ListMemo::new();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&ai.join("old").join("d3").join("f3.txt")));
        assert!(!held.holds(&ai.join("old").join("d3").join("f4.txt")));
        assert_eq!(
            held.big_lists.len(),
            1,
            "the large list keeps its own key set"
        );
        let held_again = assert_same_as_today(&conn, &memo, &probes);
        assert!(Arc::ptr_eq(&held.big_lists[0], &held_again.big_lists[0]));
        assert_eq!(memo.parses(), 2);

        // The large list rewritten.
        big.truncate(500);
        write_list(&ai, &big);
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(!held.holds(&ai.join("old").join("d59").join("f1099.txt")));
        assert!(held.big_lists.is_empty(), "now small enough to merge");
        // The small list deleted.
        std::fs::remove_file(small.join(crate::backup::MANIFEST_NAME)).unwrap();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(
            held.holds(&small.join("other.txt")),
            "inside a project: the whole folder"
        );
        // A folder of copies renamed.
        std::fs::rename(ai.join("old").join("d3"), ai.join("old").join("d3-moved")).unwrap();
        assert_same_as_today(&conn, &memo, &probes);
        // A new backup row.
        let newer = project.join("_bk2");
        write_backup(&newer, &["n.txt"]);
        add_backup_at(&conn, 4, &newer);
        let mut probes = probes;
        probes.push(newer.join("n.txt"));
        assert!(assert_same_as_today(&conn, &memo, &probes).holds(&newer.join("n.txt")));
        // A project removed: the backup around it is now outside every one.
        conn.execute(
            "DELETE FROM scan_root WHERE path = ?1",
            params![project.to_string_lossy()],
        )
        .unwrap();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&ai.join("stray.txt")), "the whole folder again");
        // The recovery entry restored.
        conn.execute("UPDATE quarantine_entry SET status = 'restored'", [])
            .unwrap();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(!held.holds(&root.join("rec").join("op-7").join("b.log")));
    }

    #[test]
    fn an_unreadable_list_is_never_remembered() {
        let temp = tempfile::tempdir().unwrap();
        let (ai, project, conn) = listed_backup_around_a_project(temp.path(), &["old/a.txt"]);
        let manifest = ai.join(crate::backup::MANIFEST_NAME);
        let good = std::fs::read(&manifest).unwrap();
        std::fs::write(&manifest, b"{ not a list").unwrap();
        let probes = [
            ai.join("stray.txt"),
            ai.join("old").join("a.txt"),
            project.clone(),
        ];
        let memo = ListMemo::new();
        for _ in 0..2 {
            let held = assert_same_as_today(&conn, &memo, &probes);
            assert!(
                held.holds(&ai.join("stray.txt")),
                "unlisted around the project"
            );
            assert!(!held.holds(&project));
        }
        assert_eq!(memo.parses(), 2, "tried again on every read");
        assert_eq!(memo.len(), 0);

        std::fs::write(&manifest, good).unwrap();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(!held.holds(&ai.join("stray.txt")));
        assert!(held.holds(&ai.join("old").join("a.txt")));
        assert_eq!(memo.len(), 1);
    }

    /// Only the lists the last read used stay remembered (critique finding 8).
    #[test]
    fn the_memo_keeps_only_the_lists_still_in_use() {
        let temp = tempfile::tempdir().unwrap();
        let (_ai, project, conn) = listed_backup_around_a_project(temp.path(), &["old/a.txt"]);
        let inside = project.join("_bk");
        write_backup(&inside, &["x.txt"]);
        add_backup_at(&conn, 2, &inside);
        let memo = ListMemo::new();
        HeldCopyRoots::read_with(&conn, &memo).unwrap();
        assert_eq!(memo.len(), 2);
        conn.execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(2, 'deleted', 't')",
            [],
        )
        .unwrap();
        HeldCopyRoots::read_with(&conn, &memo).unwrap();
        assert_eq!(memo.len(), 1);
        // A journal that can't be read is still an error with a full memo,
        // never "nothing held".
        let broken = Connection::open_in_memory().unwrap();
        broken
            .execute_batch("CREATE TABLE backup(id INTEGER PRIMARY KEY, other TEXT);")
            .unwrap();
        assert!(HeldCopyRoots::read_with(&broken, &memo).is_err());
        assert_eq!(memo.len(), 1);
    }

    #[test]
    fn parallel_reads_share_the_memo() {
        let temp = tempfile::tempdir().unwrap();
        let ai = temp.path().join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let copies: Vec<String> = (0..2_000)
            .map(|at| {
                let folder = ai.join("old").join(format!("d{}", at % 40));
                std::fs::create_dir_all(&folder).unwrap();
                folder
                    .join(format!("f{at}.txt"))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        write_list(&ai, &copies);
        let catalogue = temp.path().join("catalogue.db");
        let conn = Connection::open(&catalogue).unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        add_project(&conn, &project);
        add_backup_at(&conn, 1, &ai);
        let today = HeldCopyRoots::read_uncached(&conn).unwrap();
        let memo = ListMemo::new();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let conn = Connection::open(&catalogue).unwrap();
                    for _ in 0..3 {
                        assert_eq!(HeldCopyRoots::read_with(&conn, &memo).unwrap(), today);
                    }
                });
            }
        });
        assert!(memo.parses() <= 8, "at most one parse per thread");
        assert_eq!(memo.len(), 1);
    }

    /// A listed copy written under its 8.3 short name is resolved whole, so it
    /// is held under its long name too: the pre-BV-9 read did that, and a
    /// grouped read that dropped the `~` rule would differ from it here.
    /// Volumes with 8.3 names turned off have no short name to try.
    #[cfg(windows)]
    #[test]
    fn a_short_named_copy_is_held_under_its_long_name_as_before_bv9() {
        let temp = tempfile::tempdir().unwrap();
        let ai = temp.path().join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(project.join("src")).unwrap();
        let long = ai.join("old").join("a-rather-long-copy-name.txt");
        std::fs::create_dir_all(long.parent().unwrap()).unwrap();
        std::fs::write(&long, b"copy").unwrap();
        let Some(short) = short_path(&long) else {
            return;
        };
        assert!(short.file_name().unwrap().to_string_lossy().contains('~'));
        write_list(
            &ai,
            &[
                short.to_string_lossy().into_owned(),
                ai.join("old")
                    .join("plain.txt")
                    .to_string_lossy()
                    .into_owned(),
            ],
        );
        let conn = journal();
        add_project(&conn, &project);
        add_backup_at(&conn, 1, &ai);
        let probes = [
            long.clone(),
            short.clone(),
            ai.join("old").join("plain.txt"),
            ai.join("old").join("other.txt"),
            ai.join("old"),
            project.join("src"),
        ];
        let memo = ListMemo::new();
        let held = assert_same_as_today(&conn, &memo, &probes);
        assert!(held.holds(&long));
        assert!(held.holds(&short));
        assert!(!held.holds(&ai.join("old").join("other.txt")));
        // The second read reuses the remembered list and still agrees.
        assert_same_as_today(&conn, &memo, &probes);
        assert_eq!(memo.parses(), 1);
    }

    /// The process's private commit (bytes), for the memory probe below.
    #[cfg(windows)]
    fn private_commit_bytes() -> usize {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn K32GetProcessMemoryInfo(
                process: *mut std::ffi::c_void,
                counters: *mut Counters,
                cb: u32,
            ) -> i32;
        }
        let mut counters = Counters {
            cb: std::mem::size_of::<Counters>() as u32,
            ..Counters::default()
        };
        // SAFETY: the pseudo handle needs no closing; `counters` is a
        // PROCESS_MEMORY_COUNTERS laid out as Windows defines it, with `cb` set.
        let ok =
            unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        assert_ne!(ok, 0, "GetProcessMemoryInfo failed");
        counters.pagefile_usage
    }

    /// Heap bytes a remembered list keeps, counted from its contents: each
    /// string's capacity and handle, the vectors' own capacity, and about 40
    /// bytes per B-tree entry (its 24-byte handle in a node about 60 % full).
    /// The heap's own per-allocation overhead is not counted, so this is a
    /// lower bound.
    fn remembered_list_bytes(listed: &ListedCopies) -> usize {
        let string = std::mem::size_of::<String>();
        let path = std::mem::size_of::<PathBuf>();
        let os = std::mem::size_of::<OsString>();
        let mut bytes = std::mem::size_of::<ListedCopies>();
        bytes += listed.text_keys.capacity() * string;
        bytes += listed.text_keys.iter().map(String::capacity).sum::<usize>();
        bytes += listed.folders.capacity() * std::mem::size_of::<CopyFolder>();
        for folder in &listed.folders {
            bytes += folder.key.capacity() + folder.path.capacity();
            bytes += folder.names.capacity() * os;
            bytes += folder.names.iter().map(OsString::capacity).sum::<usize>();
        }
        bytes += listed.whole.capacity() * path;
        bytes += listed.whole.iter().map(PathBuf::capacity).sum::<usize>();
        if let Some(built) = listed.built.lock().unwrap().as_ref() {
            bytes += built.resolution.capacity() * std::mem::size_of::<Option<String>>();
            bytes += built
                .resolution
                .iter()
                .flatten()
                .map(String::capacity)
                .sum::<usize>();
            bytes += built.keys.len() * 40;
            bytes += built.keys.iter().map(String::capacity).sum::<usize>();
        }
        bytes
    }

    /// BV-9 memory, run by hand: what the memo keeps for the life of the
    /// process for one listed backup of 50,000 copies in 5,000 folders (the
    /// `list_read_timing` list), counted from its contents and measured as
    /// the process's private commit before and after.
    #[cfg(windows)]
    #[test]
    #[ignore = "memory probe, run by hand"]
    fn listed_copies_memory_for_50k_copies() {
        let temp = tempfile::tempdir().unwrap();
        let ai = temp.path().join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let mut files = Vec::new();
        for folder in 0..5_000 {
            let dir = ai
                .join("old")
                .join(format!("d{}", folder / 100))
                .join(format!("f{folder}"));
            std::fs::create_dir_all(&dir).unwrap();
            for file in 0..10 {
                let path = dir.join(format!("file{file}.txt"));
                files.push(serde_json::json!({
                    "original_path": format!(r"C:\elsewhere\{folder}\{file}.txt"),
                    "backup_path": path.to_string_lossy(),
                    "bytes": 1,
                    "blake3": "00",
                }));
            }
        }
        let manifest = ai.join(crate::backup::MANIFEST_NAME);
        let list = serde_json::to_vec(&serde_json::json!({ "files": files })).unwrap();
        drop(files);
        std::fs::write(&manifest, &list).unwrap();
        let conn = journal();
        add_project(&conn, &project);
        add_backup_at(&conn, 1, &ai);
        // Warm the heap with one read whose memo is dropped, so the measured
        // growth is what a kept memo adds, not the allocator's first growth.
        drop(HeldCopyRoots::read_with(&conn, &ListMemo::new()).unwrap());
        let before = private_commit_bytes();
        let memo = ListMemo::new();
        let held = HeldCopyRoots::read_with(&conn, &memo).unwrap();
        drop(held);
        let after = private_commit_bytes();
        let listed = memo.get(blake3::hash(&list).as_bytes()).unwrap();
        let counted = remembered_list_bytes(&listed);
        let path_bytes: usize = listed.text_keys.iter().map(String::len).sum();
        eprintln!(
            "BV-9 memory: 50,000 copies ({} folders, {} text-key bytes): counted {:.1} MiB kept; private commit {:+.1} MiB after the read with the memo kept",
            listed.folders.len(),
            path_bytes,
            counted as f64 / 1_048_576.0,
            (after as f64 - before as f64) / 1_048_576.0
        );
        assert_eq!(listed.text_keys.len(), 50_000);
    }

    /// BV-9 timing, run by hand: a listed backup of 50,000 copies in 5,000
    /// folders around a project. Prints the list read alone, then a first
    /// and repeated full reads.
    #[test]
    #[ignore = "timing probe, run by hand"]
    fn list_read_timing() {
        let temp = tempfile::tempdir().unwrap();
        let ai = temp.path().join("AI");
        let project = ai.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let mut files = Vec::new();
        for folder in 0..5_000 {
            let dir = ai
                .join("old")
                .join(format!("d{}", folder / 100))
                .join(format!("f{folder}"));
            std::fs::create_dir_all(&dir).unwrap();
            for file in 0..10 {
                let path = dir.join(format!("file{file}.txt"));
                files.push(serde_json::json!({
                    "original_path": format!(r"C:\elsewhere\{folder}\{file}.txt"),
                    "backup_path": path.to_string_lossy(),
                    "bytes": 1,
                    "blake3": "00",
                }));
            }
        }
        let manifest = ai.join(crate::backup::MANIFEST_NAME);
        std::fs::write(
            &manifest,
            serde_json::to_vec(&serde_json::json!({ "files": files })).unwrap(),
        )
        .unwrap();
        let conn = journal();
        add_project(&conn, &project);
        add_backup_at(&conn, 1, &ai);
        let probe = ai.join("old").join("d3").join("f300").join("file4.txt");

        let started = std::time::Instant::now();
        let bytes = crate::backup_delete::read_manifest_bytes(&ai, &manifest).unwrap();
        let read = started.elapsed();
        let copies = crate::backup_delete::manifest_backup_paths_from_bytes(&bytes).unwrap();
        eprintln!(
            "BV-9 timing: list read alone {read:?}, read+parse {:?} ({} copies, {} bytes)",
            started.elapsed(),
            copies.len(),
            bytes.len()
        );
        let started = std::time::Instant::now();
        let mut folders: Vec<&Path> = copies
            .iter()
            .map(|copy| Path::new(copy).parent().unwrap())
            .collect();
        folders.dedup();
        for folder in &folders {
            assert!(resolved_path_key(folder).is_some());
        }
        eprintln!(
            "BV-9 timing: {} copy folders resolved alone {:?}",
            folders.len(),
            started.elapsed()
        );
        let memo = ListMemo::new();
        for round in 0..6 {
            let started = std::time::Instant::now();
            let held = HeldCopyRoots::read_with(&conn, &memo).unwrap();
            let elapsed = started.elapsed();
            assert!(held.holds(&probe));
            eprintln!("BV-9 timing: full read #{round} {elapsed:?}");
        }
        let started = std::time::Instant::now();
        let oracle = HeldCopyRoots::read_uncached(&conn).unwrap();
        eprintln!(
            "BV-9 timing: read with nothing remembered {:?}",
            started.elapsed()
        );
        assert_eq!(oracle, HeldCopyRoots::read_with(&conn, &memo).unwrap());
    }

    /// BV-9 timing, run by hand: 300 small listed backups (previous versions
    /// kept next to a catalogue that sits inside a project), the case the
    /// memo helps least: each list is still opened and read on every check.
    #[test]
    #[ignore = "timing probe, run by hand"]
    fn many_small_lists_timing() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let conn = journal();
        add_project(&conn, &project);
        for id in 0..300 {
            let backup = project.join("versions").join(format!("v{id}"));
            write_backup(&backup, &["note.md"]);
            add_backup_at(&conn, id + 1, &backup);
        }
        let memo = ListMemo::new();
        for round in 0..4 {
            let started = std::time::Instant::now();
            HeldCopyRoots::read_with(&conn, &memo).unwrap();
            eprintln!(
                "BV-9 timing: 300 small lists, read #{round} {:?}",
                started.elapsed()
            );
        }
        let started = std::time::Instant::now();
        HeldCopyRoots::read_uncached(&conn).unwrap();
        eprintln!(
            "BV-9 timing: 300 small lists, nothing remembered {:?}",
            started.elapsed()
        );
    }
}
