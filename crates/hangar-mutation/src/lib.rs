//! Everything that changes the person's files: journaled backup, move to a recovery
//! folder ("quarantine" in this code), restore and delete.
//!
//! Every executable item is gated behind the `mutation` feature. With only
//! `core`, this crate is inert — it has no dependencies and no code — so the
//! strict core lane links no executor, journal, or confirmation surface from
//! here. Modules: the destructive-action
//! state machine and single-use confirmation tokens (control), the journal
//! schema, the verified non-destructive `backup` engine, the journaled
//! `quarantine` executor and its `restore` inverse, confirm-token-gated
//! permanent delete, the Review & clean delete modes (`review_delete`, and
//! `recycle` for the Recycle Bin), and a best-effort file-lock inspector.

#[cfg(feature = "mutation")]
mod backup;
#[cfg(feature = "mutation")]
mod backup_delete;
#[cfg(feature = "mutation")]
mod bound_fs;
#[cfg(feature = "mutation")]
mod confirm;
#[cfg(feature = "mutation")]
mod elevated_helper;
#[cfg(feature = "mutation")]
mod elevated_protocol;
#[cfg(feature = "mutation")]
mod elevated_transport;
#[cfg(feature = "mutation")]
mod final_remove;
#[cfg(feature = "mutation")]
mod final_remove_facts;
#[cfg(all(feature = "mutation", test))]
mod fsops;
#[cfg(feature = "mutation")]
mod held_copies;
#[cfg(feature = "mutation")]
mod journal;
#[cfg(feature = "mutation")]
mod link_targets;
#[cfg(feature = "mutation")]
mod lock;
#[cfg(feature = "mutation")]
mod longpath;
#[cfg(feature = "mutation")]
mod object_archive;
#[cfg(feature = "mutation")]
mod object_security;
#[cfg(feature = "mutation")]
mod progress;
#[cfg(feature = "mutation")]
mod purge;
#[cfg(feature = "mutation")]
mod quarantine;
#[cfg(feature = "mutation")]
mod recover;
#[cfg(feature = "mutation")]
mod recycle;
#[cfg(feature = "mutation")]
mod restore;
#[cfg(feature = "mutation")]
mod review_delete;
#[cfg(all(feature = "mutation", test))]
mod sql_literals;
#[cfg(all(feature = "mutation", test))]
mod sql_prepare_coverage;
#[cfg(feature = "mutation")]
mod state_machine;

