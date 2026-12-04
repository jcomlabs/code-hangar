//! Backup engine — **non-destructive**.
//!
//! It only ever creates verified copies; it never moves or deletes a source.
//! Every copy is re-hashed with blake3 after writing and compared to the
//! source; if any copy fails verification the whole backup errors and is not
//! recorded as usable. A backup with `verified = 0` must never be accepted as
//! pre-deletion safety (enforced by callers / the state machine).

use std::collections::HashMap;
#[cfg(test)]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::bound_fs::{self, BoundFile, FileStamp};
use crate::progress::{MutationPhase, MutationStep, MutationWatcher, SilentWatcher};

pub(crate) const MANIFEST_NAME: &str = "codehangar-backup-manifest.json";

/// Above this size, refuse a same-volume backup unless explicitly overridden: a
/// same-volume copy does not protect against volume loss and consumes space on
/// the very volume the user is usually trying to free.
const LARGE_BACKUP_BYTES: u64 = 256 * 1024 * 1024;
const BACKUP_FIXED_SPACE_MARGIN: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupLevel {
    Minimal,
    Standard,
    Full,
}

impl BackupLevel {
    fn as_str(self) -> &'static str {
        match self {
            BackupLevel::Minimal => "minimal",
            BackupLevel::Standard => "standard",
            BackupLevel::Full => "full",
        }
    }
}

// Every Display below reaches the person, so each one says what went wrong in
// plain words. Most come from making a backup (the app puts "Couldn't back up: "
// in front), but loading and checking a finished backup (load_verified_backup,
// verify_payload, bind_payloads) also runs before a move, a permanent delete
// and an edit compare or restore. Those variants must stay true there too: no
// "copied", no "then move". A failed backup never touches the originals.
#[derive(Debug, Error)]
pub enum BackupError {
    // Only raised while a backup is being made: bind_payload maps its own I/O
    // failures to PayloadUnusable.
    #[error("A file couldn't be read or copied ({0}).")]
    Io(#[from] io::Error),
    #[error("Code Hangar couldn't record the backup ({0}). Your originals stay where they are.")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Code Hangar couldn't write the backup's list of files ({0}). Your originals stay where they are.")]
    Manifest(#[from] serde_json::Error),
    #[error(
        "Not enough free space for this backup: it needs about {} and that drive has {} free. Nothing was copied. Choose a folder on a drive with more space.",
        human_bytes(.needed),
        human_bytes(.available)
    )]
    InsufficientSpace { needed: u64, available: u64 },
    #[error("This backup is large and would be on the same drive as the originals, so one drive failure could lose both. Nothing was copied. Choose a folder on another drive, or allow a backup on the same drive in Backup options.")]
    SameVolumeRefused,
    #[error("The copy of {path} didn't match the original when checked. Your originals stay where they are.")]
    ChecksumMismatch { path: String },
    #[error("Code Hangar can't find backup #{0}. Back up again.")]
    BackupNotFound(i64),
    #[error("Backup #{0} wasn't fully checked, so it can't be used. Back up again.")]
    BackupNotVerified(i64),
    #[error("The backup's list of files is missing or can't be read ({0}). Back up again.")]
    ManifestUnreadable(String),
    // The list was read; it simply has no entry for this file.
    #[error("The backup doesn't include {0}.")]
    NotCovered(String),
    // The saved copy itself can't be trusted any more. No next step here: the
    // callers (move, permanent delete, edit compare/restore) each add their own.
    #[error("The backup copy of {path} can't be used: {reason}.")]
    PayloadUnusable { path: String, reason: String },
    #[error("Code Hangar won't back up a file whose path isn't safe: {0}")]
    UnsafeRelative(String),
    #[error("The backup folder already has a file at {0}, and Code Hangar never overwrites. Choose an empty folder.")]
    DestinationExists(String),
    #[error("Code Hangar can't use that backup folder: {0}. Choose another folder.")]
    DestinationRefused(String),
    #[error("Code Hangar won't back up through a link or junction: {0}")]
    SourceIsReparse(String),
    #[error("The backup stopped before it finished, so there is no backup. Partial copies may be left in the backup folder.")]
    Cancelled,
    /// Stopped while every file was being checked, before anything was
    /// created in the backup folder.
    #[error("You stopped the backup before anything was copied. Nothing was copied, and your originals stay where they are.")]
    StoppedBeforeCopying,
    #[error("Code Hangar won't back up a file synced by a cloud service such as OneDrive: {0}")]
    SourceIsCloudFile(String),
    // One file could not be read. Names the file and says why in plain words,
    // so a single bad file never reads as an anonymous Windows error.
    #[error("Code Hangar couldn't read {path} to back it up: {reason}. There is no backup, and your originals stay where they are.")]
    SourceUnreadable { path: String, reason: String },
}

/// A file a backup left out because it couldn't be read, with the reason in
/// plain words. Only [`create_backup_keeping_unreadable_watched`] leaves files
/// out; such a file has no copy in the backup, so nothing that needs a backup
/// may act on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSkipped {
    pub source: PathBuf,
    pub relative: String,
    pub reason: String,
}

/// Plain words for why one source file couldn't be read for a backup.
pub fn unreadable_source_reason(error: &io::Error) -> String {
    let text = error.to_string();
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        "it's open in another program".to_string()
    } else if text.contains("stream inventory") {
        "it has hidden extra data (an alternate data stream) that a backup can't hold".to_string()
    } else if text.contains("offline, recall-on-access") {
        "it may be a link or a file synced by a cloud service".to_string()
    } else if text.contains("file identity changed") {
        "it was replaced or changed since the cleanup check".to_string()
    } else if text.contains("file content changed") {
        "its contents changed since the cleanup check".to_string()
    } else if error.kind() == io::ErrorKind::NotFound {
        "it's no longer in its folder".to_string()
    } else if error.raw_os_error() == Some(5) {
        "Windows denied access to it".to_string()
    } else {
        format!("Windows reported a problem reading it ({error})")
    }
}

/// Sizes the way Windows Explorer writes them (1 KB = 1,024 bytes).
fn human_bytes(bytes: &u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = *bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else if *bytes == 1 {
        "1 byte".to_string()
    } else {
        format!("{bytes} bytes")
    }
}

/// A file to include in the backup: absolute `source` plus the path it should
/// occupy under the backup root (preserving the original layout).
#[derive(Debug, Clone)]
pub struct BackupItem {
    pub source: PathBuf,
    pub relative: String,
    /// Identity captured by the reviewed inventory. The backup executor must
    /// bind this exact object before reading any bytes.
    pub expected_source_stamp: FileStamp,
    /// blake3 reviewed through the same safe bound-source primitive. Backup is
    /// non-destructive, but it must still refuse content drift before creating
    /// any payload because this manifest later gates destructive movement.
    pub expected_source_hash: String,
}

pub struct BackupRequest<'a> {
    pub level: BackupLevel,
    pub source_root: &'a Path,
    pub destination_root: &'a Path,
    pub items: Vec<BackupItem>,
    /// The Operation Plan JSON that triggered this backup (recorded verbatim).
    pub plan_json: String,
    /// Allow a same-volume destination even for a large backup.
    pub allow_same_volume: bool,
    /// Accept a source whose only named stream is its download mark
    /// (`Zone.Identifier`, at most 64 KiB). The copy keeps the file's contents
    /// and that mark, byte for byte (live walk of 2026-10-20: a backup copy of
    /// a downloaded file had lost its mark, so Windows no longer treated the
    /// copy as downloaded); every other named stream is still refused. The
    /// in-app text save's previous version sets it, and so do the backups made
    /// before a move and before "Back up, then delete". The payload checks
    /// that later bind a backup copy accept that one mark too.
    pub allow_download_mark: bool,
}

#[derive(Debug, Clone)]
pub struct BackupResult {
    pub backup_id: i64,
    pub manifest_path: PathBuf,
    pub total_bytes: u64,
    pub verified: bool,
}

#[derive(Debug, Serialize)]
struct ManifestEntry {
    original_path: String,
    backup_path: String,
    bytes: u64,
    blake3: String,
    source_stamp: FileStamp,
    backup_stamp: FileStamp,
}

#[derive(Debug, Serialize)]
struct BackupManifest {
    schema: &'static str,
    level: BackupLevel,
    created_at: String,
    source_root: String,
    total_bytes: u64,
    verified: bool,
    files: Vec<ManifestEntry>,
    plan_json: String,
}

