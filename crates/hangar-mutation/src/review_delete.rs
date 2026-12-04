//! Review & clean delete: "Back up, then delete" and "Delete permanently, no
//! backup".
//!
//! The person picks one mode for the objects of one reviewed cleanup check.
//! This module holds the contract every front codes against:
//!
//! - [`ReviewDeleteMode`], the reasons a file stays ([`KeptReason`]) and the
//!   journal vocabulary (operation kinds, item action and item statuses);
//! - the in-memory [`ReviewDeletePreview`] and its v2 digest, which binds the
//!   exact reviewed list, identities and hashes into the single-use grant
//!   ([`crate::ReviewDeleteBinding`]);
//! - the executor, reconciler and status entry points.
//!
//! Journal contract (both in-place kinds; the Recycle Bin kind is in
//! `recycle.rs`):
//!
//! - `operation.kind` is `delete_after_backup` or `delete_no_backup`;
//!   `plan_json` is a serialized [`ReviewDeletePlanRecord`]. The operation is
//!   `executing` while it runs and stays `executing` (mutation-blocking) while
//!   any item is non-terminal. Terminal statuses are in
//!   [`ReviewDeleteOperationStatus`].
//! - Every reviewed file is one `operation_item` with action
//!   [`ITEM_ACTION_DELETE_FILE`], journaled `planned` with its expected identity
//!   (`expected_volume_id`, `expected_file_id`, `bytes`,
//!   `expected_modified_unix_seconds`, `expected_blake3`) in one transaction
//!   before the first side effect. Each item's intent is committed
//!   `planned → deleting` by compare-and-set before its disposition. A kept item
//!   records its [`KeptReason`] in `reason_code`.
//! - Folders this delete emptied are removed through their exact handle,
//!   deepest first, never above the reviewed target and never one holding a
//!   file that stays. Their rows use action `remove_dir`, journaled
//!   `deleting` before the removal, then `deleted` or `kept`.
//! - Freed space is recorded in `mutation_space_effect` with
//!   [`crate::SpaceEffectStage::SourceDeletedAfterBackup`] or
//!   [`crate::SpaceEffectStage::SourceDeletedNoBackup`].
//!
//! Reconciliation never resumes, never rolls back and is never reported as
//! "undone": it counts into the `delete_*` fields of
//! [`crate::RecoveryReport`], never into `recovered_operations` or
//! `rolled_back_items`.
//!
//! How a file is deleted (both in-place modes, Windows only):
//!
//! 1. It is bound through one share-zero, no-follow handle with DELETE access
//!    and every ancestor folder held (`bound_fs::ExclusiveBoundFile`). Another
//!    program holding it open keeps it (`inUse`); a different file, size or
//!    time keeps it (`changedSinceCheck`); a second name keeps it
//!    (`multiName`); in "Back up, then delete" a named stream other than the
//!    download mark keeps it (`extraData`). None of these get a delete intent.
//! 2. Its intent is committed `planned → deleting`.
//! 3. `dispose_confirmed` re-checks identity, bytes (BLAKE3), names and
//!    streams on that handle, sets delete-pending ignoring the read-only
//!    attribute, proves the pending state on the same handle and closes it.
//!    Anything unproved is cancelled on that handle, or measured by FileId
//!    when the cancel itself fails.
//! 4. The outcome and, for a deleted file, its space effect are committed in
//!    one transaction.
//!
//! "Back up, then delete" also reloads the verified backup made for this check
//! before anything is written, deletes only files that backup content-covers
//! (same source stamp and BLAKE3), and keeps the backup copies of each chunk
//! of [`PAYLOAD_CHUNK`] files open and checked while that chunk is deleted.
//! The delete leaves the backup in place; it goes only when the person deletes
//! it in Recovery (`backup_delete`).
//!
//! Links (junctions, symbolic links, other reparse points) and cloud-synced
//! entries are never candidates. The API layer lists each one as kept
//! ([`KeptReason::Link`], [`KeptReason::CloudOnly`]). The preview keeps any
//! candidate at or below a kept link as [`KeptReason::InsideLink`] without
//! reading it. It reads where each kept link points from the link's own
//! reparse data, without following it (`link_targets`), and keeps every
//! candidate at or below a target inside the reviewed folder (or every
//! candidate, for a target at or above the reviewed folder) as
//! [`KeptReason::LinkTarget`]; a link whose target can't be read stays as
//! [`KeptReason::UnreadLink`] and keeps everything in the reviewed folder as
//! [`KeptReason::BesideUnreadLink`]. A folder holding a kept entry is never
//! removed. Nothing is ever read, followed or deleted through a link, and
//! nothing in the reviewed list that a link points to is deleted. A target
//! outside the reviewed list is never touched either: only reviewed files are
//! ever deleted.
//!
//! No step uses the elevated helper, creates a recovery-folder entry or runs
//! for anyone but the person in the app.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::bound_fs::{DirectLocalPathPresence, FileStamp};
use crate::confirm::{ConfirmAction, ReviewDeleteAuthority, ReviewDeleteBinding};
use crate::journal::SpaceEffectStage;
use crate::progress::{MutationPhase, MutationStep, MutationWatcher, SilentWatcher};
use crate::recover::{RecoveryError, RecoveryReport};
use crate::recycle::{
    RecycleDrivePreview, RecycleDriveState, RecycleFactsSource, RecycleItemKind, RecycleItemPlan,
};

/// "Back up, then delete": how many files are deleted while one set of backup
/// copies is held open and checked. Bounds the open handles to this many.
pub const PAYLOAD_CHUNK: usize = 1_000;

/// The most files one reviewed delete may hold, in the preview and in its
/// grant. A named bound so the preview, the grant and the executor agree; it is
/// separate from the elevated helper's per-invocation cap on purpose.
pub const REVIEW_DELETE_MAX_OBJECTS: u32 = 262_144;

/// How long a preview (and the grant issued for it) stays valid.
pub const REVIEW_DELETE_PREVIEW_TTL_SECONDS: u64 = 5 * 60;

/// Domain separator hashed first into every review-delete digest.
pub const REVIEW_DELETE_DIGEST_DOMAIN: &str = "codehangar/review-delete-preview/1";

/// `operation.kind` for "Back up, then delete".
pub const OPERATION_KIND_DELETE_AFTER_BACKUP: &str = "delete_after_backup";
/// `operation.kind` for "Delete permanently, no backup".
pub const OPERATION_KIND_DELETE_NO_BACKUP: &str = "delete_no_backup";
/// `operation.kind` for "Send to the Recycle Bin".
pub const OPERATION_KIND_RECYCLE: &str = "recycle";

/// Every operation kind the Review & clean delete modes write. The generic
/// move rollback excludes all of them.
pub const REVIEW_DELETE_OPERATION_KINDS: [&str; 3] = [
    OPERATION_KIND_DELETE_AFTER_BACKUP,
    OPERATION_KIND_DELETE_NO_BACKUP,
    OPERATION_KIND_RECYCLE,
];

/// `operation_item.action` for one reviewed file of an in-place delete. It is
/// distinct from every move/restore/purge action, so no other reconciler ever
/// selects these rows.
pub const ITEM_ACTION_DELETE_FILE: &str = "review_delete_file";

/// The three ways to delete from Review & clean. The serialized names are the
/// IPC names (`backupThenDelete`, `recycleBin`, `noBackup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewDeleteMode {
    /// Verified backup made for this check, then an in-place exact-handle
    /// delete of each covered file.
    BackupThenDelete,
    /// One `SHFileOperationW` call per item, behind a hard-link safety net.
    RecycleBin,
    /// Exact-handle delete with no copy of any kind.
    NoBackup,
}

impl ReviewDeleteMode {
    pub const ALL: [ReviewDeleteMode; 3] = [
        ReviewDeleteMode::BackupThenDelete,
        ReviewDeleteMode::RecycleBin,
        ReviewDeleteMode::NoBackup,
    ];

    /// The IPC name.
    pub fn as_str(self) -> &'static str {
        match self {
            ReviewDeleteMode::BackupThenDelete => "backupThenDelete",
            ReviewDeleteMode::RecycleBin => "recycleBin",
            ReviewDeleteMode::NoBackup => "noBackup",
        }
    }

    /// Parse the IPC name. Anything else is refused.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == value)
    }

    /// The only grant kind that can authorize this mode.
    pub fn confirm_action(self) -> ConfirmAction {
        match self {
            ReviewDeleteMode::BackupThenDelete => ConfirmAction::DeleteAfterBackup,
            ReviewDeleteMode::RecycleBin => ConfirmAction::SendToRecycleBin,
            ReviewDeleteMode::NoBackup => ConfirmAction::DeleteWithoutBackup,
        }
    }

    /// The `operation.kind` this mode journals.
    pub fn operation_kind(self) -> &'static str {
        match self {
            ReviewDeleteMode::BackupThenDelete => OPERATION_KIND_DELETE_AFTER_BACKUP,
            ReviewDeleteMode::RecycleBin => OPERATION_KIND_RECYCLE,
            ReviewDeleteMode::NoBackup => OPERATION_KIND_DELETE_NO_BACKUP,
        }
    }

    /// The mode an `operation.kind` belongs to, if it is a Review & clean kind.
    pub fn from_operation_kind(kind: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.operation_kind() == kind)
    }

    /// The `mutation_space_effect` stage a completed item of this mode records.
    pub fn space_effect_stage(self) -> SpaceEffectStage {
        match self {
            ReviewDeleteMode::BackupThenDelete => SpaceEffectStage::SourceDeletedAfterBackup,
            ReviewDeleteMode::RecycleBin => SpaceEffectStage::SentToRecycleBin,
            ReviewDeleteMode::NoBackup => SpaceEffectStage::SourceDeletedNoBackup,
        }
    }
}

/// Why an entry stays in the project. Serialized names are the IPC names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeptReason {
    /// A private (sensitive) file such as `.env`.
    Private,
    /// A file in a protected location or matching a protected rule.
    Protected,
    /// Shared with another project, or with an external hard link.
    Shared,
    /// Another program holds it open.
    InUse,
    /// Carries a named stream the chosen mode can't keep a copy of.
    ExtraData,
    /// Has more than one name (hard link count above one).
    MultiName,
    /// Bigger than the Recycle Bin on its drive can hold.
    TooBigForRecycleBin,
    /// Its drive-form path is too long for the Recycle Bin.
    PathTooLong,
    /// Windows would read its name as a different file (a trailing dot or
    /// space, a device name such as `CON`), so it is never handed to the shell.
    NameReadDifferently,
    /// The Recycle Bin on its drive would have to empty older items to take it.
    WouldEmptyRecycleBin,
    /// "Back up, then delete": the backup made for this check doesn't cover it.
    NotInBackup,
    /// Its identity or content changed since the list was reviewed.
    ChangedSinceCheck,
    /// Modes 1 and 3: on a drive where a delete couldn't be confirmed after a
    /// crash (anything but NTFS, such as a ReFS Dev Drive).
    UnprovableDrive,
    /// A link: a junction, a symbolic link or another reparse point. It is
    /// never followed or deleted, and neither is what it points to.
    Link,
    /// Synced by a cloud service such as OneDrive (online-only or kept on
    /// this PC). Deleting it could delete the cloud copy too.
    CloudOnly,
    /// Reached through a kept link or cloud-synced folder, so it is never read
    /// or deleted.
    InsideLink,
    /// A kept link points here (at it or at a folder holding it), so it is
    /// never read or deleted.
    LinkTarget,
    /// A link whose target Code Hangar couldn't read. It stays, and so does
    /// everything in the folder holding it.
    UnreadLink,
    /// In the folder of a link whose target Code Hangar couldn't read, so it
    /// is never read or deleted.
    BesideUnreadLink,
    /// One of Code Hangar's own backups, or in a recovery folder it keeps
    /// ([`crate::HeldCopyRoots`]). It is often the only copy of files deleted
    /// or moved earlier, so only Recovery ever deletes it.
    CodeHangarCopy,
}

impl KeptReason {
    pub const ALL: [KeptReason; 20] = [
        KeptReason::Private,
        KeptReason::Protected,
        KeptReason::Shared,
        KeptReason::InUse,
        KeptReason::ExtraData,
        KeptReason::MultiName,
        KeptReason::TooBigForRecycleBin,
        KeptReason::PathTooLong,
        KeptReason::NotInBackup,
        KeptReason::ChangedSinceCheck,
        KeptReason::UnprovableDrive,
        KeptReason::Link,
        KeptReason::CloudOnly,
        KeptReason::InsideLink,
        KeptReason::NameReadDifferently,
        KeptReason::WouldEmptyRecycleBin,
        KeptReason::LinkTarget,
        KeptReason::UnreadLink,
        KeptReason::BesideUnreadLink,
        KeptReason::CodeHangarCopy,
    ];

    /// True for the entries a link-aware delete keeps without ever reading
    /// them: links, cloud-synced entries, anything reached through them,
    /// anything a link points to, and the folder of a link that couldn't be
    /// read.
    pub fn is_link(self) -> bool {
        matches!(
            self,
            KeptReason::Link
                | KeptReason::CloudOnly
                | KeptReason::InsideLink
                | KeptReason::LinkTarget
                | KeptReason::UnreadLink
                | KeptReason::BesideUnreadLink
        )
    }

    /// The IPC name, also stored in `operation_item.reason_code`.
    pub fn as_str(self) -> &'static str {
        match self {
            KeptReason::Private => "private",
            KeptReason::Protected => "protected",
            KeptReason::Shared => "shared",
            KeptReason::InUse => "inUse",
            KeptReason::ExtraData => "extraData",
            KeptReason::MultiName => "multiName",
            KeptReason::TooBigForRecycleBin => "tooBigForRecycleBin",
            KeptReason::PathTooLong => "pathTooLong",
            KeptReason::NotInBackup => "notInBackup",
            KeptReason::ChangedSinceCheck => "changedSinceCheck",
            KeptReason::UnprovableDrive => "unprovableDrive",
            KeptReason::NameReadDifferently => "nameReadDifferently",
            KeptReason::WouldEmptyRecycleBin => "wouldEmptyRecycleBin",
            KeptReason::Link => "link",
            KeptReason::CloudOnly => "cloudOnly",
            KeptReason::InsideLink => "insideLink",
            KeptReason::LinkTarget => "linkTarget",
            KeptReason::UnreadLink => "unreadLink",
            KeptReason::BesideUnreadLink => "besideUnreadLink",
            KeptReason::CodeHangarCopy => "codeHangarCopy",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|reason| reason.as_str() == value)
    }
}

/// `operation_item.status` values of an in-place delete file item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDeleteItemStatus {
    /// Journaled before any side effect; its delete intent is not committed.
    Planned,
    /// Delete intent committed; the disposition may or may not have happened.
    Deleting,
    /// Deleted by Code Hangar (delete-pending proved on the only handle, or the
    /// FileId measured absent after a committed intent).
    Deleted,
    /// Still in the project (the reason is in `reason_code`).
    Kept,
    /// Never reached: stopped or interrupted before its intent was committed.
    /// Never probed into "deleted", even when the file is gone.
    NotReached,
    /// Its FileId now lives at another path: not deleted by Code Hangar.
    MovedElsewhere,
    /// Windows refused, or a check couldn't be read: still in the project.
    /// The [`ReviewDeleteFailedReason`] is in `reason_code`.
    Failed,
    /// The outcome can't be proved. Non-terminal and mutation-blocking.
    Unknown,
}

impl ReviewDeleteItemStatus {
    pub const ALL: [ReviewDeleteItemStatus; 8] = [
        ReviewDeleteItemStatus::Planned,
        ReviewDeleteItemStatus::Deleting,
        ReviewDeleteItemStatus::Deleted,
        ReviewDeleteItemStatus::Kept,
        ReviewDeleteItemStatus::NotReached,
        ReviewDeleteItemStatus::MovedElsewhere,
        ReviewDeleteItemStatus::Failed,
        ReviewDeleteItemStatus::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReviewDeleteItemStatus::Planned => "planned",
            ReviewDeleteItemStatus::Deleting => "deleting",
            ReviewDeleteItemStatus::Deleted => "deleted",
            ReviewDeleteItemStatus::Kept => "kept",
            ReviewDeleteItemStatus::NotReached => "not_reached",
            ReviewDeleteItemStatus::MovedElsewhere => "moved_elsewhere",
            ReviewDeleteItemStatus::Failed => "failed",
            ReviewDeleteItemStatus::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == value)
    }

    /// Terminal statuses let the operation settle; the others keep it blocking.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            ReviewDeleteItemStatus::Deleted
                | ReviewDeleteItemStatus::Kept
                | ReviewDeleteItemStatus::NotReached
                | ReviewDeleteItemStatus::MovedElsewhere
                | ReviewDeleteItemStatus::Failed
        )
    }
}

/// `operation.status` values of a Review & clean delete or Recycle Bin send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDeleteOperationStatus {
    /// Running, or ended with a non-terminal item. Blocks every file action.
    Executing,
    /// Every item terminal and nothing failed.
    Done,
    /// The person pressed Stop; every item terminal.
    Stopped,
    /// Every item terminal, at least one failed or was kept during execution.
    Failed,
    /// Settled by the reconciler after an interruption. Never resumed.
    InterruptedSettled,
}

impl ReviewDeleteOperationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ReviewDeleteOperationStatus::Executing => "executing",
            ReviewDeleteOperationStatus::Done => "done",
            ReviewDeleteOperationStatus::Stopped => "stopped",
            ReviewDeleteOperationStatus::Failed => "failed",
            ReviewDeleteOperationStatus::InterruptedSettled => "interrupted_settled",
        }
    }
}

/// One reviewed file, with the identity and content hash read from one
/// no-follow handle when the list was reviewed (`concrete_items_for_plan`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteFile {
    /// Absolute local path.
    pub path: PathBuf,
    /// Project-relative display text.
    pub relative: String,
    /// Volume, FileId, size and whole-second mtime from the reviewing handle.
    pub stamp: FileStamp,
    /// BLAKE3 of the content, from the same handle.
    pub blake3: String,
    /// "Send to the Recycle Bin" only: the [`RecycleItemPlan::seq`] this file
    /// is sent with. `None` in the other modes.
    pub recycle_item: Option<u32>,
}

/// An entry that stays in the project, and why. Only the last path segment of
/// `path` ever reaches the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteKept {
    pub path: PathBuf,
    pub relative: String,
    pub reason: KeptReason,
}

/// The record written verbatim to `operation.plan_json` for every Review &
/// clean delete kind, so Recovery and Past actions read one shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewDeletePlanRecord {
    pub schema: String,
    pub mode: ReviewDeleteMode,
    pub digest: String,
    pub count: u32,
    pub acknowledged: bool,
    pub backup_id: Option<i64>,
    pub target_node_id: i64,
    pub target_fingerprint: String,
    pub target_root: String,
    /// The list was deleted past a link hold after explicit local human
    /// approval (AI Connector only). Absent otherwise, so
    /// every other record reads and writes exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_hold_pass: Option<LinkHoldPassRecord>,
}

/// How a list was deleted past its link hold: the links that stayed and the
/// local human approval that allowed the person to go on. Field names remain
/// wire compatible with records written before this authority separation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkHoldPassRecord {
    /// How many links held the whole list (they all stayed).
    pub links_kept: u32,
    /// Who supplied the authority recorded for this legacy-compatible field.
    /// New records identify the person's local decision; older records may name a model.
    pub answered_by: String,
    /// When that authority was recorded (RFC 3339, UTC).
    pub answered_at: String,
    /// Authority id. New records use a backend-bound local id; older records may use
    /// the model answer's evidence fingerprint.
    pub answer_id: String,
}

/// The `schema` value of [`ReviewDeletePlanRecord`].
pub const REVIEW_DELETE_PLAN_SCHEMA: &str = "codehangar/review-delete-plan/1";

/// What a reviewed delete would do, held in memory by the app for one
/// outstanding check (never persisted, never journaled at review time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeletePreview {
    /// OS-random id of this preview ([`new_preview_id`]). The grant binds it;
    /// the digest doesn't, so a re-check of unchanged files gets the same
    /// digest under a new id and an old grant can't authorize it.
    pub preview_id: String,
    pub mode: ReviewDeleteMode,
    pub target_node_id: i64,
    pub target_fingerprint: String,
    /// Folders are removed only at or below this root, never above it.
    pub target_root: PathBuf,
    /// "Back up, then delete": the verified backup made for this check.
    pub backup_id: Option<i64>,
    /// The files the chosen mode would act on.
    pub ready: Vec<ReviewDeleteFile>,
    /// Entries that stay, with their reasons.
    pub kept: Vec<ReviewDeleteKept>,
    /// "Send to the Recycle Bin" only: one entry per shell call.
    pub recycle_items: Vec<RecycleItemPlan>,
    /// "Send to the Recycle Bin" only: the per-drive Recycle Bin state.
    pub recycle_drives: Vec<RecycleDrivePreview>,
    /// True when nothing stays, so the target folder can end up empty.
    pub folder_would_empty: bool,
    /// [`review_delete_digest`] of the fields above, computed at review time.
    pub digest: String,
    /// [`crate::LinkTargetKeeps::fingerprint`] of the kept links as read at
    /// review time: where each points and which couldn't be read. Confirm
    /// and start read the links again ([`Self::link_targets_unchanged`]).
    pub link_targets: String,
}

impl ReviewDeletePreview {
    /// The exact number of files the person is shown and the grant binds.
    pub fn count(&self) -> Result<u32, ReviewDeleteError> {
        u32::try_from(self.ready.len())
            .ok()
            .filter(|count| *count <= REVIEW_DELETE_MAX_OBJECTS)
            .ok_or(ReviewDeleteError::TooMany {
                max: REVIEW_DELETE_MAX_OBJECTS,
            })
    }

    pub fn ready_bytes(&self) -> u64 {
        self.ready
            .iter()
            .fold(0u64, |total, file| total.saturating_add(file.stamp.bytes))
    }

    /// The exact grant binding for this preview: id, digest, mode and count.
    pub fn binding(&self) -> Result<ReviewDeleteBinding, ReviewDeleteError> {
        ReviewDeleteBinding::new(
            self.preview_id.clone(),
            self.digest.clone(),
            self.mode,
            self.count()?,
        )
        .map_err(|_| ReviewDeleteError::AuthorityMismatch)
    }

