//! Review & clean: "Send to the Recycle Bin".
//!
//! Sending to the Recycle Bin is not a deletion by Code Hangar. The Windows
//! shell does it, one item per `IFileOperation` call, non-elevated, as the
//! signed-in person, with a progress sink that cancels the call whenever
//! Windows announces a delete that wouldn't go to the Recycle Bin. Code
//! Hangar only offers it where it can prove the result:
//!
//! - **Preflight** ([`preview`]) refuses a drive or an item unless the drive is
//!   a fixed local NTFS volume with a volume GUID, its per-user Recycle Bin is
//!   on with a readable size limit, no policy turns it off, every drive-form
//!   path fits in [`RECYCLE_MAX_DRIVE_PATH_CHARS`] and names exactly the file
//!   Windows will act on (no trailing dot or space, device name or `/`), every
//!   name the file would get inside the Recycle Bin fits the same limit, the
//!   item and the batch fit the limit without Windows emptying older items,
//!   and a Code Hangar-owned safety folder can be created on the same volume.
//!   Items too big for the Recycle Bin are refused, never deleted outright.
//!   The drive facts are gathered natively by a [`RecycleFactsSource`]
//!   ([`NativeRecycleFacts`]) and injected in tests. Sizes are counted in
//!   units of the larger of [`RECYCLE_ALLOCATION_UNIT`] and the drive's
//!   cluster size (at least one per file), which is never smaller than what
//!   the Recycle Bin charges for a file. The fit is checked again against a
//!   fresh Recycle Bin usage right before every item.
//! - **Items** are maximal clean subtrees ([`RecycleItemPlan`]): a folder is
//!   one item only when every entry below it is a file of the reviewed list
//!   (no link, no other file, no empty folder) and it fits the size limit on
//!   its own; every other ready file is its own item. Items are never the
//!   reviewed target folder itself.
//! - **Safety net.** Before each call every file of the item gets a journaled
//!   second name (a hard link) in the safety folder (`recycle_safety_link`).
//!   An item counts as sent only when each of its files has a name under the
//!   person's own `$Recycle.Bin` that is not delete-pending. If Windows deleted
//!   instead, the files are put back from those names and the batch stops.
//!   The extra names of sent files are kept until the whole batch has run
//!   (Windows may still empty earlier items while later ones arrive), then
//!   each file is proved in the Recycle Bin again, or put back, before its
//!   extra name is removed. An extra name is removed only while the file's
//!   other name opens to the same FileId and isn't delete-pending.
//! - **Folders** are listed again right before the shell call; after a folder
//!   was sent, its folder in the Recycle Bin is listed and anything that isn't
//!   a reviewed file stops the send and is reported.
//!
//! Journal contract: `operation.kind` is `recycle`, `plan_json` is a
//! [`crate::ReviewDeletePlanRecord`]. Each reviewed file is one
//! `operation_item` with action [`ITEM_ACTION_RECYCLE_FILE`], its recycle item
//! in `item_seq`, its reviewed identity in the `expected_*` columns and a
//! status from [`RecycleItemStatus`], journaled `planned` in one transaction
//! before the first side effect. Entries the review kept are journaled `kept`
//! with their reason in `reason_code`. `to_path` is the person's own Recycle
//! Bin folder on that drive while a file is `recycling` (so the reconciler
//! needs nothing else), and the file's own name in the Recycle Bin once it is
//! `sent`. Each safety-link row is written (`created`) and committed together
//! with the file's `planned → netting` step, before the link is made, so a
//! crash can never leave an unjournaled second name. Sent items never become
//! `quarantine_entry` rows. Space is never reported freed
//! ([`crate::SpaceEffectStage::SentToRecycleBin`] records 0). Folders the send
//! left empty are removed by `quarantine::cleanup_empty_dirs` (`remove_dir`
//! rows), never above the reviewed target and never through a link. Those
//! empty folders are removed outright, not sent: they hold no file.
//!
//! An operation stays `executing` (every file action paused) while any file
//! is `planned`, `netting`, `recycling` or `unknown`, or while any safety name
//! is still `created`. The reconciler ([`recover_interrupted`]) classifies
//! every file by all the names of its FileId and never calls the shell again,
//! never resumes and never reports anything as undone. A send it can't settle
//! is closed only by the person ([`resolve_unresolved_send`]): put the files
//! back, remove the safety names that are no longer the last name, or keep
//! the safety copies where they are.
//!
//! The mode is switched on ([`RECYCLE_MODE_READY`]). Setting it back to false hides it again: [`preview`] then
//! offers nothing and [`execute`] refuses before any write.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::bound_fs::{direct_local_path_presence, DirectLocalPathPresence};
use crate::confirm::ReviewDeleteAuthority;
use crate::progress::MutationWatcher;
use crate::recover::{RecoveryError, RecoveryReport};
use crate::review_delete::{
    check_authority, KeptReason, ReviewDeleteError, ReviewDeleteFile, ReviewDeleteMode,
    ReviewDeleteRequest, ReviewDeleteSummary,
};
use crate::FileStamp;

/// "Send to the Recycle Bin" is offered. Setting it to false hides the mode again: it
/// is then never offered and its executor refuses before any write.
pub const RECYCLE_MODE_READY: bool = true;

/// Longest drive-form path (`C:\…`) handed to the shell, in UTF-16 units.
pub const RECYCLE_MAX_DRIVE_PATH_CHARS: usize = 259;

/// Leaf of the per-user safety folder under `%LOCALAPPDATA%\CodeHangar`, used
/// when it is on the same volume as the files.
pub const RECYCLE_SAFETY_APPDATA_LEAF: &str = "recycle-safety";

/// Prefix of the hidden safety folder made for each send (inside the per-user
/// folder, or next to the target root when the per-user folder is on another
/// volume). Scans never index these folders.
pub const RECYCLE_SAFETY_FOLDER_PREFIX: &str = ".codehangar-recycle-safety";

/// `operation_item.action` for one file of a Recycle Bin send.
pub const ITEM_ACTION_RECYCLE_FILE: &str = "recycle_file";

/// The size unit the preflight counts each file in. Every file is counted as
/// at least one unit (the Recycle Bin also keeps a small record per item), so
/// the preflight never under-counts what the Recycle Bin will hold.
pub const RECYCLE_ALLOCATION_UNIT: u64 = 4096;

/// Length of the `$R……` / `$I……` name the Recycle Bin gives an item, without
/// its extension: `$R` and six characters.
const RECYCLE_BIN_ITEM_NAME_CHARS: usize = 8;

/// `operation_item.status` values of a Recycle Bin file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecycleItemStatus {
    /// Journaled before any side effect.
    Planned,
    /// Creating the safety names (`recycle_safety_link` rows).
    Netting,
    /// Handed to the shell (committed before the call).
    Recycling,
    /// Every file has a name under the person's own `$Recycle.Bin`.
    Sent,
    /// Still at its original name; the shell didn't take it.
    Stayed,
    /// Windows deleted it outright; Code Hangar put it back from the net.
    PutBack,
    /// Kept before the shell call (the reason is in `reason_code`).
    Kept,
    /// Never reached (Stop, a put-back stop, or an interruption before netting).
    NotReached,
    /// The outcome can't be proved. Non-terminal and mutation-blocking.
    Unknown,
}

impl RecycleItemStatus {
    pub const ALL: [RecycleItemStatus; 9] = [
        RecycleItemStatus::Planned,
        RecycleItemStatus::Netting,
        RecycleItemStatus::Recycling,
        RecycleItemStatus::Sent,
        RecycleItemStatus::Stayed,
        RecycleItemStatus::PutBack,
        RecycleItemStatus::Kept,
        RecycleItemStatus::NotReached,
        RecycleItemStatus::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            RecycleItemStatus::Planned => "planned",
            RecycleItemStatus::Netting => "netting",
            RecycleItemStatus::Recycling => "recycling",
            RecycleItemStatus::Sent => "sent",
            RecycleItemStatus::Stayed => "stayed",
            RecycleItemStatus::PutBack => "put_back",
            RecycleItemStatus::Kept => "kept",
            RecycleItemStatus::NotReached => "not_reached",
            RecycleItemStatus::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == value)
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RecycleItemStatus::Sent
                | RecycleItemStatus::Stayed
                | RecycleItemStatus::PutBack
                | RecycleItemStatus::Kept
                | RecycleItemStatus::NotReached
        )
    }
}

/// `recycle_safety_link.status` values (the table's CHECK constraint).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecycleSafetyLinkStatus {
    /// Journaled before the link is made: the safety name may exist. Once the
    /// link call returned, its FileId was verified.
    Created,
    /// Removed after the file was proved to be in the Recycle Bin or still in
    /// the project (or it was never made).
    Removed,
    /// Renamed back to the original path after Windows deleted outright.
    Restored,
}

impl RecycleSafetyLinkStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RecycleSafetyLinkStatus::Created => "created",
            RecycleSafetyLinkStatus::Removed => "removed",
            RecycleSafetyLinkStatus::Restored => "restored",
        }
    }
}

/// The per-drive Recycle Bin state shown in the Delete dialog. Serialized
/// names are the IPC names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecycleDriveState {
    Fits,
    TooBig,
    Off,
    Removable,
    NotNtfs,
    PolicyOff,
    UnknownLimit,
    WouldEmptyOlder,
    NoSafetyFolder,
    /// Code Hangar runs as administrator: the per-user Recycle Bin is only used when it
    /// runs normally.
    Elevated,
    /// The mode isn't offered at all (for example while
    /// [`RECYCLE_MODE_READY`] is false). The card is hidden.
    NotOffered,
}

impl RecycleDriveState {
    pub fn as_str(self) -> &'static str {
        match self {
            RecycleDriveState::Fits => "fits",
            RecycleDriveState::TooBig => "tooBig",
            RecycleDriveState::Off => "off",
            RecycleDriveState::Removable => "removable",
            RecycleDriveState::NotNtfs => "notNtfs",
            RecycleDriveState::PolicyOff => "policyOff",
            RecycleDriveState::UnknownLimit => "unknownLimit",
            RecycleDriveState::WouldEmptyOlder => "wouldEmptyOlder",
            RecycleDriveState::NoSafetyFolder => "noSafetyFolder",
            RecycleDriveState::Elevated => "elevated",
            RecycleDriveState::NotOffered => "notOffered",
        }
    }
}

/// `GetDriveTypeW`, as the preflight needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecycleDriveKind {
    Fixed,
    Removable,
    Remote,
    CdRom,
    RamDisk,
    Unknown,
}

/// Everything the preflight knows about one drive. Gathered natively in
/// production and injected in tests; never read from the webview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleDriveFacts {
    /// Display drive, such as `C:`.
    pub drive: String,
    pub kind: RecycleDriveKind,
    /// File system name as Windows reports it, such as `NTFS`.
    pub file_system: String,
    /// `\\?\Volume{…}\` from `GetVolumeNameForVolumeMountPointW`; `None` for
    /// SUBST drives and anything without a volume GUID.
    pub volume_guid: Option<String>,
    /// The volume serial, in the same form as `FileStamp::volume_id`.
    pub volume_id: Option<String>,
    /// HKCU `…\BitBucket\Volume\{GUID}` exists.
    pub bitbucket_key_present: bool,
    /// `NukeOnDelete` from that key (`Some(true)` means the bin is off).
    pub nuke_on_delete: Option<bool>,
    /// `NoRecycleFiles=1` in HKCU or HKLM `…\Policies\Explorer`.
    pub policy_no_recycle_files: bool,
    /// The size limit (`MaxCapacity`, or the `RecycleBinSize` policy), bytes.
    pub max_capacity_bytes: Option<u64>,
    /// Current usage from `SHQueryRecycleBinW`, bytes.
    pub used_bytes: Option<u64>,
    /// The folder a Code Hangar-owned safety folder is created in, on the same
    /// volume: `%LOCALAPPDATA%\CodeHangar\recycle-safety` when that is on this
    /// volume, otherwise the folder holding the target root. `None` refuses
    /// the drive (`noSafetyFolder`).
    pub safety_folder: Option<PathBuf>,
    /// The person's own Recycle Bin folder on this volume
    /// (`<volume root>\$Recycle.Bin\<own SID>`). A file counts as sent only
    /// when one of its names is below it. `None` refuses the drive.
    pub recycle_bin_folder: Option<PathBuf>,
}

/// What a directory entry is, read without following links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecycleEntryKind {
    File,
    Directory,
    /// A link, junction, mount point, cloud placeholder or anything else with
    /// a reparse point. A folder holding one is never sent as one item.
    Other,
}

/// One directory entry for the subtree grouping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleDirEntry {
    pub path: PathBuf,
    pub kind: RecycleEntryKind,
}

/// Where the preflight gets drive facts. The production source reads the
/// system; tests inject tables of facts.
pub trait RecycleFactsSource {
    /// Facts for the drive holding `path`.
    fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts>;

    /// The entries of `dir`, read without following links. Used to decide
    /// which folders are sent whole, at review and again right before the
    /// shell call. The default reads the disk.
    fn list_directory(&self, dir: &Path) -> io::Result<Vec<RecycleDirEntry>> {
        list_directory_no_follow(dir)
    }

    /// The unit sizes are counted in on the drive holding `path`: the larger
    /// of [`RECYCLE_ALLOCATION_UNIT`] and the drive's cluster size. An error
    /// refuses the drive. The default is [`RECYCLE_ALLOCATION_UNIT`].
    fn allocation_unit(&self, path: &Path) -> io::Result<u64> {
        let _ = path;
        Ok(RECYCLE_ALLOCATION_UNIT)
    }
}

/// Read `dir` without following links; any entry with a reparse point is
/// [`RecycleEntryKind::Other`].
pub fn list_directory_no_follow(dir: &Path) -> io::Result<Vec<RecycleDirEntry>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let metadata = std::fs::symlink_metadata(&path)?;
        entries.push(RecycleDirEntry {
            kind: entry_kind(&metadata),
            path,
        });
    }
    Ok(entries)
}

fn entry_kind(metadata: &std::fs::Metadata) -> RecycleEntryKind {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return RecycleEntryKind::Other;
        }
    }
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        RecycleEntryKind::Other
    } else if file_type.is_dir() {
        RecycleEntryKind::Directory
    } else if file_type.is_file() {
        RecycleEntryKind::File
    } else {
        RecycleEntryKind::Other
    }
}

/// The Recycle Bin state of one drive in a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleDrivePreview {
    pub drive: String,
    pub volume_id: Option<String>,
    pub state: RecycleDriveState,
    pub limit_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    /// `WouldEmptyOlder`: about how many bytes of older items Windows would empty.
    pub older_bytes: Option<u64>,
}

/// Whether one shell call hands over a folder or a single file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecycleItemKind {
    File,
    Folder,
}

impl RecycleItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RecycleItemKind::File => "file",
            RecycleItemKind::Folder => "folder",
        }
    }
}

/// One shell call: a maximal clean subtree (a folder whose every entry is
/// ready) or a loose ready file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleItemPlan {
    /// Position in the batch; files point at it through `recycle_item`.
    pub seq: u32,
    /// The drive-form path handed to the shell.
    pub root: PathBuf,
    pub kind: RecycleItemKind,
    pub file_count: u32,
    pub bytes: u64,
}

/// The Recycle Bin part of a preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecyclePlan {
    pub drives: Vec<RecycleDrivePreview>,
    pub items: Vec<RecycleItemPlan>,
    /// Indexes into the input files that stay, with their reasons.
    pub kept: Vec<(usize, KeptReason)>,
    /// One entry per input file: the [`RecycleItemPlan::seq`] it is sent with
    /// (copy it into [`ReviewDeleteFile::recycle_item`]), or `None` when it is
    /// kept or its drive isn't `fits`. The executor refuses a preview with a
    /// ready file that has no item.
    pub file_items: Vec<Option<u32>>,
}

impl RecyclePlan {
    /// True when every drive is `fits` and every input file is either sent
    /// with an item or kept with a reason.
    pub fn is_offerable(&self) -> bool {
        !self.items.is_empty()
            && self
                .drives
                .iter()
                .all(|drive| drive.state == RecycleDriveState::Fits)
            && self.file_items.iter().enumerate().all(|(index, item)| {
                item.is_some() || self.kept.iter().any(|(kept, _)| *kept == index)
            })
    }
}

/// How many bytes the preflight counts for a file of `bytes` logical bytes, in
/// [`RECYCLE_ALLOCATION_UNIT`] units.
pub fn recycle_allocation(bytes: u64) -> u64 {
    recycle_allocation_in(bytes, RECYCLE_ALLOCATION_UNIT)
}

/// [`recycle_allocation`] in `unit`-byte units (never smaller than
/// [`RECYCLE_ALLOCATION_UNIT`]), at least one unit per file.
fn recycle_allocation_in(bytes: u64, unit: u64) -> u64 {
    let unit = unit.max(RECYCLE_ALLOCATION_UNIT);
    bytes.div_ceil(unit).max(1).saturating_mul(unit)
}

/// Preflight and grouping for "Send to the Recycle Bin". Pure over the
/// injected facts; nothing is written.
///
/// While [`RECYCLE_MODE_READY`] is false every drive of the input is
/// `NotOffered`, no item is planned and nothing is kept, so the mode's card
/// stays hidden.
pub fn preview(
    files: &[ReviewDeleteFile],
    target_root: &Path,
    facts: &dyn RecycleFactsSource,
) -> RecyclePlan {
    preview_with_readiness(files, target_root, facts, RECYCLE_MODE_READY)
}

pub(crate) fn preview_with_readiness(
    files: &[ReviewDeleteFile],
    target_root: &Path,
    facts: &dyn RecycleFactsSource,
    ready: bool,
) -> RecyclePlan {
    preview_holding(
        files,
        target_root,
        facts,
        ready,
        &crate::HeldCopyRoots::default(),
    )
}