/// Create a verified backup. Copies every item, verifies each copy with blake3,
/// writes `codehangar-backup-manifest.json`, and records a `backup` journal row.
/// Returns an error (writing nothing usable) if space is insufficient, a large
/// same-volume backup is refused, or any copy fails verification.
pub fn create_backup(
    conn: &Connection,
    request: BackupRequest<'_>,
) -> Result<BackupResult, BackupError> {
    create_backup_watched(conn, request, &SilentWatcher)
}

/// `create_backup` with a place to report progress to and a way to stop.
///
/// Every source is checked first (identity and BLAKE3, before anything is
/// created): each is reported with 0 items done, and a stop there returns
/// `BackupError::StoppedBeforeCopying` with nothing created or recorded.
/// While copying, stopping is checked once per item, before that item's first byte is written,
/// and returns `BackupError::Cancelled`. The on-disk consequence is identical to
/// every other error this function can return: the already-copied files sit in
/// the destination, no manifest names them, and no `backup` row exists - so
/// nothing downstream can mistake the leftovers for a verified backup. The
/// caller is expected to tell the user the folder holds partial copies.
pub fn create_backup_watched(
    conn: &Connection,
    request: BackupRequest<'_>,
    watcher: &dyn MutationWatcher,
) -> Result<BackupResult, BackupError> {
    create_backup_inner(conn, request, watcher, false).map(|(result, _)| result)
}

/// `create_backup_watched` for a backup whose files may be covered one by one
/// ("Back up, then delete"): a source file that can't be read (open in another
/// program, changed since the check, hidden extra data...) is left out and
/// returned with its reason instead of failing the whole backup. Everything
/// else still fails the whole backup. When every file is left out there is no
/// backup and the first file's reason is the error.
pub fn create_backup_keeping_unreadable_watched(
    conn: &Connection,
    request: BackupRequest<'_>,
    watcher: &dyn MutationWatcher,
) -> Result<(BackupResult, Vec<BackupSkipped>), BackupError> {
    create_backup_inner(conn, request, watcher, true)
}

fn source_unreadable(item: &BackupItem, error: &io::Error) -> BackupError {
    BackupError::SourceUnreadable {
        path: item.source.to_string_lossy().to_string(),
        reason: unreadable_source_reason(error),
    }
}

/// A copy that failed after its source was bound: the destination file already
/// exists, or reading or writing failed. Either way the file is named.
fn copy_failed(item: &BackupItem, dest: &Path, error: io::Error) -> BackupError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        BackupError::DestinationExists(dest.to_string_lossy().to_string())
    } else {
        BackupError::Io(io::Error::new(
            error.kind(),
            format!(
                "copying {} to {}: {error}",
                item.source.display(),
                dest.display()
            ),
        ))
    }
}

/// Writing the backup's list of files failed after every copy was made. An
/// occupant at that name is named as one; any other failure names the list
/// and the operation, never an anonymous Windows error.
fn manifest_write_failed(manifest_path: &Path, error: io::Error) -> BackupError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        BackupError::DestinationExists(manifest_path.to_string_lossy().to_string())
    } else {
        BackupError::Io(io::Error::new(
            error.kind(),
            format!(
                "writing the backup's list of files {}: {error}",
                manifest_path.display()
            ),
        ))
    }
}

/// Bind one reviewed source and prove it is still the reviewed file.
fn bind_reviewed_source(
    item: &BackupItem,
    allow_download_mark: bool,
) -> io::Result<(BoundFile, String)> {
    let mut source = open_backup_source(&item.source, allow_download_mark)?;
    source.verify_stamp(&item.expected_source_stamp)?;
    let hash = source.verify_hash(&item.expected_source_hash)?;
    Ok((source, hash))
}