    /// Recompute the digest from the preview's own fields.
    pub fn compute_digest(&self) -> String {
        review_delete_digest(&ReviewDeleteDigestInput {
            mode: self.mode,
            target_node_id: self.target_node_id,
            target_fingerprint: &self.target_fingerprint,
            target_root: &self.target_root,
            backup_id: self.backup_id,
            files: &self.ready,
            recycle_items: &self.recycle_items,
        })
    }

    /// True when the stored digest still describes the preview's contents.
    pub fn digest_matches(&self) -> bool {
        self.digest == self.compute_digest()
    }

    /// Read the list's kept links again, without following any, and compare
    /// what they keep with what they kept when the list was reviewed. False
    /// when any link now points somewhere else or can't be read (or can be
    /// read again): the list must be checked again.
    pub fn link_targets_unchanged(&self) -> bool {
        link_targets_fingerprint(&self.target_root, &self.kept) == self.link_targets
    }

    /// The journal record for this preview.
    pub fn plan_record(
        &self,
        acknowledged: bool,
    ) -> Result<ReviewDeletePlanRecord, ReviewDeleteError> {
        Ok(ReviewDeletePlanRecord {
            schema: REVIEW_DELETE_PLAN_SCHEMA.to_string(),
            mode: self.mode,
            digest: self.digest.clone(),
            count: self.count()?,
            acknowledged,
            backup_id: self.backup_id,
            target_node_id: self.target_node_id,
            target_fingerprint: self.target_fingerprint.clone(),
            target_root: self.target_root.to_string_lossy().to_string(),
            link_hold_pass: None,
        })
    }
}

/// The inputs of the v2 review-delete digest.
#[derive(Debug, Clone, Copy)]
pub struct ReviewDeleteDigestInput<'a> {
    pub mode: ReviewDeleteMode,
    pub target_node_id: i64,
    pub target_fingerprint: &'a str,
    /// The folder-removal boundary.
    pub target_root: &'a Path,
    pub backup_id: Option<i64>,
    pub files: &'a [ReviewDeleteFile],
    pub recycle_items: &'a [RecycleItemPlan],
}

/// `"v2:" + blake3(domain ‖ mode ‖ target ‖ fingerprint ‖ target root ‖
/// backup? ‖ sorted files ‖ recycle grouping)`, lowercase hex.
///
/// Every field is length-prefixed (strings, paths) or fixed-width little
/// endian (numbers), so two different inputs never share an encoding. Files
/// are sorted by their encoded path, so the digest doesn't depend on the order
/// they were found in; recycle items are sorted by `seq`. Each file carries
/// kind, volume, FileId, size, whole-second mtime, BLAKE3 and its recycle item.
pub fn review_delete_digest(input: &ReviewDeleteDigestInput<'_>) -> String {
    let mut hasher = blake3::Hasher::new();
    put_bytes(&mut hasher, REVIEW_DELETE_DIGEST_DOMAIN.as_bytes());
    put_bytes(&mut hasher, input.mode.as_str().as_bytes());
    hasher.update(&input.target_node_id.to_le_bytes());
    put_bytes(&mut hasher, input.target_fingerprint.as_bytes());
    put_bytes(&mut hasher, &path_bytes(input.target_root));
    put_optional_i64(&mut hasher, input.backup_id);

    let mut files: Vec<(Vec<u8>, &ReviewDeleteFile)> = input
        .files
        .iter()
        .map(|file| (path_bytes(&file.path), file))
        .collect();
    files.sort_by(|left, right| left.0.cmp(&right.0));
    hasher.update(&(files.len() as u64).to_le_bytes());
    for (path, file) in files {
        put_bytes(&mut hasher, &path);
        put_bytes(&mut hasher, b"file");
        put_bytes(&mut hasher, file.stamp.volume_id.as_bytes());
        put_bytes(&mut hasher, file.stamp.file_id.as_bytes());
        hasher.update(&file.stamp.bytes.to_le_bytes());
        put_optional_i64(&mut hasher, file.stamp.modified_unix_seconds);
        put_bytes(&mut hasher, file.blake3.as_bytes());
        match file.recycle_item {
            Some(seq) => {
                hasher.update(&[1]);
                hasher.update(&seq.to_le_bytes());
            }
            None => {
                hasher.update(&[0]);
            }
        }
    }

    let mut items: Vec<&RecycleItemPlan> = input.recycle_items.iter().collect();
    items.sort_by_key(|item| item.seq);
    hasher.update(&(items.len() as u64).to_le_bytes());
    for item in items {
        hasher.update(&item.seq.to_le_bytes());
        put_bytes(&mut hasher, &path_bytes(&item.root));
        put_bytes(&mut hasher, item.kind.as_str().as_bytes());
        hasher.update(&item.file_count.to_le_bytes());
        hasher.update(&item.bytes.to_le_bytes());
    }
    format!("v2:{}", hasher.finalize().to_hex())
}

fn put_bytes(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn put_optional_i64(hasher: &mut blake3::Hasher, value: Option<i64>) {
    match value {
        Some(value) => {
            hasher.update(&[1]);
            hasher.update(&value.to_le_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
}

/// A lossless byte encoding of a path: UTF-16LE code units on Windows (so an
/// unpaired surrogate never collapses into another name), raw bytes on Unix.
fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        path.as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(any(windows, unix)))]
    {
        path.to_string_lossy().as_bytes().to_vec()
    }
}

/// A fresh OS-random preview id (64 lowercase hex characters). A random-source
/// failure fails closed.
pub fn new_preview_id() -> Result<String, ReviewDeleteError> {
    crate::confirm::secure_random_hex_256().map_err(|_| ReviewDeleteError::NotAvailable)
}

/// Everything the preview builder needs, gathered by the API layer from
/// `concrete_items_for_plan(.., ProtectedPolicy::Keep)`.
pub struct ReviewDeletePreviewRequest<'a> {
    pub mode: ReviewDeleteMode,
    pub target_node_id: i64,
    pub target_fingerprint: &'a str,
    pub target_root: &'a Path,
    /// "Back up, then delete" after its backup: the verified backup id.
    pub backup_id: Option<i64>,
    /// Concrete files, each with its one-handle identity and hash.
    pub candidates: Vec<ReviewDeleteFile>,
    /// Entries the API layer already keeps (private, protected, shared, not
    /// in backup), reported alongside the builder's own kept files.
    pub kept: Vec<ReviewDeleteKept>,
    /// "Send to the Recycle Bin" only: where the drive facts come from. `None`
    /// refuses the mode.
    pub recycle_facts: Option<&'a dyn RecycleFactsSource>,
    /// Code Hangar's held copies, as the API read them for this check:
    /// "Send to the Recycle Bin" never makes a folder item around or in one
    /// (the engine would refuse it, VF-5). `None` holds nothing.
    pub held_copies: Option<&'a crate::HeldCopyRoots>,
}

/// Build the in-memory preview for one mode: per-file handle checks (link
/// count, named streams), kept reasons, the Recycle Bin grouping and drive
/// states, `folder_would_empty` and the digest. Nothing is written.
///
/// Each candidate is read again through one no-follow, read-only handle
/// ([`crate::inspect_review_delete_file`]):
///
/// - a file that can't be opened because another program holds it stays as
///   `inUse`; one that can't be read, or whose FileId, size, time or BLAKE3
///   differ from the candidate's, stays as `changedSinceCheck`;
/// - a file with more than one name stays as `multiName` in every mode;
/// - in "Back up, then delete", a file with a named stream other than the
///   download mark stays as `extraData` (its backup can't hold that data).
///
/// A candidate at or below a kept link or cloud-synced entry
/// ([`KeptReason::Link`], [`KeptReason::CloudOnly`]) stays as
/// [`KeptReason::InsideLink`] and is never opened. A candidate at or below
/// what a kept link points to stays as [`KeptReason::LinkTarget`]; when a
/// link's target can't be read, every candidate stays as
/// [`KeptReason::BesideUnreadLink`] (and that link as
/// [`KeptReason::UnreadLink`]). Neither is opened.
///
/// A candidate outside `target_root` refuses the whole list. Duplicates are
/// kept once. "Back up, then delete" needs its backup id; the other modes
/// never carry one. "Send to the Recycle Bin" is refused if
/// [`crate::RECYCLE_MODE_READY`] is set to false or without drive facts, and every
/// file it keeps must belong to exactly one planned shell call.
pub fn preview_from_items(
    request: ReviewDeletePreviewRequest<'_>,
) -> Result<ReviewDeletePreview, ReviewDeleteError> {
    preview_with(request, None, &SilentWatcher)
}

/// [`preview_from_items`], reporting each candidate to `watcher` just before
/// it is read ([`MutationPhase::Recheck`]) and stopping at that boundary when
/// `watcher` asks to: then it answers [`ReviewDeleteError::Stopped`] and no
/// preview exists. Either way nothing is written: the preview only reads.
pub fn preview_from_items_watched(
    request: ReviewDeletePreviewRequest<'_>,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeletePreview, ReviewDeleteError> {
    preview_with(request, None, watcher)
}

/// [`preview_from_items`] past a link hold (AI Connector only): the whole-list hold of readable links pointing to the
/// reviewed folder itself or to a folder above it is passed, only when
/// `subject` is still exactly this list's
/// [`crate::LinkTargetKeeps::link_hold_subject`] (the one a recorded second
/// opinion Yes is bound to). Anything else refuses the whole list with
/// [`ReviewDeleteError::LinkHoldChanged`]. The links themselves still stay as
/// [`KeptReason::Link`] and nothing is read through them; a target strictly
/// inside the reviewed folder still keeps what it holds.
pub fn preview_from_items_past_link_hold(
    request: ReviewDeletePreviewRequest<'_>,
    subject: &str,
) -> Result<ReviewDeletePreview, ReviewDeleteError> {
    preview_with(request, Some(subject), &SilentWatcher)
}

/// [`preview_from_items_past_link_hold`], watched and stoppable exactly like
/// [`preview_from_items_watched`].
pub fn preview_from_items_past_link_hold_watched(
    request: ReviewDeletePreviewRequest<'_>,
    subject: &str,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeletePreview, ReviewDeleteError> {
    preview_with(request, Some(subject), watcher)
}

fn preview_with(
    request: ReviewDeletePreviewRequest<'_>,
    past_link_hold: Option<&str>,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeletePreview, ReviewDeleteError> {
    if request.candidates.len() > REVIEW_DELETE_MAX_OBJECTS as usize {
        return Err(ReviewDeleteError::TooMany {
            max: REVIEW_DELETE_MAX_OBJECTS,
        });
    }
    let mode = request.mode;
    let backup_id = match mode {
        ReviewDeleteMode::BackupThenDelete => {
            Some(request.backup_id.ok_or(ReviewDeleteError::BackupRequired)?)
        }
        ReviewDeleteMode::RecycleBin | ReviewDeleteMode::NoBackup => None,
    };
    let target_root = request.target_root;
    let mut kept = request.kept;
    // What each kept link points to, read from its reparse data without
    // following it. Targets inside the reviewed folder stay.
    let mut link_targets = crate::link_targets::LinkTargetKeeps::read(target_root, &kept);
    let link_targets_read = link_targets.fingerprint();
    if let Some(subject) = past_link_hold {
        if !link_targets.lift_whole_list(subject) {
            return Err(ReviewDeleteError::LinkHoldChanged);
        }
    }
    link_targets.mark_unread_links(&mut kept);
    // Links and cloud-synced entries that stay. Nothing at or below one is
    // ever opened: reading through a link would follow it.
    let link_roots: HashSet<String> = kept
        .iter()
        .filter(|kept| {
            matches!(
                kept.reason,
                KeptReason::Link | KeptReason::UnreadLink | KeptReason::CloudOnly
            )
        })
        .map(|kept| path_key(&kept.path))
        .collect();
    let mut ready: Vec<ReviewDeleteFile> = Vec::with_capacity(request.candidates.len());
    // Duplicates are the same object (volume and FileId), never names that
    // only look alike once lowercased: NTFS can hold both of those.
    let mut seen: HashSet<(String, String)> = HashSet::with_capacity(request.candidates.len());
    // A path the API layer already keeps (private, protected, shared, a link,
    // ...) is never also a candidate: it stays, reported once.
    let kept_paths: HashSet<String> = kept.iter().map(|kept| path_key(&kept.path)).collect();
    // Progress and Stop, at each candidate's boundary, before it is read.
    let total_items = request.candidates.len() as u64;
    let total_bytes = request.candidates.iter().fold(0u64, |total, candidate| {
        total.saturating_add(candidate.stamp.bytes)
    });
    let mut done_bytes = 0u64;
    for (done_items, mut candidate) in (0u64..).zip(request.candidates) {
        if watcher.cancelled() {
            return Err(ReviewDeleteError::Stopped);
        }
        watcher.step(&MutationStep {
            phase: MutationPhase::Recheck,
            done_items,
            total_items,
            done_bytes,
            total_bytes,
            current: candidate.relative.clone(),
        });
        done_bytes = done_bytes.saturating_add(candidate.stamp.bytes);
        if !is_at_or_inside(&candidate.path, target_root) {
            return Err(ReviewDeleteError::OutsideTarget);
        }
        if hangar_protect::is_strong_protected_path(&candidate.path.to_string_lossy()) {
            return Err(ReviewDeleteError::NeverDeletable);
        }
        if kept_paths.contains(&path_key(&candidate.path)) {
            continue;
        }
        if !seen.insert(identity_key(&candidate)) {
            continue;
        }
        candidate.recycle_item = None;
        if at_or_below_link(&candidate.path, target_root, &link_roots) {
            kept.push(ReviewDeleteKept {
                path: candidate.path,
                relative: candidate.relative,
                reason: KeptReason::InsideLink,
            });
            continue;
        }
        if let Some(reason) = link_targets.reason_for(&candidate.path) {
            kept.push(ReviewDeleteKept {
                path: candidate.path,
                relative: candidate.relative,
                reason,
            });
            continue;
        }
        match check_candidate(&candidate, mode) {
            None => ready.push(candidate),
            Some(reason) => kept.push(ReviewDeleteKept {
                path: candidate.path,
                relative: candidate.relative,
                reason,
            }),
        }
    }
    // A stop asked for while the last file was read still counts.
    if watcher.cancelled() {
        return Err(ReviewDeleteError::Stopped);
    }
    watcher.step(&MutationStep {
        phase: MutationPhase::Recheck,
        done_items: total_items,
        total_items,
        done_bytes: total_bytes,
        total_bytes,
        current: String::new(),
    });

    let (ready, recycle_items, recycle_drives) = if mode == ReviewDeleteMode::RecycleBin {
        plan_recycle(
            ready,
            &mut kept,
            target_root,
            request.recycle_facts,
            request.held_copies,
        )?
    } else {
        (ready, Vec::new(), Vec::new())
    };

    let mut preview = ReviewDeletePreview {
        preview_id: new_preview_id()?,
        mode,
        target_node_id: request.target_node_id,
        target_fingerprint: request.target_fingerprint.to_string(),
        target_root: target_root.to_path_buf(),
        backup_id,
        folder_would_empty: kept.is_empty() && !ready.is_empty(),
        ready,
        kept,
        recycle_items,
        recycle_drives,
        digest: String::new(),
        link_targets: link_targets_read,
    };
    preview.count()?;
    preview.digest = preview.compute_digest();
    Ok(preview)
}

/// [`crate::LinkTargetKeeps::fingerprint`] of the links in a reviewed list's
/// `kept`, read now. A link reported as [`KeptReason::UnreadLink`] is read
/// again like any other link, exactly as the review read it.
fn link_targets_fingerprint(target_root: &Path, kept: &[ReviewDeleteKept]) -> String {
    let links: Vec<ReviewDeleteKept> = kept
        .iter()
        .filter(|kept| matches!(kept.reason, KeptReason::Link | KeptReason::UnreadLink))
        .map(|kept| ReviewDeleteKept {
            path: kept.path.clone(),
            relative: kept.relative.clone(),
            reason: KeptReason::Link,
        })
        .collect();
    crate::link_targets::LinkTargetKeeps::read(target_root, &links).fingerprint()
}

/// `path` is a kept link, or lies below one, without leaving `root`. Lexical
/// only: nothing on disk is read.
fn at_or_below_link(path: &Path, root: &Path, link_roots: &HashSet<String>) -> bool {
    if link_roots.is_empty() {
        return false;
    }
    path.ancestors()
        .take_while(|ancestor| is_at_or_inside(ancestor, root))
        .any(|ancestor| link_roots.contains(&path_key(ancestor)))
}

/// Why one candidate can't be deleted by `mode`, read through one read-only
/// handle. `None` means it is ready.
fn check_candidate(candidate: &ReviewDeleteFile, mode: ReviewDeleteMode) -> Option<KeptReason> {
    match crate::bound_fs::inspect_review_delete_file(&candidate.path) {
        Err(error) if crate::bound_fs::is_in_use_error(&error) => Some(KeptReason::InUse),
        Err(_) => Some(KeptReason::ChangedSinceCheck),
        Ok(facts) => kept_reason_for(&facts, candidate, mode),
    }
}

/// Why `facts`, read for `candidate`, keep it in `mode`. `None` means ready.
/// Modes 1 and 3 keep a file off NTFS: Recovery could never settle its delete
/// after a crash, so file actions would stay paused for good. The Recycle Bin
/// mode checks each drive itself.
fn kept_reason_for(
    facts: &crate::bound_fs::ReviewDeleteFacts,
    candidate: &ReviewDeleteFile,
    mode: ReviewDeleteMode,
) -> Option<KeptReason> {
    if !stamp_matches_reviewed(&facts.stamp, &candidate.stamp) || facts.blake3 != candidate.blake3 {
        Some(KeptReason::ChangedSinceCheck)
    } else if mode != ReviewDeleteMode::RecycleBin && !facts.on_delete_provable_drive() {
        Some(KeptReason::UnprovableDrive)
    } else if facts.link_count != 1 {
        Some(KeptReason::MultiName)
    } else if mode == ReviewDeleteMode::BackupThenDelete && facts.has_extra_data() {
        Some(KeptReason::ExtraData)
    } else {
        None
    }
}

/// The object a file names: its volume and FileId.
fn identity_key(file: &ReviewDeleteFile) -> (String, String) {
    (file.stamp.volume_id.clone(), file.stamp.file_id.clone())
}

type RecyclePreviewParts = (
    Vec<ReviewDeleteFile>,
    Vec<RecycleItemPlan>,
    Vec<RecycleDrivePreview>,
);

/// The Recycle Bin part of a preview: the preflight and grouping come from
/// `recycle::preview`; files it keeps move to `kept`, and every other file
/// must belong to exactly one planned shell call or nothing is offered.
///
/// A file on a drive whose state isn't `fits` (the bin is off, too small,
/// would empty older items, ...) stays in the list without a shell call, so
/// the dialog can show that drive's state and numbers. Such a preview can't be
/// confirmed (the API refuses unless every drive fits) and the executor
/// refuses any file without a shell call before its first write.
fn plan_recycle(
    ready: Vec<ReviewDeleteFile>,
    kept: &mut Vec<ReviewDeleteKept>,
    target_root: &Path,
    facts: Option<&dyn RecycleFactsSource>,
    held: Option<&crate::HeldCopyRoots>,
) -> Result<RecyclePreviewParts, ReviewDeleteError> {
    plan_recycle_holding(
        ready,
        kept,
        target_root,
        facts,
        crate::recycle::RECYCLE_MODE_READY,
        held,
    )
}

#[cfg(test)]
fn plan_recycle_with_readiness(
    ready: Vec<ReviewDeleteFile>,
    kept: &mut Vec<ReviewDeleteKept>,
    target_root: &Path,
    facts: Option<&dyn RecycleFactsSource>,
    mode_ready: bool,
) -> Result<RecyclePreviewParts, ReviewDeleteError> {
    plan_recycle_holding(ready, kept, target_root, facts, mode_ready, None)
}

fn plan_recycle_holding(
    ready: Vec<ReviewDeleteFile>,
    kept: &mut Vec<ReviewDeleteKept>,
    target_root: &Path,
    facts: Option<&dyn RecycleFactsSource>,
    mode_ready: bool,
    held: Option<&crate::HeldCopyRoots>,
) -> Result<RecyclePreviewParts, ReviewDeleteError> {
    if !mode_ready {
        return Err(ReviewDeleteError::RecycleNotOffered);
    }
    let facts = facts.ok_or(ReviewDeleteError::RecycleNotOffered)?;
    let none = crate::HeldCopyRoots::default();
    let plan = crate::recycle::preview_holding(
        &ready,
        target_root,
        facts,
        mode_ready,
        held.unwrap_or(&none),
    );
    let kept_at: HashMap<usize, KeptReason> = plan.kept.iter().copied().collect();
    let refused_volumes: HashSet<&str> = plan
        .drives
        .iter()
        .filter(|drive| drive.state != RecycleDriveState::Fits)
        .filter_map(|drive| drive.volume_id.as_deref())
        .collect();
    let mut sending = Vec::with_capacity(ready.len());
    for (index, mut file) in ready.into_iter().enumerate() {
        if let Some(reason) = kept_at.get(&index) {
            kept.push(ReviewDeleteKept {
                path: file.path,
                relative: file.relative,
                reason: *reason,
            });
            continue;
        }
        let mut owners = plan.items.iter().filter(|item| match item.kind {
            RecycleItemKind::File => path_key(&item.root) == path_key(&file.path),
            RecycleItemKind::Folder => is_at_or_inside(&file.path, &item.root),
        });
        match (owners.next(), owners.next()) {
            (Some(owner), None) => file.recycle_item = Some(owner.seq),
            (None, None) if refused_volumes.contains(file.stamp.volume_id.as_str()) => {
                file.recycle_item = None;
            }
            _ => return Err(ReviewDeleteError::RecycleNotOffered),
        }
        sending.push(file);
    }
    Ok((sending, plan.items, plan.drives))
}

/// The reviewed stamp still describes `actual`: same volume and FileId, same
/// size, and the same modified time when the review recorded one.
fn stamp_matches_reviewed(actual: &FileStamp, reviewed: &FileStamp) -> bool {
    actual.same_object(reviewed)
        && actual.bytes == reviewed.bytes
        && (reviewed.modified_unix_seconds.is_none()
            || actual.modified_unix_seconds == reviewed.modified_unix_seconds)
}

/// Exact authority key for a Windows path. The extended prefix, separator
/// spelling and drive-letter case are presentation aliases; every later
/// component preserves case because an NTFS directory can contain distinct
/// `Project` and `project` siblings.
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let text = text.replace('/', "\\");
    let text = text.trim_end_matches('\\');
    if cfg!(windows)
        && text.len() >= 2
        && text.as_bytes()[0].is_ascii_alphabetic()
        && text.as_bytes()[1] == b':'
    {
        format!("{}{}", text[..1].to_ascii_uppercase(), &text[1..])
    } else {
        text.to_string()
    }
}

/// `path` is `root` itself or below it (lexical, component-bounded).
fn is_at_or_inside(path: &Path, root: &Path) -> bool {
    let path = path_key(path);
    let root = path_key(root);
    path == root
        || path
            .strip_prefix(&root)
            .is_some_and(|suffix| suffix.starts_with('\\'))
}

/// Display drive of a path, such as `C:`; empty when it has no drive letter.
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

/// What the executor is asked to do, after the API layer consumed both the
/// grant and the in-memory preview by compare-and-set.
pub struct ReviewDeleteRequest<'a> {
    /// The preview the person confirmed.
    pub preview: &'a ReviewDeletePreview,
    /// The "I understand these files can't be recovered" tick. Required for
    /// "Delete permanently, no backup"; recorded for every mode.
    pub acknowledged: bool,
    /// Set when the list was checked past its link hold: written into the
    /// operation's record before the first side effect.
    pub link_hold_pass: Option<LinkHoldPassRecord>,
}