#[cfg(feature = "mutation")]
pub use backup::{
    create_backup, create_backup_keeping_unreadable_watched, create_backup_watched,
    load_verified_backup, unreadable_source_reason, BackupCopy, BackupError, BackupItem,
    BackupLevel, BackupRequest, BackupResult, BackupSkipped, VerifiedBackup,
    VerifiedBackupPayloadGuard,
};
#[cfg(feature = "mutation")]
pub use backup_delete::{
    delete as delete_backup, forget as forget_backup, inspect as inspect_backup_delete,
    original_paths as backup_original_paths, BackupDeleteBlocker, BackupDeleteBlockerCode,
    BackupDeleteError, BackupDeleteFacts, BackupDeleteKept, BackupDeleteSummary, BackupForgotten,
    BackupOnlyCopy, BACKUP_DELETE_DIGEST_DOMAIN, ITEM_ACTION_BACKUP_DELETE_FILE,
    OPERATION_KIND_BACKUP_DELETE, OPERATION_KIND_BACKUP_FORGET,
};
#[cfg(feature = "mutation")]
pub use bound_fs::{
    delete_plain_local_tree_exact, direct_local_path_presence, inspect_local_edit_file,
    inspect_local_mutation_file, inspect_local_mutation_file_allowing_download_mark,
    inspect_review_delete_file, locate_recorded_folder, nearest_directory_volume_id,
    validate_local_mutation_path, BoundObjectProof, BoundScratchRoot, CommittedObjectArchive,
    DirectLocalPathPresence, FileStamp, ObjectArchiveContainer, RecordedFolderPlace,
    ReviewDeleteFacts, DOWNLOAD_MARK_STREAM,
};
#[cfg(feature = "mutation")]
pub use confirm::{
    ConfirmAction, ConfirmIssueError, ConfirmTokenStore, ConfirmationBinding,
    ReviewDeleteAuthority, ReviewDeleteBinding,
};
#[cfg(feature = "mutation")]
pub use elevated_helper::{
    enable_object_backup_privileges, PrivilegeGuard, PrivilegeProof, PRIVILEGE_BACKUP,
    PRIVILEGE_RESTORE, PRIVILEGE_SECURITY, REQUIRED_OBJECT_PRIVILEGES,
};
#[cfg(feature = "mutation")]
pub use elevated_protocol::{
    archive_path_for_capability, decode_authenticated, encode_authenticated,
    scratch_leaf_for_capability, ElevatedCapability, ElevatedFailure, ElevatedItemResult,
    ElevatedObjectResult, ElevatedRequest, ElevatedResponse, ElevatedSuccess, ExpectedObject,
    ExpectedScratchRoot, FrameContext, FrameRole, ParentBinding, FRAME_HEADER_BYTES,
    FRAME_MAC_BYTES, FRAME_MIN_DECLARED_BYTES, FRAME_PREFIX_BYTES, FRAME_WIRE_VERSION,
    MAX_CAPABILITIES_PER_INVOCATION, MAX_CAPABILITY_LIFETIME_SECONDS, MAX_FRAME_BYTES,
    OBJECT_ARCHIVE_DIRECTORY_NAME, PROTOCOL_SCHEMA,
};
#[cfg(feature = "mutation")]
pub use elevated_transport::{
    current_parent_binding, invoke_elevated_helper, run_elevated_helper_cli,
    set_consent_owner_source, verify_release_installation, ElevatedTransportError,
    ReleaseInstallationVerification, MAX_RESIDENT_CAPABILITIES_PER_INVOCATION,
    RELEASE_IDENTITY_REQUIREMENT, RELEASE_MANIFEST_FILE_NAME, RELEASE_MANIFEST_SCHEMA,
};
#[cfg(feature = "mutation")]
pub use final_remove::{
    build_final_remove_preview, execute_final_remove_batch, execute_final_remove_batch_controlled,
    final_remove_confirmation_binding, FinalRemoveBatchControl, FinalRemoveBatchItemResult,
    FinalRemoveBatchObserver, FinalRemoveBatchPhase, FinalRemoveBatchProgress,
    FinalRemoveBatchResult, FinalRemoveBlockedSubtree, FinalRemoveError,
    FinalRemoveInterruptionReason, FinalRemoveObjectDecision, FinalRemovePreview,
    FinalRemoveProjectPreview, FinalRemoveProjectResult, FinalRemoveScope, FinalRemoveVolumeImpact,
    OBJECT_ARCHIVE_PROOF_SCHEMA,
};
#[cfg(feature = "mutation")]
pub use final_remove_facts::{
    final_remove_group_facts, FinalRemoveFactsError, FinalRemoveGroupFacts,
    FinalRemoveGroupOperation,
};
#[cfg(feature = "mutation")]
pub use held_copies::{held_key, HeldCopiesError, HeldCopyRoots};
#[cfg(feature = "mutation")]
pub use journal::{
    backup_other_references, ensure_journal_schema, record_space_effect, JournalError,
    SpaceEffectStage, StartOverCarryRule, START_OVER_CARRY_RULES, START_OVER_UNLINKED_ID,
};
#[cfg(feature = "mutation")]
pub use link_targets::{LinkTargetKeeps, WholeListLink};
#[cfg(feature = "mutation")]
pub use lock::{inspect_lock, LockState};
#[cfg(feature = "mutation")]
pub use object_archive::{
    finalize_object_archive_v2, verify_object_archive_v2, FinalizeObjectArchiveParams,
    ObjectArchiveError, ObjectArchiveProof, VerifyObjectArchiveParams,
};
#[cfg(feature = "mutation")]
pub use progress::{MutationPhase, MutationStep, MutationWatcher, SilentWatcher};
#[cfg(feature = "mutation")]
pub use purge::{permanent_delete_entry, PurgeError, PurgeOutcome};
#[cfg(feature = "mutation")]
pub use quarantine::{
    quarantine, quarantine_watched, ItemOutcome, QuarantineEntryResult, QuarantineError,
    QuarantineItem, QuarantineRequest, QuarantineResult,
};
#[cfg(feature = "mutation")]
pub use recover::{recover_interrupted, RecoveryError, RecoveryReport};
#[cfg(feature = "mutation")]
pub use recycle::{
    execute as execute_recycle, execute_with_facts as execute_recycle_with_facts,
    list_directory_no_follow, preview as preview_recycle, recycle_allocation,
    resolve_unresolved_send as resolve_unresolved_recycle_send,
    resolve_unresolved_sends as resolve_unresolved_recycle_sends, status as recycle_status,
    NativeRecycleFacts, NativeShellRecycler, RecycleBinPresence, RecycleDirEntry,
    RecycleDriveFacts, RecycleDriveKind, RecycleDrivePreview, RecycleDriveState, RecycleEntryKind,
    RecycleFactsSource, RecycleItemKind, RecycleItemPlan, RecycleItemStatus, RecyclePlan,
    RecycleResolveOutcome, RecycleSafetyLinkStatus, RecycleStatusCount, RecycleUnresolvedDecision,
    ShellHandoffAuthority, ShellRecycleOutcome, ShellRecycler, ITEM_ACTION_RECYCLE_FILE,
    RECYCLE_ALLOCATION_UNIT, RECYCLE_MAX_DRIVE_PATH_CHARS, RECYCLE_MODE_READY,
    RECYCLE_SAFETY_APPDATA_LEAF, RECYCLE_SAFETY_FOLDER_PREFIX, SHELL_E_ACCESS_DENIED,
};
#[cfg(feature = "mutation")]
pub use restore::{
    copy_back_keeping_held, restore_entry, restore_entry_origin_plan_json, restore_entry_to_folder,
    CopyBackOutcome, RestoreError, RestoreOutcome,
};
#[cfg(feature = "mutation")]
pub use review_delete::{
    execute as execute_review_delete, new_preview_id as new_review_delete_preview_id,
    preview_from_items as preview_review_delete,
    preview_from_items_past_link_hold as preview_review_delete_past_link_hold,
    preview_from_items_past_link_hold_watched as preview_review_delete_past_link_hold_watched,
    preview_from_items_watched as preview_review_delete_watched, review_delete_digest,
    status as review_delete_status, KeptReason, LinkHoldPassRecord, RecyclePutBack,
    ReviewDeleteDigestInput, ReviewDeleteError, ReviewDeleteFailed, ReviewDeleteFailedReason,
    ReviewDeleteFile, ReviewDeleteFreed, ReviewDeleteItemStatus, ReviewDeleteKept,
    ReviewDeleteMode, ReviewDeleteOperationStatus, ReviewDeletePlanRecord, ReviewDeletePreview,
    ReviewDeletePreviewRequest, ReviewDeleteRequest, ReviewDeleteStatus, ReviewDeleteSummary,
    ITEM_ACTION_DELETE_FILE, OPERATION_KIND_DELETE_AFTER_BACKUP, OPERATION_KIND_DELETE_NO_BACKUP,
    OPERATION_KIND_RECYCLE, REVIEW_DELETE_DIGEST_DOMAIN, REVIEW_DELETE_MAX_OBJECTS,
    REVIEW_DELETE_OPERATION_KINDS, REVIEW_DELETE_PLAN_SCHEMA, REVIEW_DELETE_PREVIEW_TTL_SECONDS,
};
#[cfg(feature = "mutation")]
pub use state_machine::{OperationState, StateError};

/// Returns true. Used by `hangar-api` (under its `mutation` feature) to prove
/// the optional dependency chain links, without exposing any executor surface.
#[cfg(feature = "mutation")]
pub fn mutation_foundations_linked() -> bool {
    OperationState::Draft.can_transition_to(OperationState::Reviewed)
}

/// Cloud Files are never mutation inputs. Even `cloud_local` (fully materialized)
/// remains provider-backed and a local unlink can propagate remotely.
#[cfg(all(feature = "mutation", test))]
pub(crate) fn is_cloud_reparse_kind(kind: Option<&str>) -> bool {
    matches!(kind, Some("cloud_local" | "cloud_placeholder"))
}