fn create_backup_inner(
    conn: &Connection,
    mut request: BackupRequest<'_>,
    watcher: &dyn MutationWatcher,
    keep_unreadable: bool,
) -> Result<(BackupResult, Vec<BackupSkipped>), BackupError> {
    bound_fs::validate_local_mutation_path(request.source_root)?;
    bound_fs::validate_local_mutation_path(request.destination_root)?;
    bound_fs::validate_local_mutation_path(&request.destination_root.join(MANIFEST_NAME))?;
    // Refuse a destination that is itself protected/sensitive. Existing payload
    // or manifest files are handled atomically by CREATE_NEW; a path-based
    // exists/free-space probe here would reintroduce a check/use race and could
    // traverse an unbound junction.
    let dest_text = request.destination_root.to_string_lossy().to_string();
    if hangar_protect::is_strong_protected_path(&dest_text)
        || hangar_protect::is_sensitive_path(&dest_text)
        || hangar_protect::protected_level_for_path(&dest_text).is_some()
    {
        return Err(BackupError::DestinationRefused(format!(
            "{dest_text} is a protected or private location"
        )));
    }
    // Refuse before creating the destination. Creating a backup folder inside
    // the reviewed tree is itself an unwanted mutation of the source.
    if is_inside(request.destination_root, request.source_root) {
        return Err(BackupError::DestinationRefused(
            "it's inside the folder you're backing up".to_string(),
        ));
    }
    let containment_guard = bound_fs::bind_destination_outside_directory(
        request.destination_root,
        request.source_root,
    )?;
    // One folder holds one backup: its list of files has a fixed name, so a
    // second backup into a folder that already holds one could never write
    // its list (CREATE_NEW refuses it) and would fail only after copying
    // everything. Refuse now, before any file is read or created, and say
    // why. This no-follow look is advisory only: CREATE_NEW on the list
    // stays the authority if one appears meanwhile.
    let manifest_path = request.destination_root.join(MANIFEST_NAME);
    if let bound_fs::DirectLocalPathPresence::Present { .. } =
        bound_fs::direct_local_path_presence(&manifest_path)
    {
        return Err(BackupError::DestinationRefused(format!(
            "{dest_text} already holds a backup made earlier (its list of files, {}, is there), and one folder holds one backup. Nothing was copied",
            manifest_path.display()
        )));
    }

    // Validate and bind every reviewed source before any destination-side
    // creation. Hash as well as identity/size/mtime is checked now, and then
    // checked again on the exact handle used for each copy. This reads every
    // file, so it reports each one (nothing is backed up yet: 0 done) and
    // Stop is read before each: nothing has been created then.
    let mut skipped = Vec::new();
    let mut readable = Vec::with_capacity(request.items.len());
    let checking_total = request.items.len() as u64;
    let checking_bytes: u64 = request
        .items
        .iter()
        .map(|item| item.expected_source_stamp.bytes)
        .sum();
    for item in std::mem::take(&mut request.items) {
        if watcher.cancelled() {
            return Err(BackupError::StoppedBeforeCopying);
        }
        watcher.step(&MutationStep {
            phase: MutationPhase::Backup,
            done_items: 0,
            total_items: checking_total,
            done_bytes: 0,
            total_bytes: checking_bytes,
            current: item.relative.clone(),
        });
        bound_fs::validate_local_mutation_path(&item.source)?;
        match bind_reviewed_source(&item, request.allow_download_mark) {
            Ok(_) => readable.push(item),
            Err(error) if keep_unreadable => skipped.push(BackupSkipped {
                reason: unreadable_source_reason(&error),
                source: item.source,
                relative: item.relative,
            }),
            Err(error) => return Err(source_unreadable(&item, &error)),
        }
    }
    request.items = readable;
    // A stop asked for while the last file was checked still counts.
    if watcher.cancelled() {
        return Err(BackupError::StoppedBeforeCopying);
    }
    if keep_unreadable && request.items.is_empty() && !skipped.is_empty() {
        let first = &skipped[0];
        return Err(BackupError::SourceUnreadable {
            path: first.source.to_string_lossy().to_string(),
            reason: first.reason.clone(),
        });
    }
    let total_bytes: u64 = request
        .items
        .iter()
        .map(|item| item.expected_source_stamp.bytes)
        .sum();

    if !request.allow_same_volume
        && total_bytes >= LARGE_BACKUP_BYTES
        && containment_guard.same_volume()
    {
        return Err(BackupError::SameVolumeRefused);
    }

    // The nearest existing destination ancestor remains handle-bound while the
    // volume query runs, so a junction/mount swap cannot redirect this check.
    if total_bytes > 0 {
        let needed = total_bytes
            .saturating_add(total_bytes / 20)
            .saturating_add(BACKUP_FIXED_SPACE_MARGIN);
        let available = containment_guard.available_space_bytes().ok_or_else(|| {
            BackupError::DestinationRefused(
                "Code Hangar can't check the free space on that drive".to_string(),
            )
        })?;
        if available < needed {
            return Err(BackupError::InsufficientSpace { needed, available });
        }
    }

    let mut entries = Vec::with_capacity(request.items.len());
    let mut copied_bytes = 0u64;
    let item_total = request.items.len() as u64;
    let planned_bytes: u64 = request
        .items
        .iter()
        .map(|item| item.expected_source_stamp.bytes)
        .sum();
    for (item_index, item) in request.items.iter().enumerate() {
        // Ask before touching this item, never during it. A stop here leaves the
        // same state as stopping after the previous item.
        if watcher.cancelled() {
            return Err(BackupError::Cancelled);
        }
        watcher.step(&MutationStep {
            phase: MutationPhase::Backup,
            done_items: item_index as u64,
            total_items: item_total,
            done_bytes: copied_bytes,
            total_bytes: planned_bytes,
            current: item.relative.clone(),
        });
        // No-follow: never back up through a reparse point (symlink/junction) — it
        // could resolve outside the source and is not the file the plan inspected. A cloud
        // placeholder (is_reparse=0, reparse_kind='cloud_placeholder') is refused here too:
        // copying it would force a network hydration or capture only a stub.
        // Engine-level path safety (defense-in-depth, not just the API caller): only
        // plain components, so the destination can never escape destination_root.
        let dest = safe_dest(request.destination_root, &item.relative)?;
        // One source handle binds no-follow classification, file identity and
        // content. The destination uses CREATE_NEW and is copied, flushed and
        // verified through its still-open handle, so a raced occupant is never
        // overwritten and a replaced source is never silently accepted.
        let (mut source, source_hash) =
            match bind_reviewed_source(item, request.allow_download_mark) {
                Ok(bound) => bound,
                // Nothing was created for this file yet, so leaving it out
                // leaves no partial copy behind.
                Err(error) if keep_unreadable => {
                    skipped.push(BackupSkipped {
                        source: item.source.clone(),
                        relative: item.relative.clone(),
                        reason: unreadable_source_reason(&error),
                    });
                    continue;
                }
                Err(error) => return Err(source_unreadable(item, &error)),
            };
        let source_stamp = source.stamp().clone();
        // A downloaded file's copy keeps its download mark: the backup is
        // still treated as downloaded by Windows, wherever it goes from there.
        let created = bound_fs::copy_to_new_keeping_download_mark(&mut source, &dest, &source_hash)
            .map_err(|error| copy_failed(item, &dest, error))?;
        let dest_hash = created.hash().to_string();
        let backup_stamp = created.stamp().clone();
        let bytes = backup_stamp.bytes;
        copied_bytes += bytes;
        entries.push(ManifestEntry {
            original_path: item.source.to_string_lossy().to_string(),
            backup_path: dest.to_string_lossy().to_string(),
            bytes,
            blake3: dest_hash,
            source_stamp,
            backup_stamp,
        });
    }
    if entries.is_empty() {
        if let Some(first) = skipped.first() {
            return Err(BackupError::SourceUnreadable {
                path: first.source.to_string_lossy().to_string(),
                reason: first.reason.clone(),
            });
        }
    }

    watcher.step(&MutationStep {
        phase: MutationPhase::Backup,
        done_items: item_total,
        total_items: item_total,
        done_bytes: copied_bytes,
        total_bytes: planned_bytes,
        current: "Writing the backup manifest".to_string(),
    });

    // Reaching here means every copy verified.
    let verified = true;
    let created_at = chrono::Utc::now().to_rfc3339();
    let manifest = BackupManifest {
        schema: "backup_manifest/1",
        level: request.level,
        created_at: created_at.clone(),
        source_root: request.source_root.to_string_lossy().to_string(),
        total_bytes: copied_bytes,
        verified,
        files: entries,
        plan_json: request.plan_json,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    bound_fs::write_new(&manifest_path, &manifest_bytes)
        .map_err(|error| manifest_write_failed(&manifest_path, error))?;

    conn.execute(
        "INSERT INTO backup(level, destination, manifest_path, total_bytes, verified, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            request.level.as_str(),
            request.destination_root.to_string_lossy(),
            manifest_path.to_string_lossy(),
            copied_bytes as i64,
            verified as i64,
            created_at
        ],
    )?;
    let backup_id = conn.last_insert_rowid();

    Ok((
        BackupResult {
            backup_id,
            manifest_path,
            total_bytes: copied_bytes,
            verified,
        },
        skipped,
    ))
}

#[cfg(test)]
fn validate_backup_identity_fields(
    relative: &str,
    is_reparse: bool,
    reparse_kind: Option<&str>,
) -> Result<(), BackupError> {
    if crate::is_cloud_reparse_kind(reparse_kind) {
        Err(BackupError::SourceIsCloudFile(relative.to_string()))
    } else if is_reparse {
        Err(BackupError::SourceIsReparse(relative.to_string()))
    } else {
        Ok(())
    }
}

/// Read-only view of a backup manifest entry (for coverage verification).
#[derive(Debug, Deserialize)]
struct ManifestReadEntry {
    original_path: String,
    backup_path: String,
    blake3: String,
    #[serde(default)]
    source_stamp: Option<FileStamp>,
    #[serde(default)]
    backup_stamp: Option<FileStamp>,
}

#[derive(Debug, Deserialize)]
struct ManifestRead {
    verified: bool,
    files: Vec<ManifestReadEntry>,
}

/// The recorded location and hash of one backed-up file.
#[derive(Debug, Clone)]
pub struct BackupCopy {
    /// Absolute path of the backup payload on disk.
    pub backup_path: String,
    /// blake3 the backup recorded for the copy.
    pub blake3: String,
    source_stamp: Option<FileStamp>,
    pub(crate) backup_stamp: Option<FileStamp>,
}

/// A backup confirmed verified, with the per-source-file copies it recorded.
/// Used to enforce the Gate-3 invariant: no move / permanent delete without a
/// verified backup that covers the item.
#[derive(Debug, Clone)]
pub struct VerifiedBackup {
    pub backup_id: i64,
    pub manifest_path: String,
    manifest_stamp: FileStamp,
    manifest_hash: String,
    /// Normalised original source path -> recorded backup copy (path + blake3).
    pub copies: HashMap<String, BackupCopy>,
}

/// Opaque collection of verified, still-open backup payload handles. Keeping
/// this guard alive prevents a payload from being replaced between the move
/// gate and the last corresponding source rename.
#[derive(Debug)]
pub struct VerifiedBackupPayloadGuard {
    _payloads: Vec<BoundFile>,
}

impl VerifiedBackup {
    /// Rebind the exact manifest that supplied this backup's copy list. Backup deletion keeps
    /// this read handle open for every other backup whose payload it counts; on Windows it
    /// prevents that manifest from being removed or replaced during the delete.
    pub(crate) fn bind_manifest(&self) -> Result<BoundFile, BackupError> {
        let unreadable = |error: io::Error| {
            BackupError::ManifestUnreadable(format!("{}: {error}", self.manifest_path))
        };
        let mut manifest =
            BoundFile::open_read(Path::new(&self.manifest_path)).map_err(unreadable)?;
        manifest
            .verify_stamp(&self.manifest_stamp)
            .map_err(unreadable)?;
        manifest
            .verify_hash(&self.manifest_hash)
            .map_err(unreadable)?;
        Ok(manifest)
    }

    /// True if this backup contains a verified copy of `source_path`.
    pub fn covers(&self, source_path: &str) -> bool {
        self.copies.contains_key(&normalize_source_key(source_path))
    }

    /// The recorded blake3 of the backed-up copy of `source_path`, if covered.
    pub fn hash_for(&self, source_path: &str) -> Option<&str> {
        self.copies
            .get(&normalize_source_key(source_path))
            .map(|copy| copy.blake3.as_str())
    }

    /// The verified backup payload metadata for one original source path.
    pub fn copy_for(&self, source_path: &str) -> Option<&BackupCopy> {
        self.copies.get(&normalize_source_key(source_path))
    }