/// Why a file couldn't be deleted (or sent). Serialized names are the IPC
/// names of `DeleteSummary.failed[].reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewDeleteFailedReason {
    /// Another program had it open.
    InUse,
    /// Windows refused (permissions, or a read-only file on an old Windows).
    AccessDenied,
    /// Its path is too long for the action.
    PathTooLong,
    /// Anything else; the detail says what.
    Error,
}

impl ReviewDeleteFailedReason {
    pub const ALL: [ReviewDeleteFailedReason; 4] = [
        ReviewDeleteFailedReason::InUse,
        ReviewDeleteFailedReason::AccessDenied,
        ReviewDeleteFailedReason::PathTooLong,
        ReviewDeleteFailedReason::Error,
    ];

    /// The IPC name.
    pub fn as_str(self) -> &'static str {
        match self {
            ReviewDeleteFailedReason::InUse => "inUse",
            ReviewDeleteFailedReason::AccessDenied => "accessDenied",
            ReviewDeleteFailedReason::PathTooLong => "pathTooLong",
            ReviewDeleteFailedReason::Error => "error",
        }
    }

    /// The reason for an I/O error from Windows: sharing or lock violations
    /// (32, 33) are "in use", access denied (5) and permission errors are
    /// "access denied", too-long names (206, 111) are "path too long".
    pub fn from_io_error(error: &std::io::Error) -> Self {
        match error.raw_os_error() {
            Some(32 | 33) => ReviewDeleteFailedReason::InUse,
            Some(5) => ReviewDeleteFailedReason::AccessDenied,
            Some(206 | 111) => ReviewDeleteFailedReason::PathTooLong,
            _ if error.kind() == std::io::ErrorKind::PermissionDenied => {
                ReviewDeleteFailedReason::AccessDenied
            }
            _ => ReviewDeleteFailedReason::Error,
        }
    }
}

/// A file that couldn't be handled and is still in the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteFailed {
    pub path: PathBuf,
    pub relative: String,
    /// The IPC reason (`inUse`, `accessDenied`, `pathTooLong`, `error`).
    pub reason: ReviewDeleteFailedReason,
    /// The executor's own wording, kept under "Technical details".
    pub detail: String,
}

/// Space actually freed on one drive by completed removals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteFreed {
    /// Display drive, such as `C:`.
    pub drive: String,
    pub volume_id: String,
    pub bytes: u64,
}

/// "Send to the Recycle Bin": the item Windows deleted outright, whose files
/// Code Hangar put back from its safety names before stopping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecyclePutBack {
    /// Project-relative display text of the item root.
    pub item: String,
    /// Files put back.
    pub count: u32,
    /// Items sent to the Recycle Bin before the batch stopped.
    pub sent_before: u32,
}

/// The result of one Review & clean delete, for every mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteSummary {
    pub operation_id: i64,
    pub mode: ReviewDeleteMode,
    /// Files deleted (modes 1 and 3) or sent to the Recycle Bin (mode 2).
    pub done_files: u64,
    pub done_bytes: u64,
    /// Mode 2 only: items (shell calls) that reached the Recycle Bin.
    pub recycle_items: Option<u32>,
    /// Everything that stayed: the preview's kept entries plus the ones kept
    /// during execution.
    pub kept: Vec<ReviewDeleteKept>,
    pub failed: Vec<ReviewDeleteFailed>,
    /// The person pressed Stop.
    pub stopped: bool,
    /// Files the run never reached (Stop, or a put-back stop in mode 2).
    pub not_reached: u64,
    /// At least one item's outcome can't be proved; file actions stay paused.
    pub outcome_unknown: bool,
    /// The target folder was proved absent or empty afterwards.
    pub folder_empty: bool,
    /// Modes 1 and 3 only; mode 2 frees nothing until the bin is emptied.
    pub freed_by_drive: Vec<ReviewDeleteFreed>,
    /// Mode 1: the backup that holds the deleted files. It stays until the
    /// person deletes it in Recovery.
    pub backup_id: Option<i64>,
    pub put_back: Option<RecyclePutBack>,
    /// Mode 2 only: entries Windows sent to the Recycle Bin with a folder item
    /// that weren't in the reviewed list (they are in the Recycle Bin, not
    /// deleted). The send stopped when it saw them.
    pub unreviewed_sent: Vec<PathBuf>,
}

#[derive(Debug, Error)]
pub enum ReviewDeleteError {
    #[error(
        "This way of deleting isn't available in this version of Code Hangar. Nothing was deleted."
    )]
    NotAvailable,
    #[error("This list has more than {max} files, which is more than Code Hangar deletes at once. Nothing was deleted.")]
    TooMany { max: u32 },
    #[error("This delete doesn't match the list you confirmed, so nothing was deleted. Press Check again.")]
    AuthorityMismatch,
    #[error("Tick the box to confirm these files can't be recovered. Nothing was deleted.")]
    NotAcknowledged,
    #[error("Back up, then delete needs the backup made for this check. Nothing was deleted.")]
    BackupRequired,
    #[error("Code Hangar isn't offering the Recycle Bin for these files. Nothing was sent.")]
    RecycleNotOffered,
    #[error("A file in this list isn't inside the folder you checked, so nothing was deleted. Press Check again.")]
    OutsideTarget,
    /// A file Code Hangar never deletes (`.ssh`, AI apps' secret settings), whatever was ticked.
    #[error("A file in this list is one Code Hangar never deletes (.ssh or an AI app's secret settings), so nothing was deleted. Press Check again.")]
    NeverDeletable,
    #[error("The links in this folder changed since you chose to delete past them, so nothing was deleted. Press Check again.")]
    LinkHoldChanged,
    /// A file in the list is one of Code Hangar's own backups or held
    /// recovery copies ([`crate::HeldCopyRoots`]).
    #[error("A file in this list is a Code Hangar backup or is in a recovery folder Code Hangar keeps, so nothing was deleted. Delete backups and recovery copies in Recovery. Press Check again.")]
    HeldCopy,
    /// Code Hangar couldn't read its own list of backups and recovery
    /// folders, so it can't prove the list holds none of them.
    #[error("Code Hangar couldn't read its list of backups and recovery folders ({0}), so nothing was deleted.")]
    HeldCopiesUnreadable(String),
    #[error("The backup made for this check can't be used ({0}). Nothing was deleted. Back up again, then delete.")]
    BackupUnusable(String),
    /// The check was stopped before its list was made ([`preview_from_items_watched`]).
    #[error("You stopped the check. Nothing was checked or deleted.")]
    Stopped,
    #[error("A file couldn't be deleted ({0}).")]
    Io(#[from] std::io::Error),
    #[error("Code Hangar couldn't record the delete ({0}).")]
    Sqlite(#[from] rusqlite::Error),
}

/// Checks every executor runs before its first write: the consumed grant is for
/// this mode, this digest and this count; the preview still hashes to that
/// digest; the mode's own preconditions hold. Pure, so it is tested alone.
pub(crate) fn check_authority(
    authority: &ReviewDeleteAuthority,
    request: &ReviewDeleteRequest<'_>,
) -> Result<(), ReviewDeleteError> {
    let preview = request.preview;
    let binding = authority.binding();
    let count = preview.count()?;
    if authority.action() != preview.mode.confirm_action()
        || binding.preview_id() != preview.preview_id
        || binding.mode() != preview.mode
        || binding.preview_digest() != preview.digest
        || binding.count() != count
        || !preview.digest_matches()
    {
        return Err(ReviewDeleteError::AuthorityMismatch);
    }
    match preview.mode {
        ReviewDeleteMode::NoBackup if !request.acknowledged => {
            Err(ReviewDeleteError::NotAcknowledged)
        }
        ReviewDeleteMode::BackupThenDelete if preview.backup_id.is_none() => {
            Err(ReviewDeleteError::BackupRequired)
        }
        _ => Ok(()),
    }
}

/// Run "Back up, then delete" or "Delete permanently, no backup" (the Recycle
/// Bin mode has its own executor in `recycle.rs`). Blocking; Stop is read from
/// `watcher.cancelled()` between files.
///
/// Order of work:
///
/// 1. The consumed grant must match this preview ([`check_authority`]); every
///    file must be at or below the reviewed target and carry no Recycle Bin
///    item.
/// 2. "Back up, then delete" reloads its verified backup. A file whose backup
///    copy isn't recorded with the same source stamp and BLAKE3 stays as
///    `notInBackup`. An unreadable backup refuses the whole delete.
/// 3. One transaction journals the operation (`plan_json` is the
///    [`ReviewDeletePlanRecord`]), the preview's kept entries as `kept`, and
///    every reviewed file as `planned` (or `kept`) with its expected identity.
///    Nothing on disk has changed yet.
/// 4. Files are handled deepest first. In "Back up, then delete" the backup
///    copies of each chunk of [`PAYLOAD_CHUNK`] files are opened and checked
///    first and stay open while that chunk is deleted; a copy that is missing
///    or changed keeps its file as `notInBackup`.
/// 5. Per file: bind it share-zero; cheap checks (identity, one name, streams
///    for mode 1) keep it without an intent; then `planned → deleting` is
///    committed; then `dispose_confirmed` decides; the outcome and its space
///    effect are committed in one transaction.
/// 6. An outcome that can't be proved (`unknown`) stops the run; the
///    operation then stays `executing`, which pauses every file action until
///    Recovery settles it. Stop and that stop leave the remaining files
///    `not_reached`.
/// 7. Folders emptied by this delete are removed deepest first, only at or
///    below the reviewed target, never one holding a file that stays.
pub fn execute(
    conn: &Connection,
    authority: ReviewDeleteAuthority,
    request: ReviewDeleteRequest<'_>,
    watcher: &dyn MutationWatcher,
) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
    check_authority(&authority, &request)?;
    let preview = request.preview;
    if preview.mode == ReviewDeleteMode::RecycleBin {
        return Err(ReviewDeleteError::AuthorityMismatch);
    }
    let mut seen: HashSet<(String, String)> = HashSet::with_capacity(preview.ready.len());
    for file in &preview.ready {
        if file.recycle_item.is_some() || !seen.insert(identity_key(file)) {
            return Err(ReviewDeleteError::AuthorityMismatch);
        }
        if !is_at_or_inside(&file.path, &preview.target_root) {
            return Err(ReviewDeleteError::OutsideTarget);
        }
        if hangar_protect::is_strong_protected_path(&file.path.to_string_lossy()) {
            return Err(ReviewDeleteError::NeverDeletable);
        }
    }
    refuse_held_copies(conn, preview)?;
    #[cfg(windows)]
    {
        in_place::run(
            conn,
            preview,
            request.acknowledged,
            request.link_hold_pass.as_ref(),
            watcher,
        )
    }
    #[cfg(not(windows))]
    {
        // The exact-handle delete exists only on Windows. Nothing is written.
        let _ = (conn, watcher);
        Err(ReviewDeleteError::NotAvailable)
    }
}

/// The engine's own guard, for every way Review & clean deletes, before its
/// first write: no file in the list may be one of Code Hangar's backups or
/// held recovery copies, and no Recycle Bin item may hold one. The roots are
/// read from the journal on `conn`; a journal that can't be read refuses the
/// whole delete (nothing is written).
pub(crate) fn refuse_held_copies(
    conn: &Connection,
    preview: &ReviewDeletePreview,
) -> Result<(), ReviewDeleteError> {
    let held = crate::HeldCopyRoots::read(conn)
        .map_err(|error| ReviewDeleteError::HeldCopiesUnreadable(error.to_string()))?
        .for_target(&preview.target_root);
    if held.is_empty() {
        return Ok(());
    }
    if preview.ready.iter().any(|file| held.holds(&file.path))
        || preview
            .recycle_items
            .iter()
            .any(|item| held.overlaps(&item.root))
    {
        return Err(ReviewDeleteError::HeldCopy);
    }
    Ok(())
}