/// [`preview_with_readiness`], never grouping files into a folder item that
/// is, holds or lies in one of Code Hangar's held copies. The engine refuses
/// any item that overlaps one (`review_delete::refuse_held_copies`), and a
/// held folder can be gone from disk while the journal still holds it, so a
/// folder the disk shows as all ready would be planned again on every check
/// and refused every time (VF-5). Such files go as file items instead.
pub(crate) fn preview_holding(
    files: &[ReviewDeleteFile],
    target_root: &Path,
    facts: &dyn RecycleFactsSource,
    ready: bool,
    held: &crate::HeldCopyRoots,
) -> RecyclePlan {
    let source = facts;
    let mut plan = RecyclePlan {
        file_items: vec![None; files.len()],
        ..RecyclePlan::default()
    };
    let mut volumes: Vec<String> = Vec::new();
    let mut by_volume: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, file) in files.iter().enumerate() {
        let volume = file.stamp.volume_id.clone();
        if !by_volume.contains_key(&volume) {
            volumes.push(volume.clone());
        }
        by_volume.entry(volume).or_default().push(index);
    }

    let mut offered: Vec<usize> = Vec::new();
    let mut limit_by_volume: HashMap<String, VolumeLimits> = HashMap::new();
    for volume in volumes {
        let indexes = &by_volume[&volume];
        let first = &files[indexes[0]];
        let mut drive = RecycleDrivePreview {
            drive: display_drive(&first.path),
            volume_id: Some(volume.clone()),
            state: RecycleDriveState::NotOffered,
            limit_bytes: None,
            used_bytes: None,
            older_bytes: None,
        };
        if !ready {
            plan.drives.push(drive);
            continue;
        }
        let facts = match facts.drive_facts(&first.path) {
            Ok(facts) => facts,
            // Elevated: said as such, not as an unreadable limit (live walk of 13 Nov 2026,
            // run as administrator the card said Windows hadn't set the Recycle Bin up).
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                drive.state = RecycleDriveState::Elevated;
                plan.drives.push(drive);
                continue;
            }
            Err(_) => {
                drive.state = RecycleDriveState::UnknownLimit;
                plan.drives.push(drive);
                continue;
            }
        };
        drive.limit_bytes = facts.max_capacity_bytes;
        drive.used_bytes = facts.used_bytes;
        let (limit, used) = match drive_refusal(&facts, &volume)
            .and_then(|limits| safety_folder_outside(&facts, target_root).map(|()| limits))
        {
            Ok(limits) => limits,
            Err(state) => {
                drive.state = state;
                plan.drives.push(drive);
                continue;
            }
        };
        let (Some(bin), Ok(unit)) = (
            facts.recycle_bin_folder.clone(),
            source.allocation_unit(&first.path),
        ) else {
            drive.state = RecycleDriveState::UnknownLimit;
            plan.drives.push(drive);
            continue;
        };
        let mut batch = 0u64;
        let mut on_drive = Vec::new();
        for &index in indexes {
            let file = &files[index];
            if !is_strictly_inside(&file.path, target_root) {
                // Never offered: the executor only acts below the target.
                continue;
            }
            // A name the shell would read differently (a trailing dot or
            // space, a device name such as `CON`): the file stays with its
            // own reason. A path too long for the shell, or a name too long
            // inside the Recycle Bin (where Windows would delete outright):
            // the file stays as too long.
            if drive_form_len(&file.path) <= RECYCLE_MAX_DRIVE_PATH_CHARS
                && !shell_addresses_exactly(&file.path)
            {
                plan.kept.push((index, KeptReason::NameReadDifferently));
                continue;
            }
            if drive_form_len(&file.path) > RECYCLE_MAX_DRIVE_PATH_CHARS
                || !fits_in_bin(&bin, &file.path, drive_form_len(&file.path))
            {
                plan.kept.push((index, KeptReason::PathTooLong));
                continue;
            }
            let allocation = recycle_allocation_in(file.stamp.bytes, unit);
            if allocation > limit {
                plan.kept.push((index, KeptReason::TooBigForRecycleBin));
                continue;
            }
            batch = batch.saturating_add(allocation);
            on_drive.push(index);
        }
        drive.state = batch_state(limit, used, batch);
        if drive.state == RecycleDriveState::WouldEmptyOlder {
            drive.older_bytes = Some(used.saturating_add(batch).saturating_sub(limit));
        }
        if drive.state == RecycleDriveState::Fits {
            offered.extend(on_drive);
            limit_by_volume.insert(volume, VolumeLimits { limit, unit, bin });
        }
        plan.drives.push(drive);
    }
    group_items(
        files,
        target_root,
        source,
        &offered,
        &limit_by_volume,
        held,
        &mut plan,
    );
    plan
}

/// What the grouping needs to know about a drive that fits.
struct VolumeLimits {
    limit: u64,
    unit: u64,
    bin: PathBuf,
}

/// Refuse a drive from its facts alone, or return its (limit, used) bytes.
fn drive_refusal(
    facts: &RecycleDriveFacts,
    volume_id: &str,
) -> Result<(u64, u64), RecycleDriveState> {
    if facts.volume_id.as_deref() != Some(volume_id) {
        // Facts for another volume (a mount point, a changed drive): nothing
        // about this drive's Recycle Bin can be read.
        return Err(RecycleDriveState::UnknownLimit);
    }
    if facts.kind != RecycleDriveKind::Fixed {
        return Err(RecycleDriveState::Removable);
    }
    if !facts.file_system.eq_ignore_ascii_case("NTFS") {
        return Err(RecycleDriveState::NotNtfs);
    }
    if facts.policy_no_recycle_files {
        return Err(RecycleDriveState::PolicyOff);
    }
    if facts.nuke_on_delete == Some(true) {
        return Err(RecycleDriveState::Off);
    }
    let (Some(limit), Some(used)) = (facts.max_capacity_bytes, facts.used_bytes) else {
        return Err(RecycleDriveState::UnknownLimit);
    };
    if facts.volume_guid.is_none()
        || !facts.bitbucket_key_present
        || facts.nuke_on_delete.is_none()
        || facts.recycle_bin_folder.is_none()
    {
        return Err(RecycleDriveState::UnknownLimit);
    }
    if facts.safety_folder.is_none() {
        return Err(RecycleDriveState::NoSafetyFolder);
    }
    Ok((limit, used))
}

/// The safety folder must be outside the reviewed target: a safety name
/// inside a folder being sent would go to the Recycle Bin with it.
fn safety_folder_outside(
    facts: &RecycleDriveFacts,
    target_root: &Path,
) -> Result<(), RecycleDriveState> {
    match facts.safety_folder.as_deref() {
        Some(folder)
            if path_key(folder) != path_key(target_root)
                && !is_strictly_inside(folder, target_root) =>
        {
            Ok(())
        }
        _ => Err(RecycleDriveState::NoSafetyFolder),
    }
}

fn batch_state(limit: u64, used: u64, batch: u64) -> RecycleDriveState {
    if batch > limit {
        RecycleDriveState::TooBig
    } else if used.saturating_add(batch) > limit {
        RecycleDriveState::WouldEmptyOlder
    } else {
        RecycleDriveState::Fits
    }
}

/// Assign every offered file to an item: its outermost clean ancestor folder
/// strictly below the target root that fits the limit on its own, or itself.
fn group_items(
    files: &[ReviewDeleteFile],
    target_root: &Path,
    facts: &dyn RecycleFactsSource,
    offered: &[usize],
    limit_by_volume: &HashMap<String, VolumeLimits>,
    held: &crate::HeldCopyRoots,
    plan: &mut RecyclePlan,
) {
    let ready: HashMap<String, u64> = offered
        .iter()
        .map(|&index| {
            let unit = limit_by_volume
                .get(&files[index].stamp.volume_id)
                .map_or(RECYCLE_ALLOCATION_UNIT, |limits| limits.unit);
            (
                authority_path_key(&files[index].path),
                recycle_allocation_in(files[index].stamp.bytes, unit),
            )
        })
        .collect();
    let mut grouper = Grouper {
        facts,
        ready: &ready,
        memo: HashMap::new(),
        kinds: HashMap::new(),
    };
    let mut roots: BTreeMap<String, (PathBuf, RecycleItemKind, Vec<usize>)> = BTreeMap::new();
    for &index in offered {
        let file = &files[index];
        let Some(limits) = limit_by_volume.get(&file.stamp.volume_id) else {
            continue;
        };
        let mut chosen = None;
        for dir in ancestors_below(&file.path, target_root) {
            if held.overlaps(&dir) {
                // Never a folder item around or in a held copy (VF-5).
                continue;
            }
            if !grouper.is_plain_directory(&dir) {
                // A link or mount point is never handed to the shell as a
                // folder; the folders below it are still considered.
                continue;
            }
            if let Some(clean) = grouper.clean(&dir) {
                // The folder fits the limit on its own, the shell reads its
                // name exactly, and its deepest file still fits the path
                // limit inside the Recycle Bin; otherwise a folder below it
                // (with a shorter name inside the Recycle Bin) is tried.
                if clean.allocation <= limits.limit
                    && shell_addresses_exactly(&dir)
                    && fits_in_bin(&limits.bin, &dir, clean.deepest)
                {
                    chosen = Some(dir);
                    break;
                }
            }
        }
        let (root, kind) = match chosen {
            Some(dir) => (dir, RecycleItemKind::Folder),
            None => (file.path.clone(), RecycleItemKind::File),
        };
        roots
            .entry(authority_path_key(&root))
            .or_insert_with(|| (root, kind, Vec::new()))
            .2
            .push(index);
    }
    for (seq, (root, kind, members)) in roots.into_values().enumerate() {
        let seq = u32::try_from(seq).unwrap_or(u32::MAX);
        let bytes = members.iter().fold(0u64, |total, &index| {
            total.saturating_add(files[index].stamp.bytes)
        });
        for &index in &members {
            plan.file_items[index] = Some(seq);
        }
        plan.items.push(RecycleItemPlan {
            seq,
            root,
            kind,
            file_count: u32::try_from(members.len()).unwrap_or(u32::MAX),
            bytes,
        });
    }
}

/// A folder whose every entry below is a ready file.
#[derive(Debug, Clone, Copy)]
struct CleanFolder {
    allocation: u64,
    /// Drive-form length of its longest file path, in UTF-16 units.
    deepest: usize,
}

struct Grouper<'a> {
    facts: &'a dyn RecycleFactsSource,
    ready: &'a HashMap<String, u64>,
    memo: HashMap<String, Option<CleanFolder>>,
    /// What each listed entry is, as its parent's listing reported it.
    kinds: HashMap<String, RecycleEntryKind>,
}

impl Grouper<'_> {
    /// True when `dir` is a plain folder (no link, junction or mount point)
    /// according to its parent's no-follow listing.
    fn is_plain_directory(&mut self, dir: &Path) -> bool {
        let key = authority_path_key(dir);
        if !self.kinds.contains_key(&key) {
            let Some(parent) = dir.parent() else {
                return false;
            };
            if let Ok(entries) = self.facts.list_directory(parent) {
                for entry in entries {
                    self.kinds
                        .insert(authority_path_key(&entry.path), entry.kind);
                }
            }
        }
        self.kinds.get(&key) == Some(&RecycleEntryKind::Directory)
    }

    /// `Some` when every entry below `dir` is a ready file (at least one),
    /// with no link, other file or empty folder.
    fn clean(&mut self, dir: &Path) -> Option<CleanFolder> {
        let key = authority_path_key(dir);
        if let Some(known) = self.memo.get(&key) {
            return *known;
        }
        let result = self.evaluate(dir);
        self.memo.insert(key, result);
        result
    }

    fn evaluate(&mut self, dir: &Path) -> Option<CleanFolder> {
        let entries = self.facts.list_directory(dir).ok()?;
        // Every clean subfolder holds at least one file, so any entry here
        // means the folder isn't empty.
        let mut any = false;
        let mut allocation = 0u64;
        let mut deepest = 0usize;
        for entry in entries {
            self.kinds
                .insert(authority_path_key(&entry.path), entry.kind);
            match entry.kind {
                RecycleEntryKind::File => {
                    let bytes = *self.ready.get(&authority_path_key(&entry.path))?;
                    allocation = allocation.saturating_add(bytes);
                    deepest = deepest.max(drive_form_len(&entry.path));
                }
                RecycleEntryKind::Directory => {
                    let child = self.clean(&entry.path)?;
                    allocation = allocation.saturating_add(child.allocation);
                    deepest = deepest.max(child.deepest);
                }
                RecycleEntryKind::Other => return None,
            }
            any = true;
        }
        any.then_some(CleanFolder {
            allocation,
            deepest,
        })
    }
}

/// Every file below `root` (recursively), as path keys, when the subtree is
/// still clean: no link or other reparse entry and no empty folder. `None`
/// otherwise.
fn enumerate_clean_subtree(facts: &dyn RecycleFactsSource, root: &Path) -> Option<Vec<String>> {
    fn walk(facts: &dyn RecycleFactsSource, dir: &Path, out: &mut Vec<String>) -> Option<()> {
        let before = out.len();
        for entry in facts.list_directory(dir).ok()? {
            match entry.kind {
                RecycleEntryKind::File => out.push(authority_path_key(&entry.path)),
                RecycleEntryKind::Directory => walk(facts, &entry.path, out)?,
                RecycleEntryKind::Other => return None,
            }
        }
        (out.len() > before).then_some(())
    }
    let mut out = Vec::new();
    walk(facts, root, &mut out)?;
    Some(out)
}

/// Ancestors of `path` strictly below `root`, outermost first.
fn ancestors_below(path: &Path, root: &Path) -> Vec<PathBuf> {
    let mut ancestors: Vec<PathBuf> = path
        .ancestors()
        .skip(1)
        .take_while(|ancestor| is_strictly_inside_authority(ancestor, root))
        .map(Path::to_path_buf)
        .collect();
    ancestors.reverse();
    ancestors
}

/// A case-insensitive comparison key: drive-form, backslashes, no trailing
/// separator, lowercase.
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.trim_end_matches('\\').to_lowercase()
}

/// Exact authority key for a path that may live below an NTFS directory with
/// case sensitivity enabled. The drive letter and separator spelling are not
/// object identity, but every later component keeps its exact case. Folding
/// those components can merge real siblings such as `Foo` and `foo` and hand
/// an unreviewed subtree to the shell.
fn authority_path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let trimmed = text.trim_end_matches('\\');
    if trimmed.len() >= 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        format!("{}{}", trimmed[..1].to_ascii_uppercase(), &trimmed[1..])
    } else {
        trimmed.to_string()
    }
}

fn is_strictly_inside_authority(path: &Path, root: &Path) -> bool {
    let path = authority_path_key(path);
    let root = authority_path_key(root);
    path.len() > root.len() + 1 && path.starts_with(&root) && path.as_bytes()[root.len()] == b'\\'
}

fn is_strictly_inside(path: &Path, root: &Path) -> bool {
    let path = path_key(path);
    let root = path_key(root);
    path.len() > root.len() + 1 && path.starts_with(&root) && path.as_bytes()[root.len()] == b'\\'
}

/// The drive-form path (`C:\…`) the shell is given.
pub fn drive_form_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 2
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && rest.as_bytes()[1] == b':' =>
        {
            PathBuf::from(rest)
        }
        _ => path.to_path_buf(),
    }
}

fn drive_form_len(path: &Path) -> usize {
    let path = drive_form_path(path);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        path.as_os_str().encode_wide().count()
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().encode_utf16().count()
    }
}

fn utf16_len(text: &std::ffi::OsStr) -> usize {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        text.encode_wide().count()
    }
    #[cfg(not(windows))]
    {
        text.to_string_lossy().encode_utf16().count()
    }
}

/// True when the name inside the Recycle Bin of the deepest file of an item
/// rooted at `item_root` fits [`RECYCLE_MAX_DRIVE_PATH_CHARS`]. The item
/// itself becomes `<bin folder>\$R` + six characters + its extension, and
/// every file below it keeps its relative path. A name longer than that makes
/// Windows ask to delete outright, which the shell's no-UI mode accepts, so
/// such an item is never handed to the shell.
fn fits_in_bin(bin_folder: &Path, item_root: &Path, deepest_file_len: usize) -> bool {
    let extension = item_root
        .extension()
        .map_or(0, |extension| 1 + utf16_len(extension));
    let below_root = deepest_file_len.saturating_sub(drive_form_len(item_root));
    drive_form_len(bin_folder)
        .saturating_add(1 + RECYCLE_BIN_ITEM_NAME_CHARS)
        .saturating_add(extension)
        .saturating_add(below_root)
        <= RECYCLE_MAX_DRIVE_PATH_CHARS
}

/// True when the shell acts on exactly the object this path names: a plain
/// drive-form path (`X:\…`) whose every component Windows keeps as written
/// (no trailing dot or space, no device name such as `CON` or `NUL`, no `/`,
/// stream `:`, wildcard or control character, no `.`/`..`), and which
/// `GetFullPathNameW` returns unchanged. Code Hangar opens `\\?\` paths, the
/// shell doesn't: for any other name the two could be different files
/// (`a.` would be sent as `a`).
pub(crate) fn shell_addresses_exactly(path: &Path) -> bool {
    let form = drive_form_path(path);
    let Some(text) = form.to_str() else {
        return false;
    };
    let bytes = text.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return false;
    }
    if !text[3..].split('\\').all(component_is_plain) {
        return false;
    }
    full_path_round_trips(&form)
}