    /// Resolve a live source by exact spelling first, then by one unique native
    /// source stamp. The fallback preserves legitimate aliases on an ordinary
    /// case-insensitive volume without ever folding case: case-distinct NTFS
    /// siblings have different file identities, and multiple hard-link names
    /// with the same identity are deliberately ambiguous.
    pub fn copy_for_live_source(
        &self,
        source_path: &str,
        expected_source_stamp: &FileStamp,
    ) -> Option<&BackupCopy> {
        if let Some(exact) = self.copy_for(source_path) {
            if exact.source_stamp.as_ref() == Some(expected_source_stamp) {
                return Some(exact);
            }
        }
        let mut matching = self
            .copies
            .values()
            .filter(|copy| copy.source_stamp.as_ref() == Some(expected_source_stamp));
        let unique = matching.next()?;
        matching.next().is_none().then_some(unique)
    }

    /// Prove the backup can actually restore `source_path`: the recorded payload
    /// file must still exist on disk AND still hash to the recorded blake3. This is
    /// the guarantee a path-string (or even a manifest-hash) match cannot give — a
    /// manifest can outlive its payload (volume gone, file truncated, antivirus
    /// quarantine). Call this before an irreversible delete of the last live copy.
    pub fn verify_payload(&self, source_path: &str) -> Result<(), BackupError> {
        let _payload = self.bind_payload(source_path)?;
        Ok(())
    }

    /// Prove and hold the payload selected for a live source. Selection uses
    /// the same exact-spelling-plus-stamp rule as the coverage gate, so an
    /// ordinary case alias cannot pass coverage and then fail (or bind a
    /// different case-sensitive sibling) when the payload handle is retained.
    pub(crate) fn bind_payload_for_live_source(
        &self,
        source_path: &str,
        expected_source_stamp: &FileStamp,
    ) -> Result<BoundFile, BackupError> {
        let copy = self
            .copy_for_live_source(source_path, expected_source_stamp)
            .ok_or_else(|| BackupError::NotCovered(source_path.to_string()))?;
        self.bind_selected_payload(source_path, copy)
    }

    /// Hold every payload needed by a live-source move. All copies are bound
    /// before the first source is moved.
    pub fn bind_live_payloads(
        &self,
        sources: &[(String, FileStamp)],
    ) -> Result<VerifiedBackupPayloadGuard, BackupError> {
        let mut payloads = Vec::with_capacity(sources.len());
        for (source_path, source_stamp) in sources {
            payloads.push(self.bind_payload_for_live_source(source_path, source_stamp)?);
        }
        Ok(VerifiedBackupPayloadGuard {
            _payloads: payloads,
        })
    }

    pub fn bind_payloads(
        &self,
        source_paths: &[String],
    ) -> Result<VerifiedBackupPayloadGuard, BackupError> {
        let mut payloads = Vec::with_capacity(source_paths.len());
        for source_path in source_paths {
            payloads.push(self.bind_payload(source_path)?);
        }
        Ok(VerifiedBackupPayloadGuard {
            _payloads: payloads,
        })
    }

    /// Prove and hold the exact backup payload while an irreversible action is
    /// in flight. Legacy manifests without handle identity cannot authorize it.
    pub(crate) fn bind_payload(&self, source_path: &str) -> Result<BoundFile, BackupError> {
        let copy = self
            .copies
            .get(&normalize_source_key(source_path))
            .ok_or_else(|| BackupError::NotCovered(source_path.to_string()))?;
        self.bind_selected_payload(source_path, copy)
    }

    fn bind_selected_payload(
        &self,
        source_path: &str,
        copy: &BackupCopy,
    ) -> Result<BoundFile, BackupError> {
        let unusable = |reason: String| BackupError::PayloadUnusable {
            path: source_path.to_string(),
            reason,
        };
        let expected_stamp = copy.backup_stamp.as_ref().ok_or_else(|| {
            unusable(
                "the backup was made by an older version of Code Hangar, which didn't record enough to check this copy"
                    .to_string(),
            )
        })?;
        // A backup copy of a downloaded file carries its download mark (see
        // `BackupRequest::allow_download_mark`); every other named stream is
        // still refused here.
        let mut payload = BoundFile::open_read_allowing_download_mark(Path::new(&copy.backup_path))
            .map_err(|error| {
                unusable(if error.kind() == io::ErrorKind::NotFound {
                    "it's no longer in the backup folder".to_string()
                } else {
                    format!("Code Hangar couldn't open it ({error})")
                })
            })?;
        payload.verify_stamp(expected_stamp).map_err(|_| {
            unusable("it was replaced or changed after the backup was checked".to_string())
        })?;
        payload.verify_hash(&copy.blake3).map_err(|error| {
            unusable(if error.kind() == io::ErrorKind::InvalidData {
                "its contents changed after the backup was checked".to_string()
            } else {
                format!("Code Hangar couldn't read it ({error})")
            })
        })?;
        Ok(payload)
    }
}

impl BackupCopy {
    pub fn source_stamp(&self) -> Option<&FileStamp> {
        self.source_stamp.as_ref()
    }
}

/// Normalise only the separator spelling used for manifest lookups. Letter
/// case is authority: an NTFS directory can contain case-distinct siblings,
/// and one sibling's backup must never cover or replace the other sibling.
fn normalize_source_key(path: &str) -> String {
    path.replace('\\', "/")
}

/// Load a backup row, require `verified = 1`, re-read its manifest from disk,
/// require the manifest itself reports `verified: true`, and return the per-file
/// hashes. Fails (so no move/delete proceeds) if the backup is missing,
/// unverified, or its manifest is gone/corrupt.
pub fn load_verified_backup(
    conn: &Connection,
    backup_id: i64,
) -> Result<VerifiedBackup, BackupError> {
    let row = conn
        .query_row(
            "SELECT manifest_path, verified FROM backup WHERE id = ?1",
            [backup_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? == 1)),
        )
        .optional()?;
    let (manifest_path, verified) = row.ok_or(BackupError::BackupNotFound(backup_id))?;
    if !verified {
        return Err(BackupError::BackupNotVerified(backup_id));
    }
    let manifest_path_ref = Path::new(&manifest_path);
    bound_fs::validate_local_mutation_path(manifest_path_ref)
        .map_err(|err| BackupError::ManifestUnreadable(format!("{manifest_path}: {err}")))?;
    let mut manifest_file = BoundFile::open_read(manifest_path_ref)
        .map_err(|err| BackupError::ManifestUnreadable(format!("{manifest_path}: {err}")))?;
    let bytes = manifest_file
        .read_all()
        .map_err(|err| BackupError::ManifestUnreadable(format!("{manifest_path}: {err}")))?;
    let manifest_stamp = manifest_file.stamp().clone();
    let manifest_hash = blake3::hash(&bytes).to_hex().to_string();
    let manifest: ManifestRead = serde_json::from_slice(&bytes)
        .map_err(|err| BackupError::ManifestUnreadable(format!("{manifest_path}: {err}")))?;
    if !manifest.verified {
        return Err(BackupError::BackupNotVerified(backup_id));
    }
    let mut copies = HashMap::with_capacity(manifest.files.len());
    for entry in manifest.files {
        let original_path = entry.original_path;
        let key = normalize_source_key(&original_path);
        let copy = BackupCopy {
            backup_path: entry.backup_path,
            blake3: entry.blake3,
            source_stamp: entry.source_stamp,
            backup_stamp: entry.backup_stamp,
        };
        if copies.insert(key, copy).is_some() {
            return Err(BackupError::ManifestUnreadable(format!(
                "{manifest_path}: the manifest names the same exact source path more than once ({original_path})"
            )));
        }
    }
    Ok(VerifiedBackup {
        backup_id,
        manifest_path,
        manifest_stamp,
        manifest_hash,
        copies,
    })
}

/// Bind one backup source. With `allow_download_mark` a file whose only named
/// stream is its download mark is accepted; otherwise the strict one-stream
/// profile applies.
fn open_backup_source(path: &Path, allow_download_mark: bool) -> std::io::Result<BoundFile> {
    if allow_download_mark {
        BoundFile::open_read_allowing_download_mark(path)
    } else {
        BoundFile::open_read(path)
    }
}