// Test-only fault: fail right after the journal transaction commits, before
// the first file is touched (a crash at the worst moment for the journal).
#[cfg(test)]
thread_local! {
    static FAIL_AFTER_JOURNAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn injected_fault_after_journal() -> Result<(), ReviewDeleteError> {
    #[cfg(test)]
    if FAIL_AFTER_JOURNAL.with(|flag| flag.get()) {
        return Err(ReviewDeleteError::Io(io::Error::other(
            "deterministic fault after the journal commit",
        )));
    }
    Ok(())
}

/// Journal a kept or failed outcome on an item row.
fn set_item_outcome(
    conn: &Connection,
    item_id: i64,
    status: ReviewDeleteItemStatus,
    reason_code: Option<&str>,
    detail: Option<&str>,
) -> Result<(), ReviewDeleteError> {
    conn.execute(
        "UPDATE operation_item SET status = ?2, reason_code = ?3, detail = ?4 WHERE id = ?1",
        params![item_id, status.as_str(), reason_code, detail],
    )?;
    Ok(())
}

#[cfg(windows)]
mod in_place {
    use super::*;
    use crate::bound_fs::{
        is_in_use_error, is_unprovable_drive_error, BoundDirectory, BoundFile, DisposeKeptReason,
        DisposeOutcome, ExclusiveBoundFile, StreamPolicy, DOWNLOAD_MARK_STREAM,
    };

    /// Where one file ended up during a run.
    enum FileEnd {
        Deleted,
        Kept(KeptReason, String),
        Failed(ReviewDeleteFailedReason, String),
        MovedElsewhere,
        Unknown,
    }

    struct Run<'a> {
        preview: &'a ReviewDeletePreview,
        operation_id: i64,
        summary: ReviewDeleteSummary,
        freed: BTreeMap<String, ReviewDeleteFreed>,
        /// Paths still in (or possibly in) their folder after the run.
        staying: Vec<PathBuf>,
        deleted: Vec<PathBuf>,
        kept_during_run: usize,
    }

    pub(super) fn run(
        conn: &Connection,
        preview: &ReviewDeletePreview,
        acknowledged: bool,
        link_hold_pass: Option<&LinkHoldPassRecord>,
        watcher: &dyn MutationWatcher,
    ) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
        let mode = preview.mode;
        let policy = match mode {
            ReviewDeleteMode::BackupThenDelete => StreamPolicy::DownloadMarkOnly,
            _ => StreamPolicy::AnyStreams,
        };

        // 2. The backup, before anything is written.
        let backup = match mode {
            ReviewDeleteMode::BackupThenDelete => {
                let backup_id = preview.backup_id.ok_or(ReviewDeleteError::BackupRequired)?;
                Some(
                    crate::backup::load_verified_backup(conn, backup_id)
                        .map_err(|error| ReviewDeleteError::BackupUnusable(error.to_string()))?,
                )
            }
            _ => None,
        };

        // Deepest first, so a folder's files go before the folder is tried.
        let mut order: Vec<&ReviewDeleteFile> = preview.ready.iter().collect();
        order.sort_by(|left, right| {
            depth(&right.path)
                .cmp(&depth(&left.path))
                .then_with(|| left.path.cmp(&right.path))
        });
        let covered: Vec<bool> = order
            .iter()
            .map(|file| match &backup {
                Some(backup) => backup
                    .copy_for_live_source(&file.path.to_string_lossy(), &file.stamp)
                    .is_some_and(|copy| {
                        copy.blake3 == file.blake3 && copy.source_stamp() == Some(&file.stamp)
                    }),
                None => true,
            })
            .collect();

        // 3. Journal everything before the first side effect.
        let mut record = preview.plan_record(acknowledged)?;
        record.link_hold_pass = link_hold_pass.cloned();
        let plan_json = serde_json::to_string(&record)
            .map_err(|error| ReviewDeleteError::Io(io::Error::other(error)))?;
        let now = Utc::now().to_rfc3339();
        let transaction = conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO operation(kind, status, plan_json, target_node_id, target_fingerprint,
                                   backup_id, created_at, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![
                mode.operation_kind(),
                ReviewDeleteOperationStatus::Executing.as_str(),
                plan_json,
                preview.target_node_id,
                preview.target_fingerprint,
                preview.backup_id,
                now,
            ],
        )?;
        let operation_id = transaction.last_insert_rowid();
        for kept in &preview.kept {
            transaction.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, status, reason_code)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    operation_id,
                    ITEM_ACTION_DELETE_FILE,
                    kept.path.to_string_lossy(),
                    ReviewDeleteItemStatus::Kept.as_str(),
                    kept.reason.as_str(),
                ],
            )?;
        }
        let mut item_ids: Vec<i64> = Vec::with_capacity(order.len());
        for (file, covered) in order.iter().zip(&covered) {
            let (status, reason) = if *covered {
                (ReviewDeleteItemStatus::Planned, None)
            } else {
                (
                    ReviewDeleteItemStatus::Kept,
                    Some(KeptReason::NotInBackup.as_str()),
                )
            };
            transaction.execute(
                "INSERT INTO operation_item(
                    operation_id, action, from_path, bytes, expected_volume_id,
                    expected_file_id, expected_blake3, expected_modified_unix_seconds,
                    checksum_before, status, reason_code)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?7, ?9, ?10)",
                params![
                    operation_id,
                    ITEM_ACTION_DELETE_FILE,
                    file.path.to_string_lossy(),
                    i64::try_from(file.stamp.bytes).unwrap_or(i64::MAX),
                    file.stamp.volume_id,
                    file.stamp.file_id,
                    file.blake3,
                    file.stamp.modified_unix_seconds,
                    status.as_str(),
                    reason,
                ],
            )?;
            item_ids.push(transaction.last_insert_rowid());
        }
        transaction.commit()?;
        injected_fault_after_journal()?;

        let mut run = Run {
            preview,
            operation_id,
            summary: ReviewDeleteSummary {
                operation_id,
                mode,
                done_files: 0,
                done_bytes: 0,
                recycle_items: None,
                kept: preview.kept.clone(),
                failed: Vec::new(),
                stopped: false,
                not_reached: 0,
                outcome_unknown: false,
                folder_empty: false,
                freed_by_drive: Vec::new(),
                backup_id: preview.backup_id,
                put_back: None,
                unreviewed_sent: Vec::new(),
            },
            freed: BTreeMap::new(),
            staying: preview.kept.iter().map(|kept| kept.path.clone()).collect(),
            deleted: Vec::new(),
            kept_during_run: 0,
        };
        for (file, covered) in order.iter().zip(&covered) {
            if !covered {
                run.keep(file, KeptReason::NotInBackup);
            }
        }

        // 4 + 5. Chunk by chunk, file by file.
        let total_items = order.len() as u64;
        let total_bytes = preview.ready_bytes();
        let mut done_items = 0u64;
        let mut done_bytes = 0u64;
        'chunks: for start in (0..order.len()).step_by(PAYLOAD_CHUNK) {
            let end = (start + PAYLOAD_CHUNK).min(order.len());
            // Held until this chunk is done: the backup copies can't be
            // replaced while their source files are deleted.
            let mut held_copies: Vec<BoundFile> = Vec::new();
            let mut usable = vec![true; end - start];
            if let Some(backup) = &backup {
                for index in start..end {
                    if !covered[index] {
                        continue;
                    }
                    // Reading a copy can take a while: Stop is honoured
                    // before each one, not only once the chunk is bound.
                    if watcher.cancelled() {
                        run.summary.stopped = true;
                        break 'chunks;
                    }
                    let file = order[index];
                    match backup
                        .bind_payload_for_live_source(&file.path.to_string_lossy(), &file.stamp)
                    {
                        Ok(copy) => held_copies.push(copy),
                        Err(error) => {
                            usable[index - start] = false;
                            set_item_outcome(
                                conn,
                                item_ids[index],
                                ReviewDeleteItemStatus::Kept,
                                Some(KeptReason::NotInBackup.as_str()),
                                Some(&error.to_string()),
                            )?;
                            run.keep(file, KeptReason::NotInBackup);
                        }
                    }
                }
            }
            for index in start..end {
                if !covered[index] || !usable[index - start] {
                    continue;
                }
                if watcher.cancelled() {
                    run.summary.stopped = true;
                    break 'chunks;
                }
                let file = order[index];
                watcher.step(&MutationStep {
                    phase: MutationPhase::Delete,
                    done_items,
                    total_items,
                    done_bytes,
                    total_bytes,
                    current: file.relative.clone(),
                });
                let end_state = delete_one(conn, item_ids[index], file, policy)?;
                done_items += 1;
                done_bytes = done_bytes.saturating_add(file.stamp.bytes);
                if run.record(conn, item_ids[index], file, end_state)? {
                    // An unproved outcome: stop here and keep file actions
                    // paused until Recovery settles it.
                    break 'chunks;
                }
            }
            drop(held_copies);
        }
        watcher.step(&MutationStep {
            phase: MutationPhase::Delete,
            done_items,
            total_items,
            done_bytes,
            total_bytes,
            current: String::new(),
        });

        // Files never reached keep no intent and are never probed.
        let never_reached = conn.execute(
            "UPDATE operation_item SET status = ?3
             WHERE operation_id = ?1 AND action = ?2 AND status = 'planned'",
            params![
                operation_id,
                ITEM_ACTION_DELETE_FILE,
                ReviewDeleteItemStatus::NotReached.as_str()
            ],
        )?;
        run.summary.not_reached = never_reached as u64;
        if never_reached > 0 {
            let mut statement = conn.prepare(
                "SELECT from_path FROM operation_item
                 WHERE operation_id = ?1 AND action = ?2 AND status = 'not_reached'",
            )?;
            let paths = statement
                .query_map(params![operation_id, ITEM_ACTION_DELETE_FILE], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            run.staying.extend(paths.into_iter().map(PathBuf::from));
        }

        // 7. Folders this delete emptied.
        remove_emptied_folders(
            conn,
            operation_id,
            &preview.target_root,
            &run.deleted,
            &run.staying,
        )?;
        run.summary.folder_empty = folder_absent_or_empty(&preview.target_root);
        run.finish(conn)
    }

    impl Run<'_> {
        fn keep(&mut self, file: &ReviewDeleteFile, reason: KeptReason) {
            self.summary.kept.push(ReviewDeleteKept {
                path: file.path.clone(),
                relative: file.relative.clone(),
                reason,
            });
            self.staying.push(file.path.clone());
            self.kept_during_run += 1;
        }

        /// Journal one file's end state. Returns true when the run must stop.
        fn record(
            &mut self,
            conn: &Connection,
            item_id: i64,
            file: &ReviewDeleteFile,
            end: FileEnd,
        ) -> Result<bool, ReviewDeleteError> {
            match end {
                FileEnd::Deleted => {
                    let transaction = conn.unchecked_transaction()?;
                    transaction.execute(
                        "UPDATE operation_item SET status = ?2 WHERE id = ?1",
                        params![item_id, ReviewDeleteItemStatus::Deleted.as_str()],
                    )?;
                    crate::journal::record_space_effect(
                        &transaction,
                        self.operation_id,
                        item_id,
                        &file.stamp.volume_id,
                        self.preview.mode.space_effect_stage(),
                        file.stamp.bytes,
                    )?;
                    transaction.commit()?;
                    self.summary.done_files += 1;
                    self.summary.done_bytes =
                        self.summary.done_bytes.saturating_add(file.stamp.bytes);
                    let freed = self
                        .freed
                        .entry(file.stamp.volume_id.clone())
                        .or_insert_with(|| ReviewDeleteFreed {
                            drive: display_drive(&file.path),
                            volume_id: file.stamp.volume_id.clone(),
                            bytes: 0,
                        });
                    freed.bytes = freed.bytes.saturating_add(file.stamp.bytes);
                    self.deleted.push(file.path.clone());
                    Ok(false)
                }
                FileEnd::Kept(reason, detail) => {
                    set_item_outcome(
                        conn,
                        item_id,
                        ReviewDeleteItemStatus::Kept,
                        Some(reason.as_str()),
                        Some(&detail),
                    )?;
                    self.keep(file, reason);
                    Ok(false)
                }
                FileEnd::Failed(reason, detail) => {
                    set_item_outcome(
                        conn,
                        item_id,
                        ReviewDeleteItemStatus::Failed,
                        Some(reason.as_str()),
                        Some(&detail),
                    )?;
                    self.summary.failed.push(ReviewDeleteFailed {
                        path: file.path.clone(),
                        relative: file.relative.clone(),
                        reason,
                        detail,
                    });
                    self.staying.push(file.path.clone());
                    Ok(false)
                }
                FileEnd::MovedElsewhere => {
                    set_item_outcome(
                        conn,
                        item_id,
                        ReviewDeleteItemStatus::MovedElsewhere,
                        None,
                        Some("the file now has another name; Code Hangar didn't delete it"),
                    )?;
                    self.staying.push(file.path.clone());
                    self.kept_during_run += 1;
                    Ok(false)
                }
                FileEnd::Unknown => {
                    // Already journaled `unknown` by `delete_one`.
                    self.summary.outcome_unknown = true;
                    self.staying.push(file.path.clone());
                    Ok(true)
                }
            }
        }

        fn finish(mut self, conn: &Connection) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
            let status = if self.summary.outcome_unknown {
                ReviewDeleteOperationStatus::Executing
            } else if self.summary.stopped {
                ReviewDeleteOperationStatus::Stopped
            } else if !self.summary.failed.is_empty() || self.kept_during_run > 0 {
                ReviewDeleteOperationStatus::Failed
            } else {
                ReviewDeleteOperationStatus::Done
            };
            let finished_at =
                (status != ReviewDeleteOperationStatus::Executing).then(|| Utc::now().to_rfc3339());
            let error = self
                .summary
                .failed
                .first()
                .map(|failed| failed.detail.clone());
            conn.execute(
                "UPDATE operation
                 SET status = ?2, recovered_bytes = ?3, finished_at = ?4, error = ?5
                 WHERE id = ?1",
                params![
                    self.operation_id,
                    status.as_str(),
                    i64::try_from(self.summary.done_bytes).unwrap_or(i64::MAX),
                    finished_at,
                    error,
                ],
            )?;
            self.summary.freed_by_drive = self.freed.into_values().collect();
            Ok(self.summary)
        }
    }

    fn depth(path: &Path) -> usize {
        path.components().count()
    }

    /// Bind, check, commit the intent, dispose. Kept files get no intent when
    /// a cheap check already keeps them.
    fn delete_one(
        conn: &Connection,
        item_id: i64,
        file: &ReviewDeleteFile,
        policy: StreamPolicy,
    ) -> Result<FileEnd, ReviewDeleteError> {
        let bound = match ExclusiveBoundFile::open(&file.path) {
            Ok(bound) => bound,
            Err(error) if is_in_use_error(&error) => {
                return Ok(FileEnd::Kept(
                    KeptReason::InUse,
                    format!("another program has it open ({error})"),
                ))
            }
            Err(error) if is_unprovable_drive_error(&error) => {
                return Ok(FileEnd::Kept(
                    KeptReason::UnprovableDrive,
                    error.to_string(),
                ))
            }
            Err(error) => {
                return Ok(FileEnd::Kept(
                    KeptReason::ChangedSinceCheck,
                    format!("it couldn't be opened as the reviewed file ({error})"),
                ))
            }
        };
        if bound.verify_stamp(&file.stamp).is_err() {
            return Ok(FileEnd::Kept(
                KeptReason::ChangedSinceCheck,
                "a different file, size or last-changed time than the review".to_string(),
            ));
        }
        match bound.link_count() {
            Ok(1) => {}
            Ok(links) => {
                return Ok(FileEnd::Kept(
                    KeptReason::MultiName,
                    format!("it has {links} names"),
                ))
            }
            Err(error) => {
                return Ok(FileEnd::Failed(
                    ReviewDeleteFailedReason::from_io_error(&error),
                    format!("couldn't read how many names it has ({error})"),
                ))
            }
        }
        if policy == StreamPolicy::DownloadMarkOnly {
            match bound.named_streams() {
                Ok(streams) => {
                    if let Some(name) = streams
                        .iter()
                        .find(|name| !name.eq_ignore_ascii_case(DOWNLOAD_MARK_STREAM))
                    {
                        return Ok(FileEnd::Kept(
                            KeptReason::ExtraData,
                            format!("it carries a named stream ({name}) its backup doesn't hold"),
                        ));
                    }
                }
                Err(error) => {
                    return Ok(FileEnd::Failed(
                        ReviewDeleteFailedReason::from_io_error(&error),
                        format!("couldn't read its named streams ({error})"),
                    ))
                }
            }
        }

        // The durable intent, by compare-and-set, before the disposition.
        let committed = conn.execute(
            "UPDATE operation_item SET status = ?2 WHERE id = ?1 AND status = ?3",
            params![
                item_id,
                ReviewDeleteItemStatus::Deleting.as_str(),
                ReviewDeleteItemStatus::Planned.as_str()
            ],
        )?;
        if committed != 1 {
            return Err(ReviewDeleteError::Io(io::Error::other(
                "the journal row of this file changed before its delete; nothing was deleted",
            )));
        }

        let original = path_key(&file.path);
        Ok(
            match bound.dispose_confirmed(&file.stamp, &file.blake3, policy) {
                DisposeOutcome::Deleted | DisposeOutcome::DeletedAfterFailedCancel { .. } => {
                    FileEnd::Deleted
                }
                DisposeOutcome::Kept { reason, detail } => kept_or_failed(reason, detail),
                DisposeOutcome::PresentAfterFailedCancel {
                    reason,
                    detail,
                    names,
                } => {
                    if names.iter().any(|name| path_key(name) == original) {
                        kept_or_failed(reason, detail)
                    } else {
                        FileEnd::MovedElsewhere
                    }
                }
                DisposeOutcome::Unknown { detail } => {
                    set_item_outcome(
                        conn,
                        item_id,
                        ReviewDeleteItemStatus::Unknown,
                        None,
                        Some(&detail),
                    )?;
                    FileEnd::Unknown
                }
            },
        )
    }

    fn kept_or_failed(reason: DisposeKeptReason, detail: String) -> FileEnd {
        match reason {
            DisposeKeptReason::ChangedSinceCheck => {
                FileEnd::Kept(KeptReason::ChangedSinceCheck, detail)
            }
            DisposeKeptReason::MultiName => FileEnd::Kept(KeptReason::MultiName, detail),
            DisposeKeptReason::ExtraData => FileEnd::Kept(KeptReason::ExtraData, detail),
            DisposeKeptReason::Refused => {
                FileEnd::Failed(ReviewDeleteFailedReason::AccessDenied, detail)
            }
            DisposeKeptReason::NotConfirmed => {
                FileEnd::Failed(ReviewDeleteFailedReason::Error, detail)
            }
        }
    }

    /// Remove the folders this delete emptied, deepest first. A folder is
    /// tried only when it is at or below `root`, holds a deleted file's path
    /// and holds no path that stays. Each is journaled `deleting` before its
    /// exact-handle disposition, which refuses a non-empty folder or a link.
    fn remove_emptied_folders(
        conn: &Connection,
        operation_id: i64,
        root: &Path,
        deleted: &[PathBuf],
        staying: &[PathBuf],
    ) -> Result<(), ReviewDeleteError> {
        let mut blocked: HashSet<String> = HashSet::new();
        for path in staying {
            let mut cursor = path.parent();
            while let Some(dir) = cursor {
                if !is_at_or_inside(dir, root) || !blocked.insert(path_key(dir)) {
                    break;
                }
                cursor = dir.parent();
            }
        }
        let mut folders: BTreeMap<String, PathBuf> = BTreeMap::new();
        for path in deleted {
            let mut cursor = path.parent();
            while let Some(dir) = cursor {
                if !is_at_or_inside(dir, root) {
                    break;
                }
                let key = path_key(dir);
                if blocked.contains(&key) {
                    break;
                }
                folders.entry(key).or_insert_with(|| dir.to_path_buf());
                cursor = dir.parent();
            }
        }
        let mut ordered: Vec<PathBuf> = folders.into_values().collect();
        ordered.sort_by(|left, right| depth(right).cmp(&depth(left)).then_with(|| left.cmp(right)));
        for dir in ordered {
            conn.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, status)
                 VALUES (?1, 'remove_dir', ?2, ?3)",
                params![
                    operation_id,
                    dir.to_string_lossy(),
                    ReviewDeleteItemStatus::Deleting.as_str()
                ],
            )?;
            let item_id = conn.last_insert_rowid();
            let (status, detail) = match BoundDirectory::open_for_delete(&dir)
                .and_then(BoundDirectory::delete_exact)
            {
                Ok(()) => (ReviewDeleteItemStatus::Deleted, None),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    (ReviewDeleteItemStatus::NotReached, Some(error.to_string()))
                }
                Err(error) => (ReviewDeleteItemStatus::Kept, Some(error.to_string())),
            };
            set_item_outcome(conn, item_id, status, None, detail.as_deref())?;
        }
        Ok(())
    }

    /// True when `root` is gone or is an empty folder. A read failure is false.
    fn folder_absent_or_empty(root: &Path) -> bool {
        match crate::bound_fs::direct_local_path_presence(root) {
            DirectLocalPathPresence::Absent => true,
            DirectLocalPathPresence::Present {
                is_directory: true, ..
            } => BoundDirectory::open_for_delete(root)
                .and_then(|directory| directory.is_empty_exact())
                .unwrap_or(false),
            DirectLocalPathPresence::Present { .. } | DirectLocalPathPresence::Ambiguous(_) => {
                false
            }
        }
    }
}