fn component_is_plain(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." || name.ends_with(['.', ' ']) {
        return false;
    }
    if name
        .chars()
        .any(|c| c < ' ' || matches!(c, '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return false;
    }
    !is_device_name(name)
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0`–`COM9` and
/// `LPT0`–`LPT9` (also with superscript digits), with or without an
/// extension or trailing spaces before it.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut chars = upper.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let rest: Vec<char> = chars.collect();
    (prefix == "COM" || prefix == "LPT")
        && rest.len() == 1
        && matches!(rest[0], '0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')
}

#[cfg(windows)]
fn full_path_round_trips(form: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::GetFullPathNameW;
    let input: Vec<u16> = form
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buffer = vec![0u16; input.len() + 16];
    let written = unsafe {
        GetFullPathNameW(
            input.as_ptr(),
            buffer.len() as u32,
            buffer.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    } as usize;
    written != 0 && written < buffer.len() && buffer[..written] == input[..input.len() - 1]
}

#[cfg(not(windows))]
fn full_path_round_trips(_form: &Path) -> bool {
    true
}

fn display_drive(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        format!("{}:", (bytes[0] as char).to_ascii_uppercase())
    } else {
        String::new()
    }
}

/// Project-relative display text of `path` below `root`.
fn relative_text(root: &Path, path: &Path) -> String {
    if is_strictly_inside(path, root) {
        let skip = drive_form_path(root).components().count();
        let rest: PathBuf = drive_form_path(path).components().skip(skip).collect();
        if !rest.as_os_str().is_empty() {
            return rest.to_string_lossy().to_string();
        }
    }
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// Where one file is after a shell call, from all the names of its FileId.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileWhereabouts {
    /// A name under the person's own Recycle Bin folder (that name), and none
    /// at the original path.
    InBin(PathBuf),
    /// Still at its original path, and not in the Recycle Bin.
    AtOriginal,
    /// Only the safety name is left: Windows deleted the original outright.
    OnlyNet,
    /// Anything else. The safety name stays and the send stays unresolved.
    Unclear(String),
}

/// Classify one file by every current name of its FileId. Pure.
pub(crate) fn classify_names(
    names: &[PathBuf],
    original: &Path,
    net: Option<&Path>,
    bin_folder: Option<&Path>,
) -> FileWhereabouts {
    // This first pass is deliberately spelling-tolerant: FileId names can use
    // the extended prefix and different case on an ordinary Windows directory.
    // `locate` follows this structural classification with exact native object
    // checks for the original, safety and Recycle Bin directory authorities.
    let original_key = path_key(original);
    let net_key = net.map(path_key);
    let mut in_bin = None;
    let mut at_original = false;
    let mut net_present = false;
    let mut elsewhere = 0usize;
    for name in names {
        let key = path_key(name);
        if key == original_key {
            at_original = true;
        } else if net_key.as_deref() == Some(key.as_str()) {
            net_present = true;
        } else if bin_folder.is_some_and(|bin| is_strictly_inside(name, bin)) {
            in_bin.get_or_insert_with(|| drive_form_path(name));
        } else {
            elsewhere += 1;
        }
    }
    if elsewhere > 0 {
        return FileWhereabouts::Unclear(format!(
            "the file has {elsewhere} name(s) outside the project, the Recycle Bin and the safety folder"
        ));
    }
    match (in_bin, at_original) {
        (Some(name), false) => FileWhereabouts::InBin(name),
        (None, true) => FileWhereabouts::AtOriginal,
        (None, false) if net_present => FileWhereabouts::OnlyNet,
        (None, false) => {
            FileWhereabouts::Unclear("the file has no name Code Hangar can account for".to_string())
        }
        (Some(_), true) => FileWhereabouts::Unclear(
            "the file is both in the project and in the Recycle Bin".to_string(),
        ),
    }
}

/// What the shell reported for one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellRecycleOutcome {
    /// The call's HRESULT (0 on success): the first failure of creating the
    /// shell item, setting up the operation or `PerformOperations`.
    pub return_code: i32,
    /// `GetAnyOperationsAborted`.
    pub any_operations_aborted: bool,
    /// Windows announced a delete that wouldn't go to the Recycle Bin and
    /// the progress sink cancelled it.
    pub outright_delete_refused: bool,
}

impl ShellRecycleOutcome {
    /// A call that did nothing and failed with `return_code`.
    pub fn failed(return_code: i32) -> Self {
        Self {
            return_code,
            any_operations_aborted: true,
            outright_delete_refused: false,
        }
    }
}

/// `HRESULT_FROM_WIN32(ERROR_ACCESS_DENIED)`.
pub const SHELL_E_ACCESS_DENIED: i32 = 0x8007_0005_u32 as i32;

/// `HRESULT_FROM_WIN32(ERROR_TIMEOUT)`: Code Hangar stopped waiting for the
/// shell. The call may still be running on its own thread, so a file still at
/// its original name is not proved to have stayed.
pub const SHELL_E_TIMEOUT: i32 = 0x8007_05B4_u32 as i32;

/// Process-local authority for the short interval between releasing the
/// executor's share-zero handles and asking the pathname-based Windows Shell
/// to recycle the item. It deliberately carries full native write times and
/// reviewed content digests without changing the durable [`FileStamp`] wire
/// format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellHandoffAuthority {
    root_stamp: FileStamp,
    root_modified_100ns: u64,
    kind: RecycleItemKind,
    files: Vec<ShellFileAuthority>,
    tree: Vec<ShellTreeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ShellFileAuthority {
    /// Empty for a single-file item; otherwise exact-case relative to root.
    relative: PathBuf,
    stamp: FileStamp,
    modified_100ns: u64,
    blake3: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ShellTreeEntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ShellTreeEntry {
    relative: PathBuf,
    kind: ShellTreeEntryKind,
}

#[cfg(windows)]
fn direct_tree_entries(root: &Path) -> Option<Vec<ShellTreeEntry>> {
    use crate::bound_fs::BoundDirectory;

    fn walk(root: &Path, directory: &Path, out: &mut Vec<ShellTreeEntry>) -> Option<()> {
        let bound = BoundDirectory::open_for_delete(directory).ok()?;
        let before = bound.current_ephemeral_stamp().ok()?;
        let entries = std::fs::read_dir(directory)
            .ok()?
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let mut children = Vec::new();
        for entry in entries {
            let kind = entry.file_type().ok()?;
            if kind.is_symlink() {
                return None;
            }
            let path = entry.path();
            let relative = path.strip_prefix(root).ok()?.to_path_buf();
            if kind.is_file() {
                out.push(ShellTreeEntry {
                    relative,
                    kind: ShellTreeEntryKind::File,
                });
            } else if kind.is_dir() {
                out.push(ShellTreeEntry {
                    relative: relative.clone(),
                    kind: ShellTreeEntryKind::Directory,
                });
                children.push(path);
            } else {
                return None;
            }
        }
        if bound.current_ephemeral_stamp().ok()? != before {
            return None;
        }
        drop(bound);
        for child in children {
            walk(root, &child, out)?;
        }
        Some(())
    }

    let mut entries = Vec::new();
    walk(root, root, &mut entries)?;
    entries.sort();
    Some(entries)
}

#[cfg(windows)]
fn directory_ephemeral_stamp(path: &Path) -> Option<(FileStamp, u64)> {
    crate::bound_fs::BoundDirectory::open_for_delete(path)
        .ok()?
        .current_ephemeral_stamp()
        .ok()
}

#[cfg(windows)]
fn shell_file_matches(root: &Path, expected: &ShellFileAuthority) -> bool {
    let path = if expected.relative.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(&expected.relative)
    };
    crate::bound_fs::inspect_ephemeral_file_evidence(&path).is_ok_and(|actual| {
        actual.stamp == expected.stamp
            && actual.modified_100ns == expected.modified_100ns
            && actual.blake3 == expected.blake3
    })
}

#[cfg(windows)]
fn shell_authority_matches(root: &Path, expected: &ShellHandoffAuthority) -> bool {
    match expected.kind {
        RecycleItemKind::File => {
            expected.files.len() == 1
                && expected.files[0].relative.as_os_str().is_empty()
                && shell_file_matches(root, &expected.files[0])
                && shell_file_matches(root, &expected.files[0])
        }
        RecycleItemKind::Folder => {
            if directory_ephemeral_stamp(root)
                != Some((expected.root_stamp.clone(), expected.root_modified_100ns))
            {
                return false;
            }
            if direct_tree_entries(root).as_ref() != Some(&expected.tree)
                || !expected
                    .files
                    .iter()
                    .all(|file| shell_file_matches(root, file))
                || direct_tree_entries(root).as_ref() != Some(&expected.tree)
            {
                return false;
            }
            directory_ephemeral_stamp(root)
                == Some((expected.root_stamp.clone(), expected.root_modified_100ns))
        }
    }
}

#[cfg(all(test, windows))]
fn current_shell_authority(root: &Path) -> Option<ShellHandoffAuthority> {
    let (root_stamp, is_directory) = match direct_local_path_presence(root) {
        DirectLocalPathPresence::Present {
            stamp,
            is_directory,
        } => (stamp, is_directory),
        _ => return None,
    };
    if !is_directory {
        let file = crate::bound_fs::inspect_ephemeral_file_evidence(root).ok()?;
        return Some(ShellHandoffAuthority {
            root_stamp: file.stamp.clone(),
            root_modified_100ns: file.modified_100ns,
            kind: RecycleItemKind::File,
            files: vec![ShellFileAuthority {
                relative: PathBuf::new(),
                stamp: file.stamp,
                modified_100ns: file.modified_100ns,
                blake3: file.blake3,
            }],
            tree: Vec::new(),
        });
    }
    let (checked_root, root_modified_100ns) = directory_ephemeral_stamp(root)?;
    if checked_root != root_stamp {
        return None;
    }
    let tree = direct_tree_entries(root)?;
    let files = tree
        .iter()
        .filter(|entry| entry.kind == ShellTreeEntryKind::File)
        .map(|entry| entry.relative.clone())
        .map(|relative| {
            let evidence =
                crate::bound_fs::inspect_ephemeral_file_evidence(&root.join(&relative)).ok()?;
            Some(ShellFileAuthority {
                relative,
                stamp: evidence.stamp,
                modified_100ns: evidence.modified_100ns,
                blake3: evidence.blake3,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ShellHandoffAuthority {
        root_stamp,
        root_modified_100ns,
        kind: RecycleItemKind::Folder,
        files,
        tree,
    })
}

/// The one seam to the Windows shell. The production implementation
/// ([`NativeShellRecycler`]) runs one `IFileOperation::DeleteItem` with
/// `FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_NO_UI |
/// FOF_NO_CONNECTED_ELEMENTS` and a progress sink whose `PreDeleteItem`
/// cancels the call unless Windows says the item goes to the Recycle Bin
/// (`TSF_DELETE_RECYCLE_IF_POSSIBLE`), on a dedicated apartment-threaded
/// thread, never on an async pool thread, and never while Code Hangar runs
/// elevated. Tests use fakes that rename into a fake `$Recycle.Bin`, delete
/// outright, or do nothing.
///
/// The outcome of a call is never trusted by itself: every file is classified
/// afterwards by all the names of its FileId, and the safety names stay the
/// second line of defence against an outright delete.
pub trait ShellRecycler: Send + Sync {
    /// Ask Windows to recycle `item_root`, but only while the exact native
    /// object at that name is still `expected`. Production rechecks this
    /// authority in the shell worker and again from `PreDeleteItem`; test
    /// implementations receive the same contract.
    fn send_to_recycle_bin(
        &self,
        item_root: &Path,
        authority: &ShellHandoffAuthority,
    ) -> ShellRecycleOutcome;
}

/// Run "Send to the Recycle Bin" with the drive facts read from this system.
/// Blocking; Stop is read from `watcher.cancelled()` between items.
///
/// Refuses while [`RECYCLE_MODE_READY`] is false, before touching the journal,
/// the disk or the shell.
pub fn execute(
    conn: &Connection,
    authority: ReviewDeleteAuthority,
    request: ReviewDeleteRequest<'_>,
    shell: &dyn ShellRecycler,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
    let facts = NativeRecycleFacts::new(&request.preview.target_root);
    execute_with_readiness(
        conn,
        authority,
        request,
        shell,
        &facts,
        watcher,
        RECYCLE_MODE_READY,
    )
}

/// [`execute`] with an explicit facts source (the API layer passes the same
/// source it reviewed with). Also refuses while [`RECYCLE_MODE_READY`] is false.
pub fn execute_with_facts(
    conn: &Connection,
    authority: ReviewDeleteAuthority,
    request: ReviewDeleteRequest<'_>,
    shell: &dyn ShellRecycler,
    facts: &dyn RecycleFactsSource,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
    execute_with_readiness(
        conn,
        authority,
        request,
        shell,
        facts,
        watcher,
        RECYCLE_MODE_READY,
    )
}

fn execute_with_readiness(
    conn: &Connection,
    authority: ReviewDeleteAuthority,
    request: ReviewDeleteRequest<'_>,
    shell: &dyn ShellRecycler,
    facts: &dyn RecycleFactsSource,
    watcher: &dyn MutationWatcher,
    ready: bool,
) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
    check_authority(&authority, &request)?;
    if request.preview.mode != ReviewDeleteMode::RecycleBin {
        return Err(ReviewDeleteError::AuthorityMismatch);
    }
    if !ready {
        return Err(ReviewDeleteError::RecycleNotOffered);
    }
    crate::review_delete::refuse_held_copies(conn, request.preview)?;
    run_send(conn, &request, shell, facts, watcher)
}

#[cfg(not(windows))]
fn run_send(
    conn: &Connection,
    request: &ReviewDeleteRequest<'_>,
    shell: &dyn ShellRecycler,
    facts: &dyn RecycleFactsSource,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
    let _ = (conn, request, shell, facts, watcher);
    Err(ReviewDeleteError::NotAvailable)
}

#[cfg(windows)]
fn run_send(
    conn: &Connection,
    request: &ReviewDeleteRequest<'_>,
    shell: &dyn ShellRecycler,
    facts: &dyn RecycleFactsSource,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
    send::run(conn, request, shell, facts, watcher)
}

/// Per-volume context the executor proved before its first write.
#[derive(Debug, Clone)]
struct VolumeContext {
    safety_parent: PathBuf,
    bin_folder: PathBuf,
    /// Size unit of this drive (see [`RecycleFactsSource::allocation_unit`]).
    unit: u64,
    /// Recycle Bin usage when the send started.
    used_at_start: u64,
}

/// Every structural and preflight check, before any write. Anything wrong
/// refuses the whole send with [`ReviewDeleteError::RecycleNotOffered`].
fn validate_send(
    preview: &crate::review_delete::ReviewDeletePreview,
    facts: &dyn RecycleFactsSource,
) -> Result<HashMap<String, VolumeContext>, ReviewDeleteError> {
    let refuse = || ReviewDeleteError::RecycleNotOffered;
    if preview.ready.is_empty() || preview.recycle_items.is_empty() {
        return Err(refuse());
    }
    let mut items: HashMap<u32, &RecycleItemPlan> = HashMap::new();
    for item in &preview.recycle_items {
        if items.insert(item.seq, item).is_some()
            || !is_strictly_inside_authority(&item.root, &preview.target_root)
            || drive_form_len(&item.root) > RECYCLE_MAX_DRIVE_PATH_CHARS
            || !shell_addresses_exactly(&item.root)
        {
            return Err(refuse());
        }
    }
    // Item roots never overlap: no root is inside (or equal to) another.
    let mut keys: Vec<String> = preview
        .recycle_items
        .iter()
        .map(|item| authority_path_key(&item.root))
        .collect();
    keys.sort();
    for pair in keys.windows(2) {
        if pair[1] == pair[0]
            || (pair[1].starts_with(&pair[0]) && pair[1].as_bytes()[pair[0].len()] == b'\\')
        {
            return Err(refuse());
        }
    }
    let mut members: HashMap<u32, (u32, u64)> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    for file in &preview.ready {
        let Some(item) = file.recycle_item.and_then(|seq| items.get(&seq)) else {
            return Err(refuse());
        };
        let inside = match item.kind {
            RecycleItemKind::File => {
                authority_path_key(&file.path) == authority_path_key(&item.root)
            }
            RecycleItemKind::Folder => is_strictly_inside_authority(&file.path, &item.root),
        };
        if !inside
            || !seen.insert(authority_path_key(&file.path))
            || drive_form_len(&file.path) > RECYCLE_MAX_DRIVE_PATH_CHARS
            || !shell_addresses_exactly(&file.path)
        {
            return Err(refuse());
        }
        let entry = members.entry(item.seq).or_default();
        entry.0 = entry.0.saturating_add(1);
        entry.1 = entry.1.saturating_add(file.stamp.bytes);
    }
    for item in &preview.recycle_items {
        if members.get(&item.seq) != Some(&(item.file_count, item.bytes))
            || (item.kind == RecycleItemKind::File && item.file_count != 1)
        {
            return Err(refuse());
        }
    }
    // Fresh facts: the drive must still fit the whole batch now, and every
    // file's name inside the Recycle Bin must still fit the path limit.
    let mut by_volume: BTreeMap<String, Vec<&ReviewDeleteFile>> = BTreeMap::new();
    for file in &preview.ready {
        by_volume
            .entry(file.stamp.volume_id.clone())
            .or_default()
            .push(file);
    }
    for volume in by_volume.keys() {
        let reviewed_fits = preview.recycle_drives.iter().any(|drive| {
            drive.volume_id.as_deref() == Some(volume.as_str())
                && drive.state == RecycleDriveState::Fits
        });
        if !reviewed_fits {
            return Err(refuse());
        }
    }
    let mut contexts = HashMap::new();
    for (volume, on_volume) in by_volume {
        let sample = on_volume[0].path.as_path();
        let source = facts;
        let facts = source.drive_facts(sample).map_err(|_| refuse())?;
        let (limit, used) = drive_refusal(&facts, &volume).map_err(|_| refuse())?;
        let unit = source.allocation_unit(sample).map_err(|_| refuse())?;
        let mut batch = 0u64;
        let mut largest = 0u64;
        for file in &on_volume {
            let allocation = recycle_allocation_in(file.stamp.bytes, unit);
            batch = batch.saturating_add(allocation);
            largest = largest.max(allocation);
        }
        if largest > limit || batch_state(limit, used, batch) != RecycleDriveState::Fits {
            return Err(refuse());
        }
        safety_folder_outside(&facts, &preview.target_root).map_err(|_| refuse())?;
        let (Some(safety_parent), Some(bin_folder)) = (
            facts.safety_folder.clone(),
            facts.recycle_bin_folder.clone(),
        ) else {
            return Err(refuse());
        };
        for file in &on_volume {
            let Some(item) = file.recycle_item.and_then(|seq| items.get(&seq)) else {
                return Err(refuse());
            };
            if !fits_in_bin(&bin_folder, &item.root, drive_form_len(&file.path)) {
                return Err(refuse());
            }
        }
        contexts.insert(
            volume,
            VolumeContext {
                safety_parent,
                bin_folder,
                unit,
                used_at_start: used,
            },
        );
    }
    Ok(contexts)
}

#[cfg(windows)]
mod send {
    use super::*;
    use crate::bound_fs::{
        is_in_use_error, open_by_file_id, path_names_live_file, remove_net_name_keeping,
        rename_back_no_replace, same_direct_local_directory, BoundDirectory, ExclusiveBoundFile,
        FileIdLookup, OwnedDirectory,
    };
    use crate::progress::{MutationPhase, MutationStep};
    use crate::review_delete::{
        RecyclePutBack, ReviewDeleteFailed, ReviewDeleteFailedReason, ReviewDeleteKept,
        ReviewDeleteOperationStatus, ReviewDeletePreview,
    };
    use crate::{FileStamp, SpaceEffectStage};
    use rusqlite::params;

    /// Test-only hook type: run with the item's `seq` right after its shell call.
    #[cfg(test)]
    pub(super) type AfterShellHook = Box<dyn FnMut(u32)>;

    #[cfg(test)]
    thread_local! {
        /// Test-only crash points: the executor panics right after the named
        /// step, as a process kill would stop it there.
        pub(super) static CRASH_AFTER: std::cell::Cell<Option<&'static str>> =
            const { std::cell::Cell::new(None) };
        /// Test-only hook run right after the shell call of each item, before
        /// anything is classified (to change the disk as Windows or the
        /// person could while the batch runs).
        pub(super) static AFTER_SHELL: std::cell::RefCell<Option<AfterShellHook>> =
            const { std::cell::RefCell::new(None) };
    }

    fn crash_point(_name: &'static str) {
        #[cfg(test)]
        CRASH_AFTER.with(|point| {
            if point.get() == Some(_name) {
                panic!("simulated crash after {_name}");
            }
        });
    }

    fn after_shell(_seq: u32) {
        #[cfg(test)]
        AFTER_SHELL.with(|hook| {
            if let Some(hook) = hook.borrow_mut().as_mut() {
                hook(_seq);
            }
        });
    }