/// Resolve `relative` under `root`, rejecting any component that is not a plain
/// path segment (`..`, absolute roots, Windows drive prefixes). Because only
/// `Normal`/`CurDir` components are allowed, the result can never escape `root`.
fn safe_dest(root: &Path, relative: &str) -> Result<PathBuf, BackupError> {
    let normalized = relative.replace('\\', "/");
    let rel = Path::new(normalized.trim_start_matches('/'));
    for component in rel.components() {
        match component {
            std::path::Component::Normal(_) | std::path::Component::CurDir => {}
            _ => return Err(BackupError::UnsafeRelative(relative.to_string())),
        }
    }
    Ok(root.join(rel))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativePathIdentity {
    volume_id: String,
    file_id: String,
}

/// Native identity for an existing plain local object. This is used only to
/// prove that two spellings name the same object. Missing, inaccessible,
/// reparse and cloud-backed paths never gain alias authority.
fn native_path_identity(path: &Path) -> Option<NativePathIdentity> {
    bound_fs::validate_local_mutation_path(path).ok()?;
    let identity = hangar_fs::inspect_path_identity(path);
    if identity.inaccessible || identity.is_symlink || identity.is_reparse {
        return None;
    }
    Some(NativePathIdentity {
        volume_id: identity.volume_id?,
        file_id: identity.inode_key?,
    })
}

/// A case-preserving path key. Only namespace and separator presentation are
/// normalised; every filesystem component keeps its spelling.
fn containment_key(path: &Path) -> Option<String> {
    if !path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
        || bound_fs::validate_local_mutation_path(path).is_err()
    {
        return None;
    }
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let text = text.replace('/', "\\");
    let text = text.trim_end_matches('\\');
    if cfg!(windows)
        && text.len() >= 2
        && text.as_bytes()[0].is_ascii_alphabetic()
        && text.as_bytes()[1] == b':'
    {
        Some(format!("{}{}", text[..1].to_ascii_uppercase(), &text[1..]))
    } else {
        Some(text.to_string())
    }
}

fn exact_at_or_inside(child: &str, ancestor: &str) -> bool {
    child == ancestor
        || child
            .strip_prefix(ancestor)
            .is_some_and(|suffix| suffix.starts_with('\\'))
}

/// True only when both spellings are exact or existing native identities prove
/// that they name the same object.
pub(crate) fn same_path_object(left: &Path, right: &Path) -> bool {
    let (Some(left_key), Some(right_key)) = (containment_key(left), containment_key(right)) else {
        return false;
    };
    if left_key == right_key {
        return true;
    }
    native_path_identity(Path::new(&left_key))
        .zip(native_path_identity(Path::new(&right_key)))
        .is_some_and(|(left, right)| left == right)
}

/// Component-boundary containment with case-preserving authority. An exact
/// spelling is sufficient. When only case differs, the ancestor-sized prefix
/// of `child` and `ancestor` must both exist and have the same native identity.
/// A case-sensitive `Foo`/`foo` sibling therefore never crosses the boundary;
/// a normal Windows case alias still works after native proof.
pub(crate) fn is_inside(child: &Path, ancestor: &Path) -> bool {
    let (Some(child_key), Some(ancestor_key)) = (containment_key(child), containment_key(ancestor))
    else {
        return false;
    };
    if exact_at_or_inside(&child_key, &ancestor_key) {
        return true;
    }

    // Avoid filesystem probes unless the old case-insensitive comparison says
    // this could be a spelling alias. Distinct namespaces stay distinct.
    if !exact_at_or_inside(&child_key.to_lowercase(), &ancestor_key.to_lowercase()) {
        return false;
    }
    let ancestor_parts = Path::new(&ancestor_key).components().count();
    let child_prefix: PathBuf = Path::new(&child_key)
        .components()
        .take(ancestor_parts)
        .map(|component| component.as_os_str())
        .collect();
    native_path_identity(&child_prefix)
        .zip(native_path_identity(Path::new(&ancestor_key)))
        .is_some_and(|(child, ancestor)| child == ancestor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn manifest_source_keys_preserve_case_distinct_ntfs_names() {
        assert_ne!(
            normalize_source_key(r"C:\project\README.md"),
            normalize_source_key(r"C:\project\readme.md")
        );
        assert_eq!(
            normalize_source_key(r"C:\project\README.md"),
            normalize_source_key("C:/project/README.md")
        );
    }

    #[test]
    fn live_source_alias_uses_one_unique_native_stamp_without_case_folding() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let file = source.path().join("README.md");
        fs::write(&file, b"same native file").unwrap();
        let expected = crate::bound_fs::inspect_local_mutation_file(&file)
            .unwrap()
            .0;
        let conn = journaled_conn();
        let result = create_backup(
            &conn,
            BackupRequest {
                level: BackupLevel::Minimal,
                source_root: source.path(),
                destination_root: &destination.path().join("backup"),
                items: vec![reviewed_item(file, "README.md")],
                plan_json: "{\"kind\":\"alias-test\"}".to_string(),
                allow_same_volume: true,
                allow_download_mark: false,
            },
        )
        .unwrap();
        let backup = load_verified_backup(&conn, result.backup_id).unwrap();
        let differently_spelled = source.path().join("readme.md");
        let copy = backup
            .copy_for_live_source(&differently_spelled.to_string_lossy(), &expected)
            .expect("one exact native stamp should authorize an ordinary-volume alias");
        assert_eq!(copy.source_stamp(), Some(&expected));
        let _held = backup
            .bind_payload_for_live_source(&differently_spelled.to_string_lossy(), &expected)
            .expect("the payload binding must use the same stamp-aware alias rule");
    }

    #[test]
    fn live_source_stamp_fallback_refuses_ambiguous_hard_link_names() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let first = source.path().join("first.md");
        let second = source.path().join("second.md");
        fs::write(&first, b"one native object").unwrap();
        fs::hard_link(&first, &second).unwrap();
        let expected = crate::bound_fs::inspect_local_mutation_file(&first)
            .unwrap()
            .0;
        let conn = journaled_conn();
        let result = create_backup(
            &conn,
            BackupRequest {
                level: BackupLevel::Minimal,
                source_root: source.path(),
                destination_root: &destination.path().join("backup"),
                items: vec![
                    reviewed_item(first, "first.md"),
                    reviewed_item(second, "second.md"),
                ],
                plan_json: "{\"kind\":\"hard-link-alias-test\"}".to_string(),
                allow_same_volume: true,
                allow_download_mark: false,
            },
        )
        .unwrap();
        let backup = load_verified_backup(&conn, result.backup_id).unwrap();
        let unrecorded_alias = source.path().join("third.md");
        assert!(backup
            .copy_for_live_source(&unrecorded_alias.to_string_lossy(), &expected)
            .is_none());
        assert!(backup
            .bind_payload_for_live_source(&unrecorded_alias.to_string_lossy(), &expected)
            .is_err());
    }

    #[cfg(windows)]
    fn enable_case_sensitive(path: &Path) -> bool {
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
    #[test]
    fn containment_accepts_an_ordinary_case_alias_only_after_native_proof() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("ContainmentRoot");
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        let alias = temp.path().join("containmentroot").join("child");
        assert!(
            alias.exists(),
            "the test requires a case-insensitive folder"
        );
        assert!(is_inside(&alias, &root));
        assert!(same_path_object(
            &temp.path().join("containmentroot"),
            &root
        ));
    }

    #[cfg(windows)]
    #[test]
    fn containment_and_backup_binding_refuse_case_sensitive_siblings() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("case-sensitive-parent");
        fs::create_dir(&parent).unwrap();
        if !enable_case_sensitive(&parent) {
            eprintln!("skipped: this PC cannot make a case-sensitive test folder");
            return;
        }
        let upper = parent.join("Foo");
        let lower = parent.join("foo");
        fs::create_dir(&upper).unwrap();
        fs::create_dir(&lower).unwrap();
        let upper_file = upper.join("item.md");
        let lower_file = lower.join("item.md");
        fs::write(&upper_file, b"upper").unwrap();
        fs::write(&lower_file, b"lower").unwrap();
        assert!(!is_inside(&lower_file, &upper));
        assert!(!same_path_object(&upper, &lower));

        let destination = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let result = create_backup(
            &conn,
            BackupRequest {
                level: BackupLevel::Minimal,
                source_root: &upper,
                destination_root: &destination.path().join("backup"),
                items: vec![reviewed_item(upper_file, "item.md")],
                plan_json: "{\"kind\":\"case-sensitive-source-test\"}".to_string(),
                allow_same_volume: true,
                allow_download_mark: false,
            },
        )
        .unwrap();
        let lower_stamp = crate::bound_fs::inspect_local_mutation_file(&lower_file)
            .unwrap()
            .0;
        let backup = load_verified_backup(&conn, result.backup_id).unwrap();
        assert!(backup
            .copy_for_live_source(&lower_file.to_string_lossy(), &lower_stamp)
            .is_none());
        assert!(backup
            .bind_payload_for_live_source(&lower_file.to_string_lossy(), &lower_stamp)
            .is_err());
    }

    fn journaled_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        conn
    }

    fn reviewed_item(source: PathBuf, relative: &str) -> BackupItem {
        let (expected_source_stamp, expected_source_hash) =
            crate::bound_fs::inspect_local_mutation_file(&source).unwrap();
        BackupItem {
            source,
            relative: relative.to_string(),
            expected_source_stamp,
            expected_source_hash,
        }
    }

    /// Only a backup that asks for it (the in-app text save's previous
    /// version) accepts a source carrying a download mark; the copy holds the
    /// contents only.
    #[cfg(windows)]
    #[test]
    fn only_a_text_save_backup_accepts_a_download_marked_source() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = source.path().join("notes.md");
        fs::write(&file, b"downloaded notes").unwrap();
        fs::write(
            format!("{}:Zone.Identifier", file.display()),
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        let (expected_source_stamp, expected_source_hash) =
            crate::bound_fs::inspect_local_edit_file(&file).unwrap();
        fn request<'a>(
            source_root: &'a Path,
            destination_root: &'a Path,
            item: BackupItem,
            allow_download_mark: bool,
        ) -> BackupRequest<'a> {
            BackupRequest {
                level: BackupLevel::Minimal,
                source_root,
                destination_root,
                items: vec![item],
                plan_json: "{\"kind\":\"edit_snapshot\"}".to_string(),
                allow_same_volume: true,
                allow_download_mark,
            }
        }
        let item = || BackupItem {
            source: file.clone(),
            relative: "notes.md".to_string(),
            expected_source_stamp: expected_source_stamp.clone(),
            expected_source_hash: expected_source_hash.clone(),
        };

        let conn = journaled_conn();
        let strict = dest.path().join("strict");
        assert!(create_backup(&conn, request(source.path(), &strict, item(), false)).is_err());
        assert!(!strict.join("notes.md").exists());

        let edit = dest.path().join("edit");
        let result = create_backup(&conn, request(source.path(), &edit, item(), true)).unwrap();
        assert!(result.verified);
        assert_eq!(
            fs::read(edit.join("notes.md")).unwrap(),
            b"downloaded notes"
        );
        // The copy keeps the download mark, byte for byte.
        assert_eq!(
            fs::read(format!(
                "{}:Zone.Identifier",
                edit.join("notes.md").display()
            ))
            .unwrap(),
            b"[ZoneTransfer]\r\nZoneId=3\r\n"
        );
    }

    fn marked_request<'a>(
        source_root: &'a Path,
        destination_root: &'a Path,
        items: Vec<BackupItem>,
    ) -> BackupRequest<'a> {
        BackupRequest {
            level: BackupLevel::Standard,
            source_root,
            destination_root,
            items,
            plan_json: "{\"schema\":\"operation_plan/1\"}".to_string(),
            allow_same_volume: true,
            allow_download_mark: true,
        }
    }

    fn reviewed_marked_item(source: PathBuf, relative: &str) -> BackupItem {
        let (expected_source_stamp, expected_source_hash) =
            crate::bound_fs::inspect_local_mutation_file_allowing_download_mark(&source).unwrap();
        BackupItem {
            source,
            relative: relative.to_string(),
            expected_source_stamp,
            expected_source_hash,
        }
    }

    /// Native QA of 2026-09-25: one downloaded file stopped the whole backup
    /// for a move or a delete with "Windows reported a problem reading or
    /// writing a file". A backup copies contents only, so a file whose one
    /// extra stream is its download mark is backed up like any other.
    #[cfg(windows)]
    #[test]
    fn a_move_or_delete_backup_copies_a_download_marked_file() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let plain = source.path().join("plain.txt");
        let marked = source.path().join("downloaded.pdf");
        fs::write(&plain, b"plain").unwrap();
        fs::write(&marked, b"pdf bytes").unwrap();
        fs::write(
            format!("{}:Zone.Identifier", marked.display()),
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        let conn = journaled_conn();
        let backup_root = dest.path().join("backup");
        let result = create_backup(
            &conn,
            marked_request(
                source.path(),
                &backup_root,
                vec![
                    reviewed_marked_item(plain.clone(), "plain.txt"),
                    reviewed_marked_item(marked.clone(), "downloaded.pdf"),
                ],
            ),
        )
        .unwrap();
        assert!(result.verified);
        assert_eq!(
            fs::read(backup_root.join("downloaded.pdf")).unwrap(),
            b"pdf bytes"
        );
        let backup = load_verified_backup(&conn, result.backup_id).unwrap();
        assert!(backup.covers(&marked.to_string_lossy()));
        // The source keeps its mark: a backup never changes the original.
        assert!(fs::metadata(format!("{}:Zone.Identifier", marked.display())).is_ok());
        // Live walk of 2026-10-20: the copy lost the mark (a move keeps it).
        // It now carries it byte for byte, and the plain file gets none.
        assert_eq!(
            fs::read(format!(
                "{}:Zone.Identifier",
                backup_root.join("downloaded.pdf").display()
            ))
            .unwrap(),
            b"[ZoneTransfer]\r\nZoneId=3\r\n"
        );
        assert!(fs::metadata(format!(
            "{}:Zone.Identifier",
            backup_root.join("plain.txt").display()
        ))
        .is_err());
        // The marked copy still passes every payload check a move, a delete
        // and an edit compare make before they rely on it.
        backup.verify_payload(&marked.to_string_lossy()).unwrap();
        let (marked_stamp, _) =
            crate::bound_fs::inspect_local_mutation_file_allowing_download_mark(&marked).unwrap();
        let (plain_stamp, _) = crate::bound_fs::inspect_local_mutation_file(&plain).unwrap();
        backup
            .bind_live_payloads(&[
                (marked.to_string_lossy().to_string(), marked_stamp),
                (plain.to_string_lossy().to_string(), plain_stamp),
            ])
            .unwrap();
    }

    /// A backup copy is never given a second named stream: a source with any
    /// stream besides its one download mark is still refused before copying.
    #[cfg(windows)]
    #[test]
    fn a_source_with_another_hidden_stream_is_still_refused() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let marked = source.path().join("downloaded.pdf");
        fs::write(&marked, b"pdf bytes").unwrap();
        fs::write(
            format!("{}:Zone.Identifier", marked.display()),
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        let item = reviewed_marked_item(marked.clone(), "downloaded.pdf");
        fs::write(format!("{}:extra", marked.display()), b"hidden").unwrap();
        let conn = journaled_conn();
        let backup_root = dest.path().join("backup");
        let error = create_backup(
            &conn,
            marked_request(source.path(), &backup_root, vec![item]),
        )
        .unwrap_err();
        assert!(
            matches!(error, BackupError::SourceUnreadable { .. }),
            "{error:?}"
        );
        assert!(!backup_root.join("downloaded.pdf").exists());
    }

    /// One file that can't be read is named with a plain reason. A backup that
    /// needs every file fails as a whole; a delete backup leaves that file out
    /// and backs up the rest, so the delete can keep just that file.
    #[cfg(windows)]
    #[test]
    fn an_unreadable_file_is_named_and_a_delete_backup_leaves_only_it_out() {
        use std::os::windows::fs::OpenOptionsExt;

        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let good = source.path().join("good.txt");
        let busy = source.path().join("busy.log");
        let hidden = source.path().join("hidden.txt");
        fs::write(&good, b"good").unwrap();
        fs::write(&busy, b"busy").unwrap();
        fs::write(&hidden, b"hidden").unwrap();
        let items = || {
            vec![
                reviewed_marked_item(good.clone(), "good.txt"),
                reviewed_marked_item(busy.clone(), "busy.log"),
                reviewed_marked_item(hidden.clone(), "hidden.txt"),
            ]
        };
        let reviewed = items();
        // After the review: another program holds busy.log with no sharing,
        // and hidden.txt gains a named stream a backup can't hold.
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&busy)
            .unwrap();
        fs::write(format!("{}:extra", hidden.display()), b"x").unwrap();
        // Writing a stream doesn't change the file's identity or contents,
        // but it may touch the last-changed time: review hidden.txt again by
        // identity only, keeping the reviewed hash.
        let reviewed = reviewed
            .into_iter()
            .map(|mut item| {
                if item.relative == "hidden.txt" {
                    let facts = crate::bound_fs::inspect_review_delete_file(&hidden).unwrap();
                    item.expected_source_stamp = facts.stamp;
                }
                item
            })
            .collect::<Vec<_>>();

        let conn = journaled_conn();
        let strict_root = dest.path().join("strict");
        let error = create_backup(
            &conn,
            marked_request(source.path(), &strict_root, reviewed.clone()),
        )
        .unwrap_err();
        let text = error.to_string();
        assert!(
            matches!(error, BackupError::SourceUnreadable { .. }),
            "{text}"
        );
        assert!(text.contains("busy.log"), "the file is named: {text}");
        assert!(text.contains("open in another program"), "{text}");
        assert!(!text.contains("os error"), "plain words: {text}");

        let keep_root = dest.path().join("keep");
        let (result, skipped) = create_backup_keeping_unreadable_watched(
            &conn,
            marked_request(source.path(), &keep_root, reviewed),
            &SilentWatcher,
        )
        .unwrap();
        assert!(result.verified);
        let backup = load_verified_backup(&conn, result.backup_id).unwrap();
        assert!(backup.covers(&good.to_string_lossy()));
        assert!(!backup.covers(&busy.to_string_lossy()));
        assert!(!backup.covers(&hidden.to_string_lossy()));
        let left_out = skipped
            .iter()
            .map(|item| (item.relative.as_str(), item.reason.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            left_out,
            vec![
                ("busy.log", "it's open in another program"),
                (
                    "hidden.txt",
                    "it has hidden extra data (an alternate data stream) that a backup can't hold"
                ),
            ]
        );
        assert!(!keep_root.join("busy.log").exists());
    }

    #[test]
    fn backup_copies_verifies_and_records() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        fs::create_dir_all(source.path().join("docs")).unwrap();
        fs::write(source.path().join("README.md"), b"hello readme").unwrap();
        fs::write(source.path().join("docs/overview.md"), b"overview body").unwrap();

        let conn = journaled_conn();
        let result = create_backup(
            &conn,
            BackupRequest {
                level: BackupLevel::Standard,
                source_root: source.path(),
                destination_root: &dest.path().join("backup"),
                items: vec![
                    reviewed_item(source.path().join("README.md"), "README.md"),
                    reviewed_item(source.path().join("docs/overview.md"), "docs/overview.md"),
                ],
                plan_json: "{\"schema\":\"operation_plan/1\"}".to_string(),
                allow_same_volume: true,
                allow_download_mark: false,
            },
        )
        .unwrap();

        assert!(result.verified);
        assert!(result.total_bytes > 0);

        // Copies exist and are byte-identical.
        let copied = fs::read(dest.path().join("backup/README.md")).unwrap();
        assert_eq!(copied, b"hello readme");

        // Manifest exists, records both files, and its recorded hash matches a
        // re-hash of the written copy (proves verify-after-write).
        let manifest_text = fs::read_to_string(&result.manifest_path).unwrap();
        assert!(manifest_text.contains("backup_manifest/1"));
        assert!(manifest_text.contains("docs/overview.md"));
        assert!(manifest_text.contains("\"verified\": true"));
        let verified_backup = load_verified_backup(&conn, result.backup_id).unwrap();
        let source_path = source.path().join("README.md");
        let manifest_stamp = verified_backup
            .copy_for(&source_path.to_string_lossy())
            .and_then(BackupCopy::source_stamp)
            .expect("a new verified manifest must preserve the reviewed source stamp");
        assert_eq!(
            manifest_stamp,
            &crate::inspect_local_mutation_file(&source_path).unwrap().0
        );

        // Journal row recorded as verified.
        let (verified, total): (i64, i64) = conn
            .query_row(
                "SELECT verified, total_bytes FROM backup WHERE id = ?1",
                [result.backup_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(verified, 1);
        assert_eq!(total as u64, result.total_bytes);
    }

    /// Every source is read once more before anything is copied: each is
    /// reported (nothing backed up yet), and a stop there leaves no copy, no
    /// folder and no record. Unstopped, the same backup is made as before.
    #[test]
    fn a_stop_while_the_sources_are_checked_copies_nothing() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Mutex;

        /// (phase, done, total, current) of one report.
        type Seen = (MutationPhase, u64, u64, String);
        struct Recorder {
            steps: Mutex<Vec<Seen>>,
            stop_after: usize,
            stopped: AtomicBool,
        }
        impl MutationWatcher for Recorder {
            fn step(&self, step: &MutationStep) {
                let mut steps = self.steps.lock().unwrap();
                steps.push((
                    step.phase,
                    step.done_items,
                    step.total_items,
                    step.current.clone(),
                ));
                if steps.len() >= self.stop_after {
                    self.stopped.store(true, Ordering::SeqCst);
                }
            }
            fn cancelled(&self) -> bool {
                self.stopped.load(Ordering::SeqCst)
            }
        }
        let recorder = |stop_after: usize| Recorder {
            steps: Mutex::new(Vec::new()),
            stop_after,
            stopped: AtomicBool::new(false),
        };

        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(source.path().join(name), name.as_bytes()).unwrap();
        }
        fn request<'a>(source: &'a Path, destination: &'a Path) -> BackupRequest<'a> {
            BackupRequest {
                level: BackupLevel::Standard,
                source_root: source,
                destination_root: destination,
                items: ["a.txt", "b.txt", "c.txt"]
                    .into_iter()
                    .map(|name| reviewed_item(source.join(name), name))
                    .collect(),
                plan_json: "{\"schema\":\"operation_plan/1\"}".to_string(),
                allow_same_volume: true,
                allow_download_mark: false,
            }
        }
        let conn = journaled_conn();

        // Stopped while the second file is checked: nothing is created.
        let stopped_root = dest.path().join("stopped");
        let stopping = recorder(2);
        let error = create_backup_keeping_unreadable_watched(
            &conn,
            request(source.path(), &stopped_root),
            &stopping,
        )
        .unwrap_err();
        assert!(
            matches!(error, BackupError::StoppedBeforeCopying),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            "You stopped the backup before anything was copied. Nothing was copied, and your originals stay where they are."
        );
        assert!(!stopped_root.exists(), "no backup folder is created");
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0, "nothing is recorded");
        assert_eq!(
            *stopping.steps.lock().unwrap(),
            vec![
                (MutationPhase::Backup, 0, 3, "a.txt".to_string()),
                (MutationPhase::Backup, 0, 3, "b.txt".to_string()),
            ]
        );

        // Unstopped: every file is checked, then copied, as before.
        let made_root = dest.path().join("made");
        let watched = recorder(usize::MAX);
        let result =
            create_backup_watched(&conn, request(source.path(), &made_root), &watched).unwrap();
        assert!(result.verified);
        let steps = watched.steps.lock().unwrap().clone();
        let checked: Vec<&str> = steps
            .iter()
            .take(3)
            .map(|(_, done, _, current)| {
                assert_eq!(*done, 0);
                current.as_str()
            })
            .collect();
        assert_eq!(checked, ["a.txt", "b.txt", "c.txt"]);
        assert!(steps
            .iter()
            .skip(3)
            .any(|(_, done, total, _)| *done == 3 && *total == 3));
    }

    #[test]
    fn empty_backup_is_verified_and_recorded() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let conn = journaled_conn();
        let result = create_backup(
            &conn,
            BackupRequest {
                level: BackupLevel::Minimal,
                source_root: source.path(),
                destination_root: &dest.path().join("empty-backup"),
                items: Vec::new(),
                plan_json: "{}".to_string(),
                allow_same_volume: true,
                allow_download_mark: false,
            },
        )
        .unwrap();
        assert!(result.verified);
        assert_eq!(result.total_bytes, 0);
        assert!(result.manifest_path.exists());
    }

    #[test]
    fn same_volume_uses_bound_volume_identity() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let guard = bound_fs::bind_destination_outside_directory(destination.path(), source.path())
            .unwrap();
        assert!(guard.same_volume());
        assert!(guard.available_space_bytes().is_some());
    }

    #[test]
    fn safe_dest_rejects_parent_traversal() {
        let root = Path::new("backup-root");
        assert!(safe_dest(root, "a/b/c.txt").is_ok());
        assert!(matches!(
            safe_dest(root, "../escape").unwrap_err(),
            BackupError::UnsafeRelative(_)
        ));
        assert!(matches!(
            safe_dest(root, "a/../../escape").unwrap_err(),
            BackupError::UnsafeRelative(_)
        ));
    }

    #[test]
    fn backup_identity_gate_refuses_both_cloud_states() {
        for (is_reparse, kind) in [(true, "cloud_local"), (false, "cloud_placeholder")] {
            assert!(matches!(
                validate_backup_identity_fields("cloud.bin", is_reparse, Some(kind)),
                Err(BackupError::SourceIsCloudFile(_))
            ));
        }
    }

    fn one_file_request<'a>(
        source_root: &'a Path,
        dest: &'a Path,
        file: PathBuf,
    ) -> BackupRequest<'a> {
        BackupRequest {
            level: BackupLevel::Standard,
            source_root,
            destination_root: dest,
            items: vec![reviewed_item(file, "f.bin")],
            plan_json: "{}".to_string(),
            allow_same_volume: true,
            allow_download_mark: false,
        }
    }

    #[test]
    fn backup_refuses_destination_inside_source() {
        let source = tempfile::tempdir().unwrap();
        let file = source.path().join("f.bin");
        fs::write(&file, b"x").unwrap();
        let inside = source.path().join("inside-backup");
        let conn = journaled_conn();
        let err = create_backup(&conn, one_file_request(source.path(), &inside, file)).unwrap_err();
        assert!(matches!(err, BackupError::DestinationRefused(_)));
        assert!(
            !inside.exists(),
            "refusing an unsafe destination must not create it inside the source"
        );
    }

    #[test]
    fn backup_refuses_to_clobber_an_existing_manifest() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = source.path().join("f.bin");
        fs::write(&file, b"x").unwrap();
        let conn = journaled_conn();
        create_backup(
            &conn,
            one_file_request(source.path(), dest.path(), file.clone()),
        )
        .unwrap();
        // A second backup into the same destination is refused (would clobber).
        let err =
            create_backup(&conn, one_file_request(source.path(), dest.path(), file)).unwrap_err();
        assert!(matches!(err, BackupError::DestinationRefused(_)), "{err:?}");
    }

    /// Live walk of 2026-10-20: a second backup of OTHER files into a folder
    /// that already held a backup copied every file, then failed on the list
    /// of files with an anonymous "Windows reported a problem reading or
    /// writing a file". The folder is now refused before anything is read or
    /// copied, and the refusal names the folder, the list and the reason.
    #[test]
    fn a_second_backup_into_a_folder_holding_one_is_refused_before_copying() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let first = source.path().join("stopbatch.bin");
        let second = source.path().join("acltest.bin");
        fs::write(&first, b"first backup").unwrap();
        fs::write(&second, b"second backup, other files").unwrap();
        let conn = journaled_conn();
        let request = |file: PathBuf, relative: &str| BackupRequest {
            level: BackupLevel::Standard,
            source_root: source.path(),
            destination_root: dest.path(),
            items: vec![reviewed_item(file, relative)],
            plan_json: "{}".to_string(),
            allow_same_volume: true,
            allow_download_mark: true,
        };
        let first_id = create_backup(&conn, request(first, "stopbatch.bin"))
            .unwrap()
            .backup_id;

        let err = create_backup(&conn, request(second, "acltest.bin")).unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, BackupError::DestinationRefused(_)), "{err:?}");
        assert!(
            text.starts_with("Code Hangar can't use that backup folder: "),
            "{text}"
        );
        assert!(text.contains(&dest.path().display().to_string()), "{text}");
        assert!(text.contains(MANIFEST_NAME), "{text}");
        assert!(text.contains("already holds a backup"), "{text}");
        assert!(text.contains("Nothing was copied"), "{text}");
        assert!(
            !dest.path().join("acltest.bin").exists(),
            "the refusal comes before any file is copied"
        );
        let backups: i64 = conn
            .query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))
            .unwrap();
        assert_eq!(backups, 1, "only the first backup is recorded");
        // The first backup is untouched and still usable.
        let first_backup = load_verified_backup(&conn, first_id).unwrap();
        assert!(first_backup.covers(&source.path().join("stopbatch.bin").to_string_lossy()));
        first_backup
            .verify_payload(&source.path().join("stopbatch.bin").to_string_lossy())
            .unwrap();
    }

    /// A list of files that appears after the early look (a race) is still
    /// refused by CREATE_NEW, and the error names the list, not an anonymous
    /// Windows problem.
    #[test]
    fn a_manifest_that_appears_during_the_backup_is_named() {
        let error = manifest_write_failed(
            Path::new("D:\\Backups\\walk\\codehangar-backup-manifest.json"),
            io::Error::from(io::ErrorKind::AlreadyExists),
        );
        assert!(matches!(error, BackupError::DestinationExists(_)));
        assert!(error
            .to_string()
            .contains("D:\\Backups\\walk\\codehangar-backup-manifest.json"));
        let other = manifest_write_failed(
            Path::new("D:\\Backups\\walk\\codehangar-backup-manifest.json"),
            io::Error::from_raw_os_error(112),
        )
        .to_string();
        assert!(
            other.contains("writing the backup's list of files D:\\Backups\\walk\\codehangar-backup-manifest.json"),
            "{other}"
        );
    }

    #[test]
    fn backup_copy_fault_before_fsync_does_not_journal_a_verified_backup() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = source.path().join("f.bin");
        fs::write(&file, b"payload").unwrap();
        let conn = journaled_conn();
        let backup_root = dest.path().join("backup");
        crate::bound_fs::set_test_fault(Some(crate::bound_fs::FaultPoint::CopyAfterCreate));
        let error = create_backup(
            &conn,
            one_file_request(source.path(), &backup_root, file.clone()),
        );
        crate::bound_fs::set_test_fault(None);
        assert!(error.is_err(), "{error:?}");
        let backups: i64 = conn
            .query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))
            .unwrap();
        assert_eq!(backups, 0);
        assert_eq!(fs::read(&file).unwrap(), b"payload");
        assert!(
            !backup_root.join("f.bin").exists(),
            "a failed copy must delete the exact CREATE_NEW object"
        );
    }

    #[test]
    fn backup_manifest_write_fault_does_not_journal_a_verified_backup() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = source.path().join("f.bin");
        fs::write(&file, b"payload").unwrap();
        let conn = journaled_conn();
        let backup_root = dest.path().join("backup");
        crate::bound_fs::set_test_fault(Some(crate::bound_fs::FaultPoint::WriteAfterCreate));
        let error = create_backup(
            &conn,
            one_file_request(source.path(), &backup_root, file.clone()),
        );
        crate::bound_fs::set_test_fault(None);
        assert!(error.is_err(), "{error:?}");
        let backups: i64 = conn
            .query_row("SELECT COUNT(*) FROM backup", [], |row| row.get(0))
            .unwrap();
        assert_eq!(backups, 0);
        assert_eq!(fs::read(&file).unwrap(), b"payload");
        assert!(
            !backup_root.join("codehangar-backup-manifest.json").exists(),
            "a failed manifest write must not leave a journal-accepted backup"
        );
    }

    #[test]
    fn backup_rejects_same_bytes_with_a_different_reviewed_identity() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = source.path().join("f.bin");
        fs::write(&file, b"same bytes").unwrap();
        let reviewed = reviewed_item(file.clone(), "f.bin");
        fs::remove_file(&file).unwrap();
        fs::write(&file, b"same bytes").unwrap();

        let conn = journaled_conn();
        let request = BackupRequest {
            level: BackupLevel::Standard,
            source_root: source.path(),
            destination_root: &dest.path().join("backup"),
            items: vec![reviewed],
            plan_json: "{}".to_string(),
            allow_same_volume: true,
            allow_download_mark: false,
        };
        let error = create_backup(&conn, request).unwrap_err();
        // The identity refusal, now in plain words and naming the file.
        assert!(
            matches!(&error, BackupError::SourceUnreadable { path, reason }
                if path.ends_with("f.bin")
                    && reason == "it was replaced or changed since the cleanup check"),
            "{error}"
        );
        assert!(!dest.path().join("backup").exists());
    }
}