/// Settle interrupted in-place deletes. Runs from `recover_interrupted` after
/// the Recovery batch reconciler and before the generic move rollback, which
/// never sees these kinds.
///
/// Per file row (`review_delete_file`):
///
/// - `planned` → `not_reached`, without probing: its intent was never
///   committed, so even a file that is gone now wasn't deleted by Code Hangar;
/// - `deleting` and `unknown` are probed by the recorded FileId: at the
///   original path → `kept`; the measured not-found result with the original
///   path missing or naming another object → `deleted` (plus its space
///   effect); found under other names only → `moved_elsewhere`; anything
///   else, or no recorded identity → `unknown` (still blocking);
/// - every other status is left as it is.
///
/// Folder rows (`remove_dir`) still `deleting` or `pending` are `deleted` when
/// the path is not found and `kept` when a folder is there.
///
/// The operation becomes `interrupted_settled` only when every row is
/// terminal. Nothing is ever deleted, resumed or rolled back here, so running
/// this twice changes nothing more.
pub(crate) fn recover_interrupted(
    conn: &Connection,
    report: &mut RecoveryReport,
) -> Result<(), RecoveryError> {
    let operations: Vec<(i64, String)> = {
        let mut statement = conn.prepare(
            "SELECT id, kind FROM operation
             WHERE kind IN ('delete_after_backup', 'delete_no_backup')
               AND status IN ('executing', 'backup_running', 'verifying')
             ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    for (operation_id, kind) in operations {
        let Some(mode) = ReviewDeleteMode::from_operation_kind(&kind) else {
            report.delete_operations_unresolved += 1;
            continue;
        };
        if settle_operation(conn, operation_id, mode, report)? {
            conn.execute(
                "UPDATE operation SET status = ?2, finished_at = COALESCE(finished_at, ?3)
                 WHERE id = ?1",
                params![
                    operation_id,
                    ReviewDeleteOperationStatus::InterruptedSettled.as_str(),
                    Utc::now().to_rfc3339()
                ],
            )?;
            report.delete_operations_settled += 1;
        } else {
            report.delete_operations_unresolved += 1;
        }
    }
    Ok(())
}

struct RecoveryRow {
    id: i64,
    action: String,
    path: String,
    status: String,
    bytes: Option<i64>,
    volume_id: Option<String>,
    file_id: Option<String>,
    modified: Option<i64>,
}

/// Reconcile one operation's rows. Returns true when every row is terminal.
fn settle_operation(
    conn: &Connection,
    operation_id: i64,
    mode: ReviewDeleteMode,
    report: &mut RecoveryReport,
) -> Result<bool, RecoveryError> {
    let rows: Vec<RecoveryRow> = {
        let mut statement = conn.prepare(
            "SELECT id, action, COALESCE(from_path, ''), status, bytes, expected_volume_id,
                    expected_file_id, expected_modified_unix_seconds
             FROM operation_item WHERE operation_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([operation_id], |row| {
            Ok(RecoveryRow {
                id: row.get(0)?,
                action: row.get(1)?,
                path: row.get(2)?,
                status: row.get(3)?,
                bytes: row.get(4)?,
                volume_id: row.get(5)?,
                file_id: row.get(6)?,
                modified: row.get(7)?,
            })
        })?;
        rows.collect::<Result<_, _>>()?
    };
    let mut all_terminal = true;
    for row in rows {
        let status = ReviewDeleteItemStatus::parse(&row.status);
        if row.action == ITEM_ACTION_DELETE_FILE {
            let next = match status {
                Some(ReviewDeleteItemStatus::Planned) => ReviewDeleteItemStatus::NotReached,
                Some(ReviewDeleteItemStatus::Deleting | ReviewDeleteItemStatus::Unknown) => {
                    probe_deleting_file(&row)
                }
                Some(settled) if settled.is_terminal() => continue,
                // An unrecognized status is never counted as settled.
                _ => {
                    all_terminal = false;
                    report.delete_files_unknown += 1;
                    continue;
                }
            };
            let transaction = conn.unchecked_transaction()?;
            transaction.execute(
                "UPDATE operation_item SET status = ?2 WHERE id = ?1",
                params![row.id, next.as_str()],
            )?;
            if next == ReviewDeleteItemStatus::Deleted {
                let bytes = row.bytes.and_then(|bytes| u64::try_from(bytes).ok());
                crate::journal::record_space_effect(
                    &transaction,
                    operation_id,
                    row.id,
                    row.volume_id.as_deref().unwrap_or_default(),
                    mode.space_effect_stage(),
                    bytes.unwrap_or(0),
                )?;
            }
            transaction.commit()?;
            match next {
                ReviewDeleteItemStatus::NotReached => report.delete_files_not_reached += 1,
                ReviewDeleteItemStatus::Deleted => report.delete_files_deleted += 1,
                ReviewDeleteItemStatus::Kept => report.delete_files_kept += 1,
                ReviewDeleteItemStatus::MovedElsewhere => report.delete_files_moved_elsewhere += 1,
                _ => {
                    all_terminal = false;
                    report.delete_files_unknown += 1;
                }
            }
        } else if row.action == "remove_dir" {
            if matches!(row.status.as_str(), "deleting" | "pending") {
                let next = match crate::bound_fs::direct_local_path_presence(Path::new(&row.path)) {
                    DirectLocalPathPresence::Absent => ReviewDeleteItemStatus::Deleted,
                    // Something is at that path (a folder, or anything else
                    // put there since): the folder wasn't removed.
                    DirectLocalPathPresence::Present { .. } => ReviewDeleteItemStatus::Kept,
                    DirectLocalPathPresence::Ambiguous(_) => {
                        all_terminal = false;
                        continue;
                    }
                };
                conn.execute(
                    "UPDATE operation_item SET status = ?2 WHERE id = ?1",
                    params![row.id, next.as_str()],
                )?;
            } else if !matches!(
                row.status.as_str(),
                "deleted" | "kept" | "not_reached" | "done" | "failed"
            ) {
                all_terminal = false;
            }
        } else {
            // A row this reconciler doesn't know: never settle over it.
            all_terminal = false;
        }
    }
    Ok(all_terminal)
}

/// Where a file with a committed delete intent is now. Never deletes.
fn probe_deleting_file(row: &RecoveryRow) -> ReviewDeleteItemStatus {
    let (Some(volume_id), Some(file_id)) = (row.volume_id.as_ref(), row.file_id.as_ref()) else {
        return ReviewDeleteItemStatus::Unknown;
    };
    if row.path.is_empty() {
        return ReviewDeleteItemStatus::Unknown;
    }
    let expected = FileStamp {
        volume_id: volume_id.clone(),
        file_id: file_id.clone(),
        bytes: row
            .bytes
            .and_then(|bytes| u64::try_from(bytes).ok())
            .unwrap_or(0),
        modified_unix_seconds: row.modified,
    };
    #[cfg(windows)]
    {
        use crate::bound_fs::{probe_file_identity, FileIdPresence};
        match probe_file_identity(Path::new(&row.path), &expected) {
            FileIdPresence::AtOriginalPath => ReviewDeleteItemStatus::Kept,
            FileIdPresence::Absent => ReviewDeleteItemStatus::Deleted,
            FileIdPresence::ElsewhereOnly { .. } => ReviewDeleteItemStatus::MovedElsewhere,
            FileIdPresence::Unknown(_) => ReviewDeleteItemStatus::Unknown,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = expected;
        ReviewDeleteItemStatus::Unknown
    }
}

/// Journal counts of one in-place delete, read-only. Used for Past actions and
/// for "Checked: 600 files were deleted and 640 are still in the project."
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewDeleteStatus {
    pub operation_id: i64,
    pub mode: Option<ReviewDeleteMode>,
    pub operation_status: String,
    pub deleted_files: u64,
    pub deleted_bytes: u64,
    pub kept_files: u64,
    pub not_reached_files: u64,
    pub moved_elsewhere_files: u64,
    /// Files Windows refused or a check couldn't read; still in the project.
    pub failed_files: u64,
    /// `planned`, `deleting` or `unknown`: still blocking.
    pub unresolved_files: u64,
    pub kept_by_reason: BTreeMap<KeptReason, u64>,
}

/// Read the journal counts of one in-place delete. Returns `None` when the
/// operation doesn't exist or isn't an in-place Review & clean delete.
pub fn status(
    conn: &Connection,
    operation_id: i64,
) -> Result<Option<ReviewDeleteStatus>, ReviewDeleteError> {
    let operation = conn
        .query_row(
            "SELECT kind, status FROM operation WHERE id = ?1",
            [operation_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((kind, operation_status)) = operation else {
        return Ok(None);
    };
    let mode = match ReviewDeleteMode::from_operation_kind(&kind) {
        Some(mode @ (ReviewDeleteMode::BackupThenDelete | ReviewDeleteMode::NoBackup)) => mode,
        _ => return Ok(None),
    };
    let mut result = ReviewDeleteStatus {
        operation_id,
        mode: Some(mode),
        operation_status,
        ..ReviewDeleteStatus::default()
    };
    let mut statement = conn.prepare(
        "SELECT status, reason_code, COUNT(*), COALESCE(SUM(bytes), 0)
         FROM operation_item
         WHERE operation_id = ?1 AND action = ?2
         GROUP BY status, reason_code",
    )?;
    let rows = statement.query_map(params![operation_id, ITEM_ACTION_DELETE_FILE], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (item_status, reason, count, bytes) = row?;
        let count = u64::try_from(count).unwrap_or(0);
        let bytes = u64::try_from(bytes).unwrap_or(0);
        match ReviewDeleteItemStatus::parse(&item_status) {
            Some(ReviewDeleteItemStatus::Deleted) => {
                result.deleted_files += count;
                result.deleted_bytes = result.deleted_bytes.saturating_add(bytes);
            }
            Some(ReviewDeleteItemStatus::Kept) => {
                result.kept_files += count;
                if let Some(reason) = reason.as_deref().and_then(KeptReason::parse) {
                    *result.kept_by_reason.entry(reason).or_default() += count;
                }
            }
            Some(ReviewDeleteItemStatus::NotReached) => result.not_reached_files += count,
            Some(ReviewDeleteItemStatus::MovedElsewhere) => result.moved_elsewhere_files += count,
            Some(ReviewDeleteItemStatus::Failed) => result.failed_files += count,
            // Planned, deleting, unknown and any unrecognized value stay
            // unresolved: an unreadable status is never counted as settled.
            _ => result.unresolved_files += count,
        }
    }
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confirm::ConfirmTokenStore;
    use crate::recycle::RecycleItemKind;

    /// A drive whose Recycle Bin can't take the files keeps its state in the
    /// preview (for the dialog), with no shell call for its files; a file on
    /// a drive that fits but belongs to no call still refuses the preview.
    #[test]
    fn recycle_drive_states_reach_the_preview_without_a_shell_call() {
        struct BinOff;
        impl RecycleFactsSource for BinOff {
            fn drive_facts(&self, _path: &Path) -> io::Result<crate::recycle::RecycleDriveFacts> {
                Ok(crate::recycle::RecycleDriveFacts {
                    drive: "C:".to_string(),
                    kind: crate::recycle::RecycleDriveKind::Fixed,
                    file_system: "NTFS".to_string(),
                    volume_guid: Some(
                        r"\\?\Volume{00000000-0000-0000-0000-000000000001}\".to_string(),
                    ),
                    volume_id: Some("0011aabb".to_string()),
                    bitbucket_key_present: true,
                    nuke_on_delete: Some(true),
                    policy_no_recycle_files: false,
                    max_capacity_bytes: Some(1 << 30),
                    used_bytes: Some(0),
                    safety_folder: None,
                    recycle_bin_folder: None,
                })
            }
        }
        let root = Path::new(r"C:\Projects\Payments API");
        let ready = vec![file(
            r"C:\Projects\Payments API\src\a.rs",
            "0x01",
            10,
            &"a".repeat(64),
        )];
        let mut kept = Vec::new();
        let (sending, items, drives) =
            plan_recycle_with_readiness(ready.clone(), &mut kept, root, Some(&BinOff), true)
                .unwrap();
        assert!(kept.is_empty());
        assert!(items.is_empty(), "nothing is handed to the shell");
        assert_eq!(sending.len(), 1);
        assert_eq!(sending[0].recycle_item, None);
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].state, RecycleDriveState::Off);
        assert_eq!(drives[0].limit_bytes, Some(1 << 30));

        // Not ready: nothing is offered, whatever the drive says.
        assert!(matches!(
            plan_recycle_with_readiness(ready, &mut kept, root, Some(&BinOff), false),
            Err(ReviewDeleteError::RecycleNotOffered)
        ));
    }

    #[test]
    fn off_ntfs_files_stay_in_modes_1_and_3() {
        let candidate = file(r"C:\Dev\app\a.rs", "7", 5, &"a".repeat(64));
        let facts = |file_system: &str| crate::bound_fs::ReviewDeleteFacts {
            stamp: candidate.stamp.clone(),
            blake3: candidate.blake3.clone(),
            link_count: 1,
            named_streams: Vec::new(),
            file_system: file_system.to_string(),
        };
        let expected = if cfg!(windows) {
            Some(KeptReason::UnprovableDrive)
        } else {
            None
        };
        for mode in [
            ReviewDeleteMode::NoBackup,
            ReviewDeleteMode::BackupThenDelete,
        ] {
            assert_eq!(kept_reason_for(&facts("ReFS"), &candidate, mode), expected);
            assert_eq!(kept_reason_for(&facts("NTFS"), &candidate, mode), None);
        }
        // The Recycle Bin mode reports the drive's own state instead.
        assert_eq!(
            kept_reason_for(&facts("ReFS"), &candidate, ReviewDeleteMode::RecycleBin),
            None
        );
        assert_eq!(
            KeptReason::parse("unprovableDrive"),
            Some(KeptReason::UnprovableDrive)
        );
    }

    #[test]
    fn names_equal_only_when_lowercased_are_both_reviewed() {
        // Two different objects whose names differ only in case (a
        // case-sensitive folder). Neither exists here, so both stay as
        // changed; the point is that neither is dropped from the list.
        let root = std::env::temp_dir().join("code-hangar-no-such-project-7f3a");
        let upper = root.join("A.txt");
        let lower = root.join("a.txt");
        let candidate = |path: &Path, file_id: &str| ReviewDeleteFile {
            path: path.to_path_buf(),
            relative: path.file_name().unwrap().to_string_lossy().to_string(),
            stamp: FileStamp {
                volume_id: "1".to_string(),
                file_id: file_id.to_string(),
                bytes: 1,
                modified_unix_seconds: Some(1),
            },
            blake3: "a".repeat(64),
            recycle_item: None,
        };
        let preview = preview_from_items(ReviewDeletePreviewRequest {
            mode: ReviewDeleteMode::NoBackup,
            target_node_id: 1,
            target_fingerprint: "fp",
            target_root: &root,
            backup_id: None,
            candidates: vec![
                candidate(&upper, "10"),
                candidate(&lower, "11"),
                // The same object listed twice is still listed once.
                candidate(&lower, "11"),
            ],
            kept: Vec::new(),
            recycle_facts: None,
            held_copies: None,
        })
        .unwrap();
        let mut kept: Vec<String> = preview
            .kept
            .iter()
            .map(|kept| kept.relative.clone())
            .collect();
        kept.sort();
        assert_eq!(kept, vec!["A.txt".to_string(), "a.txt".to_string()]);
        assert!(preview.ready.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn candidate_in_case_distinct_target_sibling_is_refused_before_delete_review() {
        use std::fs;

        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("case-sensitive-parent");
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
        let selected = parent.join("Project");
        let sibling = parent.join("project");
        fs::create_dir(&selected).unwrap();
        fs::create_dir(&sibling).unwrap();
        let victim = sibling.join("victim.txt");
        fs::write(&victim, b"must not be reviewed or deleted").unwrap();
        let facts = crate::bound_fs::inspect_review_delete_file(&victim).unwrap();
        let candidate = ReviewDeleteFile {
            path: victim.clone(),
            relative: "victim.txt".to_string(),
            stamp: facts.stamp,
            blake3: facts.blake3,
            recycle_item: None,
        };

        let result = preview_from_items(ReviewDeletePreviewRequest {
            mode: ReviewDeleteMode::NoBackup,
            target_node_id: 1,
            target_fingerprint: "fp",
            target_root: &selected,
            backup_id: None,
            candidates: vec![candidate],
            kept: Vec::new(),
            recycle_facts: None,
            held_copies: None,
        });
        assert!(matches!(result, Err(ReviewDeleteError::OutsideTarget)));
        assert_eq!(
            fs::read(&victim).unwrap(),
            b"must not be reviewed or deleted"
        );
    }

    /// A last line of defence below the API: whatever the person ticked, a
    /// file under `.ssh` never reaches a delete list.
    #[test]
    fn a_file_under_ssh_never_reaches_a_delete_list() {
        use std::fs;

        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        fs::create_dir_all(project.join(".ssh")).unwrap();
        let key = project.join(".ssh").join("id_ed25519");
        fs::write(&key, b"must never be deleted").unwrap();
        let facts = crate::bound_fs::inspect_review_delete_file(&key).unwrap();
        let candidate = ReviewDeleteFile {
            path: key.clone(),
            relative: ".ssh/id_ed25519".to_string(),
            stamp: facts.stamp,
            blake3: facts.blake3,
            recycle_item: None,
        };
        let result = preview_from_items(ReviewDeletePreviewRequest {
            mode: ReviewDeleteMode::NoBackup,
            target_node_id: 1,
            target_fingerprint: "fp",
            target_root: &project,
            backup_id: None,
            candidates: vec![candidate],
            kept: Vec::new(),
            recycle_facts: None,
            held_copies: None,
        });
        assert!(matches!(result, Err(ReviewDeleteError::NeverDeletable)));
        assert_eq!(fs::read(&key).unwrap(), b"must never be deleted");
    }

    /// The delete check's second read (the preview) reports each file just
    /// before reading it, and a stop at that boundary leaves no list at all.
    /// Unwatched, the same list gives the same preview as before.
    #[test]
    fn a_watched_preview_reports_each_file_and_stops_at_a_boundary() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Mutex;

        /// (phase, done, total, total bytes, current) of one report.
        type Seen = (MutationPhase, u64, u64, u64, String);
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
                    step.total_bytes,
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

        // None of these exist, so each stays as changed; the point is the reports.
        let root = std::env::temp_dir().join("code-hangar-no-such-project-watched-9c2e");
        let candidate = |name: &str, file_id: &str| ReviewDeleteFile {
            path: root.join(name),
            relative: name.to_string(),
            stamp: FileStamp {
                volume_id: "1".to_string(),
                file_id: file_id.to_string(),
                bytes: 2,
                modified_unix_seconds: Some(1),
            },
            blake3: "a".repeat(64),
            recycle_item: None,
        };
        let request = || ReviewDeletePreviewRequest {
            mode: ReviewDeleteMode::NoBackup,
            target_node_id: 1,
            target_fingerprint: "fp",
            target_root: &root,
            backup_id: None,
            candidates: vec![
                candidate("a.txt", "1"),
                candidate("b.txt", "2"),
                candidate("c.txt", "3"),
            ],
            kept: Vec::new(),
            recycle_facts: None,
            held_copies: None,
        };

        let watched = recorder(usize::MAX);
        let preview = preview_from_items_watched(request(), &watched).unwrap();
        assert_eq!(preview.kept.len(), 3);
        let recheck =
            |done: u64, current: &str| (MutationPhase::Recheck, done, 3, 6, current.to_string());
        assert_eq!(
            *watched.steps.lock().unwrap(),
            vec![
                recheck(0, "a.txt"),
                recheck(1, "b.txt"),
                recheck(2, "c.txt"),
                recheck(3, "")
            ]
        );

        let stopping = recorder(1);
        assert!(matches!(
            preview_from_items_watched(request(), &stopping),
            Err(ReviewDeleteError::Stopped)
        ));
        assert_eq!(stopping.steps.lock().unwrap().len(), 1);

        let plain = preview_from_items(request()).unwrap();
        assert_eq!(plain.kept, preview.kept);
        assert!(plain.ready.is_empty());
    }

    fn file(path: &str, file_id: &str, bytes: u64, hash: &str) -> ReviewDeleteFile {
        ReviewDeleteFile {
            path: PathBuf::from(path),
            relative: path.rsplit('\\').next().unwrap_or(path).to_string(),
            stamp: FileStamp {
                volume_id: "0011aabb".to_string(),
                file_id: file_id.to_string(),
                bytes,
                modified_unix_seconds: Some(1_700_000_000),
            },
            blake3: hash.to_string(),
            recycle_item: None,
        }
    }

    fn preview(mode: ReviewDeleteMode) -> ReviewDeletePreview {
        let mut preview = ReviewDeletePreview {
            preview_id: "preview-1".to_string(),
            mode,
            target_node_id: 42,
            target_fingerprint: "fp-1".to_string(),
            target_root: PathBuf::from(r"C:\Projects\Payments API"),
            backup_id: (mode == ReviewDeleteMode::BackupThenDelete).then_some(7),
            ready: vec![
                file(
                    r"C:\Projects\Payments API\src\a.rs",
                    "0x01",
                    10,
                    &"a".repeat(64),
                ),
                file(
                    r"C:\Projects\Payments API\src\b.rs",
                    "0x02",
                    20,
                    &"b".repeat(64),
                ),
            ],
            kept: vec![ReviewDeleteKept {
                path: PathBuf::from(r"C:\Projects\Payments API\.env"),
                relative: ".env".to_string(),
                reason: KeptReason::Private,
            }],
            recycle_items: Vec::new(),
            recycle_drives: Vec::new(),
            folder_would_empty: false,
            digest: String::new(),
            link_targets: String::new(),
        };
        preview.digest = preview.compute_digest();
        preview
    }

    fn authority_for(
        store: &ConfirmTokenStore,
        preview: &ReviewDeletePreview,
    ) -> ReviewDeleteAuthority {
        let binding = preview.binding().unwrap();
        let action = preview.mode.confirm_action();
        let token = store.issue_review_delete(action, binding.clone()).unwrap();
        store
            .consume_review_delete(&token, action, &binding)
            .unwrap()
    }

    #[test]
    fn names_match_the_ipc_and_journal_contract() {
        for mode in ReviewDeleteMode::ALL {
            assert_eq!(ReviewDeleteMode::parse(mode.as_str()), Some(mode));
            assert_eq!(
                serde_json::to_value(mode).unwrap(),
                serde_json::json!(mode.as_str())
            );
            assert_eq!(
                ReviewDeleteMode::from_operation_kind(mode.operation_kind()),
                Some(mode)
            );
            assert!(mode.confirm_action().is_review_delete());
        }
        assert_eq!(ReviewDeleteMode::parse("permanent_delete"), None);
        assert_eq!(ReviewDeleteMode::from_operation_kind("quarantine"), None);
        assert_eq!(
            REVIEW_DELETE_OPERATION_KINDS,
            ["delete_after_backup", "delete_no_backup", "recycle"]
        );
        assert_eq!(
            ReviewDeleteMode::BackupThenDelete
                .space_effect_stage()
                .as_str(),
            "source_deleted_after_backup"
        );
        assert_eq!(
            ReviewDeleteMode::NoBackup.space_effect_stage().as_str(),
            "source_deleted_no_backup"
        );
        assert_eq!(
            ReviewDeleteMode::RecycleBin.space_effect_stage().as_str(),
            "sent_to_recycle_bin"
        );
        let names: Vec<&str> = KeptReason::ALL
            .iter()
            .map(|reason| reason.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "private",
                "protected",
                "shared",
                "inUse",
                "extraData",
                "multiName",
                "tooBigForRecycleBin",
                "pathTooLong",
                "notInBackup",
                "changedSinceCheck",
                "unprovableDrive",
                "link",
                "cloudOnly",
                "insideLink",
                "nameReadDifferently",
                "wouldEmptyRecycleBin",
                "linkTarget",
                "unreadLink",
                "besideUnreadLink",
                "codeHangarCopy"
            ]
        );
        let links: Vec<KeptReason> = KeptReason::ALL
            .into_iter()
            .filter(|reason| reason.is_link())
            .collect();
        assert_eq!(
            links,
            [
                KeptReason::Link,
                KeptReason::CloudOnly,
                KeptReason::InsideLink,
                KeptReason::LinkTarget,
                KeptReason::UnreadLink,
                KeptReason::BesideUnreadLink
            ]
        );
        for reason in KeptReason::ALL {
            assert_eq!(KeptReason::parse(reason.as_str()), Some(reason));
            assert_eq!(
                serde_json::to_value(reason).unwrap(),
                serde_json::json!(reason.as_str())
            );
        }
        for status in ReviewDeleteItemStatus::ALL {
            assert_eq!(ReviewDeleteItemStatus::parse(status.as_str()), Some(status));
        }
        assert!(!ReviewDeleteItemStatus::Planned.is_terminal());
        assert!(!ReviewDeleteItemStatus::Deleting.is_terminal());
        assert!(!ReviewDeleteItemStatus::Unknown.is_terminal());
        // The action is outside every other reconciler's action list.
        for other in [
            "move_bound",
            "copy_delete_bound",
            "bound_move",
            "move",
            "copy_delete",
            "delete_bound",
            "remove_dir",
        ] {
            assert_ne!(ITEM_ACTION_DELETE_FILE, other);
        }
    }

    #[test]
    fn digest_is_v2_and_order_independent() {
        let original = preview(ReviewDeleteMode::NoBackup);
        assert!(original.digest.starts_with("v2:"));
        assert_eq!(original.digest.len(), 67);
        assert!(original.digest[3..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        ReviewDeleteBinding::new("p", original.digest.clone(), original.mode, 2)
            .expect("the digest is accepted by the grant binding");

        let mut reversed = original.clone();
        reversed.ready.reverse();
        assert_eq!(reversed.compute_digest(), original.digest);
        // The kept list isn't part of what gets deleted, so it isn't hashed.
        let mut other_kept = original.clone();
        other_kept.kept.clear();
        assert_eq!(other_kept.compute_digest(), original.digest);
    }

    #[test]
    fn digest_changes_with_every_bound_field() {
        let original = preview(ReviewDeleteMode::BackupThenDelete);
        let mut variants: Vec<ReviewDeletePreview> = Vec::new();
        let mut push = |change: &dyn Fn(&mut ReviewDeletePreview)| {
            let mut changed = original.clone();
            change(&mut changed);
            variants.push(changed);
        };
        push(&|p| p.mode = ReviewDeleteMode::NoBackup);
        push(&|p| p.target_node_id = 43);
        push(&|p| p.target_fingerprint = "fp-2".to_string());
        push(&|p| p.target_root = PathBuf::from(r"C:\Projects"));
        push(&|p| p.backup_id = Some(8));
        push(&|p| p.backup_id = None);
        push(&|p| p.ready[0].path = PathBuf::from(r"C:\Projects\Payments API\src\c.rs"));
        push(&|p| p.ready[0].stamp.volume_id = "0011aabc".to_string());
        push(&|p| p.ready[0].stamp.file_id = "0x03".to_string());
        push(&|p| p.ready[0].stamp.bytes = 11);
        push(&|p| p.ready[0].stamp.modified_unix_seconds = Some(1_700_000_001));
        push(&|p| p.ready[0].stamp.modified_unix_seconds = None);
        push(&|p| p.ready[0].blake3 = "c".repeat(64));
        push(&|p| p.ready[0].recycle_item = Some(0));
        push(&|p| {
            p.ready.pop();
        });
        push(&|p| {
            p.recycle_items.push(RecycleItemPlan {
                seq: 0,
                root: PathBuf::from(r"C:\Projects\Payments API\src"),
                kind: RecycleItemKind::Folder,
                file_count: 2,
                bytes: 30,
            })
        });
        for (index, variant) in variants.iter().enumerate() {
            assert_ne!(
                variant.compute_digest(),
                original.digest,
                "variant {index} must change the digest"
            );
        }
        // Field boundaries are unambiguous: moving bytes between adjacent
        // fields changes the digest.
        let mut shifted = original.clone();
        shifted.ready[0].stamp.volume_id = "0011aab".to_string();
        shifted.ready[0].stamp.file_id = "b0x01".to_string();
        assert_ne!(shifted.compute_digest(), original.digest);
    }

    #[test]
    fn authority_must_match_mode_digest_count_and_contents() {
        let store = ConfirmTokenStore::default();
        let confirmed = preview(ReviewDeleteMode::NoBackup);

        let authority = authority_for(&store, &confirmed);
        assert!(check_authority(
            &authority,
            &ReviewDeleteRequest {
                preview: &confirmed,
                acknowledged: true,
                link_hold_pass: None,
            }
        )
        .is_ok());
        assert!(matches!(
            check_authority(
                &authority,
                &ReviewDeleteRequest {
                    preview: &confirmed,
                    acknowledged: false,
                    link_hold_pass: None,
                }
            ),
            Err(ReviewDeleteError::NotAcknowledged)
        ));

        // A preview edited after the grant (same stored digest) is refused.
        let mut tampered = confirmed.clone();
        tampered.ready[1].blake3 = "f".repeat(64);
        assert!(matches!(
            check_authority(
                &authority,
                &ReviewDeleteRequest {
                    preview: &tampered,
                    acknowledged: true,
                    link_hold_pass: None,
                }
            ),
            Err(ReviewDeleteError::AuthorityMismatch)
        ));
        // The same contents under another preview id (a re-check) are refused:
        // the id isn't in the digest, so only the grant binding catches it.
        let mut rechecked = confirmed.clone();
        rechecked.preview_id = "preview-2".to_string();
        assert_eq!(rechecked.compute_digest(), confirmed.digest);
        assert!(matches!(
            check_authority(
                &authority,
                &ReviewDeleteRequest {
                    preview: &rechecked,
                    acknowledged: true,
                    link_hold_pass: None,
                }
            ),
            Err(ReviewDeleteError::AuthorityMismatch)
        ));
        // A different preview, even correctly hashed, is refused.
        let mut other = confirmed.clone();
        other.ready.pop();
        other.digest = other.compute_digest();
        assert!(matches!(
            check_authority(
                &authority,
                &ReviewDeleteRequest {
                    preview: &other,
                    acknowledged: true,
                    link_hold_pass: None,
                }
            ),
            Err(ReviewDeleteError::AuthorityMismatch)
        ));
        // Another mode's preview is refused by this mode's authority.
        let recycle = preview(ReviewDeleteMode::RecycleBin);
        assert!(matches!(
            check_authority(
                &authority,
                &ReviewDeleteRequest {
                    preview: &recycle,
                    acknowledged: true,
                    link_hold_pass: None,
                }
            ),
            Err(ReviewDeleteError::AuthorityMismatch)
        ));

        // "Back up, then delete" needs its backup.
        let mut no_backup = preview(ReviewDeleteMode::BackupThenDelete);
        no_backup.backup_id = None;
        no_backup.digest = no_backup.compute_digest();
        let authority = authority_for(&store, &no_backup);
        assert!(matches!(
            check_authority(
                &authority,
                &ReviewDeleteRequest {
                    preview: &no_backup,
                    acknowledged: false,
                    link_hold_pass: None,
                }
            ),
            Err(ReviewDeleteError::BackupRequired)
        ));
    }

    #[test]
    fn recycle_preview_never_runs_in_place_and_refusals_write_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        let store = ConfirmTokenStore::default();
        // The Recycle Bin mode never runs through the in-place executor.
        let recycle = preview(ReviewDeleteMode::RecycleBin);
        let authority = authority_for(&store, &recycle);
        assert!(matches!(
            execute(
                &conn,
                authority,
                ReviewDeleteRequest {
                    preview: &recycle,
                    acknowledged: true,
                    link_hold_pass: None,
                },
                &crate::progress::SilentWatcher,
            ),
            Err(ReviewDeleteError::AuthorityMismatch)
        ));
        // A confirmed list with a file outside its target is refused whole.
        let mut outside = preview(ReviewDeleteMode::NoBackup);
        outside.ready[0].path = PathBuf::from(r"C:\Elsewhere\a.rs");
        outside.digest = outside.compute_digest();
        let authority = authority_for(&store, &outside);
        assert!(matches!(
            execute(
                &conn,
                authority,
                ReviewDeleteRequest {
                    preview: &outside,
                    acknowledged: true,
                    link_hold_pass: None,
                },
                &crate::progress::SilentWatcher,
            ),
            Err(ReviewDeleteError::OutsideTarget)
        ));
        let operations: i64 = conn
            .query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))
            .unwrap();
        assert_eq!(operations, 0, "nothing is journaled by a refused delete");
    }

    #[test]
    fn preview_refuses_before_reading_any_file() {
        let root = Path::new(r"C:\p");
        let request = |mode, backup_id, candidates| ReviewDeletePreviewRequest {
            mode,
            target_node_id: 1,
            target_fingerprint: "fp",
            target_root: root,
            backup_id,
            candidates,
            kept: Vec::new(),
            recycle_facts: None,
            held_copies: None,
        };
        // Back up, then delete needs the backup made for this check.
        assert!(matches!(
            preview_from_items(request(
                ReviewDeleteMode::BackupThenDelete,
                None,
                Vec::new()
            )),
            Err(ReviewDeleteError::BackupRequired)
        ));
        // A candidate outside the reviewed folder refuses the whole list.
        assert!(matches!(
            preview_from_items(request(
                ReviewDeleteMode::NoBackup,
                None,
                vec![file(r"C:\q\a.rs", "0x01", 1, &"a".repeat(64))]
            )),
            Err(ReviewDeleteError::OutsideTarget)
        ));
        // A sibling that only shares a name prefix is outside too.
        assert!(matches!(
            preview_from_items(request(
                ReviewDeleteMode::NoBackup,
                None,
                vec![file(r"C:\p2\a.rs", "0x01", 1, &"a".repeat(64))]
            )),
            Err(ReviewDeleteError::OutsideTarget)
        ));
        // The Recycle Bin is never offered without drive facts.
        assert!(matches!(
            preview_from_items(request(ReviewDeleteMode::RecycleBin, None, Vec::new())),
            Err(ReviewDeleteError::RecycleNotOffered)
        ));
        // An empty list builds a preview that can't be confirmed.
        let empty =
            preview_from_items(request(ReviewDeleteMode::NoBackup, Some(9), Vec::new())).unwrap();
        assert_eq!(empty.backup_id, None, "only mode 1 carries a backup");
        assert!(!empty.folder_would_empty);
        assert!(empty.binding().is_err());
    }

    #[test]
    fn no_elevated_helper_reference() {
        let source = include_str!("review_delete.rs");
        let production = source
            .split(concat!("#[cfg(test)]\n", "mod tests {"))
            .next()
            .unwrap();
        for forbidden in [
            concat!("elevated", "_transport"),
            concat!("elevated", "_helper"),
            concat!("object", "_archive"),
            concat!("invoke", "_elevated"),
            concat!("quarantine", "_entry"),
            concat!("crate::", "quarantine"),
            concat!("final", "_remove"),
        ] {
            assert!(
                !production.contains(forbidden),
                "review_delete.rs must not depend on {forbidden}"
            );
        }
    }

    #[cfg(windows)]
    mod on_disk {
        use super::*;
        use crate::bound_fs::{set_test_hook, RacePoint};
        use std::fs;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        struct Fixture {
            dir: tempfile::TempDir,
            conn: Connection,
            root: PathBuf,
        }

        impl Fixture {
            fn new(files: &[(&str, &[u8])]) -> Self {
                let dir = tempfile::tempdir().unwrap();
                let conn = Connection::open(dir.path().join("journal.db")).unwrap();
                crate::ensure_journal_schema(&conn).unwrap();
                let root = dir.path().join("project");
                fs::create_dir_all(&root).unwrap();
                let fixture = Self { dir, conn, root };
                for (relative, bytes) in files {
                    fixture.write(relative, bytes);
                }
                fixture
            }

            fn path(&self, relative: &str) -> PathBuf {
                self.root.join(relative.replace('/', "\\"))
            }

            fn write(&self, relative: &str, bytes: &[u8]) {
                let path = self.path(relative);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, bytes).unwrap();
            }

            fn db_path(&self) -> PathBuf {
                self.dir.path().join("journal.db")
            }

            fn candidate(&self, relative: &str) -> ReviewDeleteFile {
                let path = self.path(relative);
                let facts = crate::bound_fs::inspect_review_delete_file(&path).unwrap();
                ReviewDeleteFile {
                    path,
                    relative: relative.to_string(),
                    stamp: facts.stamp,
                    blake3: facts.blake3,
                    recycle_item: None,
                }
            }

            fn check(
                &self,
                mode: ReviewDeleteMode,
                relatives: &[&str],
                backup_id: Option<i64>,
            ) -> ReviewDeletePreview {
                preview_from_items(ReviewDeletePreviewRequest {
                    mode,
                    target_node_id: 1,
                    target_fingerprint: "fp",
                    target_root: &self.root,
                    backup_id,
                    candidates: relatives
                        .iter()
                        .map(|relative| self.candidate(relative))
                        .collect(),
                    kept: Vec::new(),
                    recycle_facts: None,
                    held_copies: None,
                })
                .unwrap()
            }

            fn run(
                &self,
                preview: &ReviewDeletePreview,
                watcher: &dyn MutationWatcher,
            ) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
                let store = ConfirmTokenStore::default();
                let authority = authority_for(&store, preview);
                execute(
                    &self.conn,
                    authority,
                    ReviewDeleteRequest {
                        preview,
                        acknowledged: true,
                        link_hold_pass: None,
                    },
                    watcher,
                )
            }

            fn delete(&self, preview: &ReviewDeletePreview) -> ReviewDeleteSummary {
                self.run(preview, &crate::progress::SilentWatcher).unwrap()
            }

            /// Verified backup of `relatives` into `<dir>/backup`.
            fn backup(&self, relatives: &[&str]) -> i64 {
                crate::create_backup(
                    &self.conn,
                    crate::BackupRequest {
                        level: crate::BackupLevel::Standard,
                        source_root: &self.root,
                        destination_root: &self.dir.path().join("backup"),
                        items: relatives
                            .iter()
                            .map(|relative| {
                                let source = self.path(relative);
                                let (expected_source_stamp, expected_source_hash) =
                                    crate::inspect_local_mutation_file(&source).unwrap();
                                crate::BackupItem {
                                    source,
                                    relative: (*relative).to_string(),
                                    expected_source_stamp,
                                    expected_source_hash,
                                }
                            })
                            .collect(),
                        plan_json: "{}".to_string(),
                        allow_same_volume: true,
                        allow_download_mark: false,
                    },
                )
                .unwrap()
                .backup_id
            }

            /// `(file name, status, reason_code)` of every file row.
            fn rows(&self, operation_id: i64) -> Vec<(String, String, Option<String>)> {
                let mut statement = self
                    .conn
                    .prepare(
                        "SELECT from_path, status, reason_code FROM operation_item
                         WHERE operation_id = ?1 AND action = ?2 ORDER BY from_path",
                    )
                    .unwrap();
                statement
                    .query_map(params![operation_id, ITEM_ACTION_DELETE_FILE], |row| {
                        let path: String = row.get(0)?;
                        Ok((
                            Path::new(&path)
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .to_string(),
                            row.get(1)?,
                            row.get(2)?,
                        ))
                    })
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap()
            }

            fn status_of(&self, operation_id: i64, name: &str) -> (String, Option<String>) {
                let row = self
                    .rows(operation_id)
                    .into_iter()
                    .find(|(file, _, _)| file == name)
                    .unwrap_or_else(|| panic!("no row for {name}"));
                (row.1, row.2)
            }

            fn operation_status(&self, operation_id: i64) -> String {
                self.conn
                    .query_row(
                        "SELECT status FROM operation WHERE id = ?1",
                        [operation_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            }

            fn only_operation(&self) -> i64 {
                self.conn
                    .query_row("SELECT MAX(id) FROM operation", [], |row| row.get(0))
                    .unwrap()
            }
        }

        fn kept_reasons(summary: &ReviewDeleteSummary) -> Vec<(String, KeptReason)> {
            summary
                .kept
                .iter()
                .map(|kept| (kept.relative.clone(), kept.reason))
                .collect()
        }

        /// Stops the run after `limit` files were handed to the executor.
        struct StopAfter {
            limit: usize,
            seen: AtomicUsize,
        }

        impl MutationWatcher for StopAfter {
            fn step(&self, step: &crate::MutationStep) {
                assert_eq!(step.phase, crate::MutationPhase::Delete);
                if !step.current.is_empty() {
                    self.seen.fetch_add(1, Ordering::SeqCst);
                }
            }

            fn cancelled(&self) -> bool {
                self.seen.load(Ordering::SeqCst) >= self.limit
            }
        }

        struct HookReset;
        impl Drop for HookReset {
            fn drop(&mut self) {
                set_test_hook(None);
                FAIL_AFTER_JOURNAL.with(|flag| flag.set(false));
            }
        }

        /// Journal a delete, then stop as if the app crashed right after the
        /// journal commit: every file stays `planned`, nothing is touched.
        fn crash_after_journal(fixture: &Fixture, preview: &ReviewDeletePreview) -> i64 {
            let _reset = HookReset;
            FAIL_AFTER_JOURNAL.with(|flag| flag.set(true));
            let error = fixture
                .run(preview, &crate::progress::SilentWatcher)
                .unwrap_err();
            assert!(error.to_string().contains("after the journal commit"));
            fixture.only_operation()
        }

        fn set_row_status(fixture: &Fixture, operation_id: i64, name: &str, status: &str) {
            let changed = fixture
                .conn
                .execute(
                    "UPDATE operation_item SET status = ?3
                     WHERE operation_id = ?1 AND action = ?4 AND from_path LIKE '%' || ?2",
                    params![operation_id, name, status, ITEM_ACTION_DELETE_FILE],
                )
                .unwrap();
            assert_eq!(changed, 1);
        }

        fn recover(fixture: &Fixture) -> RecoveryReport {
            crate::recover_interrupted(&fixture.conn).unwrap()
        }

        // ---- Code Hangar's own held copies ----------------------------------

        /// A backup row whose folder is `<project>/_backup`, as a person's
        /// "Back up, then delete" of `<project>/old` into it records.
        fn record_backup_inside(fixture: &Fixture, id: i64) -> PathBuf {
            let folder = fixture.path("_backup");
            fixture
                .conn
                .execute(
                    "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                     VALUES(?1, 'standard', ?2, ?3, 5, 1, '2026-01-01T00:00:00Z')",
                    params![
                        id,
                        folder.to_string_lossy(),
                        folder
                            .join("codehangar-backup-manifest.json")
                            .to_string_lossy()
                    ],
                )
                .unwrap();
            folder
        }

        fn files_left(fixture: &Fixture, relatives: &[&str]) -> usize {
            relatives
                .iter()
                .filter(|relative| fixture.path(relative).exists())
                .count()
        }

        /// DI-1: a list that holds a live backup's copy (say, built by a
        /// caller that didn't screen it) is refused whole by the engine,
        /// nothing journaled; the same list with the backup recorded as
        /// deleted goes through.
        #[test]
        fn the_engine_refuses_a_list_holding_a_live_backup_copy() {
            let fixture = Fixture::new(&[
                ("_backup/old/a.txt", b"only copy"),
                ("_backup/codehangar-backup-manifest.json", b"{}"),
                ("b.txt", b"ordinary"),
            ]);
            record_backup_inside(&fixture, 41);
            let relatives = ["_backup/old/a.txt", "b.txt"];
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &relatives, None);
            assert_eq!(preview.ready.len(), 2);
            let error = fixture
                .run(&preview, &crate::progress::SilentWatcher)
                .unwrap_err();
            assert!(matches!(error, ReviewDeleteError::HeldCopy), "{error}");
            assert_eq!(files_left(&fixture, &relatives), 2, "nothing is deleted");
            let operations: i64 = fixture
                .conn
                .query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))
                .unwrap();
            assert_eq!(operations, 0, "nothing is journaled");

            // Recovery finished deleting that backup: its folder is ordinary.
            fixture
                .conn
                .execute(
                    "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(41, 'deleted', 't')",
                    [],
                )
                .unwrap();
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &relatives, None);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 2, "{summary:?}");
            assert_eq!(files_left(&fixture, &relatives), 0);
        }

        /// DI-1: a held recovery copy (its whole `op-N` folder) is refused the
        /// same way; a list without one is deleted as before.
        #[test]
        fn the_engine_refuses_a_list_holding_a_held_recovery_copy() {
            let fixture = Fixture::new(&[
                ("_rec/op-7/logs/a.log", b"held"),
                ("_rec/op-7/logs/other.log", b"beside the held one"),
                ("c.txt", b"ordinary"),
            ]);
            fixture
                .conn
                .execute(
                    "INSERT INTO operation(id, kind, status, plan_json, created_at)
                     VALUES(7, 'quarantine', 'done', '{}', '2026-01-01T00:00:00Z')",
                    [],
                )
                .unwrap();
            fixture
                .conn
                .execute(
                    "INSERT INTO quarantine_entry(id, operation_id, original_path, quarantine_path, status, manifest_json)
                     VALUES(1, 7, ?1, ?2, 'quarantined', '{}')",
                    params![
                        fixture.path("logs/a.log").to_string_lossy(),
                        fixture.path("_rec/op-7/logs/a.log").to_string_lossy()
                    ],
                )
                .unwrap();
            for relative in ["_rec/op-7/logs/a.log", "_rec/op-7/logs/other.log"] {
                let preview = fixture.check(ReviewDeleteMode::NoBackup, &[relative, "c.txt"], None);
                let error = fixture
                    .run(&preview, &crate::progress::SilentWatcher)
                    .unwrap_err();
                assert!(matches!(error, ReviewDeleteError::HeldCopy), "{error}");
            }
            assert_eq!(
                files_left(
                    &fixture,
                    &["_rec/op-7/logs/a.log", "_rec/op-7/logs/other.log", "c.txt"]
                ),
                3
            );
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["c.txt"], None);
            assert_eq!(fixture.delete(&preview).done_files, 1);
            assert!(!fixture.path("c.txt").exists());
        }

        /// DI-1 fail-closed: when the journal of backups can't be read, the
        /// engine can't prove the list holds none, so it deletes nothing.
        #[test]
        fn the_engine_deletes_nothing_when_it_cannot_read_the_held_roots() {
            let fixture = Fixture::new(&[("d.txt", b"ordinary")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["d.txt"], None);
            // Swap the journal's backup table for one without its folder column.
            fixture
                .conn
                .execute_batch(
                    "PRAGMA foreign_keys = OFF;
                     ALTER TABLE backup RENAME TO backup_old;
                     CREATE TABLE backup(id INTEGER PRIMARY KEY, other TEXT);",
                )
                .unwrap();
            let error = fixture
                .run(&preview, &crate::progress::SilentWatcher)
                .unwrap_err();
            assert!(
                matches!(error, ReviewDeleteError::HeldCopiesUnreadable(_)),
                "{error}"
            );
            assert!(fixture.path("d.txt").exists());
        }

        // ---- Deletion ------------------------------------------------------

        /// CH-P1-14: a path the API layer keeps (here as shared) is never
        /// also a candidate: it stays, reported once, and isn't in the list.
        #[test]
        fn a_kept_path_is_never_also_ready() {
            let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
            let preview = preview_from_items(ReviewDeletePreviewRequest {
                mode: ReviewDeleteMode::NoBackup,
                target_node_id: 1,
                target_fingerprint: "fp",
                target_root: &fixture.root,
                backup_id: None,
                candidates: vec![fixture.candidate("a.txt"), fixture.candidate("b.txt")],
                kept: vec![ReviewDeleteKept {
                    path: fixture.path("b.txt"),
                    relative: "b.txt".to_string(),
                    reason: KeptReason::Shared,
                }],
                recycle_facts: None,
                held_copies: None,
            })
            .unwrap();
            let ready: Vec<&str> = preview
                .ready
                .iter()
                .map(|file| file.relative.as_str())
                .collect();
            assert_eq!(ready, ["a.txt"]);
            assert_eq!(preview.kept.len(), 1);
            assert_eq!(preview.kept[0].reason, KeptReason::Shared);
        }

        #[test]
        fn deletes_exact_fileid_only() {
            let fixture = Fixture::new(&[("src/a.rs", b"alpha"), ("src/b.rs", b"beta")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["src/a.rs"], None);
            assert_eq!(preview.count().unwrap(), 1);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert_eq!(summary.done_bytes, 5);
            assert!(!fixture.path("src/a.rs").exists());
            assert_eq!(fs::read(fixture.path("src/b.rs")).unwrap(), b"beta");
            assert_eq!(
                fixture.rows(summary.operation_id),
                vec![("a.rs".to_string(), "deleted".to_string(), None)]
            );
            assert_eq!(fixture.operation_status(summary.operation_id), "done");
            // src still holds b.rs, so neither it nor the root was removed.
            assert!(fixture.path("src").is_dir());
            assert!(!summary.folder_empty);
            let record: ReviewDeletePlanRecord = serde_json::from_str(
                &fixture
                    .conn
                    .query_row(
                        "SELECT plan_json FROM operation WHERE id = ?1",
                        [summary.operation_id],
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(record, preview.plan_record(true).unwrap());
        }

        #[test]
        fn read_only_file_deleted() {
            let fixture = Fixture::new(&[("locked.txt", b"read only")]);
            let path = fixture.path("locked.txt");
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_readonly(true);
            fs::set_permissions(&path, permissions).unwrap();
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["locked.txt"], None);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert!(!path.exists());
        }

        #[test]
        fn zone_identifier_file_deleted_mode1() {
            let fixture = Fixture::new(&[("setup.exe", b"downloaded bytes")]);
            let backup_id = fixture.backup(&["setup.exe"]);
            // Windows adds the download mark after the fact; the backup can't
            // hold it, and Back up, then delete may delete it with the file.
            let path = fixture.path("setup.exe");
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            fs::write(
                format!("{}:Zone.Identifier", path.display()),
                b"[ZoneTransfer]\r\nZoneId=3\r\n",
            )
            .unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["setup.exe"],
                Some(backup_id),
            );
            assert_eq!(preview.count().unwrap(), 1, "{:?}", preview.kept);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1, "{:?}", summary.kept);
            assert!(!path.exists());
            assert_eq!(summary.backup_id, Some(backup_id));
            // The delete leaves the backup in place.
            let backup = crate::load_verified_backup(&fixture.conn, backup_id).unwrap();
            backup.verify_payload(&path.to_string_lossy()).unwrap();
        }

        #[test]
        fn other_named_stream_kept_mode1_deleted_mode3() {
            let fixture = Fixture::new(&[("notes.txt", b"with extra data")]);
            let path = fixture.path("notes.txt");
            let backup_id = fixture.backup(&["notes.txt"]);
            fs::write(format!("{}:thumbnail", path.display()), b"extra").unwrap();

            let mode1 = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["notes.txt"],
                Some(backup_id),
            );
            assert_eq!(mode1.count().unwrap(), 0);
            assert_eq!(
                mode1
                    .kept
                    .iter()
                    .map(|kept| kept.reason)
                    .collect::<Vec<_>>(),
                [KeptReason::ExtraData]
            );

            let mode3 = fixture.check(ReviewDeleteMode::NoBackup, &["notes.txt"], None);
            assert_eq!(mode3.count().unwrap(), 1);
            let summary = fixture.delete(&mode3);
            assert_eq!(summary.done_files, 1);
            assert!(!path.exists());
        }

        #[test]
        fn mode1_stream_added_after_check_kept() {
            let fixture = Fixture::new(&[("report.txt", b"reviewed")]);
            let path = fixture.path("report.txt");
            let backup_id = fixture.backup(&["report.txt"]);
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["report.txt"],
                Some(backup_id),
            );
            assert_eq!(preview.count().unwrap(), 1);
            // A named stream appears after every pre-arm check passed: the
            // same handle sees it after arming, cancels, and keeps the file.
            let _reset = HookReset;
            let stream = format!("{}:raced", path.display());
            set_test_hook(Some(Arc::new(move |point, _| {
                if point == RacePoint::BeforeConfirmedDisposition {
                    fs::write(&stream, b"raced").unwrap();
                }
            })));
            let summary = fixture.delete(&preview);
            set_test_hook(None);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("report.txt".to_string(), KeptReason::ExtraData)]
            );
            assert_eq!(fs::read(&path).unwrap(), b"reviewed");
            assert_eq!(
                fixture.status_of(summary.operation_id, "report.txt"),
                ("kept".to_string(), Some("extraData".to_string()))
            );
            assert_eq!(fixture.operation_status(summary.operation_id), "failed");
        }

        #[test]
        fn hardlinked_file_kept() {
            let fixture = Fixture::new(&[("shared.bin", b"two names"), ("linked.bin", b"x")]);
            fs::remove_file(fixture.path("linked.bin")).unwrap();
            fs::hard_link(fixture.path("shared.bin"), fixture.path("linked.bin")).unwrap();
            // Seen at the check.
            let at_check = fixture.check(ReviewDeleteMode::NoBackup, &["shared.bin"], None);
            assert_eq!(at_check.count().unwrap(), 0);
            assert_eq!(at_check.kept[0].reason, KeptReason::MultiName);

            // Made after the check: the executor keeps it without an intent.
            fs::remove_file(fixture.path("linked.bin")).unwrap();
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["shared.bin"], None);
            assert_eq!(preview.count().unwrap(), 1);
            fs::hard_link(fixture.path("shared.bin"), fixture.path("linked.bin")).unwrap();
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("shared.bin".to_string(), KeptReason::MultiName)]
            );
            assert_eq!(fs::read(fixture.path("shared.bin")).unwrap(), b"two names");
            assert_eq!(fs::read(fixture.path("linked.bin")).unwrap(), b"two names");
        }

        // ---- Refusals and kept items ---------------------------------------

        #[test]
        fn in_use_file_kept_not_interrupted() {
            let fixture = Fixture::new(&[("open.log", b"busy"), ("free.log", b"free")]);
            let preview =
                fixture.check(ReviewDeleteMode::NoBackup, &["open.log", "free.log"], None);
            assert_eq!(preview.count().unwrap(), 2);
            let holder = fs::File::open(fixture.path("open.log")).unwrap();
            let summary = fixture.delete(&preview);
            drop(holder);
            assert_eq!(summary.done_files, 1);
            assert!(!summary.outcome_unknown);
            assert_eq!(
                kept_reasons(&summary),
                [("open.log".to_string(), KeptReason::InUse)]
            );
            assert_eq!(fs::read(fixture.path("open.log")).unwrap(), b"busy");
            assert!(!fixture.path("free.log").exists());
            // Every row is terminal: file actions aren't paused by it.
            assert_eq!(fixture.operation_status(summary.operation_id), "failed");
            let report = recover(&fixture);
            assert_eq!(report.delete_operations_unresolved, 0);
        }

        #[test]
        fn content_changed_after_check_kept() {
            let fixture = Fixture::new(&[("data.json", b"{\"v\":1}")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["data.json"], None);
            fixture.write("data.json", b"{\"v\":2}");
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("data.json".to_string(), KeptReason::ChangedSinceCheck)]
            );
            assert_eq!(fs::read(fixture.path("data.json")).unwrap(), b"{\"v\":2}");
        }

        #[test]
        fn same_size_same_time_changed_bytes_kept() {
            let fixture = Fixture::new(&[("same.bin", b"AAAA")]);
            let path = fixture.path("same.bin");
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["same.bin"], None);
            let modified = fs::metadata(&path).unwrap().modified().unwrap();
            {
                use std::io::Write;
                let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
                file.write_all(b"BBBB").unwrap();
                file.set_modified(modified).unwrap();
            }
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("same.bin".to_string(), KeptReason::ChangedSinceCheck)]
            );
            // The bytes check ran after the intent was committed, and proved
            // the file was kept.
            assert_eq!(
                fixture.status_of(summary.operation_id, "same.bin"),
                ("kept".to_string(), Some("changedSinceCheck".to_string()))
            );
            assert_eq!(fs::read(&path).unwrap(), b"BBBB");
        }

        #[test]
        fn swapped_file_new_fileid_kept_untouched() {
            let fixture = Fixture::new(&[("swap.txt", b"same bytes")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["swap.txt"], None);
            fs::remove_file(fixture.path("swap.txt")).unwrap();
            fixture.write("swap.txt", b"same bytes");
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("swap.txt".to_string(), KeptReason::ChangedSinceCheck)]
            );
            assert_eq!(fs::read(fixture.path("swap.txt")).unwrap(), b"same bytes");
        }

        #[test]
        fn ancestor_replaced_by_junction_refuses() {
            let fixture = Fixture::new(&[("sub/inner.txt", b"inner")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["sub/inner.txt"], None);
            let real = fixture.path("sub-real");
            fs::rename(fixture.path("sub"), &real).unwrap();
            let status = std::process::Command::new("cmd.exe")
                .arg("/d")
                .arg("/c")
                .arg("mklink")
                .arg("/J")
                .arg(fixture.path("sub"))
                .arg(&real)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("sub/inner.txt".to_string(), KeptReason::ChangedSinceCheck)]
            );
            assert_eq!(fs::read(real.join("inner.txt")).unwrap(), b"inner");
            // No folder is removed through the link, and the link stays.
            assert!(fs::symlink_metadata(fixture.path("sub")).is_ok());
            fs::remove_dir(fixture.path("sub")).unwrap();
        }

        #[test]
        fn mode1_not_covered_kept() {
            let fixture = Fixture::new(&[("a.txt", b"in backup"), ("b.txt", b"not in backup")]);
            let backup_id = fixture.backup(&["a.txt"]);
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["a.txt", "b.txt"],
                Some(backup_id),
            );
            assert_eq!(preview.count().unwrap(), 2);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert!(!fixture.path("a.txt").exists());
            assert_eq!(fs::read(fixture.path("b.txt")).unwrap(), b"not in backup");
            assert_eq!(
                kept_reasons(&summary),
                [("b.txt".to_string(), KeptReason::NotInBackup)]
            );
            // Kept at journal time: it never had a delete intent.
            assert_eq!(
                fixture.status_of(summary.operation_id, "b.txt"),
                ("kept".to_string(), Some("notInBackup".to_string()))
            );
        }

        #[cfg(windows)]
        #[test]
        fn mode1_ordinary_case_alias_keeps_the_selected_payload_bound() {
            let fixture = Fixture::new(&[("CaseFile.txt", b"covered through one native file")]);
            let backup_id = fixture.backup(&["CaseFile.txt"]);
            let alias = fixture.path("casefile.txt");
            assert!(alias.exists(), "the test requires case-insensitive aliases");
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["casefile.txt"],
                Some(backup_id),
            );
            assert_eq!(preview.count().unwrap(), 1, "{:?}", preview.kept);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1, "{:?}", summary.kept);
            assert!(!alias.exists());
        }

        #[test]
        fn mode1_backup_payload_replaced_refuses_item() {
            let fixture = Fixture::new(&[("a.txt", b"original"), ("b.txt", b"second")]);
            let backup_id = fixture.backup(&["a.txt", "b.txt"]);
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["a.txt", "b.txt"],
                Some(backup_id),
            );
            let backup = crate::load_verified_backup(&fixture.conn, backup_id).unwrap();
            let copy = backup
                .copy_for(&fixture.path("a.txt").to_string_lossy())
                .unwrap()
                .backup_path
                .clone();
            fs::write(&copy, b"tampered").unwrap();
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert_eq!(fs::read(fixture.path("a.txt")).unwrap(), b"original");
            assert!(!fixture.path("b.txt").exists());
            assert_eq!(
                kept_reasons(&summary),
                [("a.txt".to_string(), KeptReason::NotInBackup)]
            );
        }

        #[test]
        fn mode1_unreadable_backup_refuses_everything() {
            let fixture = Fixture::new(&[("a.txt", b"original")]);
            let backup_id = fixture.backup(&["a.txt"]);
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["a.txt"],
                Some(backup_id),
            );
            fixture
                .conn
                .execute("UPDATE backup SET verified = 0 WHERE id = ?1", [backup_id])
                .unwrap();
            let error = fixture
                .run(&preview, &crate::progress::SilentWatcher)
                .unwrap_err();
            assert!(matches!(error, ReviewDeleteError::BackupUnusable(_)));
            assert_eq!(fs::read(fixture.path("a.txt")).unwrap(), b"original");
            let operations: i64 = fixture
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM operation WHERE kind = 'delete_after_backup'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(operations, 0);
        }

        // ---- Journal and grants --------------------------------------------

        #[test]
        fn journal_rows_exist_before_first_delete() {
            let fixture = Fixture::new(&[("x/one.txt", b"1"), ("x/two.txt", b"22")]);
            let preview = fixture.check(
                ReviewDeleteMode::NoBackup,
                &["x/one.txt", "x/two.txt"],
                None,
            );
            type Observed = Vec<Vec<(String, String)>>;
            let seen: Arc<Mutex<Observed>> = Arc::default();
            let (db, log) = (fixture.db_path(), Arc::clone(&seen));
            let _reset = HookReset;
            set_test_hook(Some(Arc::new(move |point, _| {
                if point != RacePoint::BeforeConfirmedDisposition {
                    return;
                }
                // Another connection sees the committed journal.
                let reader = Connection::open(&db).unwrap();
                let mut statement = reader
                    .prepare(
                        "SELECT o.status, i.status FROM operation_item i
                         JOIN operation o ON o.id = i.operation_id
                         WHERE i.action = 'review_delete_file' ORDER BY i.from_path",
                    )
                    .unwrap();
                let rows = statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                log.lock().unwrap().push(rows);
            })));
            let summary = fixture.delete(&preview);
            set_test_hook(None);
            assert_eq!(summary.done_files, 2);
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            // Before the first disposition: both rows exist, the one being
            // deleted is `deleting` and the other still `planned`.
            let executing = "executing".to_string();
            assert_eq!(seen[0].len(), 2);
            assert!(seen[0].iter().all(|(op, _)| *op == executing));
            let mut first: Vec<&str> = seen[0].iter().map(|(_, item)| item.as_str()).collect();
            first.sort_unstable();
            assert_eq!(first, ["deleting", "planned"]);
            let mut second: Vec<&str> = seen[1].iter().map(|(_, item)| item.as_str()).collect();
            second.sort_unstable();
            assert_eq!(second, ["deleted", "deleting"]);
        }

        #[test]
        fn preview_expired_or_consumed_refused() {
            let fixture = Fixture::new(&[("a.txt", b"a")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let store = ConfirmTokenStore::default();
            let binding = preview.binding().unwrap();
            let action = preview.mode.confirm_action();
            let token = store.issue_review_delete(action, binding.clone()).unwrap();
            let authority = store
                .consume_review_delete(&token, action, &binding)
                .unwrap();
            // A consumed grant is gone. (Expiry is pinned in confirm.rs:
            // review_delete_grant_single_use_and_expires.)
            assert!(store
                .consume_review_delete(&token, action, &binding)
                .is_none());
            // A re-check of the same files is a new preview; the old grant's
            // authority can't run it.
            let recheck = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            assert_ne!(recheck.preview_id, preview.preview_id);
            assert_eq!(recheck.digest, preview.digest);
            assert!(matches!(
                execute(
                    &fixture.conn,
                    authority,
                    ReviewDeleteRequest {
                        preview: &recheck,
                        acknowledged: true,
                        link_hold_pass: None,
                    },
                    &crate::progress::SilentWatcher
                ),
                Err(ReviewDeleteError::AuthorityMismatch)
            ));
            assert!(fixture.path("a.txt").exists());
        }

        #[test]
        fn grant_other_mode_refused() {
            let fixture = Fixture::new(&[("a.txt", b"a")]);
            let backup_id = fixture.backup(&["a.txt"]);
            let no_backup = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let after_backup = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["a.txt"],
                Some(backup_id),
            );
            let store = ConfirmTokenStore::default();
            // A grant issued for one mode can't be consumed as another.
            let token = store
                .issue_review_delete(
                    ReviewDeleteMode::NoBackup.confirm_action(),
                    no_backup.binding().unwrap(),
                )
                .unwrap();
            assert!(store
                .consume_review_delete(
                    &token,
                    ReviewDeleteMode::BackupThenDelete.confirm_action(),
                    &after_backup.binding().unwrap()
                )
                .is_none());
            // And an authority for one mode can't run another mode's preview.
            let authority = authority_for(&store, &no_backup);
            assert!(matches!(
                execute(
                    &fixture.conn,
                    authority,
                    ReviewDeleteRequest {
                        preview: &after_backup,
                        acknowledged: true,
                        link_hold_pass: None,
                    },
                    &crate::progress::SilentWatcher
                ),
                Err(ReviewDeleteError::AuthorityMismatch)
            ));
            // Without the tick, "no backup" is refused before any write.
            let authority = authority_for(&store, &no_backup);
            assert!(matches!(
                execute(
                    &fixture.conn,
                    authority,
                    ReviewDeleteRequest {
                        preview: &no_backup,
                        acknowledged: false,
                        link_hold_pass: None,
                    },
                    &crate::progress::SilentWatcher
                ),
                Err(ReviewDeleteError::NotAcknowledged)
            ));
            assert!(fixture.path("a.txt").exists());
            let operations: i64 = fixture
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM operation WHERE kind LIKE 'delete_%'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(operations, 0);
        }

        // ---- Folders and Stop ------------------------------------------------

        #[test]
        fn empty_dirs_removed_deepest_first_never_above_root() {
            let fixture = Fixture::new(&[("a/b/c/deep.txt", b"deep"), ("a/top.txt", b"top")]);
            fs::write(fixture.dir.path().join("beside.txt"), b"outside").unwrap();
            let preview = fixture.check(
                ReviewDeleteMode::NoBackup,
                &["a/b/c/deep.txt", "a/top.txt"],
                None,
            );
            assert!(preview.folder_would_empty);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 2);
            assert!(!fixture.root.exists(), "the emptied target is removed");
            assert!(summary.folder_empty);
            assert!(fixture.dir.path().is_dir(), "never above the target");
            assert_eq!(
                fs::read(fixture.dir.path().join("beside.txt")).unwrap(),
                b"outside"
            );
            let mut statement = fixture
                .conn
                .prepare(
                    "SELECT from_path, status FROM operation_item
                     WHERE operation_id = ?1 AND action = 'remove_dir' ORDER BY id",
                )
                .unwrap();
            let folders: Vec<(String, String)> = statement
                .query_map([summary.operation_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            let expected: Vec<(String, String)> = ["a/b/c", "a/b", "a", ""]
                .iter()
                .map(|relative| {
                    let path = if relative.is_empty() {
                        fixture.root.clone()
                    } else {
                        fixture.path(relative)
                    };
                    (path.to_string_lossy().to_string(), "deleted".to_string())
                })
                .collect();
            assert_eq!(folders, expected);
        }

        #[test]
        fn dir_with_kept_item_stays() {
            let fixture = Fixture::new(&[
                ("keep/open.txt", b"open"),
                ("keep/other.txt", b"other"),
                ("gone/f.txt", b"f"),
            ]);
            let preview = fixture.check(
                ReviewDeleteMode::NoBackup,
                &["keep/open.txt", "keep/other.txt", "gone/f.txt"],
                None,
            );
            let holder = fs::File::open(fixture.path("keep/open.txt")).unwrap();
            let summary = fixture.delete(&preview);
            drop(holder);
            assert_eq!(summary.done_files, 2);
            assert!(!fixture.path("gone").exists());
            assert!(fixture.path("keep/open.txt").is_file());
            assert!(!fixture.path("keep/other.txt").exists());
            assert!(fixture.root.is_dir());
            assert!(!summary.folder_empty);
            // Folders holding a file that stays aren't even tried.
            let tried: i64 = fixture
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM operation_item
                     WHERE operation_id = ?1 AND action = 'remove_dir'",
                    [summary.operation_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(tried, 1, "only `gone`");
        }

        // ---- Links stay; everything else goes -----------------------------

        fn junction(link: &Path, target: &Path) {
            let status = std::process::Command::new("cmd.exe")
                .arg("/d")
                .arg("/c")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J {}", link.display());
        }

        /// The preview the API builds when the reviewed list holds links: the
        /// links arrive as kept entries, every other file as a candidate.
        fn check_keeping_links(
            fixture: &Fixture,
            relatives: &[&str],
            links: &[&str],
        ) -> ReviewDeletePreview {
            preview_from_items(ReviewDeletePreviewRequest {
                mode: ReviewDeleteMode::NoBackup,
                target_node_id: 1,
                target_fingerprint: "fp",
                target_root: &fixture.root,
                backup_id: None,
                candidates: relatives
                    .iter()
                    .map(|relative| fixture.candidate(relative))
                    .collect(),
                kept: links
                    .iter()
                    .map(|relative| ReviewDeleteKept {
                        path: fixture.path(relative),
                        relative: (*relative).to_string(),
                        reason: KeptReason::Link,
                    })
                    .collect(),
                recycle_facts: None,
                held_copies: None,
            })
            .unwrap()
        }

        fn remove_dir_rows(fixture: &Fixture, operation_id: i64) -> Vec<String> {
            let mut statement = fixture
                .conn
                .prepare(
                    "SELECT from_path FROM operation_item
                     WHERE operation_id = ?1 AND action = 'remove_dir' ORDER BY id",
                )
                .unwrap();
            statement
                .query_map([operation_id], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        }

        #[test]
        fn link_inside_a_folder_item_stays_with_its_folder_and_target() {
            let fixture = Fixture::new(&[("pkg/a.txt", b"a"), ("pkg/b.txt", b"b")]);
            let outside = fixture.dir.path().join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("must-survive.txt"), b"outside").unwrap();
            junction(&fixture.path("pkg/link"), &outside);

            let preview = check_keeping_links(&fixture, &["pkg/a.txt", "pkg/b.txt"], &["pkg/link"]);
            assert_eq!(preview.count().unwrap(), 2);
            assert!(!preview.folder_would_empty, "a kept link keeps its folder");
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 2);
            assert!(!fixture.path("pkg/a.txt").exists());
            assert!(!fixture.path("pkg/b.txt").exists());
            // The link, its folder and what it points to all stay.
            assert!(fs::symlink_metadata(fixture.path("pkg/link")).is_ok());
            assert!(fixture.path("pkg").is_dir());
            assert_eq!(
                fs::read(outside.join("must-survive.txt")).unwrap(),
                b"outside"
            );
            assert!(!summary.folder_empty);
            assert_eq!(
                kept_reasons(&summary),
                [("pkg/link".to_string(), KeptReason::Link)]
            );
            assert_eq!(
                fixture.status_of(summary.operation_id, "link"),
                ("kept".to_string(), Some("link".to_string()))
            );
            assert!(
                remove_dir_rows(&fixture, summary.operation_id).is_empty(),
                "no folder holding a link is even tried"
            );
            // A kept link is a planned outcome, not a failure.
            assert_eq!(fixture.operation_status(summary.operation_id), "done");
            fs::remove_dir(fixture.path("pkg/link")).unwrap();
        }

        #[test]
        fn pnpm_layout_deletes_real_files_and_keeps_every_link() {
            let store = "node_modules/.pnpm/left-pad@1.3.0/node_modules/left-pad";
            let index = format!("{store}/index.js");
            let manifest = format!("{store}/package.json");
            let fixture = Fixture::new(&[
                (index.as_str(), b"module.exports = pad;"),
                (manifest.as_str(), b"{\"name\":\"left-pad\"}"),
                ("node_modules/.modules.yaml", b"layoutVersion: 5"),
            ]);
            fs::create_dir_all(fixture.path("node_modules/.pnpm/node_modules")).unwrap();
            junction(&fixture.path("node_modules/left-pad"), &fixture.path(store));
            junction(
                &fixture.path("node_modules/.pnpm/node_modules/left-pad"),
                &fixture.path(store),
            );
            let links = [
                "node_modules/left-pad",
                "node_modules/.pnpm/node_modules/left-pad",
            ];

            let preview = check_keeping_links(
                &fixture,
                &[
                    index.as_str(),
                    manifest.as_str(),
                    "node_modules/.modules.yaml",
                ],
                &links,
            );
            // Review round 2, L1: both links point at the store folder, so its
            // files stay; only the file no link points to goes.
            assert_eq!(preview.count().unwrap(), 1, "{:?}", preview.kept);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert!(!fixture.path("node_modules/.modules.yaml").exists());
            for link in links {
                assert!(
                    fs::symlink_metadata(fixture.path(link)).is_ok(),
                    "{link} stays"
                );
            }
            // The store folder the links point to stays, with its files.
            assert_eq!(
                fs::read(fixture.path(&index)).unwrap(),
                b"module.exports = pad;"
            );
            assert!(fixture.path(&manifest).is_file());
            assert!(fixture.path("node_modules/.pnpm/node_modules").is_dir());
            assert!(remove_dir_rows(&fixture, summary.operation_id).is_empty());
            let mut reasons = kept_reasons(&summary);
            reasons.sort();
            assert_eq!(
                reasons,
                [
                    (index.clone(), KeptReason::LinkTarget),
                    (manifest.clone(), KeptReason::LinkTarget),
                    (links[1].to_string(), KeptReason::Link),
                    (links[0].to_string(), KeptReason::Link),
                ]
            );
            assert_eq!(
                fixture.status_of(summary.operation_id, "index.js"),
                ("kept".to_string(), Some("linkTarget".to_string()))
            );
            for link in links {
                fs::remove_dir(fixture.path(link)).unwrap();
            }
        }

        /// Review round 2, L1: `src/shared` is a junction to `vendor/shared`,
        /// both in the reviewed list. The folder it points to stays, whole;
        /// everything else goes.
        #[test]
        fn a_folder_a_link_points_to_stays() {
            let fixture = Fixture::new(&[
                ("vendor/shared/util.js", b"util"),
                ("vendor/shared/deep/a.txt", b"a"),
                ("vendor/shared-old/b.txt", b"b"),
                ("vendor/other.js", b"other"),
                ("src/main.js", b"main"),
            ]);
            junction(&fixture.path("src/shared"), &fixture.path("vendor/shared"));
            let preview = check_keeping_links(
                &fixture,
                &[
                    "vendor/shared/util.js",
                    "vendor/shared/deep/a.txt",
                    "vendor/shared-old/b.txt",
                    "vendor/other.js",
                    "src/main.js",
                ],
                &["src/shared"],
            );
            assert_eq!(preview.count().unwrap(), 3, "{:?}", preview.kept);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 3);
            assert_eq!(
                fs::read(fixture.path("vendor/shared/util.js")).unwrap(),
                b"util"
            );
            assert_eq!(
                fs::read(fixture.path("vendor/shared/deep/a.txt")).unwrap(),
                b"a"
            );
            assert!(!fixture.path("vendor/shared-old").exists());
            assert!(!fixture.path("vendor/other.js").exists());
            assert!(!fixture.path("src/main.js").exists());
            assert!(fs::symlink_metadata(fixture.path("src/shared")).is_ok());
            let mut reasons = kept_reasons(&summary);
            reasons.sort();
            assert_eq!(
                reasons,
                [
                    ("src/shared".to_string(), KeptReason::Link),
                    (
                        "vendor/shared/deep/a.txt".to_string(),
                        KeptReason::LinkTarget
                    ),
                    ("vendor/shared/util.js".to_string(), KeptReason::LinkTarget),
                ]
            );
            assert_eq!(fixture.operation_status(summary.operation_id), "done");
            fs::remove_dir(fixture.path("src/shared")).unwrap();
        }

        /// Review round 2, L1: a relative symbolic link (when Windows lets
        /// this account make one) keeps what it points to.
        #[test]
        fn a_relative_symbolic_link_keeps_its_target() {
            let fixture = Fixture::new(&[
                ("releases/v2/main.js", b"v2"),
                ("releases/v1/main.js", b"v1"),
            ]);
            fs::create_dir_all(fixture.path("app")).unwrap();
            if let Err(error) = std::os::windows::fs::symlink_dir(
                Path::new(r"..\releases\v2"),
                fixture.path("app/current"),
            ) {
                // Creating symbolic links needs Developer Mode or elevation.
                eprintln!("skipped: {error}");
                return;
            }
            let preview = check_keeping_links(
                &fixture,
                &["releases/v2/main.js", "releases/v1/main.js"],
                &["app/current"],
            );
            assert_eq!(preview.count().unwrap(), 1, "{:?}", preview.kept);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert_eq!(
                fs::read(fixture.path("releases/v2/main.js")).unwrap(),
                b"v2"
            );
            assert!(!fixture.path("releases/v1").exists());
            fs::remove_dir(fixture.path("app/current")).unwrap();
        }

        /// Review round 2, L1: a link to a folder outside the reviewed one
        /// keeps nothing more, and a dangling link keeps nothing more.
        #[test]
        fn outside_and_dangling_targets_keep_nothing_more() {
            let fixture = Fixture::new(&[("a/x.txt", b"x"), ("b/y.txt", b"y")]);
            let outside = fixture.dir.path().join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("keep.txt"), b"outside").unwrap();
            junction(&fixture.path("a/out"), &outside);
            let gone = fixture.path("b/gone");
            fs::create_dir_all(&gone).unwrap();
            junction(&fixture.path("b/dangling"), &gone);
            fs::remove_dir(&gone).unwrap();

            let preview =
                check_keeping_links(&fixture, &["a/x.txt", "b/y.txt"], &["a/out", "b/dangling"]);
            assert_eq!(preview.count().unwrap(), 2, "{:?}", preview.kept);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 2);
            assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"outside");
            assert!(fs::symlink_metadata(fixture.path("a/out")).is_ok());
            assert!(fs::symlink_metadata(fixture.path("b/dangling")).is_ok());
            assert_eq!(
                kept_reasons(&summary)
                    .into_iter()
                    .map(|(_, reason)| reason)
                    .collect::<Vec<_>>(),
                [KeptReason::Link, KeptReason::Link]
            );
            fs::remove_dir(fixture.path("a/out")).unwrap();
            fs::remove_dir(fixture.path("b/dangling")).unwrap();
        }

        /// Review round 2, L1: a kept link that is no longer a link Code
        /// Hangar can read (here, swapped for a plain folder after the scan)
        /// keeps everything in its folder, and is reported as unreadable.
        #[test]
        fn an_unreadable_link_keeps_the_whole_reviewed_folder() {
            let fixture = Fixture::new(&[("pkg/a.txt", b"a"), ("other/b.txt", b"b")]);
            fs::create_dir_all(fixture.path("pkg/was-a-link")).unwrap();
            let preview =
                check_keeping_links(&fixture, &["pkg/a.txt", "other/b.txt"], &["pkg/was-a-link"]);
            // Where it pointed could be `other/`: nothing is deleted.
            assert_eq!(preview.count().unwrap(), 0, "{:?}", preview.kept);
            let mut reasons: Vec<(String, KeptReason)> = preview
                .kept
                .iter()
                .map(|kept| (kept.relative.clone(), kept.reason))
                .collect();
            reasons.sort();
            assert_eq!(
                reasons,
                [
                    ("other/b.txt".to_string(), KeptReason::BesideUnreadLink),
                    ("pkg/a.txt".to_string(), KeptReason::BesideUnreadLink),
                    ("pkg/was-a-link".to_string(), KeptReason::UnreadLink),
                ]
            );
        }

        /// Product contract: a readable link back to the reviewed
        /// folder or above keeps the whole list, unless the list is checked
        /// past that exact hold. Then every file goes except the link, which
        /// is never followed; what it points to outside the list is untouched.
        #[test]
        fn a_link_hold_is_passed_only_for_its_own_subject_and_keeps_the_link() {
            let fixture = Fixture::new(&[("pkg/a.js", b"a"), ("pkg/sub/b.js", b"b")]);
            let above = fixture.dir.path().to_path_buf();
            fs::write(above.join("outside.txt"), b"outside").unwrap();
            fs::create_dir_all(fixture.path(".bin")).unwrap();
            junction(&fixture.path(".bin/app"), &above);
            let relatives = ["pkg/a.js", "pkg/sub/b.js"];
            let request = || ReviewDeletePreviewRequest {
                mode: ReviewDeleteMode::NoBackup,
                target_node_id: 1,
                target_fingerprint: "fp",
                target_root: &fixture.root,
                backup_id: None,
                candidates: relatives
                    .iter()
                    .map(|relative| fixture.candidate(relative))
                    .collect(),
                kept: vec![ReviewDeleteKept {
                    path: fixture.path(".bin/app"),
                    relative: ".bin/app".to_string(),
                    reason: KeptReason::Link,
                }],
                recycle_facts: None,
                held_copies: None,
            };
            // Held: nothing can go.
            let held = preview_from_items(request()).unwrap();
            assert_eq!(held.count().unwrap(), 0, "{:?}", held.kept);
            // Another subject is refused, never read as a pass.
            assert!(matches!(
                preview_from_items_past_link_hold(request(), "not-this-list"),
                Err(ReviewDeleteError::LinkHoldChanged)
            ));
            let subject = crate::LinkTargetKeeps::read(&fixture.root, &request().kept)
                .link_hold_subject()
                .unwrap();
            let passed = preview_from_items_past_link_hold(request(), &subject).unwrap();
            assert_eq!(passed.count().unwrap(), 2, "{:?}", passed.kept);
            assert_ne!(passed.digest, held.digest);
            let summary = fixture.delete(&passed);
            assert_eq!(summary.done_files, 2);
            assert!(!fixture.path("pkg/a.js").exists());
            assert!(!fixture.path("pkg/sub/b.js").exists());
            // The link stays, still a link, and its target was never touched.
            let link = fs::symlink_metadata(fixture.path(".bin/app")).unwrap();
            assert!(link.file_type().is_symlink() || link.is_dir());
            assert_eq!(fs::read(above.join("outside.txt")).unwrap(), b"outside");
            assert!(fixture.db_path().exists());
            assert_eq!(
                kept_reasons(&summary),
                [(".bin/app".to_string(), KeptReason::Link)]
            );
            fs::remove_dir(fixture.path(".bin/app")).unwrap();
        }

        #[test]
        fn candidate_below_a_kept_link_is_never_opened() {
            let fixture = Fixture::new(&[("real.txt", b"real")]);
            let outside = fixture.dir.path().join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("secret.txt"), b"outside").unwrap();
            junction(&fixture.path("linked"), &outside);
            // A stale record naming a file through the link, with the identity
            // of the file it points to.
            let facts =
                crate::bound_fs::inspect_review_delete_file(&outside.join("secret.txt")).unwrap();
            let through_link = ReviewDeleteFile {
                path: fixture.path("linked/secret.txt"),
                relative: "linked/secret.txt".to_string(),
                stamp: facts.stamp,
                blake3: facts.blake3,
                recycle_item: None,
            };
            let preview = preview_from_items(ReviewDeletePreviewRequest {
                mode: ReviewDeleteMode::NoBackup,
                target_node_id: 1,
                target_fingerprint: "fp",
                target_root: &fixture.root,
                backup_id: None,
                candidates: vec![fixture.candidate("real.txt"), through_link],
                kept: vec![ReviewDeleteKept {
                    path: fixture.path("linked"),
                    relative: "linked".to_string(),
                    reason: KeptReason::Link,
                }],
                recycle_facts: None,
                held_copies: None,
            })
            .unwrap();
            // Kept for the link, not for a failed read through it: a read
            // would have kept it as changedSinceCheck.
            assert_eq!(preview.count().unwrap(), 1);
            assert!(preview.kept.iter().any(|kept| {
                kept.relative == "linked/secret.txt" && kept.reason == KeptReason::InsideLink
            }));
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 1);
            assert_eq!(fs::read(outside.join("secret.txt")).unwrap(), b"outside");
            assert!(fs::symlink_metadata(fixture.path("linked")).is_ok());
            fs::remove_dir(fixture.path("linked")).unwrap();
        }

        #[test]
        fn folder_swapped_for_a_junction_after_review_deletes_nothing_through_it() {
            let fixture = Fixture::new(&[("cache/data.bin", b"same bytes"), ("keep.txt", b"k")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["cache/data.bin"], None);
            // After the review, the folder is swapped for a junction to a
            // folder outside the project holding a file with the same name
            // and bytes.
            let outside = fixture.dir.path().join("elsewhere");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("data.bin"), b"same bytes").unwrap();
            fs::rename(fixture.path("cache"), fixture.dir.path().join("cache-real")).unwrap();
            junction(&fixture.path("cache"), &outside);
            let summary = fixture.delete(&preview);
            assert_eq!(summary.done_files, 0);
            assert_eq!(
                kept_reasons(&summary),
                [("cache/data.bin".to_string(), KeptReason::ChangedSinceCheck)]
            );
            assert_eq!(fs::read(outside.join("data.bin")).unwrap(), b"same bytes");
            assert_eq!(
                fs::read(fixture.dir.path().join("cache-real/data.bin")).unwrap(),
                b"same bytes"
            );
            assert!(fs::symlink_metadata(fixture.path("cache")).is_ok());
            assert!(remove_dir_rows(&fixture, summary.operation_id).is_empty());
            fs::remove_dir(fixture.path("cache")).unwrap();
        }

        #[test]
        fn stop_between_items_leaves_rest_untouched() {
            let fixture = Fixture::new(&[("1.txt", b"1"), ("2.txt", b"2"), ("3.txt", b"3")]);
            let preview = fixture.check(
                ReviewDeleteMode::NoBackup,
                &["1.txt", "2.txt", "3.txt"],
                None,
            );
            let watcher = StopAfter {
                limit: 1,
                seen: AtomicUsize::new(0),
            };
            let summary = fixture.run(&preview, &watcher).unwrap();
            assert!(summary.stopped);
            assert_eq!(summary.done_files, 1);
            assert_eq!(summary.not_reached, 2);
            let remaining = ["1.txt", "2.txt", "3.txt"]
                .iter()
                .filter(|name| fixture.path(name).exists())
                .count();
            assert_eq!(remaining, 2);
            assert_eq!(fixture.operation_status(summary.operation_id), "stopped");
            let statuses: Vec<String> = fixture
                .rows(summary.operation_id)
                .into_iter()
                .map(|(_, status, _)| status)
                .collect();
            assert_eq!(
                statuses
                    .iter()
                    .filter(|status| *status == "not_reached")
                    .count(),
                2
            );
            assert!(fixture.root.is_dir());
        }

        #[test]
        fn stop_is_honoured_before_each_backup_copy_is_read() {
            let fixture = Fixture::new(&[("a.txt", b"a"), ("b.txt", b"b")]);
            let backup_id = fixture.backup(&["a.txt", "b.txt"]);
            let preview = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["a.txt", "b.txt"],
                Some(backup_id),
            );
            // A copy goes missing: reading it would keep its file as not in
            // the backup. A Stop pressed first must win over reading copies.
            let backup = crate::load_verified_backup(&fixture.conn, backup_id).unwrap();
            let copy = backup
                .copy_for(&fixture.path("b.txt").to_string_lossy())
                .unwrap();
            fs::remove_file(&copy.backup_path).unwrap();
            let watcher = StopAfter {
                limit: 0,
                seen: AtomicUsize::new(0),
            };
            let summary = fixture.run(&preview, &watcher).unwrap();
            assert!(summary.stopped);
            assert_eq!(summary.done_files, 0);
            assert!(kept_reasons(&summary).is_empty(), "no copy was read");
            assert_eq!(summary.not_reached, 2);
            assert!(fixture.path("a.txt").exists() && fixture.path("b.txt").exists());
        }

        // ---- Recovery ------------------------------------------------------

        #[test]
        fn interrupted_folder_removal_over_a_file_settles_as_kept() {
            let fixture = Fixture::new(&[("a.txt", b"a"), ("sub/b.txt", b"b")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let operation_id = crash_after_journal(&fixture, &preview);
            // A folder removal was in flight, and the path now names a file.
            fixture
                .conn
                .execute(
                    "INSERT INTO operation_item(operation_id, action, from_path, status)
                     VALUES (?1, 'remove_dir', ?2, 'deleting')",
                    params![operation_id, fixture.path("sub/b.txt").to_string_lossy()],
                )
                .unwrap();
            let report = recover(&fixture);
            assert_eq!(report.delete_operations_settled, 1);
            assert_eq!(report.delete_operations_unresolved, 0);
            assert_eq!(
                fixture.operation_status(operation_id),
                "interrupted_settled"
            );
            let status: String = fixture
                .conn
                .query_row(
                    "SELECT status FROM operation_item
                     WHERE operation_id = ?1 AND action = 'remove_dir'",
                    [operation_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(status, "kept");
            assert_eq!(fs::read(fixture.path("sub/b.txt")).unwrap(), b"b");
        }

        #[test]
        fn recover_planned_is_not_reached_even_if_absent() {
            let fixture = Fixture::new(&[("a.txt", b"a"), ("b.txt", b"b")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt", "b.txt"], None);
            let operation_id = crash_after_journal(&fixture, &preview);
            assert_eq!(fixture.operation_status(operation_id), "executing");
            assert!(fixture.path("a.txt").exists() && fixture.path("b.txt").exists());
            // Someone else removes a file while the app is down.
            fs::remove_file(fixture.path("a.txt")).unwrap();
            let report = recover(&fixture);
            assert_eq!(report.delete_files_not_reached, 2);
            assert_eq!(report.delete_files_deleted, 0);
            assert_eq!(report.delete_operations_settled, 1);
            assert_eq!(report.recovered_operations, 0);
            assert_eq!(
                fixture.operation_status(operation_id),
                "interrupted_settled"
            );
            assert_eq!(fixture.status_of(operation_id, "a.txt").0, "not_reached");
            assert!(fixture.path("b.txt").exists());
        }

        #[test]
        fn deleting_present_is_kept() {
            let fixture = Fixture::new(&[("a.txt", b"a")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let operation_id = crash_after_journal(&fixture, &preview);
            set_row_status(&fixture, operation_id, "a.txt", "deleting");
            let report = recover(&fixture);
            assert_eq!(report.delete_files_kept, 1);
            assert_eq!(report.delete_operations_settled, 1);
            assert_eq!(fixture.status_of(operation_id, "a.txt").0, "kept");
            assert_eq!(fs::read(fixture.path("a.txt")).unwrap(), b"a");
        }

        #[test]
        fn deleting_absent_is_deleted() {
            let fixture = Fixture::new(&[("a.txt", b"abc")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let operation_id = crash_after_journal(&fixture, &preview);
            set_row_status(&fixture, operation_id, "a.txt", "deleting");
            // The disposition happened just before the crash.
            fs::remove_file(fixture.path("a.txt")).unwrap();
            let report = recover(&fixture);
            assert_eq!(report.delete_files_deleted, 1);
            assert_eq!(report.delete_operations_settled, 1);
            assert_eq!(fixture.status_of(operation_id, "a.txt").0, "deleted");
            let (stage, bytes): (String, i64) = fixture
                .conn
                .query_row(
                    "SELECT lifecycle_stage, logical_bytes FROM mutation_space_effect
                     WHERE operation_id = ?1",
                    [operation_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(stage, "source_deleted_no_backup");
            assert_eq!(bytes, 3);
        }

        #[test]
        fn moved_elsewhere_terminal() {
            let fixture = Fixture::new(&[("a.txt", b"a")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let operation_id = crash_after_journal(&fixture, &preview);
            set_row_status(&fixture, operation_id, "a.txt", "deleting");
            fs::rename(fixture.path("a.txt"), fixture.path("renamed.txt")).unwrap();
            let report = recover(&fixture);
            assert_eq!(report.delete_files_moved_elsewhere, 1);
            assert_eq!(report.delete_files_deleted, 0);
            assert_eq!(report.delete_operations_settled, 1);
            assert_eq!(
                fixture.status_of(operation_id, "a.txt").0,
                "moved_elsewhere"
            );
            assert_eq!(fs::read(fixture.path("renamed.txt")).unwrap(), b"a");
        }

        #[test]
        fn unknown_blocks() {
            let fixture = Fixture::new(&[("a.txt", b"a")]);
            let preview = fixture.check(ReviewDeleteMode::NoBackup, &["a.txt"], None);
            let operation_id = crash_after_journal(&fixture, &preview);
            set_row_status(&fixture, operation_id, "a.txt", "deleting");
            fixture
                .conn
                .execute(
                    "UPDATE operation_item SET expected_file_id = NULL WHERE operation_id = ?1",
                    [operation_id],
                )
                .unwrap();
            for _ in 0..2 {
                let report = recover(&fixture);
                assert_eq!(report.delete_operations_unresolved, 1);
                assert_eq!(report.delete_operations_settled, 0);
                assert_eq!(report.delete_files_unknown, 1);
                assert_eq!(fixture.operation_status(operation_id), "executing");
                assert_eq!(fixture.status_of(operation_id, "a.txt").0, "unknown");
            }
            assert!(fixture.path("a.txt").exists());
            let read = status(&fixture.conn, operation_id).unwrap().unwrap();
            assert_eq!(read.unresolved_files, 1);
        }

        #[test]
        fn never_resumes() {
            let fixture = Fixture::new(&[("a.txt", b"a"), ("b.txt", b"b"), ("c.txt", b"c")]);
            let preview = fixture.check(
                ReviewDeleteMode::NoBackup,
                &["a.txt", "b.txt", "c.txt"],
                None,
            );
            let operation_id = crash_after_journal(&fixture, &preview);
            set_row_status(&fixture, operation_id, "b.txt", "deleting");
            let first = recover(&fixture);
            assert_eq!(first.delete_files_not_reached, 2);
            assert_eq!(first.delete_files_kept, 1);
            let second = recover(&fixture);
            assert_eq!(second, RecoveryReport::default(), "nothing left to do");
            for name in ["a.txt", "b.txt", "c.txt"] {
                assert!(fixture.path(name).exists(), "{name} is never deleted");
            }
            let effects: i64 = fixture
                .conn
                .query_row("SELECT COUNT(*) FROM mutation_space_effect", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(effects, 0);
        }

        // ---- Space ---------------------------------------------------------

        #[test]
        fn space_effect_rows_per_mode() {
            let fixture = Fixture::new(&[("m1.txt", b"12345"), ("m3.txt", b"123")]);
            let backup_id = fixture.backup(&["m1.txt"]);
            let mode1 = fixture.check(
                ReviewDeleteMode::BackupThenDelete,
                &["m1.txt"],
                Some(backup_id),
            );
            let first = fixture.delete(&mode1);
            let mode3 = fixture.check(ReviewDeleteMode::NoBackup, &["m3.txt"], None);
            let second = fixture.delete(&mode3);
            let mut statement = fixture
                .conn
                .prepare(
                    "SELECT operation_id, lifecycle_stage, logical_bytes, volume_id
                     FROM mutation_space_effect ORDER BY id",
                )
                .unwrap();
            let rows: Vec<(i64, String, i64, String)> = statement
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(
                (rows[0].0, rows[0].1.as_str(), rows[0].2),
                (first.operation_id, "source_deleted_after_backup", 5)
            );
            assert_eq!(
                (rows[1].0, rows[1].1.as_str(), rows[1].2),
                (second.operation_id, "source_deleted_no_backup", 3)
            );
            assert_eq!(rows[0].3, mode1.ready[0].stamp.volume_id);
            assert_eq!(first.freed_by_drive.len(), 1);
            assert_eq!(first.freed_by_drive[0].bytes, 5);
            assert_eq!(
                first.freed_by_drive[0].drive,
                display_drive(&fixture.root),
                "the drive the file was on"
            );
            let kinds: Vec<String> = fixture
                .conn
                .prepare("SELECT kind FROM operation ORDER BY id")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(kinds.ends_with(&[
                "delete_after_backup".to_string(),
                "delete_no_backup".to_string()
            ]));
            // No recovery-folder entry is ever made.
            let entries: i64 = fixture
                .conn
                .query_row("SELECT COUNT(*) FROM quarantine_entry", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(entries, 0);
        }
    }

    #[test]
    fn status_reads_journal_counts_and_treats_unknown_as_unresolved() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ensure_journal_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO operation(id, kind, status, plan_json, created_at)
             VALUES (5, 'delete_no_backup', 'executing', '{}', 't'),
                    (6, 'quarantine', 'done', '{}', 't'),
                    (7, 'recycle', 'done', '{}', 't')",
            [],
        )
        .unwrap();
        for (status, reason, bytes) in [
            ("deleted", None, 100),
            ("deleted", None, 50),
            ("kept", Some("inUse"), 5),
            ("kept", Some("multiName"), 5),
            ("not_reached", None, 9),
            ("moved_elsewhere", None, 9),
            ("deleting", None, 9),
            ("unknown", None, 9),
            ("planned", None, 9),
            ("garbled", None, 9),
        ] {
            conn.execute(
                "INSERT INTO operation_item(operation_id, action, from_path, bytes, status, reason_code)
                 VALUES (5, ?1, 'C:\\p\\f', ?2, ?3, ?4)",
                params![ITEM_ACTION_DELETE_FILE, bytes, status, reason],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO operation_item(operation_id, action, from_path, status)
             VALUES (5, 'remove_dir', 'C:\\p', 'done')",
            [],
        )
        .unwrap();
        let read = status(&conn, 5).unwrap().unwrap();
        assert_eq!(read.mode, Some(ReviewDeleteMode::NoBackup));
        assert_eq!(read.operation_status, "executing");
        assert_eq!(read.deleted_files, 2);
        assert_eq!(read.deleted_bytes, 150);
        assert_eq!(read.kept_files, 2);
        assert_eq!(read.kept_by_reason.get(&KeptReason::InUse), Some(&1));
        assert_eq!(read.kept_by_reason.get(&KeptReason::MultiName), Some(&1));
        assert_eq!(read.not_reached_files, 1);
        assert_eq!(read.moved_elsewhere_files, 1);
        assert_eq!(
            read.unresolved_files, 4,
            "deleting, unknown, planned, garbled"
        );
        assert_eq!(status(&conn, 6).unwrap(), None);
        assert_eq!(
            status(&conn, 7).unwrap(),
            None,
            "recycle has its own status"
        );
        assert_eq!(status(&conn, 99).unwrap(), None);
    }

    #[test]
    fn plan_record_round_trips_and_refuses_unknown_fields() {
        let confirmed = preview(ReviewDeleteMode::BackupThenDelete);
        let record = confirmed.plan_record(false).unwrap();
        assert_eq!(record.schema, REVIEW_DELETE_PLAN_SCHEMA);
        assert_eq!(record.count, 2);
        assert_eq!(record.backup_id, Some(7));
        let json = serde_json::to_string(&record).unwrap();
        assert!(json.contains("\"mode\":\"backupThenDelete\""));
        let back: ReviewDeletePlanRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, record);
        let mut value = serde_json::to_value(&record).unwrap();
        value["extra"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ReviewDeletePlanRecord>(value).is_err());
    }

    #[test]
    fn preview_ids_are_os_random_and_bind_exactly() {
        let first = new_preview_id().unwrap();
        let second = new_preview_id().unwrap();
        assert_eq!(first.len(), 64);
        assert!(first
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        assert_ne!(first, second);

        let mut confirmed = preview(ReviewDeleteMode::RecycleBin);
        confirmed.preview_id = first.clone();
        let binding = confirmed.binding().unwrap();
        assert_eq!(binding.preview_id(), first);
        assert_eq!(binding.preview_digest(), confirmed.digest);
        assert_eq!(binding.mode(), ReviewDeleteMode::RecycleBin);
        assert_eq!(binding.count(), 2);

        let mut empty = confirmed.clone();
        empty.ready.clear();
        empty.digest = empty.compute_digest();
        assert!(empty.binding().is_err(), "an empty list can't be confirmed");
    }
}