    struct Row<'a> {
        item_id: i64,
        file: &'a ReviewDeleteFile,
    }

    struct Netted {
        item_id: i64,
        link_id: i64,
        net_path: PathBuf,
    }

    /// A file proved in the Recycle Bin whose safety name is kept until the
    /// whole batch has run.
    struct SentFile {
        item_id: i64,
        link_id: i64,
        net_path: PathBuf,
        path: PathBuf,
        stamp: FileStamp,
        bin_folder: PathBuf,
        item_label: String,
    }

    #[derive(Default)]
    struct Tally {
        kept: Vec<ReviewDeleteKept>,
        failed: Vec<ReviewDeleteFailed>,
        done_files: u64,
        done_bytes: u64,
        sent_items: u32,
        unknown: bool,
        stop: bool,
        put_back: Option<RecyclePutBack>,
        sent_paths: Vec<PathBuf>,
        sent_files: Vec<SentFile>,
        /// Bytes (in drive units) sent so far, by volume.
        sent_allocation: HashMap<String, u64>,
        /// Entries Windows sent with a folder that weren't reviewed files.
        unreviewed_in_bin: Vec<PathBuf>,
    }

    impl Tally {
        fn count_put_back(&mut self, item: String) {
            match self.put_back.as_mut() {
                Some(put_back) => put_back.count += 1,
                None => {
                    self.put_back = Some(RecyclePutBack {
                        item,
                        count: 1,
                        sent_before: self.sent_items,
                    })
                }
            }
        }
    }

    fn now() -> String {
        chrono::Utc::now().to_rfc3339()
    }

    fn conflict(what: &str) -> ReviewDeleteError {
        ReviewDeleteError::Io(io::Error::other(format!(
            "the journal changed while {what}; nothing more was sent"
        )))
    }

    /// Compare-and-set one file row.
    pub(super) fn set_status(
        conn: &Connection,
        item_id: i64,
        from: &[RecycleItemStatus],
        to: RecycleItemStatus,
    ) -> Result<(), ReviewDeleteError> {
        let mut changed = 0;
        for status in from {
            changed += conn.execute(
                "UPDATE operation_item SET status = ?3 WHERE id = ?1 AND status = ?2",
                params![item_id, status.as_str(), to.as_str()],
            )?;
            if changed > 0 {
                break;
            }
        }
        if changed == 1 {
            Ok(())
        } else {
            Err(conflict("a file's step was recorded"))
        }
    }

    pub(super) fn set_detail(
        conn: &Connection,
        item_id: i64,
        reason: Option<&str>,
        detail: Option<&str>,
    ) -> Result<(), ReviewDeleteError> {
        conn.execute(
            "UPDATE operation_item
             SET reason_code = COALESCE(?2, reason_code), detail = COALESCE(?3, detail)
             WHERE id = ?1",
            params![item_id, reason, detail],
        )?;
        Ok(())
    }

    pub(super) fn set_link_status(
        conn: &Connection,
        link_id: i64,
        status: RecycleSafetyLinkStatus,
    ) -> Result<(), ReviewDeleteError> {
        conn.execute(
            "UPDATE recycle_safety_link SET status = ?2, updated_at = ?3
             WHERE id = ?1 AND status = 'created'",
            params![link_id, status.as_str(), now()],
        )?;
        Ok(())
    }

    /// Remove a safety name after its file was proved elsewhere. `keeper` is
    /// the file's other name that must survive: it has to open to the same
    /// FileId and not be delete-pending, before and while the safety name is
    /// removed. Returns true when the safety name is gone (removed now, or
    /// never made).
    pub(super) fn drop_net_name(
        conn: &Connection,
        link_id: i64,
        net_path: &Path,
        stamp: &FileStamp,
        keeper: &Path,
    ) -> Result<bool, ReviewDeleteError> {
        let gone = match direct_local_path_presence(net_path) {
            DirectLocalPathPresence::Absent => true,
            DirectLocalPathPresence::Present { .. } => {
                remove_net_name_keeping(net_path, stamp, keeper).is_ok()
            }
            DirectLocalPathPresence::Ambiguous(_) => false,
        };
        if gone {
            set_link_status(conn, link_id, RecycleSafetyLinkStatus::Removed)?;
        }
        Ok(gone)
    }

    /// Where one file is, from all the names of its FileId, counting a name
    /// in the Recycle Bin or at the original path only while it opens to the
    /// same FileId and isn't delete-pending (a delete-pending name vanishes as
    /// soon as its last handle closes).
    pub(super) fn locate(
        hint: &Path,
        stamp: &FileStamp,
        original: &Path,
        net: &Path,
        bin_folder: Option<&Path>,
    ) -> FileWhereabouts {
        let found = match open_by_file_id(hint, stamp) {
            FileIdLookup::Found { names } => {
                classify_names(&names, original, Some(net), bin_folder)
            }
            FileIdLookup::NotFoundOnVolume => FileWhereabouts::Unclear(
                "the file no longer exists under any name, not even its safety name".to_string(),
            ),
            FileIdLookup::Unknown(why) => FileWhereabouts::Unclear(why),
        };
        match found {
            FileWhereabouts::InBin(name) => {
                if !path_names_live_file(&name, stamp) {
                    return FileWhereabouts::Unclear(
                        "the file's name in the Recycle Bin is delete-pending or can't be opened"
                            .to_string(),
                    );
                }
                let Some(bin_folder) = bin_folder else {
                    return FileWhereabouts::Unclear(
                        "the file's Recycle Bin directory authority is unavailable".to_string(),
                    );
                };
                let name = drive_form_path(&name);
                let bin_folder = drive_form_path(bin_folder);
                let bin_depth = bin_folder.components().count();
                let candidate_bin: PathBuf = name.components().take(bin_depth).collect();
                if !is_strictly_inside(&name, &bin_folder)
                    || !same_direct_local_directory(&candidate_bin, &bin_folder).unwrap_or(false)
                {
                    return FileWhereabouts::Unclear(
                        "the file's name isn't below the exact reviewed Recycle Bin directory"
                            .to_string(),
                    );
                }
                FileWhereabouts::InBin(name)
            }
            FileWhereabouts::AtOriginal if !path_names_live_file(original, stamp) => {
                FileWhereabouts::Unclear(
                    "the file's original name is delete-pending or can't be opened".to_string(),
                )
            }
            FileWhereabouts::OnlyNet if !path_names_live_file(net, stamp) => {
                FileWhereabouts::Unclear(
                    "the file's safety name is delete-pending or can't be opened".to_string(),
                )
            }
            other => other,
        }
    }

    fn journal(
        conn: &Connection,
        preview: &ReviewDeletePreview,
        acknowledged: bool,
        link_hold_pass: Option<&crate::review_delete::LinkHoldPassRecord>,
    ) -> Result<(i64, Vec<i64>), ReviewDeleteError> {
        let mut record = preview.plan_record(acknowledged)?;
        record.link_hold_pass = link_hold_pass.cloned();
        let plan_json = serde_json::to_string(&record)
            .map_err(|error| ReviewDeleteError::Io(io::Error::other(error.to_string())))?;
        let transaction = conn.unchecked_transaction()?;
        let stamp = now();
        transaction.execute(
            "INSERT INTO operation(kind, status, plan_json, target_node_id, target_fingerprint,
                                   backup_id, created_at, started_at)
             VALUES (?1, 'executing', ?2, ?3, ?4, NULL, ?5, ?5)",
            params![
                ReviewDeleteMode::RecycleBin.operation_kind(),
                plan_json,
                preview.target_node_id,
                preview.target_fingerprint,
                stamp,
            ],
        )?;
        let operation_id = transaction.last_insert_rowid();
        let mut ids = Vec::with_capacity(preview.ready.len());
        for file in &preview.ready {
            transaction.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, bytes,
                    expected_volume_id, expected_file_id, expected_blake3,
                    expected_modified_unix_seconds, status, item_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'planned', ?9)",
                params![
                    operation_id,
                    ITEM_ACTION_RECYCLE_FILE,
                    file.path.to_string_lossy(),
                    i64::try_from(file.stamp.bytes).unwrap_or(i64::MAX),
                    file.stamp.volume_id,
                    file.stamp.file_id,
                    file.blake3,
                    file.stamp.modified_unix_seconds,
                    file.recycle_item,
                ],
            )?;
            ids.push(transaction.last_insert_rowid());
        }
        for kept in &preview.kept {
            transaction.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, status, reason_code)
                 VALUES (?1, ?2, ?3, 'kept', ?4)",
                params![
                    operation_id,
                    ITEM_ACTION_RECYCLE_FILE,
                    kept.path.to_string_lossy(),
                    kept.reason.as_str(),
                ],
            )?;
        }
        transaction.commit()?;
        Ok((operation_id, ids))
    }

    pub(super) fn run(
        conn: &Connection,
        request: &ReviewDeleteRequest<'_>,
        shell: &dyn ShellRecycler,
        facts: &dyn RecycleFactsSource,
        watcher: &dyn MutationWatcher,
    ) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
        let preview = request.preview;
        let contexts = validate_send(preview, facts)?;
        let (operation_id, ids) = journal(
            conn,
            preview,
            request.acknowledged,
            request.link_hold_pass.as_ref(),
        )?;

        let mut by_item: BTreeMap<u32, Vec<Row<'_>>> = BTreeMap::new();
        for (file, item_id) in preview.ready.iter().zip(ids) {
            if let Some(seq) = file.recycle_item {
                by_item.entry(seq).or_default().push(Row { item_id, file });
            }
        }
        let mut items: Vec<&RecycleItemPlan> = preview.recycle_items.iter().collect();
        items.sort_by_key(|item| item.seq);

        let total_files = preview.ready.len() as u64;
        let total_bytes = preview.ready_bytes();
        let mut tally = Tally::default();
        let mut nets: HashMap<String, OwnedDirectory> = HashMap::new();
        let mut stopped = false;
        for item in items {
            if tally.stop {
                break;
            }
            if watcher.cancelled() {
                stopped = true;
                break;
            }
            watcher.step(&MutationStep {
                phase: MutationPhase::Recycle,
                done_items: tally.done_files,
                total_items: total_files,
                done_bytes: tally.done_bytes,
                total_bytes,
                current: relative_text(&preview.target_root, &item.root),
            });
            let rows = by_item.remove(&item.seq).unwrap_or_default();
            send_item(
                conn,
                operation_id,
                preview,
                item,
                &rows,
                shell,
                facts,
                &contexts,
                &mut nets,
                &mut tally,
            )?;
        }
        // The batch is over: prove every sent file in the Recycle Bin again
        // (Windows may have emptied earlier items while later ones arrived),
        // and only then remove its safety name.
        verify_sent(conn, preview, &mut tally)?;
        watcher.step(&MutationStep {
            phase: MutationPhase::Recycle,
            done_items: tally.done_files,
            total_items: total_files,
            done_bytes: tally.done_bytes,
            total_bytes,
            current: String::new(),
        });

        let not_reached = conn.execute(
            "UPDATE operation_item SET status = 'not_reached'
             WHERE operation_id = ?1 AND action = ?2 AND status = 'planned'",
            params![operation_id, ITEM_ACTION_RECYCLE_FILE],
        )? as u64;

        // Folders the send emptied, deepest first, never above the target.
        remove_emptied_folders(conn, operation_id, &tally.sent_paths, &preview.target_root)?;
        for (_, net) in nets.drain() {
            let _ = net.remove_if_empty();
        }

        let links_left: i64 = conn.query_row(
            "SELECT COUNT(*) FROM recycle_safety_link
             WHERE operation_id = ?1 AND status = 'created'",
            [operation_id],
            |row| row.get(0),
        )?;
        let outcome_unknown = tally.unknown || links_left > 0;
        let status = if outcome_unknown {
            ReviewDeleteOperationStatus::Executing
        } else if stopped {
            ReviewDeleteOperationStatus::Stopped
        } else if tally.put_back.is_some()
            || !tally.failed.is_empty()
            || !tally.kept.is_empty()
            || !tally.unreviewed_in_bin.is_empty()
            || not_reached > 0
        {
            ReviewDeleteOperationStatus::Failed
        } else {
            ReviewDeleteOperationStatus::Done
        };
        let unreviewed = (!tally.unreviewed_in_bin.is_empty()).then(|| {
            let names: Vec<String> = tally
                .unreviewed_in_bin
                .iter()
                .take(5)
                .map(|path| path.to_string_lossy().to_string())
                .collect();
            format!(
                "Windows also sent {} entr{} that weren't in the reviewed list; they are in the Recycle Bin: {}",
                tally.unreviewed_in_bin.len(),
                if tally.unreviewed_in_bin.len() == 1 { "y" } else { "ies" },
                names.join(", ")
            )
        });
        if status == ReviewDeleteOperationStatus::Executing {
            let mut error = "Code Hangar couldn't prove where every file went; file actions stay paused until it checks again.".to_string();
            if let Some(unreviewed) = &unreviewed {
                error = format!("{error} {unreviewed}");
            }
            conn.execute(
                "UPDATE operation SET error = ?2 WHERE id = ?1",
                params![operation_id, error],
            )?;
        } else {
            conn.execute(
                "UPDATE operation SET status = ?2, finished_at = ?3, error = ?4 WHERE id = ?1",
                params![operation_id, status.as_str(), now(), unreviewed],
            )?;
        }

        let folder_empty = match direct_local_path_presence(&preview.target_root) {
            DirectLocalPathPresence::Absent => true,
            DirectLocalPathPresence::Present {
                is_directory: true, ..
            } => BoundDirectory::open_for_delete(&preview.target_root)
                .and_then(|directory| directory.is_empty_exact())
                .unwrap_or(false),
            DirectLocalPathPresence::Present { .. } | DirectLocalPathPresence::Ambiguous(_) => {
                false
            }
        };
        let mut kept = preview.kept.clone();
        kept.extend(tally.kept.into_iter().filter(|entry| {
            !preview
                .kept
                .iter()
                .any(|reviewed| reviewed.path == entry.path)
        }));
        Ok(ReviewDeleteSummary {
            operation_id,
            mode: ReviewDeleteMode::RecycleBin,
            done_files: tally.done_files,
            done_bytes: tally.done_bytes,
            recycle_items: Some(tally.sent_items),
            kept,
            failed: tally.failed,
            stopped,
            not_reached,
            outcome_unknown,
            folder_empty,
            freed_by_drive: Vec::new(),
            backup_id: None,
            put_back: tally.put_back,
            unreviewed_sent: tally.unreviewed_in_bin,
        })
    }

    /// After the batch: each sent file is proved in the Recycle Bin again
    /// before its safety name goes. A file that is left with only its safety
    /// name (Windows emptied it from the Recycle Bin while later items
    /// arrived) is put back; anything unclear keeps its safety name, and the
    /// send stays unresolved.
    fn verify_sent(
        conn: &Connection,
        preview: &ReviewDeletePreview,
        tally: &mut Tally,
    ) -> Result<(), ReviewDeleteError> {
        let sent = std::mem::take(&mut tally.sent_files);
        for file in sent {
            match locate(
                &preview.target_root,
                &file.stamp,
                &file.path,
                &file.net_path,
                Some(&file.bin_folder),
            ) {
                FileWhereabouts::InBin(name) => {
                    if !drop_net_name(conn, file.link_id, &file.net_path, &file.stamp, &name)? {
                        set_detail(
                            conn,
                            file.item_id,
                            None,
                            Some("the safety name couldn't be removed yet; it stays until Code Hangar checks again"),
                        )?;
                    }
                }
                FileWhereabouts::AtOriginal => {
                    // The person already restored it from the Recycle Bin.
                    drop_net_name(conn, file.link_id, &file.net_path, &file.stamp, &file.path)?;
                }
                FileWhereabouts::OnlyNet => {
                    match rename_back_no_replace(
                        &file.net_path,
                        &file.path,
                        &file.stamp,
                        &preview.target_root,
                    ) {
                        Ok(()) => {
                            let transaction = conn.unchecked_transaction()?;
                            set_status(
                                &transaction,
                                file.item_id,
                                &[RecycleItemStatus::Sent],
                                RecycleItemStatus::PutBack,
                            )?;
                            set_link_status(
                                &transaction,
                                file.link_id,
                                RecycleSafetyLinkStatus::Restored,
                            )?;
                            set_detail(
                                &transaction,
                                file.item_id,
                                None,
                                Some("Windows removed it from the Recycle Bin while the send ran; Code Hangar put it back"),
                            )?;
                            transaction.commit()?;
                            tally.done_files = tally.done_files.saturating_sub(1);
                            tally.done_bytes = tally.done_bytes.saturating_sub(file.stamp.bytes);
                            tally.count_put_back(file.item_label.clone());
                        }
                        Err(error) => {
                            set_detail(
                                conn,
                                file.item_id,
                                None,
                                Some(&format!(
                                    "Windows removed it from the Recycle Bin while the send ran, and putting it back failed ({error}); its safety name is kept"
                                )),
                            )?;
                            tally.unknown = true;
                        }
                    }
                }
                FileWhereabouts::Unclear(why) => {
                    set_detail(conn, file.item_id, None, Some(&why))?;
                    tally.unknown = true;
                }
            }
        }
        Ok(())
    }

    /// Remove the folders a send left empty: every folder at or below the
    /// target that held a sent item, deepest first, only while it is empty,
    /// never through a link and never above the target. A folder still holding
    /// anything (a kept file, a new file) simply stays. Each removal is
    /// journaled (`remove_dir`, `pending` first) before its handle is used.
    fn remove_emptied_folders(
        conn: &Connection,
        operation_id: i64,
        sent: &[PathBuf],
        root: &Path,
    ) -> Result<(), ReviewDeleteError> {
        let mut folders: BTreeMap<String, PathBuf> = BTreeMap::new();
        for path in sent {
            for ancestor in path.ancestors().skip(1) {
                if !(is_strictly_inside_authority(ancestor, root)
                    || authority_path_key(ancestor) == authority_path_key(root))
                {
                    break;
                }
                folders.insert(authority_path_key(ancestor), ancestor.to_path_buf());
            }
        }
        let mut ordered: Vec<PathBuf> = folders.into_values().collect();
        ordered.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));
        for folder in ordered {
            // Bind the exact folder and retain its whole ancestor chain across
            // the emptiness proof, journal write and handle-based disposition.
            let Ok(directory) = BoundDirectory::open_for_delete(&folder) else {
                continue;
            };
            if !directory.is_empty_exact().unwrap_or(false) {
                continue;
            }
            conn.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, status)
                 VALUES (?1, 'remove_dir', ?2, 'pending')",
                params![operation_id, folder.to_string_lossy()],
            )?;
            let row = conn.last_insert_rowid();
            let removed = directory.delete_exact();
            match removed {
                Ok(()) => {
                    conn.execute(
                        "UPDATE operation_item SET status = 'done' WHERE id = ?1",
                        [row],
                    )?;
                }
                Err(error) => {
                    conn.execute(
                        "UPDATE operation_item SET status = 'failed', detail = ?2 WHERE id = ?1",
                        params![row, error.to_string()],
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The folder still holds exactly the item's reviewed files, and nothing
    /// else (no link, other file or empty folder).
    fn folder_matches(
        facts: &dyn RecycleFactsSource,
        item: &RecycleItemPlan,
        rows: &[Row<'_>],
    ) -> bool {
        // Retain the exact reviewed directory and its ancestors while the
        // injected/native facts source enumerates it. This closes the old
        // classify-then-enumerate pathname race.
        let Ok(_directory) = BoundDirectory::open_for_delete(&item.root) else {
            return false;
        };
        let expected: HashSet<String> = rows
            .iter()
            .map(|row| authority_path_key(&row.file.path))
            .collect();
        enumerate_clean_subtree(facts, &item.root).is_some_and(|found| {
            found.len() == expected.len() && found.iter().all(|key| expected.contains(key))
        })
    }

    /// Room left in the Recycle Bin of `volume` right now: its limit minus the
    /// larger of a fresh usage reading and the usage at the start plus what
    /// this send already put there. `None` when the drive can't be read the
    /// same way as at the start.
    fn fresh_room(
        facts: &dyn RecycleFactsSource,
        sample: &Path,
        volume: &str,
        context: &VolumeContext,
        sent: u64,
    ) -> Option<u64> {
        let fresh = facts.drive_facts(sample).ok()?;
        let (limit, used) = drive_refusal(&fresh, volume).ok()?;
        let bin = fresh.recycle_bin_folder.as_deref()?;
        if path_key(bin) != path_key(&context.bin_folder) {
            return None;
        }
        if facts.allocation_unit(sample).ok()? > context.unit {
            return None;
        }
        let used = used.max(context.used_at_start.saturating_add(sent));
        Some(limit.saturating_sub(used))
    }

    /// Everything below the item's own folder in the Recycle Bin that isn't
    /// one of `bin_names` (a file nobody reviewed, a link, an empty folder,
    /// or a folder that can't be listed).
    ///
    /// Windows spells the Recycle Bin system directory `$RECYCLE.BIN` on
    /// secondary NTFS volumes while `drive_facts` constructs `$Recycle.Bin`.
    /// Match only the verified `<drive>:\$Recycle.Bin\<SID>` prefix
    /// case-insensitively (just like `locate` and `bin_folder_of`), while
    /// keeping exact component case for the item folder and every descendant
    /// so case-sensitive siblings inside a recycled folder stay distinct.
    pub(super) fn unreviewed_in_bin(
        facts: &dyn RecycleFactsSource,
        bin_folder: &Path,
        bin_names: &[PathBuf],
    ) -> Vec<PathBuf> {
        fn bin_relative_key(bin_key: &str, bin_depth: usize, path: &Path) -> Option<String> {
            let normalized = drive_form_path(path);
            let mut components = normalized.components();
            let prefix: PathBuf = components.by_ref().take(bin_depth).collect();
            if path_key(&prefix) != bin_key {
                return None;
            }
            let tail: PathBuf = components.collect();
            if tail.as_os_str().is_empty() {
                return None;
            }
            Some(format!("{bin_key}\\{}", authority_path_key(&tail)))
        }

        fn walk(
            facts: &dyn RecycleFactsSource,
            dir: &Path,
            bin_key: &str,
            bin_depth: usize,
            expected: &HashSet<String>,
            extra: &mut Vec<PathBuf>,
        ) {
            match facts.list_directory(dir) {
                Err(_) => extra.push(dir.to_path_buf()),
                Ok(entries) if entries.is_empty() => extra.push(dir.to_path_buf()),
                Ok(entries) => {
                    for entry in entries {
                        match entry.kind {
                            RecycleEntryKind::File
                                if bin_relative_key(bin_key, bin_depth, &entry.path)
                                    .is_some_and(|key| expected.contains(&key)) => {}
                            RecycleEntryKind::Directory => {
                                walk(facts, &entry.path, bin_key, bin_depth, expected, extra)
                            }
                            _ => extra.push(entry.path),
                        }
                    }
                }
            }
        }
        let Some(first) = bin_names.first() else {
            return Vec::new();
        };
        let normalized_bin = drive_form_path(bin_folder);
        let bin_key = path_key(&normalized_bin);
        let bin_depth = normalized_bin.components().count();
        let Some(item_in_bin) = first.ancestors().find(|ancestor| {
            ancestor
                .parent()
                .is_some_and(|parent| path_key(parent) == bin_key)
        }) else {
            return vec![first.clone()];
        };
        let expected: HashSet<String> = bin_names
            .iter()
            .filter_map(|name| bin_relative_key(&bin_key, bin_depth, name))
            .collect();
        let mut extra = Vec::new();
        walk(
            facts,
            item_in_bin,
            &bin_key,
            bin_depth,
            &expected,
            &mut extra,
        );
        extra
    }

    #[allow(clippy::too_many_arguments)]
    fn send_item(
        conn: &Connection,
        operation_id: i64,
        preview: &ReviewDeletePreview,
        item: &RecycleItemPlan,
        rows: &[Row<'_>],
        shell: &dyn ShellRecycler,
        facts: &dyn RecycleFactsSource,
        contexts: &HashMap<String, VolumeContext>,
        nets: &mut HashMap<String, OwnedDirectory>,
        tally: &mut Tally,
    ) -> Result<(), ReviewDeleteError> {
        let Some(first) = rows.first() else {
            return Ok(());
        };
        let volume = first.file.stamp.volume_id.clone();
        let Some(context) = contexts.get(&volume) else {
            return Err(ReviewDeleteError::RecycleNotOffered);
        };

        // 1. A folder still holds exactly the reviewed files, and nothing else.
        if item.kind == RecycleItemKind::Folder && !folder_matches(facts, item, rows) {
            return keep_item(
                conn,
                rows,
                &[],
                KeptReason::ChangedSinceCheck,
                "the folder changed since the check",
                tally,
            );
        }
        // 2. A fresh look at the Recycle Bin: the item must still fit without
        //    Windows emptying older items. Otherwise nothing more is sent.
        let allocation = rows.iter().fold(0u64, |total, row| {
            total.saturating_add(recycle_allocation_in(row.file.stamp.bytes, context.unit))
        });
        let sent_here = tally.sent_allocation.get(&volume).copied().unwrap_or(0);
        match fresh_room(facts, &first.file.path, &volume, context, sent_here) {
            Some(room) if allocation <= room => {}
            Some(_) => {
                tally.stop = true;
                return keep_item(
                    conn,
                    rows,
                    &[],
                    KeptReason::WouldEmptyRecycleBin,
                    "the Recycle Bin on this drive would have to empty older items to take it",
                    tally,
                );
            }
            None => {
                tally.stop = true;
                return keep_item(
                    conn,
                    rows,
                    &[],
                    KeptReason::ChangedSinceCheck,
                    "the Recycle Bin on this drive can no longer be read as it was at the check",
                    tally,
                );
            }
        }

        // 3. Each file: bound exclusively, re-checked, then given its safety
        //    name. The journal row naming the safety name (and so its folder)
        //    is committed before the folder or the name exists.
        let folder_name = format!("{RECYCLE_SAFETY_FOLDER_PREFIX}-{operation_id}");
        let net_folder = context.safety_parent.join(&folder_name);
        let mut netted: Vec<Netted> = Vec::new();
        let mut shell_files: Vec<ShellFileAuthority> = Vec::with_capacity(rows.len());
        for row in rows {
            let mut bound = match ExclusiveBoundFile::open(&row.file.path) {
                Ok(bound) => bound,
                Err(error) => {
                    let reason = if is_in_use_error(&error) {
                        KeptReason::InUse
                    } else {
                        KeptReason::ChangedSinceCheck
                    };
                    return keep_item(conn, rows, &netted, reason, &error.to_string(), tally);
                }
            };
            let checked = bound
                .verify_stamp(&row.file.stamp)
                .and_then(|()| bound.verify_hash(&row.file.blake3));
            if let Err(error) = checked {
                drop(bound);
                return keep_item(
                    conn,
                    rows,
                    &netted,
                    KeptReason::ChangedSinceCheck,
                    &error.to_string(),
                    tally,
                );
            }
            if !matches!(bound.link_count(), Ok(1)) {
                drop(bound);
                return keep_item(
                    conn,
                    rows,
                    &netted,
                    KeptReason::MultiName,
                    "the file has more than one name",
                    tally,
                );
            }
            let modified_100ns = match bound.modified_100ns() {
                Ok(value) => value,
                Err(error) => {
                    drop(bound);
                    return keep_item(
                        conn,
                        rows,
                        &netted,
                        KeptReason::ChangedSinceCheck,
                        &error.to_string(),
                        tally,
                    );
                }
            };
            let leaf = format!("{:06}-{}", item.seq, row.item_id);
            let net_path = net_folder.join(&leaf);
            let link_id = {
                let transaction = conn.unchecked_transaction()?;
                set_status(
                    &transaction,
                    row.item_id,
                    &[RecycleItemStatus::Planned],
                    RecycleItemStatus::Netting,
                )?;
                let stamp = now();
                transaction.execute(
                    "INSERT INTO recycle_safety_link(operation_id, operation_item_id, item_seq,
                        original_path, net_path, volume_serial, file_id, status,
                        created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'created', ?8, ?8)",
                    params![
                        operation_id,
                        row.item_id,
                        item.seq,
                        row.file.path.to_string_lossy(),
                        net_path.to_string_lossy(),
                        row.file.stamp.volume_id,
                        row.file.stamp.file_id,
                        stamp,
                    ],
                )?;
                let link_id = transaction.last_insert_rowid();
                transaction.commit()?;
                link_id
            };
            // From here every unwind covers this row (a name that was never
            // made is simply recorded as removed).
            netted.push(Netted {
                item_id: row.item_id,
                link_id,
                net_path,
            });
            if !nets.contains_key(&volume) {
                match BoundDirectory::create_owned_hidden(&context.safety_parent, &folder_name) {
                    Ok(net) => {
                        nets.insert(volume.clone(), net);
                    }
                    Err(error) => {
                        drop(bound);
                        // Nothing can be sent safely on this drive: stop here.
                        tally.stop = true;
                        return stay_item(
                            conn,
                            rows,
                            &netted,
                            &error,
                            "the safety folder couldn't be made",
                            tally,
                        );
                    }
                }
            }
            let net = &nets[&volume];
            if let Err(error) = bound.create_net_link(net, &leaf) {
                drop(bound);
                // The name may or may not exist: the unwind removes it if it
                // does, then this item stays in the project.
                return stay_item(
                    conn,
                    rows,
                    &netted,
                    &error,
                    "the safety name couldn't be made",
                    tally,
                );
            }
            let relative = if item.kind == RecycleItemKind::File {
                PathBuf::new()
            } else {
                match row.file.path.strip_prefix(&item.root) {
                    Ok(relative) if !relative.as_os_str().is_empty() => relative.to_path_buf(),
                    _ => {
                        drop(bound);
                        return keep_item(
                            conn,
                            rows,
                            &netted,
                            KeptReason::ChangedSinceCheck,
                            "a reviewed file is no longer inside its exact folder authority",
                            tally,
                        );
                    }
                }
            };
            shell_files.push(ShellFileAuthority {
                relative,
                stamp: row.file.stamp.clone(),
                modified_100ns,
                blake3: row.file.blake3.clone(),
            });
            drop(bound);
            crash_point("first_link");
        }

        // 4. Right before the call, the folder is listed once more: anything
        //    added while the safety names were made keeps the whole item.
        if item.kind == RecycleItemKind::Folder && !folder_matches(facts, item, rows) {
            return keep_item(
                conn,
                rows,
                &netted,
                KeptReason::ChangedSinceCheck,
                "the folder changed while it was being prepared",
                tally,
            );
        }
        // Bind the exact authority the Shell must receive after every
        // share-zero file handle has been dropped. A file is rebound and
        // hashed; a folder is enumerated natively and every reviewed file is
        // rebound, full-FILETIME checked and hashed. The worker and progress
        // sink repeat the same proof.
        let (root_stamp, root_modified_100ns) = match item.kind {
            RecycleItemKind::File if shell_files.len() == 1 => {
                (shell_files[0].stamp.clone(), shell_files[0].modified_100ns)
            }
            RecycleItemKind::Folder => match directory_ephemeral_stamp(&item.root) {
                Some(evidence) => evidence,
                None => {
                    return keep_item(
                        conn,
                        rows,
                        &netted,
                        KeptReason::ChangedSinceCheck,
                        "the folder authority could not be rebound before the Windows hand-off",
                        tally,
                    )
                }
            },
            _ => {
                return keep_item(
                    conn,
                    rows,
                    &netted,
                    KeptReason::ChangedSinceCheck,
                    "the file hand-off authority is incomplete",
                    tally,
                )
            }
        };
        let shell_tree = match item.kind {
            RecycleItemKind::File => Vec::new(),
            RecycleItemKind::Folder => {
                let Some(tree) = direct_tree_entries(&item.root) else {
                    return keep_item(
                        conn,
                        rows,
                        &netted,
                        KeptReason::ChangedSinceCheck,
                        "the direct folder tree could not be rebound before the Windows hand-off",
                        tally,
                    );
                };
                let mut actual_files: Vec<PathBuf> = tree
                    .iter()
                    .filter(|entry| entry.kind == ShellTreeEntryKind::File)
                    .map(|entry| entry.relative.clone())
                    .collect();
                let mut reviewed_files: Vec<PathBuf> = shell_files
                    .iter()
                    .map(|file| file.relative.clone())
                    .collect();
                actual_files.sort();
                reviewed_files.sort();
                if actual_files != reviewed_files || !folder_matches(facts, item, rows) {
                    return keep_item(
                        conn,
                        rows,
                        &netted,
                        KeptReason::ChangedSinceCheck,
                        "the direct folder tree no longer matches the reviewed tree",
                        tally,
                    );
                }
                tree
            }
        };
        let shell_authority = ShellHandoffAuthority {
            root_stamp,
            root_modified_100ns,
            kind: item.kind,
            files: shell_files,
            tree: shell_tree,
        };
        if !shell_authority_matches(&item.root, &shell_authority) {
            return keep_item(
                conn,
                rows,
                &netted,
                KeptReason::ChangedSinceCheck,
                "the reviewed bytes or direct tree changed before the Windows hand-off",
                tally,
            );
        }

        // 5. Every file is netted: commit the hand-over, then call the shell.
        {
            let transaction = conn.unchecked_transaction()?;
            for row in rows {
                set_status(
                    &transaction,
                    row.item_id,
                    &[RecycleItemStatus::Netting],
                    RecycleItemStatus::Recycling,
                )?;
                transaction.execute(
                    "UPDATE operation_item SET to_path = ?2 WHERE id = ?1",
                    params![row.item_id, context.bin_folder.to_string_lossy()],
                )?;
            }
            transaction.commit()?;
        }
        crash_point("recycling_committed");
        let outcome = shell.send_to_recycle_bin(&drive_form_path(&item.root), &shell_authority);
        crash_point("shell_returned");
        after_shell(item.seq);

        // 6. Classify every file by all the names of its FileId.
        let item_label = relative_text(&preview.target_root, &item.root);
        let mut sent = 0u32;
        let mut stayed = 0u32;
        let mut put_back = 0u32;
        let mut unclear = 0u32;
        let mut bin_names: Vec<PathBuf> = Vec::new();
        for (row, netted) in rows.iter().zip(&netted) {
            let whereabouts = locate(
                &preview.target_root,
                &row.file.stamp,
                &row.file.path,
                &netted.net_path,
                Some(&context.bin_folder),
            );
            match whereabouts {
                FileWhereabouts::InBin(bin_name) => {
                    let transaction = conn.unchecked_transaction()?;
                    set_status(
                        &transaction,
                        row.item_id,
                        &[RecycleItemStatus::Recycling],
                        RecycleItemStatus::Sent,
                    )?;
                    transaction.execute(
                        "UPDATE operation_item SET to_path = ?2 WHERE id = ?1",
                        params![row.item_id, bin_name.to_string_lossy()],
                    )?;
                    crate::journal::record_space_effect(
                        &transaction,
                        operation_id,
                        row.item_id,
                        &row.file.stamp.volume_id,
                        SpaceEffectStage::SentToRecycleBin,
                        row.file.stamp.bytes,
                    )?;
                    transaction.commit()?;
                    // The safety name stays until the whole batch has run.
                    tally.sent_files.push(SentFile {
                        item_id: row.item_id,
                        link_id: netted.link_id,
                        net_path: netted.net_path.clone(),
                        path: row.file.path.clone(),
                        stamp: row.file.stamp.clone(),
                        bin_folder: context.bin_folder.clone(),
                        item_label: item_label.clone(),
                    });
                    bin_names.push(bin_name);
                    *tally.sent_allocation.entry(volume.clone()).or_default() +=
                        recycle_allocation_in(row.file.stamp.bytes, context.unit);
                    tally.done_files += 1;
                    tally.done_bytes = tally.done_bytes.saturating_add(row.file.stamp.bytes);
                    sent += 1;
                }
                FileWhereabouts::AtOriginal if outcome.return_code == SHELL_E_TIMEOUT => {
                    // The shell may still be working on this item: its
                    // safety name stays and the send stays unresolved.
                    mark_unknown(
                        conn,
                        row.item_id,
                        "Windows didn't finish the call in time; the file was still in the project when Code Hangar stopped waiting, and its safety name is kept",
                    )?;
                    unclear += 1;
                }
                FileWhereabouts::AtOriginal => {
                    set_status(
                        conn,
                        row.item_id,
                        &[RecycleItemStatus::Recycling],
                        RecycleItemStatus::Stayed,
                    )?;
                    let detail = shell_detail(outcome);
                    set_detail(conn, row.item_id, None, Some(&detail))?;
                    drop_net_name(
                        conn,
                        netted.link_id,
                        &netted.net_path,
                        &row.file.stamp,
                        &row.file.path,
                    )?;
                    tally.failed.push(ReviewDeleteFailed {
                        path: row.file.path.clone(),
                        relative: row.file.relative.clone(),
                        reason: shell_reason(outcome),
                        detail,
                    });
                    stayed += 1;
                }
                FileWhereabouts::OnlyNet => {
                    match rename_back_no_replace(
                        &netted.net_path,
                        &row.file.path,
                        &row.file.stamp,
                        &preview.target_root,
                    ) {
                        Ok(()) => {
                            crash_point("put_back_renamed");
                            let transaction = conn.unchecked_transaction()?;
                            set_status(
                                &transaction,
                                row.item_id,
                                &[RecycleItemStatus::Recycling],
                                RecycleItemStatus::PutBack,
                            )?;
                            set_link_status(
                                &transaction,
                                netted.link_id,
                                RecycleSafetyLinkStatus::Restored,
                            )?;
                            transaction.commit()?;
                            put_back += 1;
                        }
                        Err(error) => {
                            mark_unknown(
                                conn,
                                row.item_id,
                                &format!(
                                    "Windows deleted the file instead of sending it, and putting it back failed ({error}); its safety name is kept"
                                ),
                            )?;
                            unclear += 1;
                        }
                    }
                }
                FileWhereabouts::Unclear(why) => {
                    mark_unknown(conn, row.item_id, &why)?;
                    unclear += 1;
                }
            }
        }
        if sent as usize == rows.len() {
            tally.sent_items += 1;
            tally.sent_paths.push(item.root.clone());
        } else {
            tally.sent_paths.extend(
                rows.iter()
                    .filter(|row| {
                        item_status(conn, row.item_id).ok().flatten()
                            == Some(RecycleItemStatus::Sent)
                    })
                    .map(|row| row.file.path.clone()),
            );
        }
        // 7. What else went with a folder: only reviewed files may be there.
        if item.kind == RecycleItemKind::Folder && sent > 0 {
            let extra = unreviewed_in_bin(facts, &context.bin_folder, &bin_names);
            if !extra.is_empty() {
                tally.unreviewed_in_bin.extend(extra);
                tally.stop = true;
            }
        }
        if put_back > 0 {
            for _ in 0..put_back {
                tally.count_put_back(item_label.clone());
            }
            tally.stop = true;
        }
        if unclear > 0 {
            tally.unknown = true;
            tally.stop = true;
        }
        if sent > 0 && stayed > 0 {
            // Windows took part of the folder: stop and let the person look.
            tally.stop = true;
        }
        Ok(())
    }

    fn item_status(
        conn: &Connection,
        item_id: i64,
    ) -> Result<Option<RecycleItemStatus>, ReviewDeleteError> {
        let status: String = conn.query_row(
            "SELECT status FROM operation_item WHERE id = ?1",
            [item_id],
            |row| row.get(0),
        )?;
        Ok(RecycleItemStatus::parse(&status))
    }

    fn mark_unknown(conn: &Connection, item_id: i64, why: &str) -> Result<(), ReviewDeleteError> {
        set_status(
            conn,
            item_id,
            &[RecycleItemStatus::Recycling, RecycleItemStatus::Netting],
            RecycleItemStatus::Unknown,
        )?;
        set_detail(conn, item_id, None, Some(why))
    }

    pub(super) fn shell_detail(outcome: ShellRecycleOutcome) -> String {
        let code = outcome.return_code as u32;
        if outcome.outright_delete_refused {
            format!(
                "Windows would have deleted it instead of sending it to the Recycle Bin, so Code Hangar cancelled the call (code 0x{code:08X})."
            )
        } else if outcome.any_operations_aborted {
            format!("Windows didn't send it to the Recycle Bin (code 0x{code:08X}, stopped).")
        } else {
            format!("Windows didn't send it to the Recycle Bin (code 0x{code:08X}).")
        }
    }

    /// The shell's result is an HRESULT: only a `HRESULT_FROM_WIN32` code is
    /// read as a Windows error; anything else (copy-engine codes, a
    /// cancellation) is a plain error.
    pub(super) fn shell_reason(outcome: ShellRecycleOutcome) -> ReviewDeleteFailedReason {
        const ERROR_ACCESS_DENIED: i32 = 5;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let code = outcome.return_code as u32;
        let win32 = match code {
            // COPYENGINE_E_SHARING_VIOLATION_SRC / _DEST.
            0x8027_0027 | 0x8027_0028 => Some(ERROR_SHARING_VIOLATION),
            // COPYENGINE_E_ACCESS_DENIED_SRC / _DEST.
            0x8027_0021 | 0x8027_0022 => Some(ERROR_ACCESS_DENIED),
            _ if code & 0xFFFF_0000 == 0x8007_0000 => Some((code & 0xFFFF) as i32),
            _ => None,
        };
        match win32 {
            Some(error) => {
                ReviewDeleteFailedReason::from_io_error(&io::Error::from_raw_os_error(error))
            }
            None => ReviewDeleteFailedReason::Error,
        }
    }

    /// Keep a whole item in the project before its shell call: undo any safety
    /// names already made, then record every file as kept.
    fn keep_item(
        conn: &Connection,
        rows: &[Row<'_>],
        netted: &[Netted],
        reason: KeptReason,
        detail: &str,
        tally: &mut Tally,
    ) -> Result<(), ReviewDeleteError> {
        unwind_nets(conn, rows, netted)?;
        for row in rows {
            set_status(
                conn,
                row.item_id,
                &[RecycleItemStatus::Planned, RecycleItemStatus::Netting],
                RecycleItemStatus::Kept,
            )?;
            set_detail(conn, row.item_id, Some(reason.as_str()), Some(detail))?;
            tally.kept.push(ReviewDeleteKept {
                path: row.file.path.clone(),
                relative: row.file.relative.clone(),
                reason,
            });
        }
        Ok(())
    }

    /// A safety name (or its folder) couldn't be made: the item stays in the
    /// project.
    fn stay_item(
        conn: &Connection,
        rows: &[Row<'_>],
        netted: &[Netted],
        error: &io::Error,
        what: &str,
        tally: &mut Tally,
    ) -> Result<(), ReviewDeleteError> {
        unwind_nets(conn, rows, netted)?;
        let detail = format!("{what} ({error})");
        for row in rows {
            set_status(
                conn,
                row.item_id,
                &[RecycleItemStatus::Planned, RecycleItemStatus::Netting],
                RecycleItemStatus::Stayed,
            )?;
            set_detail(conn, row.item_id, None, Some(&detail))?;
            tally.failed.push(ReviewDeleteFailed {
                path: row.file.path.clone(),
                relative: row.file.relative.clone(),
                reason: ReviewDeleteFailedReason::from_io_error(error),
                detail: detail.clone(),
            });
        }
        Ok(())
    }

    fn unwind_nets(
        conn: &Connection,
        rows: &[Row<'_>],
        netted: &[Netted],
    ) -> Result<(), ReviewDeleteError> {
        for net in netted {
            if let Some(row) = rows.iter().find(|row| row.item_id == net.item_id) {
                // A name that can't be removed stays `created`: the send then
                // stays unresolved until the reconciler removes it.
                drop_net_name(
                    conn,
                    net.link_id,
                    &net.net_path,
                    &row.file.stamp,
                    &row.file.path,
                )?;
            }
        }
        Ok(())
    }
}

/// Settle interrupted Recycle Bin sends by the names of each file's FileId,
/// never calling the shell again. Runs next to the in-place delete reconciler.
///
/// For each file of an unfinished send:
/// - `planned` → `not_reached`, without probing;
/// - `netting` without a safety name → `not_reached` when the file is still
///   at its original path, otherwise `unknown`;
/// - otherwise by all the names of its FileId: a name under the person's own
///   Recycle Bin (recorded in `to_path` before the call) → `sent`; only the
///   original name → `stayed` (`not_reached` if the shell was never called);
///   only the safety name → put back by a no-replace rename → `put_back`;
///   anything else → `unknown`, which keeps file actions paused.
///
/// Safety names are removed only for files proved elsewhere. A send settles
/// (`interrupted_settled`) only when every file is terminal and no safety
/// name is left; it is never resumed and never reported as undone.
pub(crate) fn recover_interrupted(
    conn: &Connection,
    report: &mut RecoveryReport,
) -> Result<(), RecoveryError> {
    let operations: Vec<i64> = {
        let mut statement = conn.prepare(
            "SELECT id FROM operation
             WHERE kind = 'recycle'
               AND status IN ('executing', 'backup_running', 'verifying')
             ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for operation_id in operations {
        #[cfg(windows)]
        let settled = reconcile::settle(conn, operation_id, report)?;
        #[cfg(not(windows))]
        let settled = false;
        if settled {
            report.recycle_operations_settled += 1;
        } else {
            report.recycle_operations_unresolved += 1;
        }
    }
    Ok(())
}

#[cfg(windows)]
mod reconcile {
    use super::send::{drop_net_name, locate, set_link_status};
    use super::*;
    use crate::bound_fs::{probe_file_identity, rename_back_no_replace, FileIdPresence};
    use crate::review_delete::{ReviewDeleteOperationStatus, ReviewDeletePlanRecord};
    use crate::{FileStamp, SpaceEffectStage};
    use rusqlite::params;

    pub(super) struct FileRow {
        pub(super) id: i64,
        pub(super) status: String,
        pub(super) from_path: String,
        pub(super) to_path: Option<String>,
        pub(super) stamp: Option<FileStamp>,
    }

    pub(super) struct LinkRow {
        pub(super) id: i64,
        pub(super) item_id: Option<i64>,
        pub(super) net_path: PathBuf,
    }

    fn set(conn: &Connection, id: i64, from: &str, to: RecycleItemStatus) -> rusqlite::Result<()> {
        conn.execute(
            "UPDATE operation_item SET status = ?3 WHERE id = ?1 AND status = ?2",
            params![id, from, to.as_str()],
        )?;
        Ok(())
    }

    fn note(conn: &Connection, id: i64, detail: &str) -> rusqlite::Result<()> {
        conn.execute(
            "UPDATE operation_item SET detail = ?2 WHERE id = ?1",
            params![id, detail],
        )?;
        Ok(())
    }

    fn map_error(error: ReviewDeleteError) -> RecoveryError {
        match error {
            ReviewDeleteError::Sqlite(error) => RecoveryError::from(error),
            other => RecoveryError::from(rusqlite::Error::ToSqlConversionFailure(Box::new(
                io::Error::other(other.to_string()),
            ))),
        }
    }

    pub(super) fn target_root(conn: &Connection, operation_id: i64) -> Option<PathBuf> {
        conn.query_row(
            "SELECT plan_json FROM operation WHERE id = ?1",
            [operation_id],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|json| serde_json::from_str::<ReviewDeletePlanRecord>(&json).ok())
        .map(|record| PathBuf::from(record.target_root))
    }

    pub(super) fn file_rows(
        conn: &Connection,
        operation_id: i64,
    ) -> rusqlite::Result<Vec<FileRow>> {
        let mut statement = conn.prepare(
            "SELECT id, status, from_path, to_path, bytes, expected_volume_id,
                    expected_file_id, expected_modified_unix_seconds
             FROM operation_item
             WHERE operation_id = ?1 AND action = ?2
             ORDER BY id",
        )?;
        let rows = statement.query_map(params![operation_id, ITEM_ACTION_RECYCLE_FILE], |row| {
            let volume: Option<String> = row.get(5)?;
            let file_id: Option<String> = row.get(6)?;
            let bytes: Option<i64> = row.get(4)?;
            Ok(FileRow {
                id: row.get(0)?,
                status: row.get(1)?,
                from_path: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                to_path: row.get(3)?,
                stamp: match (volume, file_id, bytes) {
                    (Some(volume_id), Some(file_id), Some(bytes)) => Some(FileStamp {
                        volume_id,
                        file_id,
                        bytes: u64::try_from(bytes).unwrap_or(0),
                        modified_unix_seconds: row.get(7)?,
                    }),
                    _ => None,
                },
            })
        })?;
        rows.collect()
    }

    pub(super) fn open_links(
        conn: &Connection,
        operation_id: i64,
    ) -> rusqlite::Result<Vec<LinkRow>> {
        let mut statement = conn.prepare(
            "SELECT id, operation_item_id, net_path FROM recycle_safety_link
             WHERE operation_id = ?1 AND status = 'created' ORDER BY id",
        )?;
        let rows = statement.query_map([operation_id], |row| {
            Ok(LinkRow {
                id: row.get(0)?,
                item_id: row.get(1)?,
                net_path: PathBuf::from(row.get::<_, String>(2)?),
            })
        })?;
        rows.collect()
    }

    /// The person's own Recycle Bin folder holding `name`
    /// (`<drive>\$Recycle.Bin\<SID>`), read from the name itself.
    pub(super) fn bin_folder_of(name: &Path) -> Option<PathBuf> {
        name.ancestors()
            .find(|ancestor| {
                ancestor
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|parent| {
                        parent
                            .to_string_lossy()
                            .eq_ignore_ascii_case("$Recycle.Bin")
                    })
            })
            .map(drive_form_path)
    }

    /// Settle one send. Returns true when it is settled.
    pub(super) fn settle(
        conn: &Connection,
        operation_id: i64,
        report: &mut RecoveryReport,
    ) -> Result<bool, RecoveryError> {
        let target_root = target_root(conn, operation_id);
        let files = file_rows(conn, operation_id)?;
        let links = open_links(conn, operation_id)?;
        let net_folders: HashSet<PathBuf> = {
            let mut statement =
                conn.prepare("SELECT net_path FROM recycle_safety_link WHERE operation_id = ?1")?;
            let rows = statement.query_map([operation_id], |row| row.get::<_, String>(0))?;
            rows.filter_map(Result::ok)
                .filter_map(|path| PathBuf::from(path).parent().map(Path::to_path_buf))
                .collect()
        };

        for file in &files {
            let Some(status) = RecycleItemStatus::parse(&file.status) else {
                continue;
            };
            let link = links.iter().find(|link| link.item_id == Some(file.id));
            let original = PathBuf::from(&file.from_path);
            // The hint is a folder on the file's volume: its parent, or the
            // nearest folder above it that still exists.
            let hint = original.parent().unwrap_or(&original).to_path_buf();
            match status {
                RecycleItemStatus::Planned => {
                    set(conn, file.id, &file.status, RecycleItemStatus::NotReached)?;
                    report.recycle_items_not_reached += 1;
                }
                RecycleItemStatus::Netting
                | RecycleItemStatus::Recycling
                | RecycleItemStatus::Unknown => {
                    let Some(stamp) = file.stamp.as_ref() else {
                        set(conn, file.id, &file.status, RecycleItemStatus::Unknown)?;
                        note(
                            conn,
                            file.id,
                            "the journal has no identity for this file, so where it went can't be proved",
                        )?;
                        report.recycle_items_unknown += 1;
                        continue;
                    };
                    let shell_called = status != RecycleItemStatus::Netting;
                    let Some(link) = link else {
                        let outcome = if !shell_called
                            && probe_file_identity(&original, stamp)
                                == FileIdPresence::AtOriginalPath
                            && crate::bound_fs::path_names_live_file(&original, stamp)
                        {
                            RecycleItemStatus::NotReached
                        } else {
                            RecycleItemStatus::Unknown
                        };
                        set(conn, file.id, &file.status, outcome)?;
                        if outcome == RecycleItemStatus::NotReached {
                            report.recycle_items_not_reached += 1;
                        } else {
                            report.recycle_items_unknown += 1;
                        }
                        continue;
                    };
                    let bin_folder = if shell_called {
                        file.to_path.as_deref().map(PathBuf::from)
                    } else {
                        None
                    };
                    match locate(
                        &hint,
                        stamp,
                        &original,
                        &link.net_path,
                        bin_folder.as_deref(),
                    ) {
                        FileWhereabouts::InBin(name) => {
                            let transaction = conn.unchecked_transaction()?;
                            set(&transaction, file.id, &file.status, RecycleItemStatus::Sent)?;
                            transaction.execute(
                                "UPDATE operation_item SET to_path = ?2 WHERE id = ?1",
                                params![file.id, name.to_string_lossy()],
                            )?;
                            crate::journal::record_space_effect(
                                &transaction,
                                operation_id,
                                file.id,
                                &stamp.volume_id,
                                SpaceEffectStage::SentToRecycleBin,
                                stamp.bytes,
                            )?;
                            transaction.commit()?;
                            drop_net_name(conn, link.id, &link.net_path, stamp, &name)
                                .map_err(map_error)?;
                            report.recycle_items_in_bin += 1;
                        }
                        FileWhereabouts::AtOriginal => {
                            // The shell ran, the safety name is gone and the
                            // file is back at its original path: the put-back
                            // rename happened and only its journal step was
                            // lost (the other outcomes remove a safety name
                            // only after their status is committed).
                            let net_gone = matches!(
                                direct_local_path_presence(&link.net_path),
                                DirectLocalPathPresence::Absent
                            );
                            if status == RecycleItemStatus::Recycling && net_gone {
                                let transaction = conn.unchecked_transaction()?;
                                set(
                                    &transaction,
                                    file.id,
                                    &file.status,
                                    RecycleItemStatus::PutBack,
                                )?;
                                set_link_status(
                                    &transaction,
                                    link.id,
                                    RecycleSafetyLinkStatus::Restored,
                                )
                                .map_err(map_error)?;
                                transaction.commit()?;
                                report.recycle_items_put_back += 1;
                                continue;
                            }
                            let outcome = if shell_called {
                                RecycleItemStatus::Stayed
                            } else {
                                RecycleItemStatus::NotReached
                            };
                            set(conn, file.id, &file.status, outcome)?;
                            drop_net_name(conn, link.id, &link.net_path, stamp, &original)
                                .map_err(map_error)?;
                            if shell_called {
                                report.recycle_items_stayed += 1;
                            } else {
                                report.recycle_items_not_reached += 1;
                            }
                        }
                        FileWhereabouts::OnlyNet => {
                            let put_back = target_root.as_deref().is_some_and(|root| {
                                rename_back_no_replace(&link.net_path, &original, stamp, root)
                                    .is_ok()
                            });
                            if put_back {
                                let transaction = conn.unchecked_transaction()?;
                                set(
                                    &transaction,
                                    file.id,
                                    &file.status,
                                    RecycleItemStatus::PutBack,
                                )?;
                                set_link_status(
                                    &transaction,
                                    link.id,
                                    RecycleSafetyLinkStatus::Restored,
                                )
                                .map_err(map_error)?;
                                transaction.commit()?;
                                report.recycle_items_put_back += 1;
                            } else {
                                set(conn, file.id, &file.status, RecycleItemStatus::Unknown)?;
                                note(
                                    conn,
                                    file.id,
                                    "only the safety name is left and putting the file back failed",
                                )?;
                                report.recycle_items_unknown += 1;
                            }
                        }
                        FileWhereabouts::Unclear(why) => {
                            set(conn, file.id, &file.status, RecycleItemStatus::Unknown)?;
                            note(conn, file.id, &why)?;
                            report.recycle_items_unknown += 1;
                        }
                    }
                }
                // Sent, but the batch ended before its safety name was
                // removed: prove it in the Recycle Bin again first.
                RecycleItemStatus::Sent => {
                    let (Some(link), Some(stamp)) = (link, file.stamp.as_ref()) else {
                        continue;
                    };
                    let bin = file
                        .to_path
                        .as_deref()
                        .and_then(|name| bin_folder_of(Path::new(name)));
                    match locate(&hint, stamp, &original, &link.net_path, bin.as_deref()) {
                        FileWhereabouts::InBin(name) => {
                            drop_net_name(conn, link.id, &link.net_path, stamp, &name)
                                .map_err(map_error)?;
                        }
                        FileWhereabouts::AtOriginal => {
                            drop_net_name(conn, link.id, &link.net_path, stamp, &original)
                                .map_err(map_error)?;
                        }
                        FileWhereabouts::OnlyNet => {
                            let put_back = target_root.as_deref().is_some_and(|root| {
                                rename_back_no_replace(&link.net_path, &original, stamp, root)
                                    .is_ok()
                            });
                            if put_back {
                                let transaction = conn.unchecked_transaction()?;
                                set(
                                    &transaction,
                                    file.id,
                                    &file.status,
                                    RecycleItemStatus::PutBack,
                                )?;
                                set_link_status(
                                    &transaction,
                                    link.id,
                                    RecycleSafetyLinkStatus::Restored,
                                )
                                .map_err(map_error)?;
                                transaction.commit()?;
                                note(
                                    conn,
                                    file.id,
                                    "Windows removed it from the Recycle Bin before its send was checked; Code Hangar put it back",
                                )?;
                                report.recycle_items_put_back += 1;
                            } else {
                                note(
                                    conn,
                                    file.id,
                                    "only the safety name is left and putting the file back failed",
                                )?;
                            }
                        }
                        FileWhereabouts::Unclear(why) => note(conn, file.id, &why)?,
                    }
                }
                RecycleItemStatus::PutBack => {}
                // Stayed, not reached or kept: the file belongs at its
                // original path; only a leftover safety name may need removing.
                RecycleItemStatus::Stayed
                | RecycleItemStatus::NotReached
                | RecycleItemStatus::Kept => {
                    if let (Some(link), Some(stamp)) = (link, file.stamp.as_ref()) {
                        drop_net_name(conn, link.id, &link.net_path, stamp, &original)
                            .map_err(map_error)?;
                    }
                }
            }
        }

        // Folder removals the crash interrupted: gone means done.
        let pending_dirs: Vec<(i64, String)> = {
            let mut statement = conn.prepare(
                "SELECT id, from_path FROM operation_item
                 WHERE operation_id = ?1 AND action = 'remove_dir' AND status = 'pending'",
            )?;
            let rows = statement.query_map([operation_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut ambiguous_directory = false;
        for (id, path) in pending_dirs {
            match direct_local_path_presence(Path::new(&path)) {
                DirectLocalPathPresence::Absent => {
                    conn.execute(
                        "UPDATE operation_item SET status = 'done' WHERE id = ?1",
                        [id],
                    )?;
                }
                DirectLocalPathPresence::Present { .. } => {
                    conn.execute(
                        "UPDATE operation_item SET status = 'failed' WHERE id = ?1",
                        [id],
                    )?;
                }
                DirectLocalPathPresence::Ambiguous(reason) => {
                    ambiguous_directory = true;
                    note(
                        conn,
                        id,
                        &format!(
                            "Code Hangar couldn't prove whether this folder is gone ({reason})"
                        ),
                    )?;
                }
            }
        }

        let (open_files, open_links) = open_counts(conn, operation_id)?;
        if open_files > 0 || open_links > 0 || ambiguous_directory {
            return Ok(false);
        }
        for folder in net_folders {
            remove_empty_safety_folder(&folder);
        }
        conn.execute(
            "UPDATE operation SET status = ?2, finished_at = ?3,
                    error = COALESCE(error, 'Code Hangar stopped before this send finished.')
             WHERE id = ?1",
            params![
                operation_id,
                ReviewDeleteOperationStatus::InterruptedSettled.as_str(),
                chrono::Utc::now().to_rfc3339()
            ],
        )?;
        Ok(true)
    }

    /// (non-terminal files, safety names still `created`) of one send.
    pub(super) fn open_counts(
        conn: &Connection,
        operation_id: i64,
    ) -> rusqlite::Result<(i64, i64)> {
        conn.query_row(
            "SELECT
               (SELECT COUNT(*) FROM operation_item
                WHERE operation_id = ?1 AND action = ?2
                  AND status NOT IN ('sent', 'stayed', 'put_back', 'kept', 'not_reached')),
               (SELECT COUNT(*) FROM recycle_safety_link
                WHERE operation_id = ?1 AND status = 'created')",
            params![operation_id, ITEM_ACTION_RECYCLE_FILE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// Remove a leftover safety folder only when it is a plain, empty folder
    /// whose name Code Hangar gives its safety folders.
    pub(super) fn remove_empty_safety_folder(folder: &Path) {
        let named = folder
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(RECYCLE_SAFETY_FOLDER_PREFIX));
        if !named {
            return;
        }
        if let Ok(directory) = crate::bound_fs::BoundDirectory::open_for_delete(folder) {
            if directory.is_empty_exact().unwrap_or(false) {
                let _ = directory.delete_exact();
            }
        }
    }

    /// Carry out the person's decision for one unresolved send. See
    /// [`super::resolve_unresolved_send`].
    pub(super) fn resolve(
        conn: &Connection,
        operation_id: i64,
        decision: RecycleUnresolvedDecision,
    ) -> Result<RecycleResolveOutcome, ReviewDeleteError> {
        let recovery =
            |error: RecoveryError| ReviewDeleteError::Io(io::Error::other(error.to_string()));
        let mut outcome = RecycleResolveOutcome::default();
        // Always check again first: a safety name that couldn't be removed
        // before may be removable now.
        let mut report = RecoveryReport::default();
        if settle(conn, operation_id, &mut report).map_err(recovery)? {
            outcome.settled = true;
            return Ok(outcome);
        }
        let target_root = target_root(conn, operation_id);
        let files = file_rows(conn, operation_id)?;
        for link in open_links(conn, operation_id)? {
            let Some(file) = files.iter().find(|file| Some(file.id) == link.item_id) else {
                continue;
            };
            let Some(stamp) = file.stamp.as_ref() else {
                continue;
            };
            let original = PathBuf::from(&file.from_path);
            let hint = original.parent().unwrap_or(&original).to_path_buf();
            match decision {
                RecycleUnresolvedDecision::PutBack => {
                    // Only a file whose one accounted name is its safety name
                    // goes back; nothing is ever replaced.
                    if locate(&hint, stamp, &original, &link.net_path, None)
                        != FileWhereabouts::OnlyNet
                    {
                        continue;
                    }
                    let Some(root) = target_root.as_deref() else {
                        continue;
                    };
                    if rename_back_no_replace(&link.net_path, &original, stamp, root).is_ok() {
                        let transaction = conn.unchecked_transaction()?;
                        transaction.execute(
                            "UPDATE operation_item SET status = 'put_back', detail = ?2 WHERE id = ?1",
                            params![file.id, "put back from its safety name at the person's request"],
                        )?;
                        set_link_status(&transaction, link.id, RecycleSafetyLinkStatus::Restored)?;
                        transaction.commit()?;
                        outcome.put_back += 1;
                    }
                }
                RecycleUnresolvedDecision::RemoveSafetyNames => {
                    // Removed only while another name of the same file opens
                    // and isn't delete-pending: never the last name.
                    let names = match crate::bound_fs::open_by_file_id(&hint, stamp) {
                        crate::bound_fs::FileIdLookup::Found { names } => names,
                        _ => continue,
                    };
                    let net_key = authority_path_key(&link.net_path);
                    let keeper = names.into_iter().find(|name| {
                        authority_path_key(name) != net_key
                            && crate::bound_fs::path_names_live_file(name, stamp)
                    });
                    if let Some(keeper) = keeper {
                        if drop_net_name(conn, link.id, &link.net_path, stamp, &keeper)? {
                            outcome.removed += 1;
                        }
                    }
                }
                RecycleUnresolvedDecision::KeepSafetyCopies => {}
            }
        }
        if settle(conn, operation_id, &mut report).map_err(recovery)? {
            outcome.settled = true;
            return Ok(outcome);
        }
        let left: Vec<PathBuf> = open_links(conn, operation_id)?
            .into_iter()
            .map(|link| link.net_path)
            .filter(|net| {
                !matches!(
                    direct_local_path_presence(net),
                    DirectLocalPathPresence::Absent
                )
            })
            .collect();
        let (_, open_links) = open_counts(conn, operation_id)?;
        if decision == RecycleUnresolvedDecision::KeepSafetyCopies || open_links == 0 {
            // Settled by the person: the files that stay unproved keep their
            // `unknown` status and every safety name left stays on disk as the
            // person's copy, where the message says.
            let folders: HashSet<String> = left
                .iter()
                .filter_map(|net| {
                    net.parent()
                        .map(|parent| parent.to_string_lossy().to_string())
                })
                .collect();
            let mut folders: Vec<String> = folders.into_iter().collect();
            folders.sort();
            let message = if left.is_empty() {
                "The person closed this send; Code Hangar couldn't prove where every file went."
                    .to_string()
            } else {
                format!(
                    "The person closed this send and kept {} safety cop{} in {}.",
                    left.len(),
                    if left.len() == 1 { "y" } else { "ies" },
                    folders.join(", ")
                )
            };
            conn.execute(
                "UPDATE operation SET status = ?2, finished_at = ?3, error = ?4 WHERE id = ?1",
                params![
                    operation_id,
                    ReviewDeleteOperationStatus::InterruptedSettled.as_str(),
                    chrono::Utc::now().to_rfc3339(),
                    message
                ],
            )?;
            outcome.settled = true;
        }
        outcome.safety_names_left = left;
        Ok(outcome)
    }
}

/// What the person chose for a send Code Hangar can't settle by itself (a
/// file it can't locate, or a safety name it can't remove). Serialized names
/// are the IPC names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecycleUnresolvedDecision {
    /// Put back every file whose only name left is its safety name, at its
    /// original path, never replacing anything. The send closes only when
    /// nothing is left open.
    PutBack,
    /// Remove every safety name whose file still has another name that opens
    /// to the same FileId and isn't delete-pending (in the Recycle Bin, the
    /// project or anywhere else). A safety name that is the file's last name
    /// is never removed. The send closes once no safety name is left.
    RemoveSafetyNames,
    /// Leave every safety name where it is, as the person's own copy, and
    /// close the send so file actions are no longer paused.
    KeepSafetyCopies,
}

/// The result of [`resolve_unresolved_send`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecycleResolveOutcome {
    /// The send no longer pauses file actions.
    pub settled: bool,
    pub put_back: u32,
    pub removed: u32,
    /// Safety names still on disk: the person's copies when the send was
    /// closed with [`RecycleUnresolvedDecision::KeepSafetyCopies`], otherwise
    /// what is still open.
    pub safety_names_left: Vec<PathBuf>,
}

/// The person's exit for an unresolved Recycle Bin send. First checks again
/// exactly as the reconciler does (never calling the shell), then carries
/// out `decision`. Refuses anything that isn't an unfinished Recycle Bin send
/// with [`ReviewDeleteError::NotAvailable`]. Nothing is ever deleted: a
/// safety name is removed only while the file keeps another live name.
pub fn resolve_unresolved_send(
    conn: &Connection,
    operation_id: i64,
    decision: RecycleUnresolvedDecision,
) -> Result<RecycleResolveOutcome, ReviewDeleteError> {
    use rusqlite::OptionalExtension as _;
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT kind, status FROM operation WHERE id = ?1",
            [operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match row {
        Some((kind, status))
            if kind == ReviewDeleteMode::RecycleBin.operation_kind()
                && matches!(
                    status.as_str(),
                    "executing" | "backup_running" | "verifying"
                ) => {}
        _ => return Err(ReviewDeleteError::NotAvailable),
    }
    #[cfg(windows)]
    {
        reconcile::resolve(conn, operation_id, decision)
    }
    #[cfg(not(windows))]
    {
        let _ = decision;
        Err(ReviewDeleteError::NotAvailable)
    }
}

/// [`resolve_unresolved_send`] for every unfinished Recycle Bin send, oldest
/// first. Returns each send's id and outcome.
pub fn resolve_unresolved_sends(
    conn: &Connection,
    decision: RecycleUnresolvedDecision,
) -> Result<Vec<(i64, RecycleResolveOutcome)>, ReviewDeleteError> {
    let operations: Vec<i64> = {
        let mut statement = conn.prepare(
            "SELECT id FROM operation
             WHERE kind = 'recycle'
               AND status IN ('executing', 'backup_running', 'verifying')
             ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    operations
        .into_iter()
        .map(|id| resolve_unresolved_send(conn, id, decision).map(|outcome| (id, outcome)))
        .collect()
}

/// Where a sent item is now, from its `$R` path and FileId (IPC names).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecycleBinPresence {
    InRecycleBin,
    /// The original path holds the same FileId again.
    RestoredOutside,
    /// Neither: the Recycle Bin was emptied or the item was removed from it.
    Gone,
    /// Where the file is can't be read right now (a lookup failed). Never
    /// reported as gone or as still there.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecycleStatusCount {
    pub status: RecycleBinPresence,
    pub count: u32,
}

/// The live Recycle Bin chips for one send: for every file that was sent,
/// whether its Recycle Bin name still holds it, its original path holds it
/// again, or neither. Read-only. Refuses an operation that isn't a Recycle
/// Bin send with [`ReviewDeleteError::NotAvailable`].
pub fn status(
    conn: &Connection,
    operation_id: i64,
) -> Result<Vec<RecycleStatusCount>, ReviewDeleteError> {
    use rusqlite::OptionalExtension as _;
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM operation WHERE id = ?1",
            [operation_id],
            |row| row.get(0),
        )
        .optional()?;
    if kind.as_deref() != Some(ReviewDeleteMode::RecycleBin.operation_kind()) {
        return Err(ReviewDeleteError::NotAvailable);
    }
    #[cfg(windows)]
    {
        presence_counts(conn, operation_id)
    }
    #[cfg(not(windows))]
    {
        Err(ReviewDeleteError::NotAvailable)
    }
}

#[cfg(windows)]
fn presence_counts(
    conn: &Connection,
    operation_id: i64,
) -> Result<Vec<RecycleStatusCount>, ReviewDeleteError> {
    use crate::bound_fs::{probe_file_identity, FileIdPresence};
    let mut statement = conn.prepare(
        "SELECT from_path, to_path, bytes, expected_volume_id, expected_file_id
         FROM operation_item
         WHERE operation_id = ?1 AND action = ?2 AND status = 'sent'",
    )?;
    let rows = statement.query_map(
        rusqlite::params![operation_id, ITEM_ACTION_RECYCLE_FILE],
        |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        },
    )?;
    let mut counts: BTreeMap<u8, u32> = BTreeMap::new();
    for row in rows {
        let (from, to, bytes, volume, file_id) = row?;
        let presence = match (from, to, volume, file_id) {
            (Some(from), Some(to), Some(volume_id), Some(file_id)) => {
                let stamp = crate::FileStamp {
                    volume_id,
                    file_id,
                    bytes: bytes
                        .and_then(|bytes| u64::try_from(bytes).ok())
                        .unwrap_or(0),
                    modified_unix_seconds: None,
                };
                let in_bin = probe_file_identity(Path::new(&to), &stamp);
                let at_original = probe_file_identity(Path::new(&from), &stamp);
                if in_bin == FileIdPresence::AtOriginalPath {
                    RecycleBinPresence::InRecycleBin
                } else if at_original == FileIdPresence::AtOriginalPath {
                    RecycleBinPresence::RestoredOutside
                } else if matches!(in_bin, FileIdPresence::Unknown(_))
                    || matches!(at_original, FileIdPresence::Unknown(_))
                {
                    // A failed lookup is never read as "gone".
                    RecycleBinPresence::Unknown
                } else {
                    RecycleBinPresence::Gone
                }
            }
            _ => RecycleBinPresence::Unknown,
        };
        let key = match presence {
            RecycleBinPresence::InRecycleBin => 0,
            RecycleBinPresence::RestoredOutside => 1,
            RecycleBinPresence::Gone => 2,
            RecycleBinPresence::Unknown => 3,
        };
        *counts.entry(key).or_default() += 1;
    }
    Ok(counts
        .into_iter()
        .map(|(key, count)| RecycleStatusCount {
            status: match key {
                0 => RecycleBinPresence::InRecycleBin,
                1 => RecycleBinPresence::RestoredOutside,
                2 => RecycleBinPresence::Gone,
                _ => RecycleBinPresence::Unknown,
            },
            count,
        })
        .collect())
}

/// Drive facts read from this system (drive type, file system, volume GUID,
/// the person's BitBucket settings and policies, current Recycle Bin usage,
/// the person's own SID and the safety folder location). Never reads anything
/// from the webview. On other systems every drive is unreadable.
#[derive(Debug, Clone)]
pub struct NativeRecycleFacts {
    target_root: PathBuf,
}

impl NativeRecycleFacts {
    /// Facts for a send whose reviewed target is `target_root` (the safety
    /// folder may be made next to it).
    pub fn new(target_root: &Path) -> Self {
        Self {
            target_root: target_root.to_path_buf(),
        }
    }
}

impl RecycleFactsSource for NativeRecycleFacts {
    fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts> {
        #[cfg(windows)]
        {
            native::drive_facts(path, &self.target_root)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, &self.target_root);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the Recycle Bin is only offered on Windows",
            ))
        }
    }

    fn allocation_unit(&self, path: &Path) -> io::Result<u64> {
        #[cfg(windows)]
        {
            native::allocation_unit(path)
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the Recycle Bin is only offered on Windows",
            ))
        }
    }
}

/// The production shell seam: one `IFileOperation` delete with
/// `FOFX_RECYCLEONDELETE`, no UI and no connected files, on its own
/// apartment-threaded thread, whose progress sink cancels any delete Windows
/// won't route to the Recycle Bin. Refuses (and does nothing) while Code
/// Hangar runs elevated or for a path the shell would read differently. On
/// other systems it does nothing and reports failure.
#[derive(Debug, Clone, Copy, Default)]
pub struct NativeShellRecycler;

impl ShellRecycler for NativeShellRecycler {
    fn send_to_recycle_bin(
        &self,
        item_root: &Path,
        authority: &ShellHandoffAuthority,
    ) -> ShellRecycleOutcome {
        #[cfg(windows)]
        {
            native::shell_send(item_root, authority)
        }
        #[cfg(not(windows))]
        {
            let _ = (item_root, authority);
            ShellRecycleOutcome::failed(SHELL_E_ACCESS_DENIED)
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::os::windows::ffi::OsStrExt as _;

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }

    fn volume_root(path: &Path) -> io::Result<String> {
        use windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW;
        let wide_path = wide(drive_form_path(path).as_os_str());
        let mut buffer = vec![0u16; 1024];
        let ok = unsafe {
            GetVolumePathNameW(wide_path.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(from_wide(&buffer))
    }

    fn drive_kind(root: &str) -> RecycleDriveKind {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows_sys::Win32::System::WindowsProgramming::{
            DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
        };
        let root = wide(std::ffi::OsStr::new(root));
        match unsafe { GetDriveTypeW(root.as_ptr()) } {
            DRIVE_FIXED => RecycleDriveKind::Fixed,
            DRIVE_REMOVABLE => RecycleDriveKind::Removable,
            DRIVE_REMOTE => RecycleDriveKind::Remote,
            DRIVE_CDROM => RecycleDriveKind::CdRom,
            DRIVE_RAMDISK => RecycleDriveKind::RamDisk,
            _ => RecycleDriveKind::Unknown,
        }
    }

    fn file_system(root: &str) -> Option<String> {
        use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
        let root = wide(std::ffi::OsStr::new(root));
        let mut name = [0u16; 64];
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                name.as_mut_ptr(),
                name.len() as u32,
            )
        };
        (ok != 0).then(|| from_wide(&name))
    }

    fn volume_guid(root: &str) -> Option<String> {
        use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
        let root = wide(std::ffi::OsStr::new(root));
        let mut buffer = [0u16; 128];
        let ok = unsafe {
            GetVolumeNameForVolumeMountPointW(
                root.as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
            )
        };
        (ok != 0).then(|| from_wide(&buffer))
    }

    fn total_bytes(root: &str) -> Option<u64> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let root = wide(std::ffi::OsStr::new(root));
        let mut available = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        let ok =
            unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut available, &mut total, &mut free) };
        (ok != 0).then_some(total)
    }

    /// Bytes per cluster of the volume at `root`.
    fn cluster_bytes(root: &str) -> Option<u64> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceW;
        let root = wide(std::ffi::OsStr::new(root));
        let mut sectors_per_cluster = 0u32;
        let mut bytes_per_sector = 0u32;
        let mut free_clusters = 0u32;
        let mut total_clusters = 0u32;
        let ok = unsafe {
            GetDiskFreeSpaceW(
                root.as_ptr(),
                &mut sectors_per_cluster,
                &mut bytes_per_sector,
                &mut free_clusters,
                &mut total_clusters,
            )
        };
        let bytes = u64::from(sectors_per_cluster) * u64::from(bytes_per_sector);
        (ok != 0 && bytes > 0).then_some(bytes)
    }

    pub(super) fn allocation_unit(path: &Path) -> io::Result<u64> {
        let root = volume_root(path)?;
        cluster_bytes(&root)
            .map(|cluster| cluster.max(RECYCLE_ALLOCATION_UNIT))
            .ok_or_else(|| io::Error::other("the drive's cluster size can't be read"))
    }

    fn used_bytes(root: &str) -> Option<u64> {
        use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
        let root = wide(std::ffi::OsStr::new(root));
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..SHQUERYRBINFO::default()
        };
        let result = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
        (result >= 0).then(|| u64::try_from(info.i64Size).unwrap_or(0))
    }

    enum RegValue {
        Value(u32),
        Missing,
        Unreadable,
    }

    fn reg_dword(
        hive: windows_sys::Win32::System::Registry::HKEY,
        key: &str,
        value: &str,
    ) -> RegValue {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_DWORD};
        let key = wide(std::ffi::OsStr::new(key));
        let value = wide(std::ffi::OsStr::new(value));
        let mut data = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                hive,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        match status {
            ERROR_SUCCESS => RegValue::Value(data),
            ERROR_FILE_NOT_FOUND => RegValue::Missing,
            _ => RegValue::Unreadable,
        }
    }

    fn reg_key_exists(hive: windows_sys::Win32::System::Registry::HKEY, key: &str) -> bool {
        use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, KEY_READ};
        let key = wide(std::ffi::OsStr::new(key));
        let mut opened: HKEY = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(hive, key.as_ptr(), 0, KEY_READ, &mut opened) };
        if status == 0 {
            unsafe { RegCloseKey(opened) };
            true
        } else {
            false
        }
    }

    /// Run `read` with this process's token (TOKEN_QUERY), closing it after.
    fn with_process_token<T>(
        read: impl FnOnce(windows_sys::Win32::Foundation::HANDLE) -> io::Result<T>,
    ) -> io::Result<T> {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::Security::TOKEN_QUERY;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = read(token);
        unsafe { CloseHandle(token) };
        result
    }

    /// True when this process runs elevated (an administrator token). The
    /// Recycle Bin is only ever used non-elevated, as the signed-in person;
    /// an unreadable answer counts as elevated.
    pub(super) fn process_is_elevated() -> bool {
        use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION};
        with_process_token(|token| {
            let mut elevation = TOKEN_ELEVATION::default();
            let mut needed = 0u32;
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    TokenElevation,
                    (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                    std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                    &mut needed,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(elevation.TokenIsElevated != 0)
        })
        .unwrap_or(true)
    }

    /// The signed-in person's SID as text (`S-1-5-21-…`).
    pub(super) fn own_sid() -> io::Result<String> {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_USER};

        with_process_token(|token| {
            let mut needed = 0u32;
            unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
            if unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 8) as u32,
                    &mut needed,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
            let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
            if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut length = 0usize;
            while unsafe { *text.add(length) } != 0 {
                length += 1;
            }
            let sid = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
            unsafe { LocalFree(text.cast()) };
            Ok(sid)
        })
    }

    fn same_volume(path: &Path, volume_id: &str) -> bool {
        crate::bound_fs::nearest_directory_volume_id(path).is_ok_and(|found| found == volume_id)
    }

    pub(super) fn drive_facts(path: &Path, target_root: &Path) -> io::Result<RecycleDriveFacts> {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
        const BITBUCKET: &str =
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";

        if process_is_elevated() {
            // The per-user Recycle Bin is only offered to the signed-in person
            // running Code Hangar normally, never to an elevated process.
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Code Hangar runs elevated; the Recycle Bin is only used non-elevated",
            ));
        }
        let root = volume_root(path)?;
        // Read from the folder holding `path` (or the nearest one above it):
        // the lookup binds folders only.
        let volume_id =
            crate::bound_fs::nearest_directory_volume_id(path.parent().unwrap_or(path)).ok();
        let guid = volume_guid(&root);
        let braces = guid.as_deref().and_then(|guid| {
            let start = guid.find('{')?;
            let end = guid.find('}')?;
            (end > start).then(|| guid[start..=end].to_string())
        });
        let key = braces
            .as_deref()
            .map(|braces| format!(r"{BITBUCKET}\{braces}"));
        let bitbucket_key_present = key
            .as_deref()
            .is_some_and(|key| reg_key_exists(HKEY_CURRENT_USER, key));
        let (nuke_on_delete, capacity_mb) = match key.as_deref() {
            Some(key) if bitbucket_key_present => (
                match reg_dword(HKEY_CURRENT_USER, key, "NukeOnDelete") {
                    RegValue::Value(value) => Some(value != 0),
                    RegValue::Missing | RegValue::Unreadable => None,
                },
                match reg_dword(HKEY_CURRENT_USER, key, "MaxCapacity") {
                    RegValue::Value(value) => Some(u64::from(value)),
                    RegValue::Missing | RegValue::Unreadable => None,
                },
            ),
            _ => (None, None),
        };
        let policy = |value: &str| -> RegValue {
            match reg_dword(HKEY_CURRENT_USER, POLICIES, value) {
                RegValue::Missing => reg_dword(HKEY_LOCAL_MACHINE, POLICIES, value),
                other => other,
            }
        };
        // An unreadable policy value counts as "off": never guess it's on.
        let policy_no_recycle_files = match policy("NoRecycleFiles") {
            RegValue::Value(value) => value != 0,
            RegValue::Missing => false,
            RegValue::Unreadable => true,
        };
        let max_capacity_bytes = match policy("RecycleBinSize") {
            RegValue::Value(percent) => {
                total_bytes(&root).map(|total| total / 100 * u64::from(percent.min(100)))
            }
            RegValue::Unreadable => None,
            RegValue::Missing => capacity_mb.map(|mb| mb.saturating_mul(1024 * 1024)),
        };
        let recycle_bin_folder = own_sid()
            .ok()
            .map(|sid| Path::new(&root).join("$Recycle.Bin").join(sid));
        let safety_folder = volume_id.as_deref().and_then(|volume| {
            let appdata = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join("CodeHangar").join(RECYCLE_SAFETY_APPDATA_LEAF));
            // Never inside the reviewed target: see `safety_folder_outside`.
            let outside = |path: &PathBuf| {
                path_key(path) != path_key(target_root) && !is_strictly_inside(path, target_root)
            };
            if let Some(appdata) = appdata.filter(|path| outside(path) && same_volume(path, volume))
            {
                return Some(appdata);
            }
            target_root
                .parent()
                .filter(|parent| same_volume(parent, volume))
                .map(Path::to_path_buf)
        });
        Ok(RecycleDriveFacts {
            drive: display_drive(path),
            kind: drive_kind(&root),
            file_system: file_system(&root).unwrap_or_default(),
            volume_guid: guid,
            volume_id,
            bitbucket_key_present,
            nuke_on_delete,
            policy_no_recycle_files,
            max_capacity_bytes,
            used_bytes: used_bytes(&root),
            safety_folder,
            recycle_bin_folder,
        })
    }

    /// How long one shell call may take before Code Hangar stops waiting.
    /// The call keeps running on its own thread; every file is then
    /// classified by its FileId as usual (and an unfinished item stays
    /// unresolved).
    const SHELL_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

    #[cfg(test)]
    type BeforeShellWorkerHook = Box<dyn FnOnce(&Path)>;

    #[cfg(test)]
    thread_local! {
        /// Runs after the caller-thread authority proof and before the worker
        /// starts. Tests use it to replace the pathname occupant in the old
        /// TOCTOU window; the worker proof must then refuse before COM runs.
        pub(super) static BEFORE_SHELL_WORKER: std::cell::RefCell<Option<BeforeShellWorkerHook>> =
            const { std::cell::RefCell::new(None) };
    }

    fn before_shell_worker(_path: &Path) {
        #[cfg(test)]
        BEFORE_SHELL_WORKER.with(|slot| {
            if let Some(hook) = slot.borrow_mut().take() {
                hook(_path);
            }
        });
    }

    #[cfg(test)]
    pub(super) fn shell_authority_for_test(path: &Path) -> Option<ShellHandoffAuthority> {
        current_shell_authority(path)
    }

    pub(super) fn shell_send(
        item_root: &Path,
        authority: &ShellHandoffAuthority,
    ) -> ShellRecycleOutcome {
        if process_is_elevated() {
            return ShellRecycleOutcome::failed(SHELL_E_ACCESS_DENIED);
        }
        if !shell_addresses_exactly(item_root) || !shell_authority_matches(item_root, authority) {
            return ShellRecycleOutcome::failed(SHELL_E_ACCESS_DENIED);
        }
        before_shell_worker(item_root);
        let root = drive_form_path(item_root);
        let authority = authority.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("code-hangar-recycle".to_string())
            .spawn(move || {
                let _ = sender.send(file_operation::recycle(&root, &authority));
            });
        if spawned.is_err() {
            return ShellRecycleOutcome::failed(SHELL_E_ACCESS_DENIED);
        }
        match receiver.recv_timeout(SHELL_CALL_TIMEOUT) {
            Ok(outcome) => outcome,
            Err(_) => ShellRecycleOutcome::failed(SHELL_E_TIMEOUT),
        }
    }

    /// `IFileOperation` through hand-written COM vtables over `windows-sys`
    /// (the base build carries no COM wrapper crate).
    mod file_operation {
        use super::super::{ShellHandoffAuthority, ShellRecycleOutcome};
        use std::cell::Cell;
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt as _;
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicU32, Ordering};
        use windows_sys::core::{GUID, HRESULT, PCWSTR, PWSTR};
        use windows_sys::Win32::Foundation::{
            E_ABORT, E_ACCESSDENIED, E_NOINTERFACE, E_POINTER, S_OK,
        };
        use windows_sys::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        use windows_sys::Win32::UI::Shell::{
            FileOperation, SHCreateItemFromParsingName, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO,
            FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, SIGDN_FILESYSPATH,
            TSF_DELETE_RECYCLE_IF_POSSIBLE,
        };

        const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
        const IID_IFILE_OPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
        const IID_IFILE_OPERATION_PROGRESS_SINK: GUID =
            GUID::from_u128(0x04b0f1a7_9490_44bc_96e1_4296a31252e2);
        const IID_ISHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);

        type Raw = *mut c_void;

        #[repr(C)]
        struct IUnknownVtbl {
            query_interface: unsafe extern "system" fn(Raw, *const GUID, *mut Raw) -> HRESULT,
            add_ref: unsafe extern "system" fn(Raw) -> u32,
            release: unsafe extern "system" fn(Raw) -> u32,
        }

        /// `IShellItem`, used only to recover the exact filesystem path that
        /// Windows is about to delete in `PreDeleteItem`.
        #[repr(C)]
        struct IShellItemVtbl {
            base: IUnknownVtbl,
            _bind_to_handler: usize,
            _get_parent: usize,
            get_display_name: unsafe extern "system" fn(Raw, i32, *mut PWSTR) -> HRESULT,
            _get_attributes: usize,
            _compare: usize,
        }

        /// `IFileOperation`, in declaration order (shobjidl_core.h). Slots
        /// Code Hangar never calls are kept as pointer-sized placeholders.
        #[repr(C)]
        struct IFileOperationVtbl {
            base: IUnknownVtbl,
            advise: unsafe extern "system" fn(Raw, Raw, *mut u32) -> HRESULT,
            unadvise: unsafe extern "system" fn(Raw, u32) -> HRESULT,
            set_operation_flags: unsafe extern "system" fn(Raw, u32) -> HRESULT,
            _set_progress_message: usize,
            _set_progress_dialog: usize,
            _set_properties: usize,
            _set_owner_window: usize,
            _apply_properties_to_item: usize,
            _apply_properties_to_items: usize,
            _rename_item: usize,
            _rename_items: usize,
            _move_item: usize,
            _move_items: usize,
            _copy_item: usize,
            _copy_items: usize,
            delete_item: unsafe extern "system" fn(Raw, Raw, Raw) -> HRESULT,
            _delete_items: usize,
            _new_item: usize,
            perform_operations: unsafe extern "system" fn(Raw) -> HRESULT,
            get_any_operations_aborted: unsafe extern "system" fn(Raw, *mut i32) -> HRESULT,
        }

        /// `IFileOperationProgressSink`, in declaration order.
        #[repr(C)]
        struct SinkVtbl {
            base: IUnknownVtbl,
            start_operations: unsafe extern "system" fn(Raw) -> HRESULT,
            finish_operations: unsafe extern "system" fn(Raw, HRESULT) -> HRESULT,
            pre_rename_item: unsafe extern "system" fn(Raw, u32, Raw, PCWSTR) -> HRESULT,
            post_rename_item:
                unsafe extern "system" fn(Raw, u32, Raw, PCWSTR, HRESULT, Raw) -> HRESULT,
            pre_move_item: unsafe extern "system" fn(Raw, u32, Raw, Raw, PCWSTR) -> HRESULT,
            post_move_item:
                unsafe extern "system" fn(Raw, u32, Raw, Raw, PCWSTR, HRESULT, Raw) -> HRESULT,
            pre_copy_item: unsafe extern "system" fn(Raw, u32, Raw, Raw, PCWSTR) -> HRESULT,
            post_copy_item:
                unsafe extern "system" fn(Raw, u32, Raw, Raw, PCWSTR, HRESULT, Raw) -> HRESULT,
            pre_delete_item: unsafe extern "system" fn(Raw, u32, Raw) -> HRESULT,
            post_delete_item: unsafe extern "system" fn(Raw, u32, Raw, HRESULT, Raw) -> HRESULT,
            pre_new_item: unsafe extern "system" fn(Raw, u32, Raw, PCWSTR) -> HRESULT,
            post_new_item: unsafe extern "system" fn(
                Raw,
                u32,
                Raw,
                PCWSTR,
                PCWSTR,
                u32,
                HRESULT,
                Raw,
            ) -> HRESULT,
            update_progress: unsafe extern "system" fn(Raw, u32, u32) -> HRESULT,
            reset_timer: unsafe extern "system" fn(Raw) -> HRESULT,
            pause_timer: unsafe extern "system" fn(Raw) -> HRESULT,
            resume_timer: unsafe extern "system" fn(Raw) -> HRESULT,
        }

        /// The progress sink. Lives in a `Box` owned by [`recycle`]; COM's
        /// reference count never frees it (if the shell still holds a
        /// reference when the call is over, the box is leaked instead).
        #[repr(C)]
        struct Sink {
            vtbl: *const SinkVtbl,
            refs: AtomicU32,
            expected_path: PathBuf,
            authority: ShellHandoffAuthority,
            /// `PreDeleteItem` calls without `TSF_DELETE_RECYCLE_IF_POSSIBLE`
            /// (each was cancelled).
            refused: Cell<u32>,
            /// `PreDeleteItem` calls that go to the Recycle Bin.
            recycled: Cell<u32>,
            /// The first failure the shell reported for an item or the whole
            /// call (`PostDeleteItem`, `FinishOperations`); 0 when none.
            failure: Cell<HRESULT>,
        }

        unsafe fn sink<'a>(this: Raw) -> &'a Sink {
            unsafe { &*(this as *const Sink) }
        }

        unsafe extern "system" fn query_interface(
            this: Raw,
            riid: *const GUID,
            out: *mut Raw,
        ) -> HRESULT {
            if out.is_null() {
                return E_POINTER;
            }
            let wanted = unsafe { &*riid };
            let same = |known: &GUID| {
                known.data1 == wanted.data1
                    && known.data2 == wanted.data2
                    && known.data3 == wanted.data3
                    && known.data4 == wanted.data4
            };
            if same(&IID_IUNKNOWN) || same(&IID_IFILE_OPERATION_PROGRESS_SINK) {
                unsafe {
                    add_ref(this);
                    *out = this;
                }
                S_OK
            } else {
                unsafe { *out = std::ptr::null_mut() };
                E_NOINTERFACE
            }
        }

        unsafe extern "system" fn add_ref(this: Raw) -> u32 {
            unsafe { sink(this) }.refs.fetch_add(1, Ordering::SeqCst) + 1
        }

        unsafe extern "system" fn release(this: Raw) -> u32 {
            unsafe { sink(this) }
                .refs
                .fetch_sub(1, Ordering::SeqCst)
                .saturating_sub(1)
        }

        unsafe extern "system" fn ok0(_this: Raw) -> HRESULT {
            S_OK
        }

        unsafe extern "system" fn finish(this: Raw, result: HRESULT) -> HRESULT {
            let sink = unsafe { sink(this) };
            if result < 0 && sink.failure.get() == 0 {
                sink.failure.set(result);
            }
            S_OK
        }

        unsafe extern "system" fn pre_rename(_: Raw, _: u32, _: Raw, _: PCWSTR) -> HRESULT {
            S_OK
        }

        unsafe extern "system" fn post_rename(
            _: Raw,
            _: u32,
            _: Raw,
            _: PCWSTR,
            _: HRESULT,
            _: Raw,
        ) -> HRESULT {
            S_OK
        }

        unsafe extern "system" fn pre_move(_: Raw, _: u32, _: Raw, _: Raw, _: PCWSTR) -> HRESULT {
            S_OK
        }

        unsafe extern "system" fn post_move(
            _: Raw,
            _: u32,
            _: Raw,
            _: Raw,
            _: PCWSTR,
            _: HRESULT,
            _: Raw,
        ) -> HRESULT {
            S_OK
        }

        unsafe fn shell_item_path(item: Raw) -> Option<PathBuf> {
            if item.is_null() {
                return None;
            }
            let vtbl = unsafe { &**(item as *const *const IShellItemVtbl) };
            let mut display: PWSTR = std::ptr::null_mut();
            let result = unsafe { (vtbl.get_display_name)(item, SIGDN_FILESYSPATH, &mut display) };
            if result < 0 || display.is_null() {
                return None;
            }
            let mut length = 0usize;
            while unsafe { *display.add(length) } != 0 {
                length += 1;
            }
            let path = PathBuf::from(String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(display, length)
            }));
            unsafe { CoTaskMemFree(display.cast()) };
            Some(path)
        }

        /// The guard: a delete Windows won't route to the Recycle Bin (too
        /// big, name too long inside it, Recycle Bin off …) is cancelled here,
        /// before anything is deleted, together with the rest of the call.
        /// The shell's own item is also rebound here: a pathname occupant
        /// replaced after review is never accepted merely because its spelling
        /// is unchanged.
        unsafe extern "system" fn pre_delete(this: Raw, flags: u32, item: Raw) -> HRESULT {
            let sink = unsafe { sink(this) };
            if flags & (TSF_DELETE_RECYCLE_IF_POSSIBLE as u32) == 0 {
                sink.refused.set(sink.refused.get() + 1);
                E_ABORT
            } else if unsafe { shell_item_path(item) }.is_none_or(|path| {
                super::super::path_key(&path) != super::super::path_key(&sink.expected_path)
                    || !super::super::shell_authority_matches(&path, &sink.authority)
            }) {
                if sink.failure.get() == 0 {
                    sink.failure.set(E_ACCESSDENIED);
                }
                E_ABORT
            } else {
                sink.recycled.set(sink.recycled.get() + 1);
                S_OK
            }
        }

        unsafe extern "system" fn post_delete(
            this: Raw,
            _flags: u32,
            _item: Raw,
            result: HRESULT,
            _in_bin: Raw,
        ) -> HRESULT {
            let sink = unsafe { sink(this) };
            if result < 0 && sink.failure.get() == 0 {
                sink.failure.set(result);
            }
            S_OK
        }

        unsafe extern "system" fn post_new(
            _: Raw,
            _: u32,
            _: Raw,
            _: PCWSTR,
            _: PCWSTR,
            _: u32,
            _: HRESULT,
            _: Raw,
        ) -> HRESULT {
            S_OK
        }

        unsafe extern "system" fn update(_: Raw, _: u32, _: u32) -> HRESULT {
            S_OK
        }

        static SINK_VTBL: SinkVtbl = SinkVtbl {
            base: IUnknownVtbl {
                query_interface,
                add_ref,
                release,
            },
            start_operations: ok0,
            finish_operations: finish,
            pre_rename_item: pre_rename,
            post_rename_item: post_rename,
            pre_move_item: pre_move,
            post_move_item: post_move,
            pre_copy_item: pre_move,
            post_copy_item: post_move,
            pre_delete_item: pre_delete,
            post_delete_item: post_delete,
            pre_new_item: pre_rename,
            post_new_item: post_new,
            update_progress: update,
            reset_timer: ok0,
            pause_timer: ok0,
            resume_timer: ok0,
        };

        /// Release a COM pointer (null is ignored).
        unsafe fn release_com(object: Raw) {
            if !object.is_null() {
                let vtbl = unsafe { *(object as *const *const IUnknownVtbl) };
                unsafe { ((*vtbl).release)(object) };
            }
        }

        /// Send `root` to the Recycle Bin with one `IFileOperation`, on the
        /// calling thread (which this initializes as a single-threaded
        /// apartment).
        pub(super) fn recycle(
            root: &Path,
            authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            // The caller-thread proof can be raced before this worker starts.
            // Refuse before initializing COM unless the exact object is still
            // present, direct-local and unchanged.
            if !super::super::shell_authority_matches(root, authority) {
                return ShellRecycleOutcome::failed(E_ACCESSDENIED);
            }
            let initialized = unsafe {
                CoInitializeEx(
                    std::ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            } >= 0;
            let outcome = unsafe { run(root, authority) };
            if initialized {
                unsafe { CoUninitialize() };
            }
            outcome
        }

        unsafe fn run(root: &Path, authority: &ShellHandoffAuthority) -> ShellRecycleOutcome {
            let path: Vec<u16> = root
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut item: Raw = std::ptr::null_mut();
            let created = unsafe {
                SHCreateItemFromParsingName(
                    path.as_ptr(),
                    std::ptr::null_mut(),
                    &IID_ISHELL_ITEM,
                    &mut item,
                )
            };
            if created < 0 || item.is_null() {
                return ShellRecycleOutcome::failed(created);
            }
            // `SHCreateItemFromParsingName` is itself pathname based. Recheck
            // immediately after it returns; `PreDeleteItem` repeats the same
            // proof on the resulting IShellItem just before Windows acts.
            if !super::super::shell_authority_matches(root, authority) {
                unsafe { release_com(item) };
                return ShellRecycleOutcome::failed(E_ACCESSDENIED);
            }
            let mut operation: Raw = std::ptr::null_mut();
            let made = unsafe {
                CoCreateInstance(
                    &FileOperation,
                    std::ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_IFILE_OPERATION,
                    &mut operation,
                )
            };
            if made < 0 || operation.is_null() {
                unsafe { release_com(item) };
                return ShellRecycleOutcome::failed(made);
            }
            let sink = Box::new(Sink {
                vtbl: &SINK_VTBL,
                refs: AtomicU32::new(1),
                expected_path: root.to_path_buf(),
                authority: authority.clone(),
                refused: Cell::new(0),
                recycled: Cell::new(0),
                failure: Cell::new(0),
            });
            let sink_ptr = &*sink as *const Sink as Raw;
            let vtbl = unsafe { &**(operation as *const *const IFileOperationVtbl) };
            let mut cookie = 0u32;
            let mut aborted = 0i32;
            let flags =
                FOF_NO_UI | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NO_CONNECTED_ELEMENTS;
            let mut result = unsafe { (vtbl.set_operation_flags)(operation, flags) };
            let mut advised = false;
            if result >= 0 {
                result = unsafe { (vtbl.advise)(operation, sink_ptr, &mut cookie) };
                advised = result >= 0;
            }
            if result >= 0 {
                result = unsafe { (vtbl.delete_item)(operation, item, std::ptr::null_mut()) };
            }
            if result >= 0 {
                result = unsafe { (vtbl.perform_operations)(operation) };
                let queried = unsafe { (vtbl.get_any_operations_aborted)(operation, &mut aborted) };
                if queried < 0 {
                    aborted = 1;
                }
            }
            if advised {
                unsafe { (vtbl.unadvise)(operation, cookie) };
            }
            unsafe {
                release_com(operation);
                release_com(item);
            }
            let refused = sink.refused.get() > 0;
            let failure = sink.failure.get();
            // `PerformOperations` can return S_OK with the item not done (a
            // file in use, for example): report the item's own failure.
            let return_code = if result < 0 {
                result
            } else if refused {
                E_ABORT
            } else if failure < 0 {
                failure
            } else if aborted != 0 {
                E_ABORT
            } else {
                result
            };
            let outcome = ShellRecycleOutcome {
                return_code,
                any_operations_aborted: aborted != 0 || refused || return_code < 0,
                outright_delete_refused: refused,
            };
            if sink.refs.load(Ordering::SeqCst) == 1 {
                drop(sink);
            } else {
                // The shell still holds the sink: never free what it may call.
                std::mem::forget(sink);
            }
            outcome
        }
    }
}

#[cfg(test)]
mod tests;
