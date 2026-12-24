//! Review & clean › Delete: the commands behind the Delete dialog.
//!
//! Three steps, each its own command, so nothing irreversible can happen on a
//! single call:
//!
//! 1. `mutation_delete_check` re-validates the cleanup check, reads every file
//!    once through one no-follow handle (identity, size, time and BLAKE3) and
//!    holds the reviewed list **in memory**: one outstanding list, valid for
//!    5 minutes. Nothing is journaled or changed. With folders kept as one
//!    item ticked, it lists and reads them with Code Hangar's list closed,
//!    shows each step like a backup does, and Stop ends it with nothing held
//!    (`mutation_delete_check_including`).
//! 2. `mutation_delete_confirm` checks the count the person was shown (and, for
//!    "Delete permanently, no backup", the acknowledgement; for "Back up, then
//!    delete", that the verified backup still covers every file) and issues a
//!    single-use grant bound to that exact list, mode and count.
//! 3. `mutation_delete_start` takes the file-action lock, refuses while an
//!    earlier action is unfinished, re-checks the plan, consumes the grant and
//!    then the reviewed list by compare-and-set, and only then runs the engine.
//!
//! The renderer can request these commands but cannot create local authority:
//! passing a link hold and the final delete each require their own default-No
//! native Windows question. No connected-app request, approval, "total
//! control" action or tool maps to them (see `agent_request_resolve` and
//! `scripts/check-no-forbidden-code.mjs`).

use serde::{Deserialize, Serialize};

/// `ready` counts of one reviewed list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReady {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// Recycle Bin items for `recycleBin`, otherwise the same as `files`.
    pub items: u64,
}

/// Entries that stay (or couldn't be handled) for one reason. `examples` holds
/// at most 8 names, each the last path segment only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReasonGroup {
    pub reason: String,
    pub count: u64,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinDriveFacts {
    pub state: String,
    pub limit_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub older_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteDrive {
    pub drive: String,
    pub freed_bytes: u64,
    pub recycle_bin: Option<RecycleBinDriveFacts>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBlocker {
    pub code: String,
    pub message: String,
}

/// A link or cloud-synced entry that stays where it is. `path` is
/// project-relative with `\` separators, exactly as it is on disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteStayingLink {
    pub path: String,
    /// `link`, `cloudOnly`, `insideLink` (reached through a link),
    /// `linkTarget` (a link points to it), `unreadLink` (a link whose target
    /// Code Hangar couldn't read) or `besideUnreadLink` (in the folder of
    /// such a link).
    pub kind: String,
}

/// A link that keeps the whole list: it points to the folder being cleaned
/// or to a folder above it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteHeldLink {
    /// Project-relative, `\` separators, exactly as it is on disk.
    pub path: String,
    /// Where it points, as its own data says (never opened or followed).
    pub target: String,
    /// 0: the folder being cleaned itself; 1: the folder holding it; and so on.
    pub levels_above: u64,
}

/// A backend-issued, short-lived capability for opening one native link-hold
/// question. It is not approval by itself. The random challenge is opaque to
/// the UI. `generation` lets both sides reject a callback retained from an
/// older check even when the files happen to have returned to the same state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkHoldApprovalCapability {
    pub challenge: String,
    pub generation: u64,
}

/// Server-owned facts shown by Windows before a link hold can be passed.
/// None of these fields comes from the renderer request that opens the
/// question. The backend retained them with the one-shot capability issued by
/// the completed check.
#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkHoldNativeFacts {
    pub target_root: String,
    pub mode: String,
    pub list_files: u64,
    pub list_digest: String,
    pub held_links: u64,
    pub held_link_samples: Vec<DeleteHeldLink>,
    pub link_subject: String,
}

/// A capability already consumed by the backend before the native Windows
/// question opens. Its fields are private and it is not serializable, so the
/// renderer cannot manufacture the post-Yes continuation. A successful
/// continuation still gathers the complete context again and requires this
/// generation to remain current before recording a local approval.
#[cfg(feature = "agent_automation")]
#[derive(Debug)]
struct LinkHoldNativeApproval {
    facts: LinkHoldNativeFacts,
    pending: crate::link_hold::PendingLinkHoldApproval,
}

#[cfg(feature = "agent_automation")]
impl LinkHoldNativeApproval {
    fn facts(&self) -> &LinkHoldNativeFacts {
        &self.facts
    }
}

/// Why the whole list stays because of links, for the dialog's plain
/// explanation. Present only when a readable link points to the folder being
/// cleaned or above it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteLinkHold {
    /// Those links, sorted by path (at most 50 listed).
    pub links: Vec<DeleteHeldLink>,
    pub links_total: u64,
    /// Links in the list whose target couldn't be read.
    pub unread: u64,
    /// Every link that holds the list could be read, so the hold may be
    /// passed (AI Connector only, after the person's local approval).
    pub passable: bool,
    /// This check passed the hold: every other file in the list can go, and
    /// the links stay.
    pub passed: bool,
    /// Opaque one-shot capability offered only by a completed, unpassed check.
    /// It can open the native question but is not local authority. It is bound
    /// in memory to this exact target, mode, backup, ticked-folder list, file
    /// list and link facts. Automatic checks never send it back.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub approval_capability: Option<LinkHoldApprovalCapability>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBackupCoverage {
    pub id: i64,
    pub folder: String,
    pub covered_files: u64,
}

/// Which folders the scan keeps as one item (node_modules, target, .venv,
/// .git and the like) a Review & clean delete lists and checks one by one
/// this time, and which kinds of file it may take that it otherwise keeps.
/// All off by default. `git` is its
/// own tick, because a Git folder holds the project's history, which no tool
/// rebuilds; `caches` is its own tick too,
/// because other programs use those folders as caches and download the files
/// again. `private` and `protected` let the delete take the project's own
/// private files (credentials) and protected files (settings written by hand),
/// each behind its own tick and warning, so a project can be cleaned completely.
/// `.ssh` is never listed or deleted, and files other places use stay.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct UnlistedInclude {
    /// Package, build and tool folders, which tools usually rebuild.
    pub rebuildable: bool,
    /// `.git` folders: the project's history.
    pub git: bool,
    /// Shared caches other programs use (`unlisted.rs`
    /// `is_inside_cache_folder`): `.cache`, npm's cache, the pnpm store,
    /// Cargo's registry, pip's and uv's caches, Go's module cache.
    pub caches: bool,
    /// The project's own private files (`hangar_protect::is_sensitive_path`:
    /// `.env`, keys, credentials). With "Back up, then delete" the backup holds
    /// a copy of them.
    pub private: bool,
    /// The project's own protected files other than Git history and `.ssh`
    /// (settings written by hand, which no tool rebuilds).
    pub protected: bool,
}

impl UnlistedInclude {
    /// Whether any folder kept as one item is listed this time (the kinds of
    /// file the delete may take don't need a listing).
    pub fn any(self) -> bool {
        self.rebuildable || self.git || self.caches
    }

    /// Whether anything at all differs from the default delete.
    pub fn changes_the_list(self) -> bool {
        self.any() || self.private || self.protected
    }

    /// Bound into a local approval to pass a link hold, so an approval for a
    /// list without these folders or files never passes one with them.
    pub fn key(self) -> String {
        let parts: Vec<&str> = [
            ("rebuildable", self.rebuildable),
            ("git", self.git),
            ("caches", self.caches),
            ("private", self.private),
            ("protected", self.protected),
        ]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(name, _)| name)
        .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!("unlisted:{}", parts.join("+"))
        }
    }
}

/// Why a file stays because of what it is, whoever listed it: `.ssh` and the
/// like always; a private file unless private files were ticked; Git history
/// unless the Git folders were ticked; any other protected file unless
/// protected files were ticked. `None` when it may be deleted on these grounds.
#[cfg(feature = "mutation")]
pub(crate) fn kept_by_kind(
    path: &str,
    include: UnlistedInclude,
) -> Option<hangar_mutation::KeptReason> {
    use hangar_mutation::KeptReason;
    // Never deletable, whatever is ticked (`.ssh`, AI apps' secret settings);
    // reported as private when it is one.
    if hangar_protect::is_strong_protected_path(path) {
        return Some(if hangar_protect::is_sensitive_path(path) {
            KeptReason::Private
        } else {
            KeptReason::Protected
        });
    }
    if hangar_protect::is_sensitive_path(path) {
        return (!include.private).then_some(KeptReason::Private);
    }
    if hangar_protect::protected_level_for_path(path).is_some() {
        let ticked = if is_git_history_path(path) {
            include.git
        } else {
            include.protected
        };
        return (!ticked).then_some(KeptReason::Protected);
    }
    None
}

/// A path inside (or naming) a `.git` folder.
#[cfg(feature = "mutation")]
fn is_git_history_path(path: &str) -> bool {
    path.replace('\\', "/")
        .to_ascii_lowercase()
        .split('/')
        .any(|part| part == ".git")
}

/// One folder the scan keeps as one item, as the Delete dialog shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteUnlistedFolder {
    /// Project-relative, `\` separators.
    pub path: String,
    /// `rebuildable` (tools usually rebuild it), `git` (the project's
    /// history) or `never` (`.ssh`: never listed or deleted).
    pub kind: String,
    /// The size the scan measured, when it did.
    pub scanned_bytes: Option<u64>,
    /// Listed and checked one by one in this check.
    pub included: bool,
    /// Code Hangar couldn't read everything inside it, so it stays as one
    /// item and nothing in it is deleted.
    pub unreadable: bool,
    /// When included: every file found inside it now (`files`,
    /// `found_bytes`), the ones among them that can join the list
    /// (`eligible_files`, `bytes`; private, protected and shared files stay),
    /// and the links inside it (never followed or deleted).
    pub files: u64,
    pub bytes: u64,
    pub links: u64,
    #[serde(default)]
    pub eligible_files: u64,
    #[serde(default)]
    pub found_bytes: u64,
    /// When included: each file was read one by one to check it now. False
    /// for the counts-only check before "Back up, then delete" makes its
    /// backup (every file is read before anything is deleted).
    #[serde(default)]
    pub inspected: bool,
    /// Ticked, but it stays whole: `sharedCache` (a shared cache other
    /// programs use, which is listed only with its own tick) or
    /// `otherProject` (it holds another project Code Hangar lists, or lies
    /// inside one) or `gitRepo` (a folder inside has its own Git history).
    /// `None` otherwise.
    #[serde(default)]
    pub kept_whole: Option<String>,
}

/// `mutation_delete_check` result (`DeleteCheck` in types.ts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCheck {
    pub preview_id: Option<String>,
    pub digest: Option<String>,
    pub mode: String,
    pub expires_at: Option<String>,
    pub needs_backup: bool,
    pub ready: DeleteReady,
    pub kept: Vec<DeleteReasonGroup>,
    pub drives: Vec<DeleteDrive>,
    pub folder_would_empty: bool,
    pub backup: Option<DeleteBackupCoverage>,
    pub blocker: Option<DeleteBlocker>,
    /// Links (junctions, symbolic links, other reparse points), cloud-synced
    /// entries, and the files that stay because of them, each by path,
    /// sorted. A link is never followed or deleted; a file a link points to
    /// stays (`linkTarget`), and when a link's target couldn't be read every
    /// other file in the list stays (`besideUnreadLink`). The folders
    /// holding them stay too.
    pub staying_links: Vec<DeleteStayingLink>,
    pub staying_links_total: u64,
    /// The whole list stays because a link points to the folder being cleaned
    /// or above it (see [`DeleteLinkHold`]); `None` otherwise.
    #[serde(default)]
    pub link_hold: Option<DeleteLinkHold>,
    /// Every folder in the list the scan keeps as one item, and whether this
    /// check listed it (see [`UnlistedInclude`]).
    #[serde(default)]
    pub unlisted: Vec<DeleteUnlistedFolder>,
}

/// `mutation_delete_confirm` result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteGrant {
    pub grant: String,
    pub expires_at: String,
}

/// Server-owned facts for the native question before any Review & clean grant.
#[cfg(feature = "mutation")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteNativeFacts {
    pub preview_id: String,
    pub digest: String,
    pub mode: String,
    pub target_root: String,
    pub ready_files: u64,
    pub ready_bytes: u64,
    pub backup_id: Option<i64>,
    pub sample_paths: Vec<String>,
    /// How many of the files are private (credentials) the person ticked.
    pub private_files: u64,
    /// How many are protected (settings written by hand) the person ticked.
    pub protected_files: u64,
}

/// How many of `paths` are private files and how many protected ones (other
/// than Git history, which has its own tick and warning).
#[cfg(feature = "mutation")]
pub fn private_and_protected_counts<'a>(paths: impl IntoIterator<Item = &'a str>) -> (u64, u64) {
    let (mut private, mut protected) = (0u64, 0u64);
    for path in paths {
        if hangar_protect::is_sensitive_path(path) {
            private += 1;
        } else if crate::unlisted::is_hand_written_config(path)
            || (hangar_protect::protected_level_for_path(path).is_some()
                && !is_git_history_path(path))
        {
            protected += 1;
        }
    }
    (private, protected)
}

/// The sentence of a delete question about private and shared files: private
/// files stay unless the person ticked them, and then the question says how
/// many go (and, with a backup, that it holds them).
#[cfg(feature = "mutation")]
pub fn private_and_shared_sentence(
    private_files: u64,
    protected_files: u64,
    backup: bool,
) -> String {
    let mut sentence = String::new();
    if private_files > 0 {
        let files = if private_files == 1 { "file" } else { "files" };
        sentence.push_str(&format!(
            "You chose to include {private_files} private {files} (passwords, keys, credentials): they are deleted too."
        ));
        if backup {
            sentence.push_str(
                " The backup holds a copy of them, passwords and keys included: keep it somewhere safe.",
            );
        }
        sentence.push(' ');
    }
    if protected_files > 0 {
        let files = if protected_files == 1 {
            "file"
        } else {
            "files"
        };
        sentence.push_str(&format!(
            "You chose to include {protected_files} protected {files} (settings written by hand): they are deleted too. "
        ));
    }
    if private_files == 0 && protected_files == 0 {
        sentence.push_str("Private files and shared files always stay.");
    } else {
        sentence.push_str("Shared files always stay.");
    }
    sentence
}

#[cfg(feature = "mutation")]
fn native_dialog_safe_text(value: &str) -> String {
    hangar_core::question_text::question_safe_text(value)
}

#[cfg(feature = "mutation")]
fn native_dialog_safe_bounded(value: &str, max_chars: usize) -> String {
    let safe = native_dialog_safe_text(value);
    if safe.chars().count() <= max_chars {
        return safe;
    }
    let keep = max_chars.saturating_sub(1);
    let mut bounded: String = safe.chars().take(keep).collect();
    bounded.push('…');
    bounded
}

/// Exact bounded text for the destructive confirmation of one reviewed list.
/// Every field comes from the retained backend preview.
#[cfg(feature = "mutation")]
fn native_review_delete_confirmation_message(facts: &DeleteNativeFacts) -> String {
    use std::fmt::Write;

    // The three ways, each with its own fixed safety sentence.
    let (question, consequence) = match facts.mode.as_str() {
        "noBackup" => (
            "Delete these files permanently, with no backup?",
            "Code Hangar keeps no copy, and they can't be restored.",
        ),
        "backupThenDelete" => (
            "Delete these files now that their backup is made?",
            "The backup stays, so you can copy files back from it. The originals are deleted. To get a file back you copy it from the backup folder yourself: Code Hangar doesn't put it back for you. Code Hangar checks the backup again before deleting.",
        ),
        "recycleBin" => (
            "Send these files to the Recycle Bin?",
            "You can restore them from the Recycle Bin until it's emptied. The space is freed only when the Recycle Bin is emptied.",
        ),
        _ => (
            "Delete these files?",
            "Code Hangar doesn't know this way of deleting, so it will refuse it.",
        ),
    };
    let mut message = format!(
        "{question}\n\nProject folder: {}\nFiles: {}\nSize: {}",
        native_dialog_safe_bounded(&facts.target_root, 320),
        facts.ready_files,
        crate::format_bytes_for_message(facts.ready_bytes),
    );
    if let Some(backup_id) = facts.backup_id {
        // The number the backup's own success message showed ("Backup #17 done").
        let _ = write!(message, "\nBackup: #{backup_id}, made for this delete");
    }
    let _ = write!(
        message,
        "\n\nFiles (first {} of {}):",
        facts.sample_paths.len().min(5),
        facts.ready_files,
    );
    for path in facts.sample_paths.iter().take(5) {
        let _ = write!(message, "\n- {}", native_dialog_safe_bounded(path, 320));
    }
    let private = private_and_shared_sentence(
        facts.private_files,
        facts.protected_files,
        facts.backup_id.is_some(),
    );
    let _ = write!(
        message,
        "\n\n{consequence} {private}\n\nChoose Yes only if you checked the full list in Code Hangar. No leaves the files as they are."
    );
    message
}

/// The Windows title for one delete, naming the way the person chose.
#[cfg(all(feature = "mutation", windows))]
fn native_review_delete_title(facts: &DeleteNativeFacts) -> &'static str {
    match facts.mode.as_str() {
        "noBackup" => "Code Hangar: delete permanently, no backup?",
        "backupThenDelete" => "Code Hangar: delete after the backup?",
        "recycleBin" => "Code Hangar: send to the Recycle Bin?",
        _ => "Code Hangar: delete files?",
    }
}

#[cfg(all(feature = "mutation", windows))]
fn confirm_native_review_delete(facts: &DeleteNativeFacts) -> Result<bool, String> {
    // A test never shows a real Windows question on the desktop: reaching it is a test bug,
    // so the test fails here instead.
    if crate::native_question::questions_forbidden() {
        return Err(crate::native_question::test_refusal());
    }
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing was changed.".to_string()
    })?;
    let title = native_review_delete_title(facts);
    let base = native_review_delete_confirmation_message(facts);
    // A delete an AI app asked for: a quick Yes is asked again (`guarded_yes`).
    hangar_core::guarded_yes(|asked_again| {
        let text = if asked_again {
            format!("{base}\n\n{}", hangar_core::QUICK_YES_AGAIN)
        } else {
            base.clone()
        };
        crate::native_question::ask_yes_no(title, &text)?
            .ok_or_else(|| "Windows couldn't show the question. Nothing was changed.".to_string())
    })
}

#[cfg(all(feature = "mutation", not(windows)))]
fn confirm_native_review_delete(_facts: &DeleteNativeFacts) -> Result<bool, String> {
    Err("Native confirmation is available only on Windows. Nothing was changed.".to_string())
}

#[cfg(all(test, feature = "mutation"))]
mod native_confirmation_tests {
    use super::*;

    #[test]
    fn final_delete_question_names_all_modes_and_bounds_adversarial_paths() {
        let long = "x".repeat(2_000);
        let mut facts = DeleteNativeFacts {
            preview_id: "review".into(),
            digest: format!("v2:{}", "c".repeat(64)),
            mode: "noBackup".into(),
            target_root: format!("C:\\project\\{long}\nspoof"),
            ready_files: 5,
            ready_bytes: 4096,
            backup_id: None,
            sample_paths: (0..5)
                .map(|index| format!("C:\\project\\{index}\u{202E}-{long}"))
                .collect(),
            private_files: 0,
            protected_files: 0,
        };
        let no_backup = native_review_delete_confirmation_message(&facts);
        assert!(no_backup.contains("Delete these files permanently, with no backup?"));
        assert!(no_backup.contains("they can't be restored"));
        assert!(!no_backup.contains(&facts.digest));
        assert!(no_backup.contains("Files: 5"));
        assert!(no_backup.contains("Size: 4.0 KB"));
        assert!(no_backup.contains("Private files and shared files always stay."));
        assert!(no_backup.contains("\\u{202E}"));
        assert!(!no_backup.contains('\u{202E}'));
        assert!(!no_backup.contains("\nspoof"));
        assert!(no_backup.contains("No leaves the files as they are."));
        assert!(
            no_backup.chars().count() < 4_000,
            "question must stay bounded"
        );

        facts.mode = "backupThenDelete".into();
        facts.backup_id = Some(17);
        let after_backup = native_review_delete_confirmation_message(&facts);
        assert!(after_backup.contains("Backup: #17, made for this delete"));
        assert!(after_backup.contains("The backup stays"));
        assert!(after_backup.contains("you copy it from the backup folder yourself"));
        facts.mode = "recycleBin".into();
        let recycle = native_review_delete_confirmation_message(&facts);
        assert!(recycle.contains("Send these files to the Recycle Bin?"));
        assert!(recycle.contains("until it's emptied"));
    }

    #[cfg(windows)]
    #[test]
    fn a_test_never_opens_the_windows_delete_question() {
        let facts = DeleteNativeFacts {
            preview_id: "review".into(),
            digest: format!("v2:{}", "c".repeat(64)),
            mode: "recycleBin".into(),
            target_root: "C:\\project".into(),
            ready_files: 1,
            ready_bytes: 1,
            backup_id: None,
            sample_paths: vec!["C:\\project\\a.txt".into()],
            private_files: 0,
            protected_files: 0,
        };
        let refused = confirm_native_review_delete(&facts).unwrap_err();
        assert!(refused.contains("A test reached a real Windows question"));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBackupRef {
    pub id: i64,
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeletePutBack {
    pub item: String,
    pub count: u64,
}

/// Recycle Bin only: entries Windows sent with a folder that weren't in the
/// reviewed list. `examples` holds at most 8 names, each the last path
/// segment only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteUnreviewedSent {
    pub count: u64,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteDriveFreed {
    pub drive: String,
    pub freed_bytes: u64,
}

/// `mutation_delete_start` result (`DeleteSummary` in types.ts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSummary {
    pub operation_id: i64,
    pub mode: String,
    pub done_files: u64,
    pub done_bytes: u64,
    pub recycle_items: Option<u64>,
    pub kept: Vec<DeleteReasonGroup>,
    pub failed: Vec<DeleteReasonGroup>,
    pub stopped: bool,
    pub outcome_unknown: bool,
    /// The checked folder is empty (or gone) after the delete.
    pub folder_empty: bool,
    /// The checked folder itself was removed: its path now reads as not
    /// found. Only ever true together with `folder_empty`.
    pub folder_removed: bool,
    pub freed_by_drive: Vec<DeleteDriveFreed>,
    pub backup: Option<DeleteBackupRef>,
    pub put_back: Option<DeletePutBack>,
    /// Files the run never reached (Stop, or Code Hangar's own stop). They are
    /// still in the project.
    #[serde(default)]
    pub not_reached: u64,
    /// Recycle Bin only: what Windows also sent with a folder item.
    #[serde(default)]
    pub unreviewed_sent: Option<DeleteUnreviewedSent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupFolderRefusal {
    pub code: String,
    pub message: String,
}

/// `mutation_backup_folder_check` result (`BackupFolderCheck` in types.ts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupFolderCheck {
    pub ok: bool,
    pub same_drive: bool,
    pub drive: String,
    pub free_bytes: u64,
    pub needed_bytes: u64,
    pub refusal: Option<BackupFolderRefusal>,
}

/// One row of `mutation_recycle_status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleStatusRow {
    pub status: String,
    pub count: u64,
}

/// The sentence every command returns in a build without file actions.
#[cfg(not(feature = "mutation"))]
const NOT_IN_THIS_VERSION: &str = "This version of Code Hangar doesn't include file actions.";

#[cfg(not(feature = "mutation"))]
mod unavailable {
    use super::*;
    use crate::AppState;
    use hangar_core::OperationPlan;

    pub fn mutation_delete_check(
        _state: &AppState,
        _plan: OperationPlan,
        _mode: String,
        _backup_id: Option<i64>,
    ) -> Result<DeleteCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_delete_check_with(
        _state: &AppState,
        _plan: OperationPlan,
        _mode: String,
        _backup_id: Option<i64>,
        _past_link_hold: bool,
    ) -> Result<DeleteCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_delete_check_including(
        _state: &AppState,
        _plan: OperationPlan,
        _mode: String,
        _backup_id: Option<i64>,
        _past_link_hold: bool,
        _include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mutation_delete_check_including_approval_capability(
        _state: &AppState,
        _plan: OperationPlan,
        _mode: String,
        _backup_id: Option<i64>,
        _past_link_hold: bool,
        _approval_capability: Option<LinkHoldApprovalCapability>,
        _include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_delete_confirm(
        _state: &AppState,
        _preview_id: String,
        _digest: String,
        _mode: String,
        _shown_count: u64,
        _acknowledged: bool,
    ) -> Result<DeleteGrant, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_delete_start(
        _state: &AppState,
        _grant: String,
        _preview_id: String,
        _digest: String,
        _mode: String,
    ) -> Result<DeleteSummary, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_backup_folder_check(
        _plan: OperationPlan,
        _destination: String,
    ) -> Result<BackupFolderCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_backup_folder_check_with(
        _plan: OperationPlan,
        _destination: String,
        _unlisted_bytes: u64,
    ) -> Result<BackupFolderCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_backup_folder_check_for(
        _state: &AppState,
        _plan: OperationPlan,
        _destination: String,
        _unlisted_bytes: u64,
    ) -> Result<BackupFolderCheck, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_backup_folder_reveal(_state: &AppState, _backup_id: i64) -> Result<(), String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_recycle_bin_open() -> Result<(), String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }

    pub fn mutation_recycle_status(
        _state: &AppState,
        _operation_id: i64,
    ) -> Result<Vec<RecycleStatusRow>, String> {
        Err(NOT_IN_THIS_VERSION.to_string())
    }
}

#[cfg(not(feature = "mutation"))]
pub use unavailable::*;

/// The strict core build has no file actions: every delete command answers
/// with the same plain sentence and touches nothing.
#[cfg(all(test, not(feature = "mutation")))]
mod core_tests {
    use super::*;
    use crate::AppState;

    #[test]
    fn core_build_refuses_every_delete_command() {
        let state = AppState::memory().unwrap();
        let plan = crate::operation_plan_build(&state, 1, "Review".to_string(), None);
        if let Ok(plan) = plan {
            assert_eq!(
                mutation_delete_check(&state, plan.clone(), "noBackup".into(), None).unwrap_err(),
                NOT_IN_THIS_VERSION
            );
            assert_eq!(
                mutation_backup_folder_check(plan, "D:\\Backups".into()).unwrap_err(),
                NOT_IN_THIS_VERSION
            );
        }
        assert_eq!(
            mutation_delete_confirm(
                &state,
                "id".into(),
                "v2:x".into(),
                "noBackup".into(),
                1,
                true
            )
            .unwrap_err(),
            NOT_IN_THIS_VERSION
        );
        assert_eq!(
            mutation_delete_start(
                &state,
                "g".into(),
                "id".into(),
                "v2:x".into(),
                "noBackup".into()
            )
            .unwrap_err(),
            NOT_IN_THIS_VERSION
        );
        assert_eq!(
            mutation_backup_folder_reveal(&state, 1).unwrap_err(),
            NOT_IN_THIS_VERSION
        );
        assert_eq!(
            mutation_recycle_bin_open().unwrap_err(),
            NOT_IN_THIS_VERSION
        );
        assert_eq!(
            mutation_recycle_status(&state, 1).unwrap_err(),
            NOT_IN_THIS_VERSION
        );
    }
}

#[cfg(feature = "mutation")]
pub use flow::*;

#[cfg(feature = "mutation")]
pub(crate) use flow::{
    kept_by_name, list_for_backup, listed_backup_items, review_delete_activity, ReviewDeleteStore,
};

#[cfg(feature = "mutation")]
mod flow {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use chrono::Utc;
    use hangar_core::OperationPlan;
    use hangar_db::DbError;
    use hangar_mutation::{
        DirectLocalPathPresence, KeptReason, MutationPhase, MutationWatcher, RecycleDriveState,
        ReviewDeleteMode, ReviewDeletePreview, SilentWatcher, RECYCLE_MODE_READY,
        REVIEW_DELETE_MAX_OBJECTS, REVIEW_DELETE_PREVIEW_TTL_SECONDS,
    };
    use rusqlite::OptionalExtension;

    use super::*;
    use crate::unlisted::{self, DeleteRoom, ListError};
    use crate::{
        backup_coverage, count_noun, ensure_no_pending_recovery, fresh_plan_checked,
        mutation_exclusive_guard, prove_cleanup_root_absent_or_empty, to_message, AppState,
        PlanRefusal, PlanRefusalCode, ProtectedPolicy, INTERNAL_LOCK_ERROR,
    };

    /// How long a reviewed list and its grant stay valid.
    const REVIEW_TTL: Duration = Duration::from_secs(REVIEW_DELETE_PREVIEW_TTL_SECONDS);

    /// At most this many names per reason group, each the last path segment.
    const MAX_EXAMPLES: usize = 8;

    /// At most this many staying links are listed by path in one check;
    /// `staying_links_total` always counts every one.
    pub(crate) const MAX_STAYING_LINKS: usize = 10_000;

    pub(crate) const EXAMPLE_PROJECT_REFUSAL: &str =
        "Example projects aren't real folders, so there's nothing to delete. Nothing changed.";
    pub(crate) const REVIEW_GONE: &str = "This check is more than 5 minutes old or was replaced by a newer one. Nothing was deleted. Press Check again.";
    pub(crate) const GRANT_USED_OR_EXPIRED: &str = "Code Hangar needs a new confirmation for this delete: the last one was already used, has expired or was for another list. Nothing was deleted. Press Check again.";
    pub(crate) const COUNT_MISMATCH: &str = "The number of files you confirmed doesn't match the checked list, so nothing was deleted. Press Check again.";
    pub(crate) const RECYCLE_NOT_OFFERED: &str =
        "Code Hangar isn't offering the Recycle Bin for these files. Nothing was sent.";
    pub(crate) const LINKS_CHANGED: &str = "A link in this folder changed since the check, so what it keeps may be different now. Nothing was deleted. Press Check again.";
    pub(crate) const BACKUP_NO_LONGER_COVERS: &str = "The backup made for this check no longer covers every file, so nothing was deleted. Press Check again, then back up again.";
    #[cfg(feature = "agent_automation")]
    pub(crate) const LINK_HOLD_NATIVE_REQUIRED: &str = "Windows must confirm this local link-hold decision before Code Hangar can check past it. Nothing was deleted. Review the link warning and choose again.";
    #[cfg(feature = "agent_automation")]
    pub(crate) const LINK_HOLD_CAPABILITY_GONE: &str = "Your choice about the link no longer applies to this check. Nothing was deleted. Look at the link warning and choose again.";
    #[cfg(feature = "agent_automation")]
    const LINK_HOLD_NATIVE_CANCELLED: &str =
        "Local link-hold approval was cancelled in Windows. Nothing was deleted or approved.";

    /// The one outstanding reviewed list, held in memory only. A new check
    /// replaces it; confirm reads it; start takes it by compare-and-set.
    #[derive(Clone, Default)]
    pub(crate) struct ReviewDeleteStore {
        inner: Arc<Mutex<Option<StoredReview>>>,
        /// "Back up, then delete" asks Windows once, before the backup, for
        /// both steps. The Yes is held here for the delete, bound to the
        /// backup it made and the exact files of the check it named. One use.
        preapproval: Arc<Mutex<Option<DeletePreapproval>>>,
    }

    /// The Yes to "Back up, then delete", held for its delete: the target,
    /// the backup the Yes started and [`crate::delete_set_digest`] of the
    /// exact files read when Windows asked.
    struct DeletePreapproval {
        target_node_id: i64,
        files_digest: String,
        backup_id: i64,
        created: Instant,
    }

    /// What a held "Back up, then delete" Yes says about one delete.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Preapproval {
        /// None held: the delete asks its own Windows question.
        None,
        /// Held, and this check lists exactly the files it was given for.
        Matches,
        /// Held, but the files changed, the backup is another or it is old.
        Differs,
    }

    #[derive(Clone)]
    struct StoredReview {
        preview: ReviewDeletePreview,
        plan: OperationPlan,
        created: Instant,
        /// Set by a successful confirm; start passes it to the engine.
        acknowledged: bool,
        /// The list was checked past its link hold: the link subject it was
        /// checked with (every link that held it and where each pointed) and
        /// the pass key of the local approval it needs. Confirm and start read
        /// the links again and need exactly this subject; start uses the approval.
        link_pass: Option<(String, String)>,
        /// The ticked folders the list took files from and the other
        /// projects' roots its check read. Confirm and start read the roots
        /// again: a project added since that one of those folders holds, or
        /// lies inside, refuses the list.
        listed_from: Option<unlisted::ListedFrom>,
    }

    impl StoredReview {
        fn expired(&self) -> bool {
            self.created.elapsed() >= REVIEW_TTL
        }

        fn matches(&self, preview_id: &str, digest: &str, mode: ReviewDeleteMode) -> bool {
            self.preview.preview_id == preview_id
                && self.preview.digest == digest
                && self.preview.mode == mode
                && !self.expired()
        }
    }

    impl ReviewDeleteStore {
        fn put(
            &self,
            preview: ReviewDeletePreview,
            plan: OperationPlan,
            link_pass: Option<(String, String)>,
            listed_from: Option<unlisted::ListedFrom>,
        ) {
            // A held Yes lives only as long as the check of its own backup.
            {
                let mut held = self.preapproval_lock();
                if held
                    .as_ref()
                    .is_some_and(|held| preview.backup_id != Some(held.backup_id))
                {
                    *held = None;
                }
            }
            *self.lock() = Some(StoredReview {
                preview,
                plan,
                created: Instant::now(),
                acknowledged: false,
                link_pass,
                listed_from,
            });
        }

        /// Drop whatever list is held (a blocked or empty check stores nothing).
        /// A held "Back up, then delete" Yes stays: the check made right after
        /// that backup is exactly the one it answers. It is still spent on first
        /// use, dropped by a check of another backup (`put`), by the next backup
        /// start, and refused once old or when the files differ.
        fn clear(&self) {
            *self.lock() = None;
        }

        fn peek(
            &self,
            preview_id: &str,
            digest: &str,
            mode: ReviewDeleteMode,
        ) -> Option<StoredReview> {
            let mut slot = self.lock();
            if slot.as_ref().is_some_and(StoredReview::expired) {
                *slot = None;
            }
            slot.as_ref()
                .filter(|stored| stored.matches(preview_id, digest, mode))
                .cloned()
        }

        fn set_acknowledged(&self, preview_id: &str, digest: &str, acknowledged: bool) -> bool {
            let mut slot = self.lock();
            match slot.as_mut() {
                Some(stored)
                    if stored.preview.preview_id == preview_id
                        && stored.preview.digest == digest
                        && !stored.expired() =>
                {
                    stored.acknowledged = acknowledged;
                    true
                }
                _ => false,
            }
        }

        /// Compare-and-set consume: the list leaves the store only when it is
        /// still the exact one confirmed.
        fn take(
            &self,
            preview_id: &str,
            digest: &str,
            mode: ReviewDeleteMode,
        ) -> Option<StoredReview> {
            let mut slot = self.lock();
            if slot
                .as_ref()
                .is_some_and(|stored| stored.matches(preview_id, digest, mode))
            {
                slot.take()
            } else {
                None
            }
        }

        fn preapprove(&self, target_node_id: i64, files_digest: String, backup_id: i64) {
            *self.preapproval_lock() = Some(DeletePreapproval {
                target_node_id,
                files_digest,
                backup_id,
                created: Instant::now(),
            });
        }

        fn forget_preapproval(&self) {
            *self.preapproval_lock() = None;
        }

        /// Consumes the held Yes whatever the outcome. It matches only a check
        /// of the same target, made with that very backup, listing exactly the
        /// files (path, identity, size, time and content) read when Windows
        /// asked. That every listed file has a verified copy with the same
        /// content is checked by the confirm and the start themselves.
        fn take_preapproval_for(&self, preview: &ReviewDeletePreview) -> Preapproval {
            let Some(held) = self.preapproval_lock().take() else {
                return Preapproval::None;
            };
            let matches = held.created.elapsed() < REVIEW_TTL
                && preview.mode == ReviewDeleteMode::BackupThenDelete
                && preview.target_node_id == held.target_node_id
                && preview.backup_id == Some(held.backup_id)
                && !preview.ready.is_empty()
                && crate::delete_set_digest(
                    preview
                        .ready
                        .iter()
                        .map(|file| (file.path.as_path(), &file.stamp, file.blake3.as_str())),
                ) == held.files_digest;
            if matches {
                Preapproval::Matches
            } else {
                Preapproval::Differs
            }
        }

        fn preapproval_lock(&self) -> std::sync::MutexGuard<'_, Option<DeletePreapproval>> {
            self.preapproval.lock().unwrap_or_else(|poisoned| {
                let mut guard = poisoned.into_inner();
                *guard = None;
                guard
            })
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, Option<StoredReview>> {
            // A poisoned slot holds nothing trustworthy; recover the guard and
            // let the caller treat the list as gone.
            self.inner.lock().unwrap_or_else(|poisoned| {
                let mut guard = poisoned.into_inner();
                *guard = None;
                guard
            })
        }

        #[cfg(test)]
        pub(crate) fn age_for_test(&self, by: Duration) {
            if let Some(stored) = self.lock().as_mut() {
                stored.created = stored.created.checked_sub(by).unwrap_or(stored.created);
            }
        }

        #[cfg(test)]
        pub(crate) fn holds_list(&self) -> bool {
            self.lock().is_some()
        }
    }

    /// "Send to the Recycle Bin" is offered (`RECYCLE_MODE_READY`). Were it
    /// switched off, every drive
    /// would read `notOffered`, the card would be hidden, and check, confirm
    /// and start would refuse the mode before anything is read or spent.
    fn recycle_offered() -> bool {
        RECYCLE_MODE_READY
    }

    /// A temporary look deletes only with "Back up, then delete": a folder outside the
    /// projects always keeps a copy in Recovery.
    pub(crate) const LOOK_BACKUP_ONLY: &str = "This folder isn't in your projects, so Code Hangar deletes in it only with Back up, then delete, which keeps a copy in Recovery. Nothing was deleted. To delete another way, right-click it and choose Show in File Explorer, and delete it there.";

    fn look_mode_refused(
        conn: &rusqlite::Connection,
        plan: &OperationPlan,
        mode: ReviewDeleteMode,
    ) -> Result<bool, DbError> {
        Ok(mode != ReviewDeleteMode::BackupThenDelete
            && hangar_db::temporary_look_root(conn, plan.target.project_id)?.is_some())
    }

    fn parse_mode(mode: &str) -> Result<ReviewDeleteMode, String> {
        ReviewDeleteMode::parse(mode).ok_or_else(|| {
            "Code Hangar doesn't know that way of deleting. Nothing was deleted.".to_string()
        })
    }

    fn is_example_plan(plan: &OperationPlan) -> bool {
        plan.target.path.trim_start().starts_with("fixture://")
    }

    fn expires_at(from_now: Duration) -> String {
        let at = Utc::now()
            + chrono::Duration::from_std(from_now).unwrap_or_else(|_| chrono::Duration::zero());
        at.to_rfc3339()
    }

    /// The last path segment only: nothing longer ever reaches the screen.
    pub(crate) fn last_segment(path: &Path) -> String {
        path.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string())
    }

    /// `C:` for a drive-letter path (with or without the `\\?\` prefix).
    pub(crate) fn display_drive(path: &Path) -> String {
        let text = path.to_string_lossy();
        let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
        let bytes = text.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            format!("{}:", (bytes[0] as char).to_ascii_uppercase())
        } else {
            String::new()
        }
    }

    fn group_by_reason<'a>(
        entries: impl IntoIterator<Item = (&'a str, &'a Path)>,
    ) -> Vec<DeleteReasonGroup> {
        let mut groups: BTreeMap<&'a str, (u64, Vec<String>)> = BTreeMap::new();
        for (reason, path) in entries {
            let group = groups.entry(reason).or_default();
            group.0 += 1;
            if group.1.len() < MAX_EXAMPLES {
                group.1.push(last_segment(path));
            }
        }
        groups
            .into_iter()
            .map(|(reason, (count, examples))| DeleteReasonGroup {
                reason: reason.to_string(),
                count,
                examples,
            })
            .collect()
    }

    fn blocked(mode: ReviewDeleteMode, code: &str, message: String) -> DeleteCheck {
        DeleteCheck {
            preview_id: None,
            digest: None,
            mode: mode.as_str().to_string(),
            expires_at: None,
            needs_backup: false,
            ready: DeleteReady::default(),
            kept: Vec::new(),
            drives: Vec::new(),
            folder_would_empty: false,
            backup: None,
            blocker: Some(DeleteBlocker {
                code: code.to_string(),
                message,
            }),
            staying_links: Vec::new(),
            staying_links_total: 0,
            link_hold: None,
            unlisted: Vec::new(),
        }
    }

    /// Every kept link, cloud-synced entry and entry reached through one, by
    /// project-relative path with `\` separators, sorted; at most
    /// [`MAX_STAYING_LINKS`] listed, all counted.
    pub(crate) fn staying_links<'a>(
        entries: impl IntoIterator<Item = (KeptReason, &'a str)>,
    ) -> (Vec<DeleteStayingLink>, u64) {
        let mut links: Vec<DeleteStayingLink> = entries
            .into_iter()
            .filter(|(reason, _)| reason.is_link())
            .map(|(reason, relative)| DeleteStayingLink {
                path: relative.replace('/', "\\"),
                kind: reason.as_str().to_string(),
            })
            .collect();
        links.sort_by(|left, right| left.path.cmp(&right.path));
        let total = links.len() as u64;
        links.truncate(MAX_STAYING_LINKS);
        (links, total)
    }

    /// The blocker a plan refusal shows in the Delete dialog.
    fn blocker_for(mode: ReviewDeleteMode, refusal: PlanRefusal) -> Result<DeleteCheck, String> {
        let (code, message) = match refusal.code {
            PlanRefusalCode::OutOfDate => (
                "outOfDate",
                "Files changed since the cleanup check, so nothing was deleted. Press Check again."
                    .to_string(),
            ),
            PlanRefusalCode::LinkCheckRunning => (
                "linkCheckRunning",
                "Wait for the link check to finish, then press Check again. Nothing was deleted."
                    .to_string(),
            ),
            PlanRefusalCode::NotFullyScanned => (
                "notFullyScanned",
                "Some folders weren't fully scanned. Re-scan the project, then press Check again."
                    .to_string(),
            ),
            PlanRefusalCode::LinksOrCloud => {
                let mut parts = Vec::new();
                if refusal.links > 0 {
                    parts.push(count_noun(refusal.links, "link", "links"));
                }
                if refusal.cloud > 0 {
                    parts.push(format!(
                        "{} synced by a cloud service such as OneDrive",
                        count_noun(refusal.cloud, "file", "files")
                    ));
                }
                (
                    "linksOrCloud",
                    format!(
                        "Code Hangar won't delete this list: it contains {}. Nothing changed.",
                        parts.join(" and ")
                    ),
                )
            }
            PlanRefusalCode::UnlistedTooBig => ("unlistedTooBig", to_message(refusal.error)),
            // Anything else is not a state the dialog can explain with a
            // blocker; the refusal's own sentence is returned as the error.
            PlanRefusalCode::Other => return Err(to_message(refusal.error)),
        };
        Ok(blocked(mode, code, message))
    }

    fn backup_folder(
        conn: &rusqlite::Connection,
        backup_id: i64,
    ) -> Result<Option<String>, DbError> {
        conn.query_row(
            "SELECT destination FROM backup WHERE id = ?1",
            [backup_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(DbError::from)
    }

    /// True once the backup was deleted in Recovery (its delete finished).
    fn backup_deleted(conn: &rusqlite::Connection, backup_id: i64) -> Result<bool, DbError> {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM backup_deletion WHERE backup_id = ?1 AND status = 'deleted')",
            [backup_id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(DbError::from)
    }

    /// Past actions stop offering "Open backup folder" once the backup is
    /// deleted; a delete that didn't finish may have left the folder, so it counts as there.
    #[test]
    fn a_backup_counts_as_deleted_only_once_its_delete_finished() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        hangar_mutation::ensure_journal_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
             VALUES (1, 'standard', 'D:\\b1', 'D:\\b1\\m.json', 1, 1, '2026-09-25T00:00:00Z'),
                    (2, 'standard', 'D:\\b2', 'D:\\b2\\m.json', 1, 1, '2026-09-25T00:00:00Z'),
                    (3, 'standard', 'D:\\b3', 'D:\\b3\\m.json', 1, 1, '2026-09-25T00:00:00Z');
             INSERT INTO backup_deletion(backup_id, status, started_at)
             VALUES (1, 'deleted', '2026-09-25T00:00:00Z'),
                    (2, 'partial', '2026-09-25T00:00:00Z');",
        )
        .unwrap();
        assert!(backup_deleted(&conn, 1).unwrap());
        assert!(!backup_deleted(&conn, 2).unwrap());
        assert!(!backup_deleted(&conn, 3).unwrap());
    }

    /// Recycle Bin facts for every drive, whatever the mode. While the mode
    /// isn't offered, every drive reads `notOffered` and the card is hidden.
    fn recycle_facts_for(
        drives: &[hangar_mutation::RecycleDrivePreview],
        drive: &str,
    ) -> RecycleBinDriveFacts {
        let not_offered = RecycleBinDriveFacts {
            state: RecycleDriveState::NotOffered.as_str().to_string(),
            limit_bytes: None,
            used_bytes: None,
            older_bytes: None,
        };
        if !recycle_offered() {
            return not_offered;
        }
        drives
            .iter()
            .find(|facts| facts.drive == drive)
            .map(|facts| RecycleBinDriveFacts {
                state: facts.state.as_str().to_string(),
                limit_bytes: facts.limit_bytes,
                used_bytes: facts.used_bytes,
                older_bytes: facts.older_bytes,
            })
            .unwrap_or(not_offered)
    }

    fn check_from_preview(
        preview: &ReviewDeletePreview,
        backup: Option<DeleteBackupCoverage>,
        stored: bool,
        link_hold: Option<DeleteLinkHold>,
        unlisted: Vec<DeleteUnlistedFolder>,
    ) -> DeleteCheck {
        let mode = preview.mode;
        let files = preview.ready.len() as u64;
        let folders = folders_below(
            &preview.target_root,
            preview.ready.iter().map(|file| file.path.as_path()),
        );
        let mut drive_bytes: BTreeMap<String, u64> = BTreeMap::new();
        for file in &preview.ready {
            let bytes = drive_bytes.entry(display_drive(&file.path)).or_default();
            *bytes = bytes.saturating_add(file.stamp.bytes);
        }
        for kept in &preview.kept {
            drive_bytes.entry(display_drive(&kept.path)).or_default();
        }
        // The Recycle Bin's per-drive state is reported whatever the mode, so
        // the dialog can show or disable that card before it is picked.
        let recycle_drives = if mode == ReviewDeleteMode::RecycleBin || !recycle_offered() {
            preview.recycle_drives.clone()
        } else {
            let facts = hangar_mutation::NativeRecycleFacts::new(&preview.target_root);
            hangar_mutation::preview_recycle(&preview.ready, &preview.target_root, &facts).drives
        };
        let (staying_links, staying_links_total) = staying_links(
            preview
                .kept
                .iter()
                .map(|kept| (kept.reason, kept.relative.as_str())),
        );
        let drives = drive_bytes
            .into_iter()
            .map(|(drive, bytes)| DeleteDrive {
                recycle_bin: Some(recycle_facts_for(&recycle_drives, &drive)),
                freed_bytes: if mode == ReviewDeleteMode::RecycleBin {
                    0
                } else {
                    bytes
                },
                drive,
            })
            .collect();
        DeleteCheck {
            preview_id: stored.then(|| preview.preview_id.clone()),
            digest: stored.then(|| preview.digest.clone()),
            mode: mode.as_str().to_string(),
            expires_at: stored.then(|| expires_at(REVIEW_TTL)),
            needs_backup: false,
            ready: DeleteReady {
                files,
                folders,
                bytes: preview.ready_bytes(),
                items: if mode == ReviewDeleteMode::RecycleBin {
                    preview.recycle_items.len() as u64
                } else {
                    files
                },
            },
            kept: group_by_reason(
                preview
                    .kept
                    .iter()
                    .map(|kept| (kept.reason.as_str(), kept.path.as_path())),
            ),
            drives,
            folder_would_empty: preview.folder_would_empty,
            backup,
            blocker: None,
            staying_links,
            staying_links_total,
            link_hold,
            unlisted,
        }
    }

    /// Review one cleanup check for one delete mode. Read-only: nothing is
    /// journaled or changed, and the reviewed list is held in memory only.
    pub fn mutation_delete_check(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
    ) -> Result<DeleteCheck, String> {
        mutation_delete_check_with(state, plan, mode, backup_id, false)
    }

    /// The whole list stays: a link points to this folder or above it. The
    /// Local edition's answer to any request to delete past such a link.
    #[cfg(not(feature = "agent_automation"))]
    const LINK_HOLD_STAYS: &str = "A link in this folder points back to it, or to a folder that holds it, so every file here stays. Nothing was deleted.";
    #[cfg(feature = "agent_automation")]
    const LINK_HOLD_CHANGED: &str = "The links in this folder changed, or one of them can't be read any more, so every file here stays. Nothing was deleted. Review the link warning and choose again.";
    #[cfg(feature = "agent_automation")]
    const LINK_HOLD_NO_APPROVAL: &str = "Every file here stays: there is no recent local approval for this exact list, or it was already used. Nothing was deleted. Review the link warning and choose again.";

    /// A capability consumed before native Yes whose full context matched
    /// again afterward, waiting for the completed check to be accepted.
    /// Keeping this separate from the wire capability makes every error, Stop
    /// and late plan revalidation drop it without recording or renewing an
    /// approval.
    struct LocalApprovalToRecord {
        #[cfg(feature = "agent_automation")]
        generation: crate::link_hold::PendingLinkHoldGeneration,
        #[cfg(feature = "agent_automation")]
        key: String,
        #[cfg(feature = "agent_automation")]
        subject: String,
        #[cfg(feature = "agent_automation")]
        list: String,
        #[cfg(feature = "agent_automation")]
        outward: crate::link_hold::OutwardLinks,
        #[cfg(feature = "agent_automation")]
        links: u32,
    }

    impl LocalApprovalToRecord {
        fn commit(self, state: &AppState) -> Result<(), String> {
            #[cfg(feature = "agent_automation")]
            {
                let approvals = &state.link_hold_approvals;
                let recorded = state.link_hold_approval_capabilities.commit_if_current(
                    &self.generation,
                    || {
                        approvals.record_local_approval_from(
                            &self.key,
                            &self.subject,
                            &self.list,
                            self.outward,
                            self.links,
                        );
                    },
                );
                if !recorded {
                    return Err(LINK_HOLD_CAPABILITY_GONE.to_string());
                }
            }
            #[cfg(not(feature = "agent_automation"))]
            let _ = state;
            Ok(())
        }
    }

    /// The pass a request to delete past the link hold may use: the link
    /// subject and the pass key of a recorded, unexpired local human approval
    /// for this exact list (its files as `gathered` read them) and way to
    /// delete. The approval is created only by the local delete-check path;
    /// model answers are stored elsewhere and never read here.
    fn link_pass_for(
        state: &AppState,
        hold: &crate::link_hold::LinkHold,
        gathered: &crate::PlanItems,
        mode: ReviewDeleteMode,
        backup_id: Option<i64>,
        pending_approval: Option<&crate::link_hold::PendingLinkHoldApproval>,
        include: UnlistedInclude,
    ) -> Result<(String, String, Option<LocalApprovalToRecord>), Box<DeleteCheck>> {
        #[cfg(not(feature = "agent_automation"))]
        {
            let _ = (state, hold, gathered, backup_id, pending_approval, include);
            Err(Box::new(blocked(
                mode,
                "linkHold",
                LINK_HOLD_STAYS.to_string(),
            )))
        }
        #[cfg(feature = "agent_automation")]
        {
            let Some(subject) = hold.subject.clone().filter(|_| !hold.is_empty()) else {
                return Err(Box::new(blocked(
                    mode,
                    "linkHoldChanged",
                    LINK_HOLD_CHANGED.to_string(),
                )));
            };
            let plan = &gathered.current_plan;
            let key = crate::link_hold::pass_key(
                plan.target.node_id,
                &plan.target_fingerprint,
                mode.as_str(),
                &subject,
                include,
            );
            let (context, outward) =
                match link_approval_context(state, hold, gathered, mode, backup_id, include) {
                    Ok(context) => context,
                    Err(()) => {
                        return Err(Box::new(blocked(
                            mode,
                            "linkHoldChanged",
                            LINK_HOLD_CHANGED.to_string(),
                        )))
                    }
                };
            // A capability is spent before the check begins. Only a byte-for-byte
            // match with the freshly rebuilt context can turn native Yes into
            // an approval. A post-backup check can only use the
            // approval already claimed by, and bound to, that backup.
            let approval_to_record = if let Some(pending) = pending_approval {
                if backup_id.is_some()
                    || !state
                        .link_hold_approval_capabilities
                        .pending_fits_current(pending, &context)
                {
                    return Err(Box::new(blocked(
                        mode,
                        "linkHoldNoApproval",
                        LINK_HOLD_NO_APPROVAL.to_string(),
                    )));
                }
                Some(LocalApprovalToRecord {
                    generation: pending.generation(),
                    key: key.clone(),
                    subject: subject.clone(),
                    list: context.list.clone(),
                    outward,
                    links: u32::try_from(hold.links.len()).unwrap_or(u32::MAX),
                })
            } else {
                None
            };
            if approval_to_record.is_none()
                && !state
                    .link_hold_approvals
                    .has_pass_for(&key, &subject, &context.list, backup_id)
            {
                return Err(Box::new(blocked(
                    mode,
                    "linkHoldNoApproval",
                    LINK_HOLD_NO_APPROVAL.to_string(),
                )));
            }
            Ok((subject, key, approval_to_record))
        }
    }

    #[cfg(feature = "agent_automation")]
    fn link_approval_context(
        state: &AppState,
        hold: &crate::link_hold::LinkHold,
        gathered: &crate::PlanItems,
        mode: ReviewDeleteMode,
        backup_id: Option<i64>,
        include: UnlistedInclude,
    ) -> Result<
        (
            crate::link_hold::LinkHoldApprovalContext,
            crate::link_hold::OutwardLinks,
        ),
        (),
    > {
        let subject = hold
            .subject
            .clone()
            .filter(|_| !hold.is_empty())
            .ok_or(())?;
        let plan = &gathered.current_plan;
        let kept: Vec<hangar_mutation::ReviewDeleteKept> = gathered
            .links
            .iter()
            .map(|link| hangar_mutation::ReviewDeleteKept {
                path: link.source.clone(),
                relative: link.relative.clone(),
                reason: link.reason,
            })
            .collect();
        let project_root = state
            .db()
            .and_then(|db| {
                db.project_path(plan.target.project_id)
                    .map_err(crate::to_message)
                    .map(|path| path.map(PathBuf::from))
            })
            .map_err(|_| ())?;
        let outward = crate::link_hold::OutwardLinks::read(project_root.as_deref(), &kept);
        let (list, list_files) = crate::link_hold::plan_items_list_identity(gathered);
        let held_link_samples = hold
            .links
            .iter()
            .take(5)
            .map(|link| DeleteHeldLink {
                path: link.relative.clone(),
                target: link.target.to_string_lossy().to_string(),
                levels_above: link.levels_above as u64,
            })
            .collect();
        let context = crate::link_hold::LinkHoldApprovalContext {
            target_node_id: plan.target.node_id,
            target_fingerprint: plan.target_fingerprint.clone(),
            target_path: crate::review_evidence::path_key(Path::new(&plan.target.path)),
            mode: mode.as_str().to_string(),
            backup_id,
            include: include.key(),
            subject,
            list,
            list_files,
            held_links: hold.links.len() as u64,
            held_link_samples,
            outward_digest: outward.digest(),
        };
        Ok((context, outward))
    }

    /// The link hold of a gathered list and, when the person asked to delete
    /// past it, the pass it may use. A request that can't be honoured returns
    /// the check to show instead (the whole list stays).
    #[allow(clippy::type_complexity)]
    fn link_hold_and_pass(
        state: &AppState,
        gathered: &crate::PlanItems,
        mode: ReviewDeleteMode,
        backup_id: Option<i64>,
        past_link_hold: bool,
        pending_approval: Option<&crate::link_hold::PendingLinkHoldApproval>,
        include: UnlistedInclude,
    ) -> Result<
        (
            crate::link_hold::LinkHold,
            Option<(String, String)>,
            Option<crate::link_hold::LinkHoldApprovalContext>,
            Option<LocalApprovalToRecord>,
        ),
        Box<DeleteCheck>,
    > {
        let links: Vec<hangar_mutation::ReviewDeleteKept> = gathered
            .links
            .iter()
            .map(|link| hangar_mutation::ReviewDeleteKept {
                path: link.source.clone(),
                relative: link.relative.clone(),
                reason: link.reason,
            })
            .collect();
        let target_root = PathBuf::from(&gathered.current_plan.target.path);
        let hold = crate::link_hold::LinkHold::read(&target_root, &links);
        if !past_link_hold {
            #[cfg(feature = "agent_automation")]
            let context = if backup_id.is_none() && hold.subject.is_some() && !hold.is_empty() {
                Some(
                    link_approval_context(state, &hold, gathered, mode, backup_id, include)
                        .map_err(|()| {
                            Box::new(blocked(
                                mode,
                                "linkHoldChanged",
                                LINK_HOLD_CHANGED.to_string(),
                            ))
                        })?
                        .0,
                )
            } else {
                None
            };
            return Ok((
                hold,
                None,
                #[cfg(feature = "agent_automation")]
                context,
                #[cfg(not(feature = "agent_automation"))]
                None,
                None,
            ));
        }
        let (subject, key, approval_to_record) = link_pass_for(
            state,
            &hold,
            gathered,
            mode,
            backup_id,
            pending_approval,
            include,
        )?;
        Ok((hold, Some((subject, key)), None, approval_to_record))
    }

    /// What the Delete dialog shows about a link hold.
    fn link_hold_wire(
        hold: &crate::link_hold::LinkHold,
        passed: bool,
        approval_capability: Option<LinkHoldApprovalCapability>,
    ) -> Option<DeleteLinkHold> {
        if hold.is_empty() {
            return None;
        }
        Some(DeleteLinkHold {
            links: hold
                .links
                .iter()
                .take(crate::link_hold::MAX_HELD_LINKS)
                .map(|link| DeleteHeldLink {
                    path: link.relative.clone(),
                    target: link.target.to_string_lossy().to_string(),
                    levels_above: link.levels_above as u64,
                })
                .collect(),
            links_total: hold.links.len() as u64,
            unread: hold.unread as u64,
            passable: hold.subject.is_some(),
            passed,
            approval_capability,
        })
    }

    /// [`mutation_delete_check`], optionally past the list's link hold
    /// (`past_link_hold`: an existing native-confirmed local approval may be
    /// reused; AI Connector only). The backend records that local decision
    /// separately from optional model advice and binds it to this exact list,
    /// target, fingerprint, way to delete and links.
    pub fn mutation_delete_check_with(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
    ) -> Result<DeleteCheck, String> {
        mutation_delete_check_including(
            state,
            plan,
            mode,
            backup_id,
            past_link_hold,
            UnlistedInclude::default(),
        )
    }

    /// [`mutation_delete_check_with`], also listing the folders the scan keeps
    /// as one item that the person ticked (`include`): their files join the checked list, read one by
    /// one like any other, and the links inside them join the link hold. The
    /// check reports every such folder in `unlisted`, ticked or not.
    ///
    /// Listing a ticked folder and reading its files can take minutes, so such
    /// a check runs in three steps:
    ///
    /// 1. With the file-action lock held for writing and Code Hangar's list
    ///    open: the plan again, its own files and what the listing needs.
    /// 2. With the lock held only for reading and the list closed: the
    ///    listing, each file read, and the reviewed list (each file read
    ///    again). A scan can run and save meanwhile; no backup, move or delete
    ///    can start. Each step shows like a backup's (`mutation_progress_status`),
    ///    and `mutation_cancel_current` stops it at the next entry or file:
    ///    the check then answers `stopped` and nothing is recorded.
    /// 3. With the lock held for writing again and the list open: the plan and
    ///    the other projects' roots must still be what step 1 read, and only
    ///    then is the reviewed list recorded.
    ///
    /// A check with nothing ticked to list runs as one step, as before. Either
    /// way, confirm and start read the plan and the kept links again (and,
    /// for a list with ticked folders, the other projects' roots), and the
    /// engine reads each file's identity and BLAKE3 again before deleting it.
    pub fn mutation_delete_check_including(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
        include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        mutation_delete_check_including_inner(
            state,
            plan,
            mode,
            backup_id,
            past_link_hold,
            None,
            include,
        )
    }

    /// Legacy-safe public entry point for a renderer-supplied capability. A
    /// wire capability can never record a local decision by itself: it is
    /// consumed and refused. The desktop command uses
    /// [`mutation_delete_check_including_native_approval`], whose native
    /// Windows question is inside this API boundary.
    #[allow(clippy::too_many_arguments)]
    pub fn mutation_delete_check_including_approval_capability(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
        approval_capability: Option<LinkHoldApprovalCapability>,
        include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        if let Some(capability) = approval_capability {
            #[cfg(feature = "agent_automation")]
            {
                // Spend before refusing, so a direct API/IPC attempt cannot
                // replay the same capability through the native command path.
                let _ = state.link_hold_approval_capabilities.take(&capability);
                return Err(LINK_HOLD_NATIVE_REQUIRED.to_string());
            }
            #[cfg(not(feature = "agent_automation"))]
            {
                let _ = capability;
                return Err(
                    "This version of Code Hangar cannot approve deletion past a link hold. Nothing was deleted."
                        .to_string(),
                );
            }
        }
        mutation_delete_check_including_inner(
            state,
            plan,
            mode,
            backup_id,
            past_link_hold,
            None,
            include,
        )
    }

    /// Consume the opaque wire capability before opening the native Windows
    /// question. This helper is private so no public Rust caller can obtain a
    /// post-question continuation and skip the question.
    #[cfg(feature = "agent_automation")]
    fn mutation_delete_link_hold_native_approval_begin(
        state: &AppState,
        capability: LinkHoldApprovalCapability,
    ) -> Result<LinkHoldNativeApproval, String> {
        let pending = state
            .link_hold_approval_capabilities
            .take(&capability)
            .ok_or_else(|| LINK_HOLD_CAPABILITY_GONE.to_string())?;
        let facts = pending.native_facts();
        Ok(LinkHoldNativeApproval { facts, pending })
    }

    /// Continue one consumed link-hold capability after the native Windows
    /// question answered Yes. Kept private with its continuation so production
    /// callers cannot invoke the post-Yes half directly.
    #[cfg(feature = "agent_automation")]
    #[allow(clippy::too_many_arguments)]
    fn mutation_delete_check_including_after_native_yes(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
        native_approval: LinkHoldNativeApproval,
        include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        mutation_delete_check_including_inner(
            state,
            plan,
            mode,
            backup_id,
            past_link_hold,
            Some(native_approval.pending),
            include,
        )
    }

    /// Consume one exact capability, ask Windows with No as the default, and
    /// only after an actual Yes perform the fresh full-context check. The
    /// consumed continuation never leaves this function or this crate's
    /// private implementation.
    pub fn mutation_delete_check_including_native_approval(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
        capability: LinkHoldApprovalCapability,
        include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        #[cfg(feature = "agent_automation")]
        {
            // Spend before parsing, waiting, asking, or returning any error.
            let native_approval =
                mutation_delete_link_hold_native_approval_begin(state, capability)?;
            if !past_link_hold {
                return Err("A local link-hold capability is valid only for a check past that hold. Nothing was deleted.".to_string());
            }
            if !crate::link_hold::confirm_native_link_hold(native_approval.facts())? {
                return Err(LINK_HOLD_NATIVE_CANCELLED.to_string());
            }
            mutation_delete_check_including_after_native_yes(
                state,
                plan,
                mode,
                backup_id,
                true,
                native_approval,
                include,
            )
        }
        #[cfg(not(feature = "agent_automation"))]
        {
            let _ = (
                state,
                plan,
                mode,
                backup_id,
                past_link_hold,
                capability,
                include,
            );
            Err(
                "This version of Code Hangar cannot approve deletion past a link hold. Nothing was deleted."
                    .to_string(),
            )
        }
    }

    /// Test-only stand-in for an actual native Yes. Production builds expose
    /// no API that turns a wire capability into a continuation without the
    /// default-No Windows question above.
    #[cfg(all(test, feature = "agent_automation"))]
    pub(crate) fn mutation_delete_check_including_after_native_yes_for_test(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
        capability: LinkHoldApprovalCapability,
        include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        let native_approval = mutation_delete_link_hold_native_approval_begin(state, capability)?;
        mutation_delete_check_including_after_native_yes(
            state,
            plan,
            mode,
            backup_id,
            past_link_hold,
            native_approval,
            include,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn mutation_delete_check_including_inner(
        state: &AppState,
        plan: OperationPlan,
        mode: String,
        backup_id: Option<i64>,
        past_link_hold: bool,
        pending_approval: Option<crate::link_hold::PendingLinkHoldApproval>,
        include: UnlistedInclude,
    ) -> Result<DeleteCheck, String> {
        #[cfg(not(feature = "agent_automation"))]
        if pending_approval.is_some() {
            return Err(
                "This version of Code Hangar cannot approve deletion past a link hold. Nothing was deleted."
                    .to_string(),
            );
        }
        let mode = parse_mode(&mode)?;
        if pending_approval.is_some() && !past_link_hold {
            return Err(
                "A local link-hold capability is valid only for a check past that hold. Nothing was deleted."
                    .to_string(),
            );
        }
        if is_example_plan(&plan) {
            return Err(EXAMPLE_PROJECT_REFUSAL.to_string());
        }
        if mode != ReviewDeleteMode::BackupThenDelete
            && state
                .db()?
                .temporary_look_root_of(plan.target.project_id)
                .map_err(to_message)?
                .is_some()
        {
            return Err(LOOK_BACKUP_ONLY.to_string());
        }
        // Any earlier list is gone the moment a new check starts, so a stale
        // list can never be confirmed after a blocked re-check.
        state.review_delete.clear();
        let gate = match state.inventory_mutation_gate.try_write() {
            Ok(gate) => gate,
            Err(std::sync::TryLockError::WouldBlock) => {
                return Ok(blocked(
                    mode,
                    "busy",
                    "Wait for the current action to finish, then press Check again.".to_string(),
                ))
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(INTERNAL_LOCK_ERROR.to_string())
            }
        };
        crate::start_over::ensure_not_waiting_to_start_over(state)?;
        let way = CheckWay {
            mode,
            backup_id,
            past_link_hold,
            pending_approval,
            include,
        };
        let Gathered {
            mut items,
            pending,
            backup,
        } = match state
            .db()?
            .with_recovery_writer(|conn| gather(conn, &plan, &way))
            .map_err(to_message)?
        {
            Gathering::Answer(answer) => return *answer,
            Gathering::Ready(gathered) => *gathered,
        };
        if let Some(pending) = pending {
            if pending.needs_listing(include) {
                drop(gate);
                return listed_check(state, &plan, &way, items, pending, backup);
            }
            // Nothing ticked to list: every such folder is only reported.
            match unlisted::list(
                &pending.folders,
                include,
                way.inspect(),
                &pending.other_roots,
            ) {
                Ok(listed) => unlisted::merge(&mut items, &pending, listed),
                Err(error) => return Ok(blocked(mode, "unlistedTooBig", error.message())),
            }
        }
        // The rest runs under the same lock, as one step.
        match finish(state, &way, items, backup, &SilentWatcher)? {
            Finished::Answer {
                check,
                approval_to_record,
            } => {
                if let Some(approval) = approval_to_record {
                    approval.commit(state)?;
                }
                Ok(check)
            }
            Finished::Stopped => Ok(stopped(mode)),
            Finished::Review {
                check,
                store,
                approval_to_record,
            } => {
                if let Some(approval) = approval_to_record {
                    approval.commit(state)?;
                }
                if let Some((preview, current, pass)) = store.map(|parts| *parts) {
                    state.review_delete.put(preview, current, pass, None);
                }
                Ok(check)
            }
        }
    }

    /// One check's way to delete, and what the person asked for with it.
    struct CheckWay {
        mode: ReviewDeleteMode,
        backup_id: Option<i64>,
        past_link_hold: bool,
        /// A capability already spent at command entry. It can record one
        /// local approval only after the full freshly gathered context matches.
        pending_approval: Option<crate::link_hold::PendingLinkHoldApproval>,
        include: UnlistedInclude,
    }

    impl CheckWay {
        /// Past a link hold, "Back up, then delete" after its backup needs the
        /// local approval that backup claimed and bound to itself.
        fn pass_backup(&self) -> Option<i64> {
            self.backup_id
                .filter(|_| self.mode == ReviewDeleteMode::BackupThenDelete)
        }

        fn needs_backup(&self) -> bool {
            self.mode == ReviewDeleteMode::BackupThenDelete && self.backup_id.is_none()
        }

        fn recycle_not_offered(&self) -> bool {
            self.mode == ReviewDeleteMode::RecycleBin && !recycle_offered()
        }

        /// "Back up, then delete" before its backup, and "Send to the Recycle
        /// Bin" while that mode isn't offered: counts from the plan only, no
        /// hashing, and nothing is held. The Recycle Bin check reports every
        /// drive as notOffered (the card stays hidden) and has no list to
        /// confirm.
        fn counts_only(&self) -> bool {
            self.needs_backup() || self.recycle_not_offered()
        }

        /// Each file is read through one no-follow handle (identity, size,
        /// time and BLAKE3).
        fn inspect(&self) -> bool {
            !self.counts_only()
        }
    }

    /// "Back up, then delete" after its backup: that backup, verified, and
    /// its folder.
    struct LoadedBackup {
        id: i64,
        folder: String,
        verified: hangar_mutation::VerifiedBackup,
    }

    /// What a check read while Code Hangar's list was open.
    struct Gathered {
        items: crate::PlanItems,
        /// What listing the folders the scan keeps as one item needs.
        pending: Option<unlisted::Pending>,
        backup: Option<LoadedBackup>,
    }

    enum Gathering {
        /// The check's answer already (a refusal): nothing more is read.
        Answer(Box<Result<DeleteCheck, String>>),
        Ready(Box<Gathered>),
    }

    fn recovery_pending(mode: ReviewDeleteMode) -> DeleteCheck {
        blocked(
            mode,
            "recoveryPending",
            "An earlier action didn't finish. Decide what to do with it first. Nothing was deleted."
                .to_string(),
        )
    }

    /// The answer to a check the person stopped: nothing it gathered is kept.
    fn stopped(mode: ReviewDeleteMode) -> DeleteCheck {
        blocked(mode, "stopped", unlisted::STOPPED.to_string())
    }

    /// Step 1, with Code Hangar's list open: the plan again, its own files
    /// (read one by one unless counts only), what listing the folders the
    /// scan keeps as one item needs, and the backup of "Back up, then delete".
    fn gather(
        conn: &mut rusqlite::Connection,
        plan: &OperationPlan,
        way: &CheckWay,
    ) -> Result<Gathering, DbError> {
        hangar_mutation::ensure_journal_schema(conn)
            .map_err(|err| DbError::FileRead(err.to_string()))?;
        if ensure_no_pending_recovery(conn).is_err() {
            return Ok(Gathering::Answer(Box::new(Ok(recovery_pending(way.mode)))));
        }
        let (items, pending) = match crate::concrete_items_before_unlisted(
            conn,
            plan,
            ProtectedPolicy::Keep,
            way.inspect(),
            way.include,
        ) {
            Ok(found) => found,
            Err(refusal) => return Ok(Gathering::Answer(Box::new(blocker_for(way.mode, refusal)))),
        };
        let backup = match way.backup_id {
            Some(id) if way.mode == ReviewDeleteMode::BackupThenDelete => {
                let verified = hangar_mutation::load_verified_backup(conn, id)
                    .map_err(|err| DbError::Message(err.to_string()))?;
                let folder = backup_folder(conn, id)?.unwrap_or_default();
                Some(LoadedBackup {
                    id,
                    folder,
                    verified,
                })
            }
            _ => None,
        };
        Ok(Gathering::Ready(Box::new(Gathered {
            items,
            pending,
            backup,
        })))
    }

    /// The most files one delete takes (lowered by some tests).
    fn max_delete_objects() -> u64 {
        #[cfg(test)]
        if let Some(max) = TEST_MAX_DELETE_OBJECTS.with(std::cell::Cell::get) {
            return max;
        }
        u64::from(REVIEW_DELETE_MAX_OBJECTS)
    }

    #[cfg(test)]
    thread_local! {
        /// A lower bound on the files one delete takes, for one test thread.
        pub(crate) static TEST_MAX_DELETE_OBJECTS: std::cell::Cell<Option<u64>> =
            const { std::cell::Cell::new(None) };
    }

    /// Steps 2 and 3 of a check that lists ticked folders (see
    /// [`mutation_delete_check_including`]). Nothing is recorded unless the
    /// whole check ran and the plan is still the one step 1 read.
    fn listed_check(
        state: &AppState,
        plan: &OperationPlan,
        way: &CheckWay,
        mut items: crate::PlanItems,
        pending: unlisted::Pending,
        backup: Option<LoadedBackup>,
    ) -> Result<DeleteCheck, String> {
        let mode = way.mode;
        let most = max_delete_objects();
        // The check's own files are already more than one delete takes:
        // nothing needs listing to say so.
        if items.items.len() as u64 > most {
            return Ok(too_many(mode));
        }
        // Step 2: the file-action lock for reading only, Code Hangar's list
        // closed. Every backup, move and delete takes the lock for writing,
        // so the progress slot is this check's until it ends.
        let reading = state
            .inventory_mutation_gate
            .read()
            .map_err(|_| INTERNAL_LOCK_ERROR.to_string())?;
        let watcher = state
            .mutation_progress
            .begin(MutationPhase::List.as_str(), 0);
        let room = DeleteRoom {
            left: most.saturating_sub(items.items.len() as u64),
            most,
        };
        let listed = match unlisted::list_watched(
            &pending.folders,
            way.include,
            way.inspect(),
            &pending.other_roots,
            Some(room),
            &watcher,
        ) {
            Ok(listed) => listed,
            Err(ListError::Stopped) => return Ok(stopped(mode)),
            Err(error) => return Ok(blocked(mode, "unlistedTooBig", error.message())),
        };
        unlisted::merge(&mut items, &pending, listed);
        let (check, store, approval_to_record) = match finish(state, way, items, backup, &watcher)?
        {
            Finished::Answer {
                check,
                approval_to_record,
            } => {
                if let Some(approval) = approval_to_record {
                    approval.commit(state)?;
                }
                return Ok(check);
            }
            Finished::Stopped => return Ok(stopped(mode)),
            Finished::Review {
                check,
                store,
                approval_to_record,
            } => (check, store, approval_to_record),
        };
        let Some((preview, _, pass)) = store.map(|parts| *parts) else {
            if let Some(approval) = approval_to_record {
                approval.commit(state)?;
            }
            return Ok(check);
        };
        drop(reading);
        // Step 3: the lock for writing again and Code Hangar's list open, only
        // to make sure the check still stands and to record it.
        let Some(gate) = write_lock_after_listing(state, &watcher)? else {
            return Ok(stopped(mode));
        };
        let answer = record(
            state,
            plan,
            &pending,
            &watcher,
            mode,
            RecordInput {
                preview,
                pass,
                check,
                approval_to_record,
            },
        );
        // The progress slot is released while the lock still keeps every
        // backup, move and delete (which claim it too) from starting.
        drop(watcher);
        drop(gate);
        answer
    }

    /// Step 3, under the file-action lock held for writing: the plan and the
    /// other projects' roots are still what step 1 read, so the reviewed list
    /// is recorded. Otherwise, or after a Stop, nothing is.
    struct RecordInput {
        preview: ReviewDeletePreview,
        pass: Option<(String, String)>,
        check: DeleteCheck,
        approval_to_record: Option<LocalApprovalToRecord>,
    }

    fn record(
        state: &AppState,
        plan: &OperationPlan,
        pending: &unlisted::Pending,
        watcher: &dyn MutationWatcher,
        mode: ReviewDeleteMode,
        input: RecordInput,
    ) -> Result<DeleteCheck, String> {
        let RecordInput {
            preview,
            pass,
            check,
            approval_to_record,
        } = input;
        crate::start_over::ensure_not_waiting_to_start_over(state)?;
        let still = state
            .db()?
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                if ensure_no_pending_recovery(conn).is_err() {
                    return Ok(Err(Ok(recovery_pending(mode))));
                }
                let current = match fresh_plan_checked(conn, plan) {
                    Ok(current) => current,
                    Err(refusal) => return Ok(Err(blocker_for(mode, refusal))),
                };
                // A project added meanwhile could keep a listed folder whole.
                if crate::other_project_roots(conn, pending.project_id)? != pending.other_roots {
                    return Ok(Err(blocker_for(
                        mode,
                        PlanRefusal::new(
                            PlanRefusalCode::OutOfDate,
                            DbError::Message(String::new()),
                        ),
                    )));
                }
                Ok(Ok(current))
            })
            .map_err(to_message)?;
        let current = match still {
            Ok(current) => current,
            Err(answer) => return answer,
        };
        // A stop pressed while the check was being made sure of still counts.
        if watcher.cancelled() {
            return Ok(stopped(mode));
        }
        // Confirm and start read the other projects' roots again.
        let listed_from = unlisted::ListedFrom::of(pending, &check.unlisted);
        // The 5 minutes start now, when the list is held.
        let mut check = check;
        if check.expires_at.is_some() {
            check.expires_at = Some(expires_at(REVIEW_TTL));
        }
        if let Some(approval) = approval_to_record {
            approval.commit(state)?;
        }
        state.review_delete.put(preview, current, pass, listed_from);
        Ok(check)
    }

    /// A project added to Code Hangar's list since the check holds a ticked
    /// folder the list took files from, is one, or lies inside one: the
    /// check would keep that folder whole now.
    pub(crate) const PROJECT_ADDED_OVER_LIST: &str = "A folder you included holds a project added to Code Hangar's list since the check, or is inside one, so nothing was deleted. Press Check again.";

    /// Whether a project added since the check overlaps the ticked folders
    /// the list took files from ([`unlisted::ListedFrom::overlapped_by`]).
    fn project_added_over(
        conn: &rusqlite::Connection,
        listed: &unlisted::ListedFrom,
    ) -> Result<bool, DbError> {
        Ok(listed.overlapped_by(&crate::other_project_roots(conn, listed.project_id)?))
    }

    /// The file-action lock for writing again after a listing. A scan that
    /// started meanwhile holds it for reading: wait for it to finish, and give
    /// up (`None`) when the person presses Stop.
    fn write_lock_after_listing<'a>(
        state: &'a AppState,
        watcher: &dyn MutationWatcher,
    ) -> Result<Option<std::sync::RwLockWriteGuard<'a, ()>>, String> {
        loop {
            match state.inventory_mutation_gate.try_write() {
                Ok(gate) => return Ok(Some(gate)),
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(INTERNAL_LOCK_ERROR.to_string())
                }
                Err(std::sync::TryLockError::WouldBlock) if watcher.cancelled() => return Ok(None),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
            }
        }
    }

    /// Why a file stays by its name alone, read now, whatever Code Hangar's
    /// list recorded when it was scanned (the names that count can change
    /// between scans): never deletable (`.ssh`), or private (`.env.local`,
    /// `.npmrc`, `id_ed25519`, ...) unless private files were ticked. `.git`
    /// files are left to the Git tick.
    pub(crate) fn kept_by_name(path: &Path, include: UnlistedInclude) -> Option<KeptReason> {
        let text = path.to_string_lossy();
        let private = hangar_protect::is_sensitive_path(&text);
        if hangar_protect::is_strong_protected_path(&text) {
            // Never deletable, whatever is ticked.
            Some(if private {
                KeptReason::Private
            } else {
                KeptReason::Protected
            })
        } else if private && !include.private {
            Some(KeptReason::Private)
        } else {
            None
        }
    }

    /// Every candidate of a check, however it was found (Code Hangar's list,
    /// or a ticked folder listed now), is read by name once more right
    /// before the list is made: one private by its name stays, reported as
    /// such, and is never a candidate.
    fn keep_private_by_name(gathered: &mut crate::PlanItems) {
        let items = std::mem::take(&mut gathered.items);
        let include = gathered.include;
        for item in items {
            match kept_by_name(&item.source, include) {
                Some(reason) => gathered.kept.push(crate::PlanKeptItem {
                    source: item.source,
                    relative: item.relative,
                    reason,
                }),
                None => gathered.items.push(item),
            }
        }
    }

    /// "Back up, then delete" with folders kept as one item ticked: what the
    /// backup covers, gathered the way the check gathers it, before the
    /// backup itself runs under the file-action lock (lib.rs).
    pub(crate) struct ListedForBackup {
        items: crate::PlanItems,
        pending: unlisted::Pending,
        /// The progress slot the listing claimed, carried on into the backup
        /// so a Stop pressed meanwhile is never lost. `None` when nothing
        /// needed listing and the lock was never let go.
        watcher: Option<crate::mutation_progress::MutationRunWatcher>,
    }

    /// The answer of a backup stopped before anything was copied.
    fn backup_stopped() -> String {
        DbError::OperationCancelled(hangar_mutation::BackupError::StoppedBeforeCopying.to_string())
            .to_string()
    }

    /// The plan changed while the ticked folders were listed for a backup.
    const PLAN_CHANGED_BEFORE_BACKUP: &str = "Files changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.";

    /// Steps 1 and 2 of the backup of "Back up, then delete" with folders
    /// kept as one item ticked, like a check's (see
    /// [`mutation_delete_check_including`]): the plan's own files with the
    /// lock held for writing and the list open; then the ticked folders
    /// listed and read with the lock held only for reading, the list closed,
    /// progress shown and Stop read at each entry and file. A stop copies and
    /// records nothing. Returns the lock held for writing again (the backup
    /// runs under it) and what to back up; `None` falls back to gathering it
    /// all under the lock.
    #[allow(clippy::type_complexity)]
    pub(crate) fn list_for_backup<'a>(
        state: &'a AppState,
        plan: &OperationPlan,
        include: UnlistedInclude,
        gate: std::sync::RwLockWriteGuard<'a, ()>,
    ) -> Result<(std::sync::RwLockWriteGuard<'a, ()>, Option<ListedForBackup>), String> {
        let (mut items, pending) = state
            .db()?
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                ensure_no_pending_recovery(conn)?;
                crate::concrete_items_before_unlisted(
                    conn,
                    plan,
                    ProtectedPolicy::Keep,
                    true,
                    include,
                )
                .map_err(|refusal| refusal.error)
            })
            .map_err(to_message)?;
        let Some(pending) = pending else {
            return Ok((gate, None));
        };
        if !pending.needs_listing(include) {
            // Nothing ticked to list: every such folder is only reported.
            let listed = unlisted::list(&pending.folders, include, true, &pending.other_roots)
                .map_err(|error| error.message())?;
            unlisted::merge(&mut items, &pending, listed);
            let listed = ListedForBackup {
                items,
                pending,
                watcher: None,
            };
            return Ok((gate, Some(listed)));
        }
        drop(gate);
        let reading = state
            .inventory_mutation_gate
            .read()
            .map_err(|_| INTERNAL_LOCK_ERROR.to_string())?;
        let watcher = state
            .mutation_progress
            .begin(MutationPhase::List.as_str(), 0);
        let most = max_delete_objects();
        let room = DeleteRoom {
            left: most.saturating_sub(items.items.len() as u64),
            most,
        };
        let listed = match unlisted::list_watched(
            &pending.folders,
            include,
            true,
            &pending.other_roots,
            Some(room),
            &watcher,
        ) {
            Ok(listed) => listed,
            Err(ListError::Stopped) => return Err(backup_stopped()),
            Err(error) => return Err(error.message()),
        };
        unlisted::merge(&mut items, &pending, listed);
        drop(reading);
        let Some(gate) = write_lock_after_listing(state, &watcher)? else {
            return Err(backup_stopped());
        };
        // Under the lock again, as a check's step 3: a start over saved while
        // the lock was let go refuses the backup before anything is copied.
        crate::start_over::ensure_not_waiting_to_start_over(state)?;
        let listed = ListedForBackup {
            items,
            pending,
            watcher: Some(watcher),
        };
        Ok((gate, Some(listed)))
    }

    /// Step 3 of that backup, with the lock held for writing again and Code
    /// Hangar's list open: when the lock was let go to list, the plan and the
    /// other projects' roots must still be what step 1 read. A file private
    /// by its name is never backed up. Returns what to back up and the
    /// listing's progress slot, if it claimed one.
    #[allow(clippy::type_complexity)]
    pub(crate) fn listed_backup_items(
        conn: &rusqlite::Connection,
        plan: &OperationPlan,
        listed: ListedForBackup,
    ) -> Result<
        (
            crate::PlanItems,
            Option<crate::mutation_progress::MutationRunWatcher>,
        ),
        DbError,
    > {
        let ListedForBackup {
            mut items,
            pending,
            watcher,
        } = listed;
        if watcher.is_some() {
            items.current_plan = fresh_plan_checked(conn, plan).map_err(|refusal| refusal.error)?;
            if crate::other_project_roots(conn, pending.project_id)? != pending.other_roots {
                return Err(DbError::Message(PLAN_CHANGED_BEFORE_BACKUP.to_string()));
            }
        }
        keep_private_by_name(&mut items);
        Ok((items, watcher))
    }

    /// What finishing a check gave.
    enum Finished {
        /// Nothing to hold: a counts-only check, or a refusal.
        Answer {
            check: DeleteCheck,
            approval_to_record: Option<LocalApprovalToRecord>,
        },
        /// The person pressed Stop.
        Stopped,
        /// A reviewed list, and what to hold for confirm and start (`None`
        /// when there is nothing to confirm).
        Review {
            check: DeleteCheck,
            store: Option<Box<StoredParts>>,
            approval_to_record: Option<LocalApprovalToRecord>,
        },
    }

    /// What [`ReviewDeleteStore::put`] holds for one reviewed list.
    type StoredParts = (ReviewDeletePreview, OperationPlan, Option<(String, String)>);

    /// Everything after the listing: the link hold, the backup's coverage and
    /// the reviewed list, each file read again. Reads files, never Code
    /// Hangar's list. `watcher` sees each file read again and can stop it.
    fn finish(
        state: &AppState,
        way: &CheckWay,
        mut gathered: crate::PlanItems,
        backup: Option<LoadedBackup>,
        watcher: &dyn MutationWatcher,
    ) -> Result<Finished, String> {
        let mode = way.mode;
        keep_private_by_name(&mut gathered);
        if gathered.items.len() > REVIEW_DELETE_MAX_OBJECTS as usize {
            return Ok(Finished::Answer {
                check: too_many(mode),
                approval_to_record: None,
            });
        }
        let (hold, pass, approval_context, approval_to_record) = match link_hold_and_pass(
            state,
            &gathered,
            mode,
            way.pass_backup(),
            way.past_link_hold,
            way.pending_approval.as_ref(),
            way.include,
        ) {
            Ok(found) => found,
            Err(check) => {
                return Ok(Finished::Answer {
                    check: *check,
                    approval_to_record: None,
                })
            }
        };
        #[cfg(not(feature = "agent_automation"))]
        let _ = approval_context;
        if way.counts_only() {
            // What each kept link points to stays, exactly as the full check
            // will keep it (read without following).
            if !keep_link_targets(
                &mut gathered,
                pass.as_ref().map(|(subject, _)| subject.as_str()),
            ) {
                return Err(hangar_mutation::ReviewDeleteError::LinkHoldChanged.to_string());
            }
            #[cfg(feature = "agent_automation")]
            let approval_capability = approval_context
                .map(|context| state.link_hold_approval_capabilities.issue(context))
                .transpose()?;
            #[cfg(not(feature = "agent_automation"))]
            let approval_capability = None;
            let link_hold = link_hold_wire(&hold, pass.is_some(), approval_capability);
            let check = counts_only_check(way, gathered, link_hold);
            return Ok(Finished::Answer {
                check,
                approval_to_record,
            });
        }
        let current = gathered.current_plan;
        let unlisted = gathered.unlisted;
        // Private, protected and shared files stay, each by its full path (the
        // journal records it) and every one counted. So do links and
        // cloud-synced entries: never followed or deleted.
        let mut kept: Vec<hangar_mutation::ReviewDeleteKept> = gathered
            .kept
            .into_iter()
            .chain(gathered.shared)
            .chain(gathered.links)
            .map(|kept| hangar_mutation::ReviewDeleteKept {
                path: kept.source,
                relative: kept.relative,
                reason: kept.reason,
            })
            .collect();

        // "Back up, then delete": only files the verified backup
        // content-covers (same source identity and BLAKE3) can go.
        let coverage = backup
            .as_ref()
            .map(|loaded| (loaded.id, loaded.folder.clone()));
        let held_roots = std::mem::take(&mut gathered.held_roots);
        let mut candidates = Vec::with_capacity(gathered.items.len());
        for item in gathered.items {
            if mode == ReviewDeleteMode::BackupThenDelete {
                // The backup copies file contents only, so hidden extra
                // data would be lost: such a file stays.
                if item.has_extra_data {
                    kept.push(hangar_mutation::ReviewDeleteKept {
                        path: item.source,
                        relative: item.relative,
                        reason: KeptReason::ExtraData,
                    });
                    continue;
                }
                let covered = backup.as_ref().is_some_and(|loaded| {
                    backup_coverage(&loaded.verified, &item)
                        .is_ok_and(|(copy, _)| copy.blake3 == item.expected_source_hash)
                });
                if !covered {
                    kept.push(hangar_mutation::ReviewDeleteKept {
                        path: item.source,
                        relative: item.relative,
                        reason: KeptReason::NotInBackup,
                    });
                    continue;
                }
            }
            candidates.push(hangar_mutation::ReviewDeleteFile {
                path: item.source,
                relative: item.relative,
                stamp: item.expected_source_stamp,
                blake3: item.expected_source_hash,
                recycle_item: None,
            });
        }

        let target_root = PathBuf::from(&current.target.path);
        let native_facts = hangar_mutation::NativeRecycleFacts::new(&target_root);
        let facts: Option<&dyn hangar_mutation::RecycleFactsSource> =
            (mode == ReviewDeleteMode::RecycleBin && recycle_offered())
                .then_some(&native_facts as &dyn hangar_mutation::RecycleFactsSource);
        let request = hangar_mutation::ReviewDeletePreviewRequest {
            mode,
            target_node_id: current.target.node_id,
            target_fingerprint: &current.target_fingerprint,
            target_root: &target_root,
            backup_id: coverage.as_ref().map(|(id, _)| *id),
            candidates,
            kept,
            recycle_facts: facts,
            held_copies: Some(&held_roots),
        };
        // Past the link hold only with the pass bound to this list; the
        // preview re-reads the links and refuses any other one.
        let preview = match &pass {
            Some((subject, _)) => hangar_mutation::preview_review_delete_past_link_hold_watched(
                request, subject, watcher,
            ),
            None => hangar_mutation::preview_review_delete_watched(request, watcher),
        };
        let preview = match preview {
            Ok(preview) => preview,
            Err(hangar_mutation::ReviewDeleteError::Stopped) => return Ok(Finished::Stopped),
            Err(err) => return Err(err.to_string()),
        };
        if !preview.digest_matches() || preview.mode != mode {
            return Err(
                "Code Hangar couldn't prepare this delete. Nothing was deleted. Press Check again."
                    .to_string(),
            );
        }
        let backup_coverage = coverage.map(|(id, folder)| DeleteBackupCoverage {
            id,
            folder,
            covered_files: preview.ready.len() as u64,
        });
        let store = !preview.ready.is_empty() && preview.binding().is_ok();
        #[cfg(feature = "agent_automation")]
        let approval_capability = approval_context
            .map(|context| state.link_hold_approval_capabilities.issue(context))
            .transpose()?;
        #[cfg(not(feature = "agent_automation"))]
        let approval_capability = None;
        let mut check = check_from_preview(
            &preview,
            backup_coverage,
            store,
            link_hold_wire(&hold, pass.is_some(), approval_capability),
            unlisted,
        );
        // A folder kept as one item (node_modules, not ticked) isn't in the
        // list, but it stays, and so does the folder holding it.
        if !every_unlisted_folder_listed(&check.unlisted) {
            check.folder_would_empty = false;
        }
        Ok(Finished::Review {
            check,
            store: store.then(|| Box::new((preview, current, pass))),
            approval_to_record,
        })
    }

    /// The counts-only check: "Back up, then delete" before its backup, or
    /// "Send to the Recycle Bin" while it isn't offered. Nothing is held.
    fn counts_only_check(
        way: &CheckWay,
        gathered: crate::PlanItems,
        link_hold: Option<DeleteLinkHold>,
    ) -> DeleteCheck {
        let mode = way.mode;
        let files = gathered.items.len() as u64;
        let bytes = gathered.items.iter().fold(0u64, |total, item| {
            total.saturating_add(item.expected_source_stamp.bytes)
        });
        let folders = folders_below(
            Path::new(&gathered.current_plan.target.path),
            gathered.items.iter().map(|item| item.source.as_path()),
        );
        let kept: Vec<(&str, &Path)> = gathered
            .kept
            .iter()
            .chain(&gathered.shared)
            .chain(&gathered.links)
            .map(|kept| (kept.reason.as_str(), kept.source.as_path()))
            .collect();
        let (staying_links, staying_links_total) = staying_links(
            gathered
                .kept
                .iter()
                .chain(&gathered.links)
                .map(|kept| (kept.reason, kept.relative.as_str())),
        );
        let mut drive_bytes: BTreeMap<String, u64> = BTreeMap::new();
        for item in &gathered.items {
            let entry = drive_bytes.entry(display_drive(&item.source)).or_default();
            *entry = entry.saturating_add(item.expected_source_stamp.bytes);
        }
        // The first check of the dialog is this one (Back up, then delete,
        // before its backup): it reports every drive's Recycle Bin state too,
        // so the card is shown (or disabled with its reason) before it is
        // picked. Read-only.
        let recycle_drives = if recycle_offered() {
            let target_root = PathBuf::from(&gathered.current_plan.target.path);
            let files: Vec<hangar_mutation::ReviewDeleteFile> = gathered
                .items
                .iter()
                .map(|item| hangar_mutation::ReviewDeleteFile {
                    path: item.source.clone(),
                    relative: item.relative.clone(),
                    stamp: item.expected_source_stamp.clone(),
                    blake3: String::new(),
                    recycle_item: None,
                })
                .collect();
            let facts = hangar_mutation::NativeRecycleFacts::new(&target_root);
            hangar_mutation::preview_recycle(&files, &target_root, &facts).drives
        } else {
            Vec::new()
        };
        let recycle_not_offered = way.recycle_not_offered();
        // A list checked past a link hold is only as current as the local approval behind it:
        // the backup must claim that approval within RECORD_VALID_FOR, so the dialog shows
        // that limit and checks again when it is reached instead of refusing the backup later.
        let expires_at = link_hold
            .as_ref()
            .filter(|hold| hold.passed)
            .map(|_| expires_at(crate::link_hold::RECORD_VALID_FOR));
        DeleteCheck {
            preview_id: None,
            digest: None,
            mode: mode.as_str().to_string(),
            expires_at,
            needs_backup: way.needs_backup(),
            ready: DeleteReady {
                files,
                folders,
                bytes,
                items: files,
            },
            // A folder kept as one item (node_modules, not ticked) stays, and so does the folder holding it.
            folder_would_empty: files > 0
                && kept.is_empty()
                && every_unlisted_folder_listed(&gathered.unlisted),
            kept: group_by_reason(kept),
            drives: drive_bytes
                .into_iter()
                .map(|(drive, bytes)| DeleteDrive {
                    recycle_bin: Some(recycle_facts_for(&recycle_drives, &drive)),
                    freed_bytes: if recycle_not_offered { 0 } else { bytes },
                    drive,
                })
                .collect(),
            backup: None,
            blocker: None,
            staying_links,
            staying_links_total,
            link_hold,
            unlisted: gathered.unlisted.clone(),
        }
    }

    /// Every folder the scan keeps as one item was ticked and listed
    /// completely, so none of them stays as one item (unlisted.rs).
    fn every_unlisted_folder_listed(unlisted: &[DeleteUnlistedFolder]) -> bool {
        unlisted
            .iter()
            .all(|folder| folder.included && !folder.unreadable)
    }

    /// The counts-only check (before "Back up, then delete" makes its backup,
    /// or while the Recycle Bin isn't offered): the files a kept link points
    /// to stay, and a link whose target can't be read keeps its folder, the
    /// same way `preview_review_delete` keeps them in the full check. Read
    /// from each link's own data, without following it. `past_link_hold`
    /// passes the whole-list hold bound to that subject; false (nothing
    /// changed) when the links no longer match it.
    #[must_use]
    fn keep_link_targets(gathered: &mut crate::PlanItems, past_link_hold: Option<&str>) -> bool {
        let links: Vec<hangar_mutation::ReviewDeleteKept> = gathered
            .links
            .iter()
            .map(|link| hangar_mutation::ReviewDeleteKept {
                path: link.source.clone(),
                relative: link.relative.clone(),
                reason: link.reason,
            })
            .collect();
        let target_root = PathBuf::from(&gathered.current_plan.target.path);
        let mut keeps = hangar_mutation::LinkTargetKeeps::read(&target_root, &links);
        if let Some(subject) = past_link_hold {
            if !keeps.lift_whole_list(subject) {
                return false;
            }
        }
        if keeps.is_empty() {
            return true;
        }
        let mut marked = links;
        keeps.mark_unread_links(&mut marked);
        for (link, marked) in gathered.links.iter_mut().zip(marked) {
            link.reason = marked.reason;
        }
        let items = std::mem::take(&mut gathered.items);
        for item in items {
            match keeps.reason_for(&item.source) {
                Some(reason) => gathered.kept.push(crate::PlanKeptItem {
                    source: item.source,
                    relative: item.relative,
                    reason,
                }),
                None => gathered.items.push(item),
            }
        }
        true
    }

    fn too_many(mode: ReviewDeleteMode) -> DeleteCheck {
        blocked(
            mode,
            "tooMany",
            format!(
                "This list has more than {}, which is more than Code Hangar deletes at once. Nothing changed. Delete a smaller folder first.",
                count_noun(u64::from(REVIEW_DELETE_MAX_OBJECTS), "file", "files")
            ),
        )
    }

    /// How many folders below `root` hold a listed file, directly or deeper,
    /// counted the way File Explorer counts a folder's contents: `root`
    /// itself isn't one. `src\a\b\x.txt` counts `src`, `src\a` and `src\a\b`.
    pub(crate) fn folders_below<'a>(root: &Path, files: impl IntoIterator<Item = &'a Path>) -> u64 {
        let mut key_cache = BTreeMap::new();
        let root_key = cached_folder_key(root, &mut key_cache);
        let mut folders = BTreeSet::new();
        for file in files {
            let mut lineage = Vec::new();
            let mut cursor = file.parent();
            while let Some(dir) = cursor {
                let key = cached_folder_key(dir, &mut key_cache);
                if key == root_key {
                    // The folder itself counts too: files in the project folder and in one
                    // folder below it are in 2 folders, not in one.
                    folders.extend(lineage);
                    folders.insert(key);
                    break;
                }
                lineage.push(key);
                cursor = dir.parent();
            }
        }
        folders.len() as u64
    }

    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
    enum FolderAuthorityKey {
        Native {
            volume_id: String,
            file_id: String,
        },
        /// Missing synthetic paths keep Explorer's ordinary Windows alias
        /// behaviour, but gain no authority over an existing object.
        AbsentAlias(String),
        /// Linked, cloud-backed or otherwise ambiguous paths retain their exact
        /// component spelling and therefore cannot merge case-sensitive peers.
        Exact(String),
    }

    fn case_preserving_path_key(path: &Path) -> String {
        let mut text = path.to_string_lossy().replace('/', "\\");
        if let Some(local) = text.strip_prefix(r"\\?\") {
            text = local.to_string();
        }
        if text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic() {
            text.replace_range(0..1, &text[..1].to_ascii_uppercase());
        }
        text.trim_end_matches('\\').to_string()
    }

    fn folder_key(path: &Path) -> FolderAuthorityKey {
        let exact = case_preserving_path_key(path);
        match hangar_mutation::direct_local_path_presence(path) {
            DirectLocalPathPresence::Present {
                stamp,
                is_directory: true,
            } => FolderAuthorityKey::Native {
                volume_id: stamp.volume_id,
                file_id: stamp.file_id,
            },
            DirectLocalPathPresence::Absent => {
                FolderAuthorityKey::AbsentAlias(exact.to_lowercase())
            }
            DirectLocalPathPresence::Present { .. } | DirectLocalPathPresence::Ambiguous(_) => {
                FolderAuthorityKey::Exact(exact)
            }
        }
    }

    fn cached_folder_key(
        path: &Path,
        cache: &mut BTreeMap<String, FolderAuthorityKey>,
    ) -> FolderAuthorityKey {
        let spelling = case_preserving_path_key(path);
        if let Some(key) = cache.get(&spelling) {
            return key.clone();
        }
        let key = folder_key(path);
        cache.insert(spelling, key.clone());
        key
    }

    /// Only the shared, pinned direct-local authority may call a folder gone.
    fn folder_is_gone(root: &Path) -> bool {
        matches!(
            hangar_mutation::direct_local_path_presence(root),
            DirectLocalPathPresence::Absent
        )
    }

    /// Read the exact held preview for a native question without issuing a
    /// grant. Confirm checks the same id, digest, mode and count after Yes.
    pub fn mutation_delete_confirmation_facts(
        state: &AppState,
        preview_id: &str,
        digest: &str,
        mode: &str,
        shown_count: u64,
        acknowledged: bool,
    ) -> Result<DeleteNativeFacts, String> {
        let mode = parse_mode(mode)?;
        let stored = state
            .review_delete
            .peek(preview_id, digest, mode)
            .ok_or_else(|| REVIEW_GONE.to_string())?;
        let preview = &stored.preview;
        let count = u64::from(preview.count().map_err(to_message)?);
        if shown_count != count {
            return Err(COUNT_MISMATCH.to_string());
        }
        if mode == ReviewDeleteMode::NoBackup && !acknowledged {
            return Err(
                "Tick the box to confirm these files can't be recovered. Nothing was deleted."
                    .to_string(),
            );
        }
        if mode == ReviewDeleteMode::BackupThenDelete && preview.backup_id.is_none() {
            return Err(
                "Back up, then delete needs the backup made for this check. Nothing was deleted."
                    .to_string(),
            );
        }
        let kinds = {
            let paths: Vec<String> = preview
                .ready
                .iter()
                .map(|file| file.path.to_string_lossy().into_owned())
                .collect();
            private_and_protected_counts(paths.iter().map(String::as_str))
        };
        Ok(DeleteNativeFacts {
            preview_id: preview.preview_id.clone(),
            digest: preview.digest.clone(),
            mode: mode.as_str().to_string(),
            target_root: preview.target_root.to_string_lossy().into_owned(),
            ready_files: count,
            ready_bytes: preview.ready_bytes(),
            backup_id: preview.backup_id,
            sample_paths: preview
                .ready
                .iter()
                .take(5)
                .map(|file| file.path.to_string_lossy().into_owned())
                .collect(),
            private_files: kinds.0,
            protected_files: kinds.1,
        })
    }

    /// Hold the Yes given to "Back up, then delete" for its delete, now that
    /// the backup `backup_id` is made and verified. `files_digest` is
    /// [`crate::delete_set_digest`] of the files read for that Windows
    /// question (`MutationTransferNativeFacts::delete_set_blake3`).
    ///
    /// Calling this switches off the delete's own Windows question for one
    /// matching check, so the only caller is the native backup command, right
    /// after its own default-No Windows question asked about the delete too.
    pub fn backup_then_delete_preapprove(
        state: &AppState,
        target_node_id: i64,
        files_digest: String,
        backup_id: i64,
    ) {
        state
            .review_delete
            .preapprove(target_node_id, files_digest, backup_id);
    }

    /// Drop any held "Back up, then delete" Yes (every backup starts with this).
    pub fn backup_then_delete_forget(state: &AppState) {
        state.review_delete.forget_preapproval();
    }

    /// The files changed between the one Windows question and the check made
    /// after the backup: the delete then waits for the person's own click.
    pub(crate) const PREAPPROVAL_DIFFERS: &str = "Some files changed while they were backed up, so nothing was deleted yet. Look at the list again, then press the Delete button to confirm in Windows.";

    /// Show the separate destructive Windows confirmation for one exact
    /// reviewed list, re-read its display facts after native Yes, and only
    /// then issue its single-use grant. The raw grant issuer is private, so a
    /// public Rust caller cannot skip the default-No question. The one
    /// exception: "Back up, then delete", whose single Windows question before
    /// the backup already asked about deleting exactly these files after that
    /// backup ([`backup_then_delete_preapprove`]). A held Yes that no longer
    /// matches refuses without asking, so the person sees the list first.
    pub fn mutation_delete_confirm(
        state: &AppState,
        preview_id: String,
        digest: String,
        mode: String,
        shown_count: u64,
        acknowledged: bool,
    ) -> Result<DeleteGrant, String> {
        let facts = mutation_delete_confirmation_facts(
            state,
            &preview_id,
            &digest,
            &mode,
            shown_count,
            acknowledged,
        )?;
        let preapproval = if parse_mode(&mode)? == ReviewDeleteMode::BackupThenDelete {
            match state
                .review_delete
                .peek(&preview_id, &digest, ReviewDeleteMode::BackupThenDelete)
            {
                Some(stored) => state.review_delete.take_preapproval_for(&stored.preview),
                None => Preapproval::None,
            }
        } else {
            Preapproval::None
        };
        if preapproval == Preapproval::Differs {
            return Err(PREAPPROVAL_DIFFERS.to_string());
        }
        if preapproval == Preapproval::None && !super::confirm_native_review_delete(&facts)? {
            return Err(
                "Delete confirmation was cancelled in Windows. Nothing was deleted.".to_string(),
            );
        }
        let current = mutation_delete_confirmation_facts(
            state,
            &preview_id,
            &digest,
            &mode,
            shown_count,
            acknowledged,
        )?;
        if current != facts {
            return Err("The reviewed delete list changed while the Windows confirmation was open. Nothing was deleted. Press Check again.".to_string());
        }
        mutation_delete_confirm_after_native_yes(
            state,
            preview_id,
            digest,
            mode,
            shown_count,
            acknowledged,
        )
    }

    /// Issue the single-use grant after native Yes and the fresh facts match.
    /// Tests call this through an explicitly test-only helper; production
    /// callers can reach it only through [`mutation_delete_confirm`].
    fn mutation_delete_confirm_after_native_yes(
        state: &AppState,
        preview_id: String,
        digest: String,
        mode: String,
        shown_count: u64,
        acknowledged: bool,
    ) -> Result<DeleteGrant, String> {
        let mode = parse_mode(&mode)?;
        let stored = state
            .review_delete
            .peek(&preview_id, &digest, mode)
            .ok_or_else(|| REVIEW_GONE.to_string())?;
        let preview = &stored.preview;
        let count = preview.count().map_err(to_message)?;
        if shown_count != u64::from(count) {
            return Err(COUNT_MISMATCH.to_string());
        }
        // A list checked past its link hold still needs its local approval.
        if let Some(pass) = &stored.link_pass {
            link_pass(state, pass, preview, false)?;
        }
        // Every list's kept links are read again: what they point to must
        // be exactly what the check saw.
        if !preview.link_targets_unchanged() {
            return Err(LINKS_CHANGED.to_string());
        }
        // So are the other projects' roots, for a list with ticked folders.
        if let Some(listed) = &stored.listed_from {
            if state
                .db()?
                .with_recovery_writer(|conn| project_added_over(conn, listed))
                .map_err(to_message)?
            {
                return Err(PROJECT_ADDED_OVER_LIST.to_string());
            }
        }
        match mode {
            ReviewDeleteMode::NoBackup if !acknowledged => {
                return Err(
                    "Tick the box to confirm these files can't be recovered. Nothing was deleted."
                        .to_string(),
                );
            }
            ReviewDeleteMode::BackupThenDelete => {
                let backup_id = preview.backup_id.ok_or_else(|| {
                    "Back up, then delete needs the backup made for this check. Nothing was deleted."
                        .to_string()
                })?;
                state
                    .db()?
                    .with_recovery_writer(|conn| {
                        hangar_mutation::ensure_journal_schema(conn)
                            .map_err(|err| DbError::FileRead(err.to_string()))?;
                        let backup = hangar_mutation::load_verified_backup(conn, backup_id)
                            .map_err(|_| DbError::Message(BACKUP_NO_LONGER_COVERS.to_string()))?;
                        for file in &preview.ready {
                            let source = file.path.to_string_lossy().to_string();
                            let covered = backup
                                .copy_for_live_source(&source, &file.stamp)
                                .is_some_and(|copy| {
                                    copy.blake3 == file.blake3
                                        && copy.source_stamp() == Some(&file.stamp)
                                });
                            if !covered {
                                return Err(DbError::Message(BACKUP_NO_LONGER_COVERS.to_string()));
                            }
                        }
                        Ok(())
                    })
                    .map_err(to_message)?;
            }
            ReviewDeleteMode::RecycleBin => {
                // Refuse the whole list when Windows would empty
                // older items, or when any drive isn't ready.
                if !recycle_offered()
                    || preview
                        .recycle_drives
                        .iter()
                        .any(|drive| drive.state != RecycleDriveState::Fits)
                {
                    return Err(RECYCLE_NOT_OFFERED.to_string());
                }
            }
            ReviewDeleteMode::NoBackup => {}
        }
        let binding = preview.binding().map_err(to_message)?;
        let grant = state
            .mutation_tokens
            .issue_review_delete(mode.confirm_action(), binding)
            .map_err(|error| error.to_string())?;
        if !state
            .review_delete
            .set_acknowledged(&preview_id, &digest, acknowledged)
        {
            return Err(REVIEW_GONE.to_string());
        }
        Ok(DeleteGrant {
            grant,
            expires_at: expires_at(REVIEW_TTL),
        })
    }

    #[cfg(all(test, feature = "online_ai"))]
    pub(crate) fn mutation_delete_confirm_after_native_yes_for_test(
        state: &AppState,
        preview_id: String,
        digest: String,
        mode: String,
        shown_count: u64,
        acknowledged: bool,
    ) -> Result<DeleteGrant, String> {
        mutation_delete_confirm_after_native_yes(
            state,
            preview_id,
            digest,
            mode,
            shown_count,
            acknowledged,
        )
    }

    /// The local approval a list checked past its link hold needs: still
    /// recorded and unexpired, and used once when `take`. The Local edition
    /// never holds such a list, and refuses one anyway. After "Back up, then
    /// delete" made its backup, only the approval that backup claimed counts.
    /// `take` returns what the delete's own record says about it. First the
    /// list's kept links are read again (none is followed): unless they give
    /// exactly the subject the list was checked with, and the approval was
    /// about, the whole list stays and nothing is deleted. So do its files:
    /// the approval is used only for exactly the files it was about.
    fn link_pass(
        state: &AppState,
        (subject, key): &(String, String),
        preview: &hangar_mutation::ReviewDeletePreview,
        take: bool,
    ) -> Result<Option<hangar_mutation::LinkHoldPassRecord>, String> {
        #[cfg(not(feature = "agent_automation"))]
        {
            let _ = (state, subject, key, preview, take);
            Err(LINK_HOLD_STAYS.to_string())
        }
        #[cfg(feature = "agent_automation")]
        {
            let now = crate::link_hold::subject_now(&preview.target_root, &preview.kept);
            if now.as_ref() != Some(subject) {
                return Err(LINK_HOLD_CHANGED.to_string());
            }
            let list = crate::link_hold::preview_list(preview);
            let approvals = &state.link_hold_approvals;
            let backup_id = preview.backup_id;
            if take {
                approvals
                    .take_pass_for(key, subject, &list, backup_id)
                    .map(|facts| Some(facts.record()))
                    .ok_or_else(|| LINK_HOLD_NO_APPROVAL.to_string())
            } else if approvals.has_pass_for(key, subject, &list, backup_id) {
                Ok(None)
            } else {
                Err(LINK_HOLD_NO_APPROVAL.to_string())
            }
        }
    }

    /// Run the confirmed delete. Blocking, like `mutation_move_start`; Stop is
    /// `mutation_cancel_current`.
    pub fn mutation_delete_start(
        state: &AppState,
        grant: String,
        preview_id: String,
        digest: String,
        mode: String,
    ) -> Result<DeleteSummary, String> {
        let mode = parse_mode(&mode)?;
        let shell = if mode == ReviewDeleteMode::RecycleBin {
            if !recycle_offered() {
                return Err(RECYCLE_NOT_OFFERED.to_string());
            }
            Some(&hangar_mutation::NativeShellRecycler as &dyn hangar_mutation::ShellRecycler)
        } else {
            None
        };
        let _inventory_guard = mutation_exclusive_guard(state)?;
        let stored = state
            .review_delete
            .peek(&preview_id, &digest, mode)
            .ok_or_else(|| REVIEW_GONE.to_string())?;
        state
            .db()?
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                ensure_no_pending_recovery(conn)?;
                // Plan freshness: schema, target, fingerprint, mutation scope,
                // link check and partial footprint, before anything is spent.
                if look_mode_refused(conn, &stored.plan, mode)? {
                    return Err(DbError::Message(LOOK_BACKUP_ONLY.to_string()));
                }
                fresh_plan_checked(conn, &stored.plan).map_err(|refusal| {
                    DbError::Message(match refusal.code {
                        PlanRefusalCode::Other => to_message(refusal.error),
                        _ => "Files changed since you checked them, so nothing was deleted. Press Check again."
                            .to_string(),
                    })
                })?;
                // The kept links are read again before anything is spent.
                if let Some(pass) = &stored.link_pass {
                    link_pass(state, pass, &stored.preview, false).map_err(DbError::Message)?;
                }
                if !stored.preview.link_targets_unchanged() {
                    return Err(DbError::Message(LINKS_CHANGED.to_string()));
                }
                // And the other projects' roots, for a list with ticked folders.
                if let Some(listed) = &stored.listed_from {
                    if project_added_over(conn, listed)? {
                        return Err(DbError::Message(PROJECT_ADDED_OVER_LIST.to_string()));
                    }
                }
                let binding = stored
                    .preview
                    .binding()
                    .map_err(|err| DbError::Message(err.to_string()))?;
                let authority = state
                    .mutation_tokens
                    .consume_review_delete(&grant, mode.confirm_action(), &binding)
                    .ok_or_else(|| DbError::Message(GRANT_USED_OR_EXPIRED.to_string()))?;
                let taken = state
                    .review_delete
                    .take(&preview_id, &digest, mode)
                    .ok_or_else(|| DbError::Message(REVIEW_GONE.to_string()))?;
                // Past a link hold: the local approval it was checked with is
                // used now, once. Without it nothing is deleted.
                let link_hold_pass = match &taken.link_pass {
                    Some(pass) => link_pass(state, pass, &taken.preview, true).map_err(DbError::Message)?,
                    None => None,
                };
                let preview = taken.preview;
                let request = hangar_mutation::ReviewDeleteRequest {
                    preview: &preview,
                    acknowledged: taken.acknowledged,
                    link_hold_pass,
                };
                let phase = if mode == ReviewDeleteMode::RecycleBin {
                    "recycle"
                } else {
                    "delete"
                };
                let watcher = state
                    .mutation_progress
                    .begin(phase, preview.ready.len() as u64);
                let outcome = match shell {
                    Some(shell) => {
                        hangar_mutation::execute_recycle(conn, authority, request, shell, &watcher)
                    }
                    None => hangar_mutation::execute_review_delete(conn, authority, request, &watcher),
                };
                state.mutation_progress.finish();
                let summary = outcome.map_err(|err| DbError::Message(err.to_string()))?;
                let backup = match summary.backup_id {
                    Some(id) => Some(DeleteBackupRef {
                        id,
                        folder: backup_folder(conn, id)?.unwrap_or_default(),
                    }),
                    None => None,
                };
                let root_is_folder =
                    matches!(taken.plan.target.kind.as_str(), "project" | "directory");
                let folder_empty = summary.folder_empty
                    && root_is_folder
                    && !summary.stopped
                    && !summary.outcome_unknown
                    && summary.failed.is_empty()
                    && prove_cleanup_root_absent_or_empty(&preview.target_root).is_ok();
                let folder_removed = folder_empty && folder_is_gone(&preview.target_root);
                Ok(summary_to_wire(summary, backup, folder_empty, folder_removed))
            })
            .map_err(to_message)
    }

    fn summary_to_wire(
        summary: hangar_mutation::ReviewDeleteSummary,
        backup: Option<DeleteBackupRef>,
        folder_empty: bool,
        folder_removed: bool,
    ) -> DeleteSummary {
        let recycle = summary.mode == ReviewDeleteMode::RecycleBin;
        DeleteSummary {
            operation_id: summary.operation_id,
            mode: summary.mode.as_str().to_string(),
            done_files: summary.done_files,
            done_bytes: summary.done_bytes,
            recycle_items: if recycle {
                Some(u64::from(summary.recycle_items.unwrap_or(0)))
            } else {
                None
            },
            kept: group_by_reason(
                summary
                    .kept
                    .iter()
                    .map(|kept| (kept.reason.as_str(), kept.path.as_path())),
            ),
            failed: group_by_reason(
                summary
                    .failed
                    .iter()
                    .map(|failed| (failed.reason.as_str(), failed.path.as_path())),
            ),
            // A put-back stop is Code Hangar's own stop, not the person's.
            stopped: summary.stopped && summary.put_back.is_none(),
            outcome_unknown: summary.outcome_unknown,
            folder_empty,
            folder_removed,
            freed_by_drive: if recycle {
                Vec::new()
            } else {
                summary
                    .freed_by_drive
                    .iter()
                    .map(|freed| DeleteDriveFreed {
                        drive: freed.drive.clone(),
                        freed_bytes: freed.bytes,
                    })
                    .collect()
            },
            backup,
            put_back: summary.put_back.map(|put_back| DeletePutBack {
                item: last_segment(Path::new(&put_back.item)),
                count: u64::from(put_back.count),
            }),
            not_reached: summary.not_reached,
            unreviewed_sent: (!summary.unreviewed_sent.is_empty()).then(|| DeleteUnreviewedSent {
                count: summary.unreviewed_sent.len() as u64,
                examples: summary
                    .unreviewed_sent
                    .iter()
                    .take(MAX_EXAMPLES)
                    .map(|path| last_segment(path))
                    .collect(),
            }),
        }
    }

    /// The same margin the backup engine asks for: 5% plus 8 MB.
    const BACKUP_FIXED_SPACE_MARGIN: u64 = 8 * 1024 * 1024;

    fn is_protected_place(path: &Path) -> Option<String> {
        let text = path.to_string_lossy().replace('/', "\\");
        let text = text
            .strip_prefix(r"\\?\")
            .unwrap_or(&text)
            .to_ascii_lowercase();
        let rest = text.get(2..).unwrap_or("");
        for (prefix, name) in [
            (r"\windows", "Windows"),
            (r"\program files (x86)", "Program Files (x86)"),
            (r"\program files", "Program Files"),
            (r"\programdata", "ProgramData"),
        ] {
            if rest == prefix || rest.starts_with(&format!("{prefix}\\")) {
                return Some(name.to_string());
            }
        }
        let original = path.to_string_lossy();
        if hangar_protect::is_strong_protected_path(&original)
            || hangar_protect::is_sensitive_path(&original)
            || hangar_protect::protected_level_for_path(&original).is_some()
        {
            return Some(last_segment(path));
        }
        None
    }

    fn containment_key(path: &Path) -> Option<String> {
        if !path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::CurDir | std::path::Component::ParentDir
                )
            })
        {
            return None;
        }
        Some(case_preserving_path_key(path))
    }

    fn exact_at_or_inside(child: &str, ancestor: &str) -> bool {
        !ancestor.is_empty()
            && (child == ancestor
                || child
                    .strip_prefix(ancestor)
                    .is_some_and(|suffix| suffix.starts_with('\\')))
    }

    fn plain_directory_identity(path: &Path) -> Option<(String, String)> {
        match hangar_mutation::direct_local_path_presence(path) {
            DirectLocalPathPresence::Present {
                stamp,
                is_directory: true,
            } => Some((stamp.volume_id, stamp.file_id)),
            DirectLocalPathPresence::Present { .. }
            | DirectLocalPathPresence::Absent
            | DirectLocalPathPresence::Ambiguous(_) => None,
        }
    }

    /// Component-boundary containment that treats case as authority. A
    /// case-only Windows alias is accepted only after both ancestor spellings
    /// resolve to the same pinned direct-local directory identity.
    fn is_inside(path: &Path, root: &Path) -> bool {
        let (Some(path_key), Some(root_key)) = (containment_key(path), containment_key(root))
        else {
            return false;
        };
        if exact_at_or_inside(&path_key, &root_key) {
            return true;
        }
        if !exact_at_or_inside(&path_key.to_lowercase(), &root_key.to_lowercase()) {
            return false;
        }

        #[cfg(not(windows))]
        {
            false
        }
        #[cfg(windows)]
        {
            let root_components = Path::new(&root_key).components().count();
            let candidate_root: PathBuf = Path::new(&path_key)
                .components()
                .take(root_components)
                .map(|component| component.as_os_str())
                .collect();
            plain_directory_identity(&candidate_root)
                .zip(plain_directory_identity(Path::new(&root_key)))
                .is_some_and(|(candidate, expected)| candidate == expected)
        }
    }

    /// Read-only check of a folder picked for "Back up, then delete", before
    /// anything is copied. A same-drive folder is reported, not refused.
    pub fn mutation_backup_folder_check(
        plan: OperationPlan,
        destination: String,
    ) -> Result<BackupFolderCheck, String> {
        mutation_backup_folder_check_with(plan, destination, 0)
    }

    /// [`mutation_backup_folder_check_with`], plus the check that needs Code
    /// Hangar's list: a NEW backup folder inside or around any project in Code
    /// Hangar (not only the folder being cleaned) is refused as
    /// `insideProject`, so a later cleanup of that project can't list the
    /// backup's copies (`crate::held_folder_project_overlap`). The desktop
    /// command uses this one.
    pub fn mutation_backup_folder_check_for(
        state: &AppState,
        plan: OperationPlan,
        destination: String,
        unlisted_bytes: u64,
    ) -> Result<BackupFolderCheck, String> {
        let mut check =
            mutation_backup_folder_check_with(plan, destination.clone(), unlisted_bytes)?;
        if check
            .refusal
            .as_ref()
            .is_some_and(|refusal| refusal.code == "unavailable" || refusal.code == "insideProject")
        {
            return Ok(check);
        }
        if let Some(project) = crate::held_folder_project_overlap(state, destination.trim())? {
            check.ok = false;
            check.refusal = Some(BackupFolderRefusal {
                code: "insideProject".to_string(),
                message: crate::backup_folder_in_project_message(&project),
            });
        }
        Ok(check)
    }

    /// [`mutation_backup_folder_check`] for a backup that also holds the files
    /// of the ticked folders the scan keeps as one item: `unlisted_bytes` is
    /// their size as the check found it (`DeleteUnlistedFolder::bytes` of the
    /// included folders), counted in the space needed and in the same-drive
    /// question.
    pub fn mutation_backup_folder_check_with(
        plan: OperationPlan,
        destination: String,
        unlisted_bytes: u64,
    ) -> Result<BackupFolderCheck, String> {
        let destination_path = PathBuf::from(destination.trim());
        let project_root = crate::plan_source_directory(&plan);
        let drive = display_drive(&destination_path);
        // Private files are never copied by a delete backup, so only the
        // listed files and the ticked folders' files count.
        let total = plan
            .mutation_scope
            .file_bytes
            .saturating_add(unlisted_bytes);
        let needed_bytes = total
            .saturating_add(total / 20)
            .saturating_add(BACKUP_FIXED_SPACE_MARGIN);
        let refused =
            |code: &str, message: String, free_bytes: u64, same_drive: bool| BackupFolderCheck {
                ok: false,
                same_drive,
                drive: drive.clone(),
                free_bytes,
                needed_bytes,
                refusal: Some(BackupFolderRefusal {
                    code: code.to_string(),
                    message,
                }),
            };
        if hangar_mutation::validate_local_mutation_path(&destination_path).is_err()
            || drive.is_empty()
        {
            return Ok(refused(
                "unavailable",
                "Code Hangar can't use this folder for a backup. Pick a folder on a drive of this PC."
                    .to_string(),
                0,
                false,
            ));
        }
        if is_inside(&destination_path, &project_root) {
            return Ok(refused(
                "insideProject",
                format!(
                    "This folder is inside {}, so the backup would be deleted with it. Pick a folder outside the project.",
                    plan.target.display_name
                ),
                0,
                false,
            ));
        }
        if let Some(place) = is_protected_place(&destination_path) {
            return Ok(refused(
                "protectedPlace",
                format!("Code Hangar doesn't put backups in {place}. Pick another folder."),
                0,
                false,
            ));
        }
        let same_drive = hangar_mutation::nearest_directory_volume_id(&destination_path)
            .ok()
            .zip(hangar_mutation::nearest_directory_volume_id(&project_root).ok())
            .map(|(dest, source)| dest == source)
            .unwrap_or_else(|| display_drive(&project_root) == drive);
        let Some(free_bytes) = hangar_fs::available_space_bytes(&destination_path) else {
            return Ok(refused(
                "unavailable",
                format!("Code Hangar can't check the free space on {drive}. Pick another folder."),
                0,
                same_drive,
            ));
        };
        if free_bytes < needed_bytes {
            return Ok(refused(
                "notEnoughSpace",
                format!(
                    "{drive} has {} free, and the backup needs about {}. Pick another folder.",
                    crate::format_bytes_for_message(free_bytes),
                    crate::format_bytes_for_message(needed_bytes)
                ),
                free_bytes,
                same_drive,
            ));
        }
        Ok(BackupFolderCheck {
            ok: true,
            same_drive,
            drive,
            free_bytes,
            needed_bytes,
            refusal: None,
        })
    }

    /// Show the backup folder of one backup in File Explorer. The folder comes
    /// from Code Hangar's own records, never from the screen.
    pub fn mutation_backup_folder_reveal(state: &AppState, backup_id: i64) -> Result<(), String> {
        let folder = state
            .db()?
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                backup_folder(conn, backup_id)
            })
            .map_err(to_message)?
            .ok_or_else(|| "Code Hangar has no backup with that number.".to_string())?;
        // The shared Explorer sink checks the current drive mapping and every
        // ancestor before it probes the stored folder. Do not call is_dir on
        // this path first: it could now point through a junction or mapping.
        crate::reveal_path_external(&folder).map_err(|error| {
            if error == "That file or folder no longer exists." {
                format!(
                    "The backup folder {folder} isn't there any more. It may have been moved or its drive isn't connected."
                )
            } else {
                error
            }
        })
    }

    /// Open the Windows Recycle Bin. The argument is fixed; nothing from the
    /// screen reaches the command line.
    pub fn mutation_recycle_bin_open() -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            std::process::Command::new(crate::windows_directory_binary("explorer.exe")?)
                .arg("shell:RecycleBinFolder")
                .spawn()
                .map_err(|err| format!("File Explorer couldn't open the Recycle Bin ({err})."))?;
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err("The Recycle Bin is a Windows feature.".to_string())
        }
    }

    /// Where the items of one Recycle Bin send are now.
    pub fn mutation_recycle_status(
        state: &AppState,
        operation_id: i64,
    ) -> Result<Vec<RecycleStatusRow>, String> {
        state
            .db()?
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|err| DbError::FileRead(err.to_string()))?;
                let rows = hangar_mutation::recycle_status(conn, operation_id)
                    .map_err(|err| DbError::Message(err.to_string()))?;
                Ok(rows
                    .into_iter()
                    .map(|row| RecycleStatusRow {
                        status: presence_name(row.status).to_string(),
                        count: u64::from(row.count),
                    })
                    .collect())
            })
            .map_err(to_message)
    }

    /// Past actions detail for one operation: `Some` only for a Review & clean
    /// delete or Recycle Bin send whose plan record reads. Counts come from
    /// the journal items, never from the record, so the row never guesses.
    pub(crate) fn review_delete_activity(
        conn: &rusqlite::Connection,
        operation_id: i64,
        kind: &str,
    ) -> Result<Option<hangar_core::ReviewDeleteActivity>, DbError> {
        if !hangar_mutation::REVIEW_DELETE_OPERATION_KINDS.contains(&kind) {
            return Ok(None);
        }
        let plan_json: Option<String> = conn
            .query_row(
                "SELECT plan_json FROM operation WHERE id = ?1",
                [operation_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(record) = plan_json.and_then(|json| {
            serde_json::from_str::<hangar_mutation::ReviewDeletePlanRecord>(&json).ok()
        }) else {
            return Ok(None);
        };
        let recycle = record.mode == ReviewDeleteMode::RecycleBin;
        let (action, done_status) = if recycle {
            (hangar_mutation::ITEM_ACTION_RECYCLE_FILE, "sent")
        } else {
            (hangar_mutation::ITEM_ACTION_DELETE_FILE, "deleted")
        };
        let done_files: i64 = conn.query_row(
            "SELECT COUNT(*) FROM operation_item
             WHERE operation_id = ?1 AND action = ?2 AND status = ?3",
            rusqlite::params![operation_id, action, done_status],
            |row| row.get(0),
        )?;
        let recycle_items = if recycle {
            let items: i64 = conn.query_row(
                "SELECT COUNT(DISTINCT item_seq) FROM operation_item
                 WHERE operation_id = ?1 AND action = ?2 AND status = ?3",
                rusqlite::params![operation_id, action, done_status],
                |row| row.get(0),
            )?;
            Some(items.max(0) as u64)
        } else {
            None
        };
        let backup = match record.backup_id {
            Some(id) => Some(hangar_core::ReviewDeleteActivityBackup {
                id,
                folder: backup_folder(conn, id)?.unwrap_or_default(),
                deleted: backup_deleted(conn, id)?,
            }),
            None => None,
        };
        Ok(Some(hangar_core::ReviewDeleteActivity {
            mode: record.mode.as_str().to_string(),
            target_root: record.target_root,
            done_files: done_files.max(0) as u64,
            recycle_items,
            backup,
            link_hold_pass: record.link_hold_pass.map(|pass| {
                hangar_core::ReviewDeleteActivityLinkPass {
                    links_kept: pass.links_kept,
                    answered_by: pass.answered_by,
                    answered_at: pass.answered_at,
                }
            }),
        }))
    }

    fn presence_name(presence: hangar_mutation::RecycleBinPresence) -> &'static str {
        match presence {
            hangar_mutation::RecycleBinPresence::InRecycleBin => "inRecycleBin",
            hangar_mutation::RecycleBinPresence::RestoredOutside => "restoredOutside",
            hangar_mutation::RecycleBinPresence::Gone => "gone",
            hangar_mutation::RecycleBinPresence::Unknown => "unknown",
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::{
            concrete_items_for_plan_with, mutation_backup_start, mutation_backup_start_for,
            mutation_move_start, mutation_preview_protected, mutation_token_issue,
            operation_plan_build, recovery_resolve,
        };
        use rusqlite::params;

        /// Unit and synthetic filesystem tests stand in for the native Yes;
        /// production callers cannot reach this raw grant path.
        fn mutation_delete_confirm(
            state: &AppState,
            preview_id: String,
            digest: String,
            mode: String,
            shown_count: u64,
            acknowledged: bool,
        ) -> Result<DeleteGrant, String> {
            super::mutation_delete_confirm_after_native_yes(
                state,
                preview_id,
                digest,
                mode,
                shown_count,
                acknowledged,
            )
        }

        const PROJECT_ID: i64 = 91_000;

        #[test]
        fn backup_folder_reveal_checks_stored_path_before_any_explorer_launch() {
            let state = AppState::memory().unwrap();
            let temp = tempfile::tempdir().unwrap();
            let missing = temp.path().join("backup-that-is-gone");
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    hangar_mutation::ensure_journal_schema(conn)
                        .map_err(|error| DbError::FileRead(error.to_string()))?;
                    conn.execute(
                        "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                         VALUES (991, 'standard', ?1, ?2, 1, 1, '2026-09-25T00:00:00Z')",
                        params![missing.to_string_lossy(), missing.join("manifest.json").to_string_lossy()],
                    )?;
                    Ok(())
                })
                .unwrap();
            let missing_error = mutation_backup_folder_reveal(&state, 991).unwrap_err();
            assert!(
                missing_error.contains("isn't there any more"),
                "{missing_error}"
            );

            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "UPDATE backup SET destination = ?1 WHERE id = 991",
                        [r"\\server\share\backup"],
                    )?;
                    Ok(())
                })
                .unwrap();
            let remote_error = mutation_backup_folder_reveal(&state, 991).unwrap_err();
            assert!(
                !remote_error.contains("isn't there any more"),
                "{remote_error}"
            );
        }

        fn unique_temp_dir(name: &str) -> PathBuf {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            std::env::temp_dir().join(format!("{name}-{nonce}"))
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

        /// A synthetic scanned project holding `files` (project-relative
        /// names), recorded exactly as a completed scan would, so the plan and
        /// the delete review read real handles.
        fn insert_project(state: &AppState, project_dir: &Path, files: &[&str]) -> Vec<PathBuf> {
            let now = "2026-01-01T00:00:00Z";
            let mut sources = Vec::new();
            for name in files {
                let source = project_dir.join(name);
                std::fs::create_dir_all(source.parent().unwrap()).unwrap();
                std::fs::write(&source, format!("review delete fixture {name}")).unwrap();
                sources.push(source);
            }
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                         VALUES(?1, 'project', ?2, 'delete-fixture', ?3, ?3, 1)",
                        params![PROJECT_ID, project_dir.to_string_lossy().as_ref(), now],
                    )?;
                    for (index, (name, source)) in files.iter().zip(&sources).enumerate() {
                        let id = PROJECT_ID + 1 + index as i64;
                        let identity = hangar_fs::inspect_path_identity(source);
                        let facts = hangar_mutation::inspect_review_delete_file(source)
                            .expect("fixture file must have a local handle proof");
                        conn.execute(
                            "INSERT INTO node(id, kind, path, name, volume_id, inode_key, link_count,
                                              size_apparent, size_allocated, mtime, first_seen_at,
                                              last_seen_at, present)
                             VALUES(?1, 'file', ?2, ?3, ?4, ?5, 1, ?6, ?6, ?7, ?8, ?8, 1)",
                            params![
                                id,
                                source.to_string_lossy().as_ref(),
                                last_segment(source),
                                identity.volume_id.as_deref(),
                                identity.inode_key.as_deref(),
                                identity.size_apparent.unwrap_or(0) as i64,
                                facts.stamp.modified_unix_seconds.unwrap().to_string(),
                                now
                            ],
                        )?;
                        conn.execute(
                            "INSERT INTO nav_item(id, project_id, node_id, path, display_path, display_name,
                                                  item_kind, priority, sort_key, fully_scanned)
                             VALUES(?1, ?2, ?1, ?3, ?3, ?4, 'file', 0, ?3, 1)",
                            params![id, PROJECT_ID, name, last_segment(source)],
                        )?;
                    }
                    for family in ["markdown", "workflow"] {
                        conn.execute(
                            "INSERT INTO relationship_index_state(
                               project_id, family, schema_version, state, built_at, error
                             ) VALUES(?1, ?2, 2, 'ready', ?3, NULL)
                             ON CONFLICT(project_id, family) DO UPDATE SET
                               schema_version = excluded.schema_version,
                               state = excluded.state,
                               built_at = excluded.built_at,
                               error = NULL",
                            params![PROJECT_ID, family, now],
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
            sources
        }

        fn plan(state: &AppState) -> OperationPlan {
            operation_plan_build(state, PROJECT_ID, "Review delete".to_string(), None).unwrap()
        }

        fn operation_count(state: &AppState) -> i64 {
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    hangar_mutation::ensure_journal_schema(conn)
                        .map_err(|err| DbError::FileRead(err.to_string()))?;
                    Ok(conn.query_row("SELECT COUNT(*) FROM operation", [], |row| row.get(0))?)
                })
                .unwrap()
        }

        fn execute_sql(state: &AppState, sql: &str) {
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    hangar_mutation::ensure_journal_schema(conn)
                        .map_err(|err| DbError::FileRead(err.to_string()))?;
                    conn.execute_batch(sql)?;
                    Ok(())
                })
                .unwrap();
        }

        fn enter_token(state: &AppState) -> String {
            mutation_token_issue(state, "enter_mutation_mode".to_string())
                .unwrap()
                .token
        }

        fn assert_blocked(check: &DeleteCheck, code: &str) {
            let blocker = check.blocker.as_ref().expect("a blocker");
            assert_eq!(blocker.code, code, "{}", blocker.message);
            assert!(check.preview_id.is_none() && check.digest.is_none());
            assert_eq!(check.ready, DeleteReady::default());
            assert!(check.kept.is_empty() && check.drives.is_empty());
            assert!(!check.needs_backup && !check.folder_would_empty);
        }

        fn checked(state: &AppState, mode: &str) -> DeleteCheck {
            let check = mutation_delete_check(state, plan(state), mode.to_string(), None).unwrap();
            assert!(check.blocker.is_none(), "{:?}", check.blocker);
            check
        }

        #[cfg(feature = "agent_automation")]
        fn locally_approved_check(
            state: &AppState,
            mode: &str,
            include: UnlistedInclude,
        ) -> DeleteCheck {
            let offered = mutation_delete_check_including(
                state,
                plan(state),
                mode.to_string(),
                None,
                false,
                include,
            )
            .unwrap();
            let capability = offered
                .link_hold
                .and_then(|hold| hold.approval_capability)
                .expect("the completed held check offers one local capability");
            let native =
                mutation_delete_link_hold_native_approval_begin(state, capability).unwrap();
            mutation_delete_check_including_after_native_yes(
                state,
                plan(state),
                mode.to_string(),
                None,
                true,
                native,
                include,
            )
            .unwrap()
        }

        fn fixture(name: &str, files: &[&str]) -> (AppState, PathBuf, Vec<PathBuf>) {
            let state = AppState::memory().unwrap();
            let root = unique_temp_dir(name);
            let project = root.join("project");
            std::fs::create_dir_all(&project).unwrap();
            let sources = insert_project(&state, &project, files);
            (state, root, sources)
        }

        /// Review & clean › Delete on a project the real scanner recorded.
        #[cfg(windows)]
        #[path = "../../../delete_flow_scan_tests.rs"]
        mod scanned;

        #[test]
        fn delete_check_refuses_out_of_date_plan() {
            let (state, root, sources) = fixture("ch-delete-out-of-date", &["a.txt"]);
            let mut stale = plan(&state);
            stale.target_fingerprint = "an older check".to_string();
            let check = mutation_delete_check(&state, stale, "noBackup".to_string(), None).unwrap();
            assert_blocked(&check, "outOfDate");
            assert!(
                !state.review_delete.holds_list(),
                "a blocked check stores nothing"
            );
            assert!(sources[0].exists());
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        #[cfg(not(feature = "agent_automation"))]
        #[test]
        fn local_build_refuses_a_forged_link_hold_capability_without_approval() {
            let (state, root, sources) = fixture("ch-delete-local-link-hold", &["a.txt"]);
            let error = mutation_delete_check_including_native_approval(
                &state,
                plan(&state),
                "noBackup".to_string(),
                None,
                true,
                LinkHoldApprovalCapability {
                    challenge: "renderer-forged".to_string(),
                    generation: 1,
                },
                UnlistedInclude::default(),
            )
            .unwrap_err();
            assert!(
                error.contains("This version of Code Hangar cannot approve"),
                "{error}"
            );
            assert!(sources[0].exists());
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn delete_check_refuses_link_check_running() {
            let (state, root, _) = fixture("ch-delete-link-check", &["a.txt"]);
            let reviewed = plan(&state);
            execute_sql(
                &state,
                &format!(
                    "UPDATE relationship_index_state SET state = 'building' WHERE project_id = {PROJECT_ID}"
                ),
            );
            let check =
                mutation_delete_check(&state, reviewed, "noBackup".to_string(), None).unwrap();
            let code = check.blocker.as_ref().map(|blocker| blocker.code.clone());
            // A running link check also changes the fingerprint; the dialog
            // still names the cause the person can act on, and stores nothing.
            assert!(
                matches!(code.as_deref(), Some("linkCheckRunning")),
                "{code:?}"
            );
            assert!(!state.review_delete.holds_list());
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn delete_check_refuses_not_fully_scanned() {
            let (state, root, _) = fixture("ch-delete-partial", &["a.txt", "b.txt"]);
            let reviewed = plan(&state);
            execute_sql(
                &state,
                &format!(
                    "UPDATE nav_item SET fully_scanned = 0 WHERE id = {}",
                    PROJECT_ID + 1
                ),
            );
            let check =
                mutation_delete_check(&state, reviewed, "noBackup".to_string(), None).unwrap();
            let code = check.blocker.as_ref().map(|blocker| blocker.code.clone());
            assert!(
                matches!(code.as_deref(), Some("notFullyScanned")),
                "{code:?}"
            );
            assert!(!state.review_delete.holds_list());
            let _ = std::fs::remove_dir_all(root);
        }

        /// A cloud-synced file no longer refuses the whole list: it stays,
        /// listed by path, and everything else can be deleted. Backup and move
        /// still refuse the list.
        #[test]
        fn delete_check_keeps_cloud_entries_and_offers_the_rest() {
            let (state, root, sources) = fixture("ch-delete-cloud", &["a.txt", "b.txt"]);
            execute_sql(
                &state,
                &format!(
                    "UPDATE node SET is_reparse = 1, reparse_kind = 'cloud_local' WHERE id = {}",
                    PROJECT_ID + 2
                ),
            );
            for mode in ["noBackup", "backupThenDelete"] {
                let check =
                    mutation_delete_check(&state, plan(&state), mode.to_string(), None).unwrap();
                assert!(check.blocker.is_none(), "{mode}: {:?}", check.blocker);
                assert_eq!(check.ready.files, 1, "{mode}");
                assert!(!check.folder_would_empty, "{mode}");
                let cloud = check
                    .kept
                    .iter()
                    .find(|group| group.reason == "cloudOnly")
                    .expect("the cloud file is reported as kept");
                assert_eq!(cloud.count, 1);
                assert_eq!(check.staying_links_total, 1);
                assert_eq!(
                    check.staying_links,
                    [DeleteStayingLink {
                        path: "b.txt".to_string(),
                        kind: "cloudOnly".to_string(),
                    }]
                );
            }
            // Move still refuses a list with a cloud-synced entry.
            let error = crate::mutation_preview_protected(&state, plan(&state)).unwrap_err();
            assert!(error.contains("synced by a cloud service"), "{error}");
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        /// A real junction inside a folder item: the check lists it by path,
        /// the delete removes every other file, and the link, the folder
        /// holding it and the folder it points to all stay.
        #[cfg(windows)]
        #[test]
        fn junction_in_a_folder_stays_and_everything_else_is_deleted() {
            let (state, root, sources) = fixture("ch-delete-junction", &["a.txt", "pkg\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let outside = root.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::write(outside.join("must-survive.txt"), "outside").unwrap();
            let link = project.join("pkg").join("link");
            let status = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(&outside)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            let link_id = PROJECT_ID + 50;
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO node(id, kind, path, name, is_reparse, reparse_kind,
                                          size_apparent, first_seen_at, last_seen_at, present)
                         VALUES(?1, 'directory', ?2, 'link', 1, 'junction', 0,
                                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                        params![link_id, link.to_string_lossy().as_ref()],
                    )?;
                    conn.execute(
                        "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                              display_name, item_kind, priority, sort_key,
                                              fully_scanned)
                         VALUES(?1, ?2, ?1, 'pkg\\link', 'pkg\\link', 'link', 'directory', 10,
                                'pkg\\link', 1)",
                        params![link_id, PROJECT_ID],
                    )?;
                    Ok(())
                })
                .unwrap();

            let check = checked(&state, "noBackup");
            assert_eq!(check.ready.files, 2);
            assert_eq!(
                check.staying_links,
                [DeleteStayingLink {
                    path: "pkg\\link".to_string(),
                    kind: "link".to_string(),
                }]
            );
            let grant = mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "noBackup".to_string(),
                check.ready.files,
                true,
            )
            .unwrap()
            .grant;
            let summary = mutation_delete_start(
                &state,
                grant,
                check.preview_id.unwrap(),
                check.digest.unwrap(),
                "noBackup".to_string(),
            )
            .unwrap();
            assert_eq!(summary.done_files, 2, "{summary:?}");
            assert!(sources.iter().all(|source| !source.exists()));
            assert!(std::fs::symlink_metadata(&link).is_ok(), "the link stays");
            assert!(project.join("pkg").is_dir(), "its folder stays");
            assert_eq!(
                std::fs::read_to_string(outside.join("must-survive.txt")).unwrap(),
                "outside"
            );
            assert!(!summary.folder_empty);
            assert!(summary
                .kept
                .iter()
                .any(|group| group.reason == "link" && group.count == 1));

            // Move still refuses a list with a link, and says why.
            let error = crate::mutation_preview_protected(&state, plan(&state)).unwrap_err();
            assert!(error.contains("can't move links"), "{error}");
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// With no link hold at all, confirm and start still read
        /// the kept links again. A real junction that pointed outside the
        /// project when checked, then retargeted at a folder of files in the
        /// list, refuses the confirm and the start; nothing is deleted.
        #[cfg(windows)]
        #[test]
        fn a_link_retargeted_into_the_list_refuses_confirm_and_start() {
            let (state, root, sources) = fixture("ch-delete-link-moved", &["a.txt", "pkg\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let outside = root.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let link = project.join("link");
            let point = |target: &Path| {
                let _ = std::fs::remove_dir(&link);
                let status = std::process::Command::new("cmd.exe")
                    .args(["/d", "/c", "mklink", "/J"])
                    .arg(&link)
                    .arg(target)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap();
                assert!(status.success());
            };
            point(&outside);
            let link_id = PROJECT_ID + 70;
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO node(id, kind, path, name, is_reparse, reparse_kind,
                                          size_apparent, first_seen_at, last_seen_at, present)
                         VALUES(?1, 'directory', ?2, 'link', 1, 'junction', 0,
                                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                        params![link_id, link.to_string_lossy().as_ref()],
                    )?;
                    conn.execute(
                        "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                              display_name, item_kind, priority, sort_key,
                                              fully_scanned)
                         VALUES(?1, ?2, ?1, 'link', 'link', 'link', 'directory', 10, 'link', 1)",
                        params![link_id, PROJECT_ID],
                    )?;
                    Ok(())
                })
                .unwrap();

            let check = checked(&state, "noBackup");
            assert_eq!(check.ready.files, 2, "the link keeps nothing yet");
            let confirm = || {
                mutation_delete_confirm(
                    &state,
                    check.preview_id.clone().unwrap(),
                    check.digest.clone().unwrap(),
                    "noBackup".to_string(),
                    check.ready.files,
                    true,
                )
            };
            // Now it points to pkg, where b.txt is: b.txt must stay.
            point(&project.join("pkg"));
            assert_eq!(confirm().unwrap_err(), LINKS_CHANGED);
            // Pointed back: the same links, so the list can be confirmed.
            point(&outside);
            let grant = confirm().unwrap().grant;
            // Retargeted between confirm and start: nothing is deleted.
            point(&project.join("pkg"));
            let error = mutation_delete_start(
                &state,
                grant,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "noBackup".to_string(),
            )
            .unwrap_err();
            assert_eq!(error, LINKS_CHANGED);
            assert!(error.contains("Press Check again"));
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0);
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// A real junction at `link` to `target`, recorded as the scan records a link.
        #[cfg(all(windows, feature = "agent_automation"))]
        fn add_junction(state: &AppState, link: &Path, target: &Path, relative: &str, id: i64) {
            let status = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO node(id, kind, path, name, is_reparse, reparse_kind,
                                          size_apparent, first_seen_at, last_seen_at, present)
                         VALUES(?1, 'directory', ?2, ?3, 1, 'junction', 0,
                                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                        params![id, link.to_string_lossy().as_ref(), last_segment(link)],
                    )?;
                    conn.execute(
                        "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                              display_name, item_kind, priority, sort_key,
                                              fully_scanned)
                         VALUES(?1, ?2, ?1, ?3, ?3, ?4, 'directory', 10, ?3, 1)",
                        params![id, PROJECT_ID, relative, last_segment(link)],
                    )?;
                    Ok(())
                })
                .unwrap();
        }

        /// Product contract: a request to delete past a link hold
        /// is refused when there is no hold to pass. In the Local edition it
        /// is always refused, and says nothing about any AI.
        #[test]
        fn a_request_to_delete_past_a_link_hold_is_refused_without_a_hold() {
            let (state, root, sources) = fixture("ch-delete-no-hold", &["a.txt"]);
            let check = mutation_delete_check_with(
                &state,
                plan(&state),
                "noBackup".to_string(),
                None,
                true,
            )
            .unwrap();
            #[cfg(feature = "agent_automation")]
            assert_blocked(&check, "linkHoldChanged");
            #[cfg(not(feature = "agent_automation"))]
            {
                assert_blocked(&check, "linkHold");
                let message = &check.blocker.as_ref().unwrap().message;
                for word in ["AI", "second opinion", "Second opinion", "Jev"] {
                    assert!(!message.contains(word), "{message}");
                }
                let capability = LinkHoldApprovalCapability {
                    challenge: "renderer-cannot-add-this-feature".to_string(),
                    generation: 1,
                };
                let direct = mutation_delete_check_including_approval_capability(
                    &state,
                    plan(&state),
                    "noBackup".to_string(),
                    None,
                    true,
                    Some(capability.clone()),
                    UnlistedInclude::default(),
                )
                .unwrap_err();
                assert!(
                    direct.contains("This version of Code Hangar cannot approve"),
                    "{direct}"
                );
                let native = mutation_delete_check_including_native_approval(
                    &state,
                    plan(&state),
                    "noBackup".to_string(),
                    None,
                    true,
                    capability,
                    UnlistedInclude::default(),
                )
                .unwrap_err();
                assert!(
                    native.contains("This version of Code Hangar cannot approve"),
                    "{native}"
                );
            }
            assert!(!state.review_delete.holds_list());
            assert!(sources[0].exists());
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        /// A real junction back to a folder above the project keeps the whole
        /// list. Model advice never passes it. Only the one-shot local warning
        /// native Yes records an approval for this exact list, way to delete and
        /// links; the delete then takes every file except the link, never
        /// follows it, and uses that approval once.
        #[cfg(all(windows, feature = "agent_automation"))]
        #[test]
        fn a_link_hold_is_passed_only_by_a_one_shot_local_approval_for_this_list() {
            let (state, root, sources) = fixture("ch-delete-link-hold", &["a.txt", "pkg\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            std::fs::write(root.join("above.txt"), "above").unwrap();
            let link = project.join("pkg").join("up");
            add_junction(&state, &link, &root, "pkg\\up", PROJECT_ID + 60);

            // Held: nothing can go, and the dialog is told why.
            let held = checked(&state, "noBackup");
            assert_eq!(held.ready.files, 0);
            let hold = held.link_hold.clone().expect("the hold is reported");
            assert!(hold.passable && !hold.passed);
            assert_eq!(hold.unread, 0);
            assert_eq!(hold.links.len(), 1);
            assert_eq!(hold.links[0].path, "pkg\\up");
            assert_eq!(hold.links[0].levels_above, 1);
            assert!(!state.review_delete.holds_list());

            // Opening the native question consumes the wire capability and
            // exposes only backend-retained facts. Dropping the private
            // continuation models No/close: it records no local approval.
            let native = mutation_delete_link_hold_native_approval_begin(
                &state,
                hold.approval_capability.clone().unwrap(),
            )
            .unwrap();
            let facts = native.facts();
            assert_eq!(
                facts.target_root,
                crate::review_evidence::path_key(&project)
            );
            assert_eq!(facts.mode, "noBackup");
            assert_eq!(facts.list_files, 2);
            assert_eq!(facts.held_links, 1);
            assert_eq!(facts.held_link_samples, hold.links);
            assert_eq!(facts.link_subject.len(), 64);
            assert_eq!(facts.list_digest.len(), 64);
            drop(native);

            let current = plan(&state);
            let subject = hangar_mutation::LinkTargetKeeps::read(
                &project,
                &[hangar_mutation::ReviewDeleteKept {
                    path: link.clone(),
                    relative: "pkg\\up".to_string(),
                    reason: KeptReason::Link,
                }],
            )
            .link_hold_subject()
            .unwrap();
            let key = |mode: &str, fingerprint: &str, subject: &str| {
                crate::link_hold::pass_key(
                    current.target.node_id,
                    fingerprint,
                    mode,
                    subject,
                    UnlistedInclude::default(),
                )
            };
            let past = |mode: &str| {
                mutation_delete_check_with(&state, plan(&state), mode.to_string(), None, true)
                    .unwrap()
            };
            let approve =
                |mode: &str| locally_approved_check(&state, mode, UnlistedInclude::default());
            // No local approval at all.
            assert_blocked(&past("noBackup"), "linkHoldNoApproval");
            // Model answers, including an exact Yes, stay advisory and cannot
            // satisfy the mutation precondition.
            let answers = &state.link_hold_answers;
            answers.record_yes(
                &key("recycleBin", &current.target_fingerprint, &subject),
                &subject,
            );
            answers.record_yes(&key("noBackup", "an older check", &subject), &subject);
            answers.record_yes(
                &key("noBackup", &current.target_fingerprint, "other links"),
                "other links",
            );
            let this_list = key("noBackup", &current.target_fingerprint, &subject);
            answers.record_yes(&this_list, &subject);
            assert_blocked(&past("noBackup"), "linkHoldNoApproval");
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0);

            // The explicit native-confirmed local decision passes this list: every file can go,
            // and the link stays.
            let passed = approve("noBackup");
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
            assert_eq!(passed.ready.files, 2);
            assert!(passed.link_hold.as_ref().is_some_and(|hold| hold.passed));
            assert_eq!(
                passed.staying_links,
                [DeleteStayingLink {
                    path: "pkg\\up".to_string(),
                    kind: "link".to_string(),
                }]
            );
            // Native Yes for the link hold is not the destructive
            // confirmation. Without the separate reviewed-delete grant,
            // start refuses and leaves both files and the local approval.
            let no_delete_confirmation = mutation_delete_start(
                &state,
                "link-hold-approval-is-not-a-delete-grant".to_string(),
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "noBackup".to_string(),
            )
            .unwrap_err();
            assert_eq!(no_delete_confirmation, GRANT_USED_OR_EXPIRED);
            assert!(sources.iter().all(|source| source.exists()));
            assert!(state.link_hold_approvals.has_available(&this_list));
            // An automatic/ordinary recheck may use a live approval but cannot
            // renew one. Once expired, the old `past_link_hold=true` state is
            // refused until another explicit native-confirmed decision occurs.
            state
                .link_hold_approvals
                .age_for_test(crate::link_hold::RECORD_VALID_FOR);
            assert_blocked(&past("noBackup"), "linkHoldNoApproval");
            assert!(!state.link_hold_approvals.has_available(&this_list));
            let passed = approve("noBackup");
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);

            // Taking an approval has the same one-shot property as expiry:
            // an ordinary recheck carrying the old UI state cannot recreate it.
            assert!(state
                .link_hold_approvals
                .take_pass(&this_list, &subject, None)
                .is_some());
            assert_blocked(&past("noBackup"), "linkHoldNoApproval");
            assert!(!state.link_hold_approvals.has_available(&this_list));
            let passed = approve("noBackup");
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);

            let confirm = |passed: &DeleteCheck| {
                mutation_delete_confirm(
                    &state,
                    passed.preview_id.clone().unwrap(),
                    passed.digest.clone().unwrap(),
                    "noBackup".to_string(),
                    passed.ready.files,
                    true,
                )
            };
            // The local approval must still be there when the delete is
            // confirmed and started.
            state.link_hold_approvals.forget(&this_list);
            assert!(confirm(&passed).is_err());

            let passed = approve("noBackup");
            let grant = confirm(&passed).unwrap().grant;
            state.link_hold_approvals.forget(&this_list);
            let error = mutation_delete_start(
                &state,
                grant,
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "noBackup".to_string(),
            )
            .unwrap_err();
            assert!(error.contains("Nothing was deleted"), "{error}");
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0);

            // Once more, with the local approval kept to the end.
            let passed = approve("noBackup");
            let grant = confirm(&passed).unwrap().grant;
            let summary = mutation_delete_start(
                &state,
                grant,
                passed.preview_id.unwrap(),
                passed.digest.unwrap(),
                "noBackup".to_string(),
            )
            .unwrap();
            assert_eq!(summary.done_files, 2, "{summary:?}");
            assert!(sources.iter().all(|source| !source.exists()));
            assert!(std::fs::symlink_metadata(&link).is_ok(), "the link stays");
            assert_eq!(
                std::fs::read_to_string(root.join("above.txt")).unwrap(),
                "above",
                "what the link points to is never touched"
            );
            // The local approval was used; the model answer was neither
            // required nor consumed.
            assert!(!state.link_hold_approvals.has_available(&this_list));
            assert!(answers.has_yes(&this_list));
            // The delete's own record identifies the local decision.
            let (record, activity) = recorded_pass(&state, summary.operation_id);
            let pass = record.link_hold_pass.expect("the record names the pass");
            assert_eq!(pass.links_kept, 1);
            assert_eq!(pass.answered_by, "You (local decision)");
            assert!(pass.answer_id.starts_with("local:"));
            assert_eq!(
                activity
                    .link_hold_pass
                    .map(|pass| (pass.links_kept, pass.answered_by)),
                Some((1, "You (local decision)".to_string()))
            );
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// A renderer cannot turn a wire capability into local authority. The
        /// native begin spends it; No/error is represented by dropping the
        /// private continuation; changed facts and concurrent replacement are
        /// refused after Yes; no challenge can be replayed.
        #[cfg(all(windows, feature = "agent_automation"))]
        #[test]
        fn stale_changed_and_retried_link_hold_capabilities_never_approve() {
            let (state, root, sources) =
                fixture("ch-delete-link-capability-stale", &["a.txt", "pkg\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let link = project.join("pkg").join("up");
            add_junction(&state, &link, &root, "pkg\\up", PROJECT_ID + 66);

            let offered = checked(&state, "noBackup");
            let old = offered
                .link_hold
                .unwrap()
                .approval_capability
                .expect("first generation");
            let offered = checked(&state, "noBackup");
            let current = offered
                .link_hold
                .unwrap()
                .approval_capability
                .expect("current generation");
            assert!(current.generation > old.generation);

            let stale = mutation_delete_link_hold_native_approval_begin(&state, old).unwrap_err();
            assert!(stale.contains("no longer applies"), "{stale}");

            // A direct API/IPC attempt is refused and spends even a current
            // capability. It cannot then be replayed through the native path.
            let direct = mutation_delete_check_including_approval_capability(
                &state,
                plan(&state),
                "noBackup".to_string(),
                None,
                true,
                Some(current.clone()),
                UnlistedInclude::default(),
            )
            .unwrap_err();
            assert!(direct.contains("Windows must confirm"), "{direct}");
            let retry =
                mutation_delete_link_hold_native_approval_begin(&state, current).unwrap_err();
            assert!(retry.contains("no longer applies"), "{retry}");

            // Native Yes cannot bless a request whose mode differs from the
            // exact server facts retained with the capability.
            let changed_capability = checked(&state, "noBackup")
                .link_hold
                .unwrap()
                .approval_capability
                .expect("generation for changed facts");
            let changed_replay = changed_capability.clone();
            let changed_native =
                mutation_delete_link_hold_native_approval_begin(&state, changed_capability)
                    .unwrap();
            assert_eq!(changed_native.facts().mode, "noBackup");
            let changed = mutation_delete_check_including_after_native_yes(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                None,
                true,
                changed_native,
                UnlistedInclude::default(),
            )
            .unwrap();
            assert_blocked(&changed, "linkHoldNoApproval");
            assert!(
                mutation_delete_link_hold_native_approval_begin(&state, changed_replay).is_err(),
                "the capability was spent before the native question"
            );

            // Native No/close drops the already-consumed private continuation;
            // a renderer cannot recover it from the wire challenge.
            let cancelled_capability = checked(&state, "noBackup")
                .link_hold
                .unwrap()
                .approval_capability
                .expect("generation for native No");
            let cancelled_replay = cancelled_capability.clone();
            let cancelled =
                mutation_delete_link_hold_native_approval_begin(&state, cancelled_capability)
                    .unwrap();
            drop(cancelled);
            assert!(
                mutation_delete_link_hold_native_approval_begin(&state, cancelled_replay).is_err(),
                "No or close consumes the capability"
            );

            let errored = checked(&state, "noBackup")
                .link_hold
                .unwrap()
                .approval_capability
                .expect("generation for the error path");
            let errored_replay = errored.clone();
            let native = mutation_delete_link_hold_native_approval_begin(&state, errored).unwrap();
            let malformed = mutation_delete_check_including_after_native_yes(
                &state,
                plan(&state),
                "not-a-delete-mode".to_string(),
                None,
                true,
                native,
                UnlistedInclude::default(),
            )
            .unwrap_err();
            assert!(
                malformed.contains("doesn't know that way of deleting"),
                "{malformed}"
            );
            let retry = mutation_delete_link_hold_native_approval_begin(&state, errored_replay)
                .unwrap_err();
            assert!(retry.contains("no longer applies"), "{retry}");

            // Another completed check while the native question is open
            // advances the target generation. Even unchanged files then make
            // the old post-Yes continuation fail closed.
            let racing = checked(&state, "noBackup")
                .link_hold
                .unwrap()
                .approval_capability
                .expect("generation opened in Windows");
            let racing_native =
                mutation_delete_link_hold_native_approval_begin(&state, racing).unwrap();
            let _replacement = checked(&state, "noBackup");
            let raced = mutation_delete_check_including_after_native_yes(
                &state,
                plan(&state),
                "noBackup".to_string(),
                None,
                true,
                racing_native,
                UnlistedInclude::default(),
            )
            .unwrap();
            assert_blocked(&raced, "linkHoldNoApproval");

            let without_capability = mutation_delete_check_including(
                &state,
                plan(&state),
                "noBackup".to_string(),
                None,
                true,
                UnlistedInclude::default(),
            )
            .unwrap();
            assert_blocked(&without_capability, "linkHoldNoApproval");

            let passed = locally_approved_check(&state, "noBackup", UnlistedInclude::default());
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
            assert!(passed.link_hold.as_ref().is_some_and(|hold| hold.passed));
            assert!(sources.iter().all(|source| source.exists()));
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// Confirm and start read the kept links again. A real junction
        /// retargeted after the check (still holding the list, but pointing
        /// somewhere else) refuses the confirm and the start: nothing is
        /// deleted and the local approval isn't used. Pointed back, the same
        /// list goes on.
        #[cfg(all(windows, feature = "agent_automation"))]
        #[test]
        fn a_link_retargeted_after_the_check_refuses_confirm_and_start() {
            let (state, root, sources) =
                fixture("ch-delete-link-retarget", &["a.txt", "pkg\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let link = project.join("pkg").join("up");
            add_junction(&state, &link, &root, "pkg\\up", PROJECT_ID + 63);
            let retarget = |target: &Path| {
                std::fs::remove_dir(&link).unwrap();
                let status = std::process::Command::new("cmd.exe")
                    .args(["/d", "/c", "mklink", "/J"])
                    .arg(&link)
                    .arg(target)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap();
                assert!(status.success());
            };
            let current = plan(&state);
            let subject = crate::link_hold::subject_now(
                &project,
                &[hangar_mutation::ReviewDeleteKept {
                    path: link.clone(),
                    relative: "pkg\\up".to_string(),
                    reason: KeptReason::Link,
                }],
            )
            .unwrap();
            let this_list = crate::link_hold::pass_key(
                current.target.node_id,
                &current.target_fingerprint,
                "noBackup",
                &subject,
                UnlistedInclude::default(),
            );
            let passed = locally_approved_check(&state, "noBackup", UnlistedInclude::default());
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
            assert_eq!(passed.ready.files, 2);
            let confirm = || {
                mutation_delete_confirm(
                    &state,
                    passed.preview_id.clone().unwrap(),
                    passed.digest.clone().unwrap(),
                    "noBackup".to_string(),
                    passed.ready.files,
                    true,
                )
            };
            // Retargeted to the folder being cleaned itself: it still holds the
            // whole list, but it isn't the link the approval was about.
            retarget(&project);
            let error = confirm().unwrap_err();
            assert_eq!(error, LINK_HOLD_CHANGED);
            // Pointed back: the same links, so the list can be confirmed.
            retarget(&root);
            let grant = confirm().unwrap().grant;
            // Retargeted between confirm and start: nothing is deleted.
            retarget(&project);
            let error = mutation_delete_start(
                &state,
                grant,
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "noBackup".to_string(),
            )
            .unwrap_err();
            assert_eq!(error, LINK_HOLD_CHANGED);
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0);
            assert!(
                state.link_hold_approvals.has_available(&this_list),
                "the local approval wasn't used"
            );
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// The operation's record and its Past actions row.
        #[cfg(all(windows, feature = "agent_automation"))]
        fn recorded_pass(
            state: &AppState,
            operation_id: i64,
        ) -> (
            hangar_mutation::ReviewDeletePlanRecord,
            hangar_core::ReviewDeleteActivity,
        ) {
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    let (kind, json): (String, String) = conn.query_row(
                        "SELECT kind, plan_json FROM operation WHERE id = ?1",
                        [operation_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?;
                    let record = serde_json::from_str(&json).unwrap();
                    let activity = review_delete_activity(conn, operation_id, &kind)?.unwrap();
                    Ok((record, activity))
                })
                .unwrap()
        }

        /// "Back up, then delete" past a link hold claims the local approval
        /// when its backup starts, so a long backup can't expire it, and binds
        /// it to that backup. Without a local approval nothing is backed up;
        /// the delete step still refuses any other backup.
        #[cfg(all(windows, feature = "agent_automation"))]
        #[test]
        fn a_backup_past_a_link_hold_claims_the_local_approval_and_binds_it_to_itself() {
            let (state, root, sources) =
                fixture("ch-delete-link-hold-backup", &["a.txt", "pkg\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let link = project.join("pkg").join("up");
            add_junction(&state, &link, &root, "pkg\\up", PROJECT_ID + 62);
            let destination = root.join("backup");
            std::fs::create_dir_all(&destination).unwrap();
            let backup_into = |destination: &Path, purpose: &str| {
                std::fs::create_dir_all(destination).unwrap();
                mutation_backup_start_for(
                    &state,
                    plan(&state),
                    destination.to_string_lossy().to_string(),
                    "standard".to_string(),
                    Some(true),
                    false,
                    enter_token(&state),
                    Some(purpose.to_string()),
                )
            };
            let backup = |purpose: &str| backup_into(&destination, purpose);
            // No local approval: nothing is backed up.
            let error = backup("deletePastLinkHold").unwrap_err();
            assert_eq!(error, crate::link_hold::BACKUP_NO_APPROVAL);
            assert!(std::fs::read_dir(&destination).unwrap().next().is_none());

            let current = plan(&state);
            let subject = hangar_mutation::LinkTargetKeeps::read(
                &project,
                &[hangar_mutation::ReviewDeleteKept {
                    path: link.clone(),
                    relative: "pkg\\up".to_string(),
                    reason: KeptReason::Link,
                }],
            )
            .link_hold_subject()
            .unwrap();
            let key = |mode: &str| {
                crate::link_hold::pass_key(
                    current.target.node_id,
                    &current.target_fingerprint,
                    mode,
                    &subject,
                    UnlistedInclude::default(),
                )
            };
            // Model advice for another way, or even an exact Yes, cannot be
            // claimed by this backup.
            state
                .link_hold_answers
                .record_yes(&key("noBackup"), &subject);
            let this_list = key("backupThenDelete");
            state.link_hold_answers.record_yes(&this_list, &subject);
            assert_eq!(
                backup("deletePastLinkHold").unwrap_err(),
                crate::link_hold::BACKUP_NO_APPROVAL
            );
            // The native-confirmed local decision records the approval. Almost 5 minutes
            // old, it is claimed and bound: after the backup it is good for
            // another 5 minutes, whatever time the backup took.
            let approved =
                locally_approved_check(&state, "backupThenDelete", UnlistedInclude::default());
            assert!(approved.blocker.is_none(), "{:?}", approved.blocker);
            let approvals = &state.link_hold_approvals;
            approvals.age_for_test(
                crate::link_hold::RECORD_VALID_FOR - std::time::Duration::from_secs(5),
            );
            let summary = backup("deletePastLinkHold").unwrap();
            assert!(summary.verified);
            approvals.age_for_test(std::time::Duration::from_secs(60));
            assert!(
                !approvals.has_available(&this_list),
                "claimed, so no longer a plain local approval"
            );
            assert!(approvals.has_pass(&this_list, &subject, Some(summary.backup_id)));

            // The check with that backup passes the hold; any other backup doesn't.
            let past = |backup_id: i64| {
                mutation_delete_check_with(
                    &state,
                    plan(&state),
                    "backupThenDelete".to_string(),
                    Some(backup_id),
                    true,
                )
                .unwrap()
            };
            let other = backup_into(&root.join("other-backup"), "delete").unwrap();
            assert_blocked(&past(other.backup_id), "linkHoldNoApproval");
            let passed = past(summary.backup_id);
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
            assert_eq!(passed.ready.files, 2);
            assert!(passed.link_hold.as_ref().is_some_and(|hold| hold.passed));
            let grant = mutation_delete_confirm(
                &state,
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "backupThenDelete".to_string(),
                passed.ready.files,
                false,
            )
            .unwrap()
            .grant;
            let done = mutation_delete_start(
                &state,
                grant,
                passed.preview_id.unwrap(),
                passed.digest.unwrap(),
                "backupThenDelete".to_string(),
            )
            .unwrap();
            assert_eq!(done.done_files, 2, "{done:?}");
            assert!(std::fs::symlink_metadata(&link).is_ok(), "the link stays");
            assert!(
                !approvals.has_pass(&this_list, &subject, Some(summary.backup_id)),
                "used once"
            );
            let (record, _) = recorded_pass(&state, done.operation_id);
            assert_eq!(record.backup_id, Some(summary.backup_id));
            assert!(record.link_hold_pass.is_some());
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// The counts-only check (Back up, then delete, before its backup)
        /// passes the same hold under the same rule.
        #[cfg(all(windows, feature = "agent_automation"))]
        #[test]
        fn the_counts_only_check_passes_a_link_hold_under_the_same_rule() {
            let (state, root, sources) = fixture("ch-delete-link-hold-counts", &["a.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let link = project.join("self");
            add_junction(&state, &link, &project, "self", PROJECT_ID + 61);
            let held = checked(&state, "backupThenDelete");
            assert!(held.needs_backup);
            assert_eq!(held.ready.files, 0);
            let hold = held.link_hold.clone().unwrap();
            assert_eq!(hold.links[0].levels_above, 0);
            let refused = mutation_delete_check_with(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                None,
                true,
            )
            .unwrap();
            assert_blocked(&refused, "linkHoldNoApproval");
            let passed =
                locally_approved_check(&state, "backupThenDelete", UnlistedInclude::default());
            assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
            assert_eq!(passed.ready.files, 1);
            assert!(passed.link_hold.unwrap().passed);
            // The held list before approval has no time limit; the one checked past the link
            // carries the local approval's, so the dialog can show it and check again in time.
            assert!(held.expires_at.is_none());
            assert!(passed.expires_at.is_some());
            assert!(sources[0].exists());
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        /// A junction points at a folder in the same
        /// reviewed list. That folder's files stay, listed by path as "a link
        /// points here", in the counts-only check and in the full one; the
        /// delete never touches them.
        #[cfg(windows)]
        #[test]
        fn files_a_link_points_to_stay_and_are_listed() {
            let (state, root, sources) =
                fixture("ch-delete-link-target", &["a.txt", "vendor\\shared\\b.txt"]);
            let project = sources[0].parent().unwrap().to_path_buf();
            let link = project.join("shared");
            let status = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(project.join("vendor").join("shared"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            let link_id = PROJECT_ID + 50;
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO node(id, kind, path, name, is_reparse, reparse_kind,
                                          size_apparent, first_seen_at, last_seen_at, present)
                         VALUES(?1, 'directory', ?2, 'shared', 1, 'junction', 0,
                                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                        params![link_id, link.to_string_lossy().as_ref()],
                    )?;
                    conn.execute(
                        "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                              display_name, item_kind, priority, sort_key,
                                              fully_scanned)
                         VALUES(?1, ?2, ?1, 'shared', 'shared', 'shared', 'directory', 10,
                                'shared', 1)",
                        params![link_id, PROJECT_ID],
                    )?;
                    Ok(())
                })
                .unwrap();

            // Before the backup: counts only, the same files stay.
            let counts = checked(&state, "backupThenDelete");
            assert!(counts.needs_backup);
            assert_eq!(counts.ready.files, 1, "{counts:?}");

            let check = checked(&state, "noBackup");
            assert_eq!(check.ready.files, 1, "{check:?}");
            assert!(check
                .kept
                .iter()
                .any(|group| group.reason == "linkTarget" && group.count == 1));
            for shown in [&counts, &check] {
                assert_eq!(
                    shown.staying_links,
                    [
                        DeleteStayingLink {
                            path: "shared".to_string(),
                            kind: "link".to_string(),
                        },
                        DeleteStayingLink {
                            path: "vendor\\shared\\b.txt".to_string(),
                            kind: "linkTarget".to_string(),
                        },
                    ]
                );
            }
            let grant = mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "noBackup".to_string(),
                check.ready.files,
                true,
            )
            .unwrap()
            .grant;
            let summary = mutation_delete_start(
                &state,
                grant,
                check.preview_id.unwrap(),
                check.digest.unwrap(),
                "noBackup".to_string(),
            )
            .unwrap();
            assert_eq!(summary.done_files, 1, "{summary:?}");
            assert!(!sources[0].exists());
            assert!(sources[1].exists(), "the file the link points to stays");
            assert!(std::fs::symlink_metadata(&link).is_ok(), "the link stays");
            std::fs::remove_dir(&link).unwrap();
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn staying_links_are_sorted_listed_by_path_and_capped() {
            let mut entries: Vec<(KeptReason, String)> = (0..MAX_STAYING_LINKS + 5)
                .map(|index| {
                    (
                        KeptReason::Link,
                        format!("node_modules/.pnpm/node_modules/pkg-{index:05}"),
                    )
                })
                .collect();
            entries.push((KeptReason::Private, ".env".to_string()));
            entries.push((KeptReason::CloudOnly, "docs/synced.md".to_string()));
            entries.push((KeptReason::InsideLink, "cloud/inner.txt".to_string()));
            let (links, total) = staying_links(
                entries
                    .iter()
                    .map(|(reason, path)| (*reason, path.as_str())),
            );
            assert_eq!(total, MAX_STAYING_LINKS as u64 + 7);
            assert_eq!(links.len(), MAX_STAYING_LINKS);
            assert_eq!(links[0].path, "cloud\\inner.txt");
            assert_eq!(links[0].kind, "insideLink");
            assert_eq!(links[1].path, "docs\\synced.md");
            assert_eq!(
                links[2].path,
                "node_modules\\.pnpm\\node_modules\\pkg-00000"
            );
            assert!(links.iter().all(|link| link.path != ".env"));
        }

        /// A file could change in the list between two readings, and then the files acted on
        /// would not be the ones the reviewed check was compared with.
        #[test]
        fn the_files_come_from_the_reading_the_check_was_compared_with() {
            use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
            let (state, root, _sources) = fixture("ch-one-reading", &["a.txt", "lib\\b.txt"]);
            let reviewed = plan(&state);
            // Every statement that reads a column only the accounting asks for.
            let readings = |work: &dyn Fn(&rusqlite::Connection)| {
                let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                state
                    .db()
                    .unwrap()
                    .with_recovery_writer(|conn| {
                        let counted = Arc::clone(&count);
                        conn.authorizer(Some(move |context: AuthContext<'_>| {
                            if let AuthAction::Read {
                                table_name: "nav_item",
                                column_name: "aggregate_bytes_partial",
                            } = context.action
                            {
                                counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            }
                            Authorization::Allow
                        }))?;
                        work(conn);
                        conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)?;
                        Ok(())
                    })
                    .unwrap();
                count.load(std::sync::atomic::Ordering::Relaxed)
            };
            let compared = readings(&|conn| {
                assert!(fresh_plan_checked(conn, &reviewed).is_ok());
            });
            assert!(compared > 0);
            for policy in [
                ProtectedPolicy::Keep,
                ProtectedPolicy::Refuse,
                ProtectedPolicy::Include,
            ] {
                let listed = readings(&|conn| {
                    let gathered = concrete_items_for_plan_with(conn, &reviewed, policy, true);
                    assert_eq!(gathered.ok().unwrap().items.len(), 2);
                });
                assert_eq!(listed, compared);
            }
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn shared_files_stay_all_counted_by_full_path_and_folders_never_listed() {
            let names: Vec<String> = (0..24).map(|index| format!("lib\\s{index}.bin")).collect();
            let mut files: Vec<&str> = names.iter().map(String::as_str).collect();
            files.push("own.txt");
            let (state, root, sources) = fixture("ch-delete-shared", &files);
            // 24 files with a second name elsewhere: not this project's own.
            execute_sql(
                &state,
                &format!(
                    "UPDATE node SET link_count = 2 WHERE id BETWEEN {} AND {}",
                    PROJECT_ID + 1,
                    PROJECT_ID + 24
                ),
            );
            let reviewed = plan(&state);
            assert!(reviewed.mutation_scope.retained_count >= 24);
            let gathered = state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    concrete_items_for_plan_with(conn, &reviewed, ProtectedPolicy::Keep, true)
                        .map_err(|refusal| refusal.error)
                })
                .unwrap();
            assert_eq!(gathered.items.len(), 1);
            assert_eq!(
                gathered.shared.len(),
                24,
                "every shared file, not the first 20"
            );
            for kept in &gathered.shared {
                assert_eq!(kept.reason, KeptReason::Shared);
                assert!(kept.source.is_absolute(), "{}", kept.source.display());
                assert!(sources.contains(&kept.source));
            }

            let check = checked(&state, "noBackup");
            let shared = check
                .kept
                .iter()
                .find(|group| group.reason == "shared")
                .expect("shared files are reported as kept");
            assert_eq!(shared.count, 24);
            assert!(!check.folder_would_empty);
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn folder_count_includes_the_root_and_every_folder_between_it_and_the_files() {
            let root = Path::new(r"C:\Projects\Payments");
            let files = [
                PathBuf::from(r"C:\Projects\Payments\README.md"),
                PathBuf::from(r"C:\Projects\Payments\src\a\b\deep.rs"),
                PathBuf::from(r"C:\Projects\Payments\src\a\b\deeper.rs"),
                PathBuf::from(r"\\?\C:\Projects\Payments\SRC\lib.rs"),
                PathBuf::from(r"C:\Elsewhere\x.rs"),
            ];
            // The project folder, src, src\a, src\a\b.
            assert_eq!(folders_below(root, files.iter().map(PathBuf::as_path)), 4);
            assert_eq!(
                folders_below(root, files[..1].iter().map(PathBuf::as_path)),
                1
            );
            // Nothing in the list: no folder.
            assert_eq!(folders_below(root, std::iter::empty()), 0);
            // A single-file check has no folder below it.
            let single = Path::new(r"C:\Projects\Payments\README.md");
            assert_eq!(folders_below(single, [single]), 0);
        }

        #[cfg(windows)]
        #[test]
        fn folder_count_accepts_an_existing_ordinary_case_alias() {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("ProjectRoot");
            let folder = root.join("Source");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("item.md"), "local").unwrap();
            let aliased_file = temp
                .path()
                .join("projectroot")
                .join("source")
                .join("item.md");

            assert_eq!(folders_below(&root, [aliased_file.as_path()]), 2);
        }

        #[cfg(windows)]
        #[test]
        fn folder_count_and_backup_containment_keep_case_sensitive_siblings_distinct() {
            let temp = tempfile::tempdir().unwrap();
            let parent = temp.path().join("case-sensitive-parent");
            std::fs::create_dir(&parent).unwrap();
            if !enable_case_sensitive(&parent) {
                eprintln!("skipped: this PC cannot make a case-sensitive test folder");
                return;
            }
            let upper = parent.join("Foo");
            let lower = parent.join("foo");
            std::fs::create_dir(&upper).unwrap();
            std::fs::create_dir(&lower).unwrap();
            let upper_file = upper.join("upper.md");
            let lower_file = lower.join("lower.md");
            std::fs::write(&upper_file, "upper").unwrap();
            std::fs::write(&lower_file, "lower").unwrap();

            assert_eq!(
                folders_below(&parent, [upper_file.as_path(), lower_file.as_path()]),
                3
            );
            assert!(!is_inside(&lower.join("backup"), &upper));
        }

        #[cfg(windows)]
        #[test]
        fn backup_containment_requires_native_proof_for_a_case_alias() {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("ProjectRoot");
            std::fs::create_dir(&root).unwrap();
            assert!(is_inside(
                &temp.path().join("projectroot").join("backup"),
                &root
            ));

            let missing_root = temp.path().join("MissingRoot");
            assert!(!is_inside(
                &temp.path().join("missingroot").join("backup"),
                &missing_root
            ));
        }

        #[test]
        fn folder_removed_only_when_the_path_is_gone() {
            let dir = unique_temp_dir("ch-delete-folder-gone");
            std::fs::create_dir_all(&dir).unwrap();
            assert!(
                !folder_is_gone(&dir),
                "an empty folder that is there wasn't removed"
            );
            std::fs::remove_dir(&dir).unwrap();
            assert!(folder_is_gone(&dir));
            assert!(
                !folder_is_gone(Path::new(r"\\server\share\gone")),
                "an unapproved remote path is ambiguous, never authoritative absence"
            );
        }

        #[test]
        fn delete_check_keeps_private_per_item() {
            let (state, root, sources) = fixture("ch-delete-private", &["a.txt", ".env"]);
            let reviewed = plan(&state);
            let gathered = state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    concrete_items_for_plan_with(conn, &reviewed, ProtectedPolicy::Keep, true)
                        .map_err(|refusal| refusal.error)
                })
                .unwrap();
            assert_eq!(gathered.items.len(), 1);
            assert_eq!(gathered.items[0].source, sources[0]);
            assert_eq!(gathered.kept.len(), 1);
            assert_eq!(gathered.kept[0].reason, KeptReason::Private);

            let check = checked(&state, "noBackup");
            assert_eq!(check.ready.files, 1);
            assert_eq!(check.ready.items, 1);
            let private = check
                .kept
                .iter()
                .find(|group| group.reason == "private")
                .expect("the private file is reported as kept");
            assert_eq!(private.count, 1);
            // Only the last path segment ever reaches the screen.
            assert_eq!(private.examples, vec![".env".to_string()]);
            let wire = serde_json::to_string(&check).unwrap();
            assert!(!wire.contains(&*root.to_string_lossy()), "{wire}");
            assert!(!check.folder_would_empty);
            assert!(
                check.preview_id.is_some() && check.digest.as_deref().unwrap().starts_with("v2:")
            );
            assert!(check.expires_at.is_some());
            // Every drive reports its Recycle Bin state, whatever the mode.
            assert!(!check.drives.is_empty());
            for drive in &check.drives {
                assert_ne!(drive.recycle_bin.as_ref().unwrap().state, "notOffered");
            }
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0, "a check journals nothing");
            let _ = std::fs::remove_dir_all(root);
        }

        /// Product contract: a project can be cleaned completely.
        /// With private files ticked, the project's own `.env` joins the list
        /// (and the delete question says so); `.ssh` never does, whatever is ticked.
        #[test]
        fn ticked_private_files_join_the_list_but_ssh_never_does() {
            let (state, root, sources) = fixture(
                "ch-delete-private-ticked",
                &["a.txt", ".env", ".ssh/id_ed25519"],
            );
            let all = UnlistedInclude {
                private: true,
                protected: true,
                ..UnlistedInclude::default()
            };
            let check = mutation_delete_check_including(
                &state,
                plan(&state),
                "noBackup".to_string(),
                None,
                false,
                all,
            )
            .unwrap();
            assert!(check.blocker.is_none(), "{:?}", check.blocker);
            assert_eq!(check.ready.files, 2, "a.txt and .env");
            let stays: Vec<&str> = check
                .kept
                .iter()
                .flat_map(|group| group.examples.iter().map(String::as_str))
                .collect();
            assert!(stays.contains(&"id_ed25519"), "{stays:?}");
            assert!(!stays.contains(&".env"), "{stays:?}");
            // Unticked, the same check keeps the .env as before.
            let plain = checked(&state, "noBackup");
            assert_eq!(plain.ready.files, 1);
            // The question names the private files the person included.
            assert_eq!(
                private_and_shared_sentence(0, 0, false),
                "Private files and shared files always stay."
            );
            let backed = private_and_shared_sentence(2, 1, true);
            assert!(backed.contains("include 2 private files"), "{backed}");
            assert!(backed.contains("keep it somewhere safe"), "{backed}");
            assert!(backed.contains("include 1 protected file"), "{backed}");
            assert!(backed.ends_with("Shared files always stay."), "{backed}");
            // Counted wherever they were found, ticked folders included.
            assert_eq!(
                private_and_protected_counts([
                    r"C:\p\node_modules\pkg\.npmrc",
                    r"C:\p\.env",
                    r"C:\p\.cargo\config.toml",
                    r"C:\p\.git\HEAD",
                    r"C:\p\src\main.rs",
                ]),
                (2, 1)
            );
            assert!(
                sources.iter().all(|source| source.exists()),
                "a check deletes nothing"
            );
            let _ = std::fs::remove_dir_all(root);
        }

        /// Names that are private now (`.env.local`,
        /// `.npmrc`, `id_ed25519`, `production.env`) in files Code Hangar's
        /// list recorded as ordinary when they were scanned. Read by name again
        /// at the check, they stay, and so at the confirm and the start; the
        /// delete's own backup never copies them either.
        #[test]
        fn files_private_by_name_now_stay_even_when_scanned_as_ordinary() {
            let names = [
                "a.txt",
                ".env.local",
                ".npmrc",
                "id_ed25519",
                "production.env",
            ];
            let (state, root, sources) = fixture("ch-delete-private-now", &names);
            execute_sql(
                &state,
                "UPDATE nav_item SET is_sensitive = 0, protected_level = NULL",
            );

            // Back up, then delete: its backup copies a.txt only.
            let destination = root.join("backup");
            std::fs::create_dir_all(&destination).unwrap();
            let backup = mutation_backup_start_for(
                &state,
                plan(&state),
                destination.to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap();
            assert_eq!(backup.item_count, 1);
            let mut copied = Vec::new();
            let mut folders = vec![destination.clone()];
            while let Some(folder) = folders.pop() {
                for entry in std::fs::read_dir(folder).unwrap() {
                    let entry = entry.unwrap();
                    if entry.file_type().unwrap().is_dir() {
                        folders.push(entry.path());
                    } else {
                        copied.push(entry.file_name().to_string_lossy().to_string());
                    }
                }
            }
            for name in &names[1..] {
                assert!(
                    !copied.iter().any(|copy| copy == name),
                    "{name}: {copied:?}"
                );
            }

            // The check keeps them, the confirm counts only a.txt, the start
            // deletes only a.txt and reports them as staying.
            let check = checked(&state, "noBackup");
            assert_eq!(check.ready.files, 1);
            let private = check
                .kept
                .iter()
                .find(|group| group.reason == "private")
                .expect("kept as private");
            assert_eq!(private.count, 4);
            assert!(mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "noBackup".to_string(),
                5,
                true,
            )
            .is_err());
            let grant = mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "noBackup".to_string(),
                1,
                true,
            )
            .unwrap()
            .grant;
            let summary = mutation_delete_start(
                &state,
                grant,
                check.preview_id.unwrap(),
                check.digest.unwrap(),
                "noBackup".to_string(),
            )
            .unwrap();
            assert_eq!(summary.done_files, 1);
            assert!(!sources[0].exists());
            for source in &sources[1..] {
                assert!(source.exists(), "{}", source.display());
            }
            assert!(
                summary
                    .kept
                    .iter()
                    .any(|group| group.reason == "private" && group.count == 4),
                "{:?}",
                summary.kept
            );
            let _ = std::fs::remove_dir_all(root);
        }

        /// Every candidate is read by name once more where the list is made,
        /// however it was found: one handed over as an ordinary file (as a
        /// stale record could) never becomes a candidate.
        #[test]
        fn a_file_private_by_name_is_never_a_candidate_however_it_arrives() {
            let (state, root, sources) = fixture("ch-delete-by-name", &["a.txt", ".env.local"]);
            let reviewed = plan(&state);
            let mut gathered = state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    concrete_items_for_plan_with(conn, &reviewed, ProtectedPolicy::Keep, true)
                        .map_err(|refusal| refusal.error)
                })
                .unwrap();
            gathered.kept.retain(|kept| kept.source != sources[1]);
            let facts = hangar_mutation::inspect_review_delete_file(&sources[1]).unwrap();
            gathered.items.push(crate::ConcreteMutationItem {
                source: sources[1].clone(),
                relative: ".env.local".to_string(),
                expected_source_stamp: facts.stamp,
                expected_source_hash: facts.blake3,
                has_extra_data: false,
            });
            let way = CheckWay {
                mode: ReviewDeleteMode::NoBackup,
                backup_id: None,
                past_link_hold: false,
                pending_approval: None,
                include: UnlistedInclude::default(),
            };
            let Finished::Review { check, store, .. } =
                finish(&state, &way, gathered, None, &SilentWatcher).unwrap()
            else {
                panic!("a reviewed list");
            };
            assert_eq!(check.ready.files, 1);
            assert!(check
                .kept
                .iter()
                .any(|group| group.reason == "private" && group.count == 1));
            let (preview, _, _) = *store.expect("a list to hold");
            assert!(preview.ready.iter().all(|file| file.path != sources[1]));
            let none = UnlistedInclude::default();
            let private = UnlistedInclude {
                private: true,
                protected: true,
                git: true,
                ..UnlistedInclude::default()
            };
            assert_eq!(
                kept_by_name(Path::new(r"C:\p\.ssh\config"), none),
                Some(KeptReason::Private)
            );
            assert_eq!(kept_by_name(Path::new(r"C:\p\.git\HEAD"), none), None);
            assert_eq!(kept_by_name(Path::new(r"C:\p\.env.example"), none), None);
            // Private files ticked: a private file may go, `.ssh` never does.
            assert_eq!(
                kept_by_name(Path::new(r"C:\p\.env"), none),
                Some(KeptReason::Private)
            );
            assert_eq!(kept_by_name(Path::new(r"C:\p\.env"), private), None);
            assert_eq!(
                kept_by_name(Path::new(r"C:\p\.ssh\id_ed25519"), private),
                Some(KeptReason::Private)
            );
            assert_eq!(
                kept_by_kind(r"C:\p\.ssh\config", private),
                Some(KeptReason::Private)
            );
            // Git history follows the Git tick, other protected files the protected tick.
            let git_only = UnlistedInclude {
                git: true,
                ..UnlistedInclude::default()
            };
            assert_eq!(
                kept_by_kind(r"C:\p\.git\HEAD", none),
                Some(KeptReason::Protected)
            );
            assert_eq!(kept_by_kind(r"C:\p\.git\HEAD", git_only), None);
            assert_eq!(
                kept_by_kind(r"C:\p\.env", git_only),
                Some(KeptReason::Private)
            );
            assert_eq!(kept_by_kind(r"C:\p\src\main.rs", none), None);
            // The approval key names every tick, in a fixed order.
            assert_eq!(none.key(), "");
            assert_eq!(git_only.key(), "unlisted:git");
            assert_eq!(private.key(), "unlisted:git+private+protected");
            let _ = std::fs::remove_dir_all(root);
        }

        /// The mode is switched on: the check reports a real Recycle Bin state
        /// for every drive (never `notOffered`), frees nothing, and a drive that
        /// isn't `fits` can't be confirmed. Nothing is journaled or sent.
        #[test]
        fn recycle_bin_mode_is_offered_with_drive_states() {
            const { assert!(RECYCLE_MODE_READY) };
            let (state, root, sources) = fixture("ch-delete-recycle-on", &["a.txt"]);
            // The dialog's first check (Back up, then delete, before its
            // backup) reports the Recycle Bin too, so the card isn't hidden.
            let first =
                mutation_delete_check(&state, plan(&state), "backupThenDelete".to_string(), None)
                    .unwrap();
            assert!(first.needs_backup);
            assert!(!first.drives.is_empty());
            for drive in &first.drives {
                assert_ne!(drive.recycle_bin.as_ref().unwrap().state, "notOffered");
            }
            let check = mutation_delete_check(&state, plan(&state), "recycleBin".to_string(), None)
                .unwrap();
            assert_eq!(check.mode, "recycleBin");
            assert!(!check.needs_backup);
            assert!(check.blocker.is_none(), "{:?}", check.blocker);
            assert!(!check.drives.is_empty());
            let known = [
                "fits",
                "tooBig",
                "off",
                "removable",
                "notNtfs",
                "policyOff",
                "unknownLimit",
                "wouldEmptyOlder",
                "noSafetyFolder",
                "elevated",
            ];
            for drive in &check.drives {
                let facts = drive.recycle_bin.as_ref().unwrap();
                assert!(known.contains(&facts.state.as_str()), "{facts:?}");
                assert_eq!(drive.freed_bytes, 0, "the Recycle Bin frees nothing");
            }
            let all_fit = check
                .drives
                .iter()
                .all(|drive| drive.recycle_bin.as_ref().unwrap().state == "fits");
            if let (false, Some(id), Some(digest)) =
                (all_fit, check.preview_id.clone(), check.digest.clone())
            {
                let error = mutation_delete_confirm(
                    &state,
                    id,
                    digest,
                    "recycleBin".into(),
                    check.ready.files,
                    false,
                )
                .unwrap_err();
                assert!(
                    error == RECYCLE_NOT_OFFERED || error == COUNT_MISMATCH,
                    "{error}"
                );
            }
            let error = mutation_delete_start(
                &state,
                "grant".into(),
                "id".into(),
                "v2:x".into(),
                "recycleBin".into(),
            )
            .unwrap_err();
            assert_eq!(error, REVIEW_GONE);
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0, "a check journals nothing");
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn example_projects_and_unknown_modes_are_refused() {
            let (state, root, _) = fixture("ch-delete-example", &["a.txt"]);
            let mut example = plan(&state);
            example.target.path = "fixture://demo".to_string();
            assert_eq!(
                mutation_delete_check(&state, example, "noBackup".to_string(), None).unwrap_err(),
                EXAMPLE_PROJECT_REFUSAL
            );
            assert!(
                mutation_delete_check(&state, plan(&state), "permanent".to_string(), None)
                    .unwrap_err()
                    .starts_with("Code Hangar doesn't know that way of deleting.")
            );
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn backup_move_unchanged_by_protected_policy() {
            let (state, root, sources) = fixture("ch-delete-policy", &["a.txt", ".env"]);
            // Without the opt-in a private file still refuses a backup.
            let error = mutation_backup_start(
                &state,
                plan(&state),
                root.join("backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
            )
            .unwrap_err();
            assert!(error.contains("a private or protected file"), "{error}");
            // A cloud entry still refuses the plan even with the opt-in.
            execute_sql(
                &state,
                &format!(
                    "UPDATE node SET is_reparse = 1, reparse_kind = 'cloud_local' WHERE id = {}",
                    PROJECT_ID + 1
                ),
            );
            let error = mutation_preview_protected(&state, plan(&state)).unwrap_err();
            assert!(error.contains("synced by a cloud service"), "{error}");
            assert!(sources.iter().all(|source| source.exists()));
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn backup_purpose_delete_skips_private_files() {
            let (state, root, _) = fixture("ch-delete-backup-purpose", &["a.txt", ".env"]);
            let destination = root.join("backup").to_string_lossy().to_string();
            let error = mutation_backup_start_for(
                &state,
                plan(&state),
                destination.clone(),
                "standard".to_string(),
                Some(true),
                true,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap_err();
            assert_eq!(error, crate::DELETE_BACKUP_NEVER_PRIVATE);
            let error = mutation_backup_start_for(
                &state,
                plan(&state),
                destination.clone(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("archive".to_string()),
            )
            .unwrap_err();
            assert!(
                error.starts_with("Code Hangar doesn't know that kind of backup."),
                "{error}"
            );

            let backup = mutation_backup_start_for(
                &state,
                plan(&state),
                destination,
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap();
            assert!(backup.verified);
            assert_eq!(backup.item_count, 1, "the private file is never copied");
            let manifest = std::fs::read_to_string(&backup.manifest_path).unwrap();
            assert!(!manifest.contains(".env"), "{manifest}");
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn backup_folder_check_cases() {
            let (state, root, _) = fixture("ch-delete-folder-check", &["a.txt"]);
            let reviewed = plan(&state);
            let inside = root.join("project").join("backups");
            let check = mutation_backup_folder_check(
                reviewed.clone(),
                inside.to_string_lossy().to_string(),
            )
            .unwrap();
            assert!(!check.ok);
            assert_eq!(check.refusal.as_ref().unwrap().code, "insideProject");

            let check = mutation_backup_folder_check(
                reviewed.clone(),
                r"C:\Windows\CodeHangarBackups".to_string(),
            )
            .unwrap();
            assert_eq!(check.refusal.as_ref().unwrap().code, "protectedPlace");
            assert_eq!(
                check.refusal.as_ref().unwrap().message,
                "Code Hangar doesn't put backups in Windows. Pick another folder."
            );

            let check =
                mutation_backup_folder_check(reviewed.clone(), r"relative\folder".to_string())
                    .unwrap();
            assert_eq!(check.refusal.as_ref().unwrap().code, "unavailable");

            // Next to the project: same drive, reported but not refused.
            let beside = root.join("backup");
            let check = mutation_backup_folder_check(
                reviewed.clone(),
                beside.to_string_lossy().to_string(),
            )
            .unwrap();
            assert!(check.ok, "{:?}", check.refusal);
            assert!(check.same_drive);
            assert!(check.needed_bytes >= reviewed.mutation_scope.file_bytes);
            // The ticked folders' files count in the space needed
            // (and so in the same-drive question), private files never do.
            let with_unlisted = mutation_backup_folder_check_with(
                reviewed.clone(),
                beside.to_string_lossy().to_string(),
                20 * 1024 * 1024,
            )
            .unwrap();
            assert_eq!(
                with_unlisted.needed_bytes - check.needed_bytes,
                20 * 1024 * 1024 + 1024 * 1024
            );
            let mut private = reviewed.clone();
            private.mutation_scope.protected_file_bytes = 5 * 1024 * 1024 * 1024;
            let check_private =
                mutation_backup_folder_check(private, beside.to_string_lossy().to_string())
                    .unwrap();
            assert_eq!(check_private.needed_bytes, check.needed_bytes);

            let mut huge = reviewed;
            huge.mutation_scope.file_bytes = u64::MAX / 4;
            let check =
                mutation_backup_folder_check(huge, beside.to_string_lossy().to_string()).unwrap();
            assert_eq!(check.refusal.as_ref().unwrap().code, "notEnoughSpace");
            assert!(!beside.exists(), "a folder check creates nothing");
            let _ = std::fs::remove_dir_all(root);
        }

        // ---- Code Hangar's own backups inside a cleaned folder -------------

        /// A backup row whose folder is `folder`, as a finished backup records
        /// it, and its id.
        fn record_backup_at(state: &AppState, id: i64, folder: &Path) {
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    hangar_mutation::ensure_journal_schema(conn)
                        .map_err(|err| DbError::FileRead(err.to_string()))?;
                    conn.execute(
                        "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                         VALUES(?1, 'standard', ?2, ?3, 1, 1, '2026-01-01T00:00:00Z')",
                        params![
                            id,
                            folder.to_string_lossy(),
                            folder
                                .join("codehangar-backup-manifest.json")
                                .to_string_lossy()
                        ],
                    )?;
                    Ok(())
                })
                .unwrap();
        }

        fn register_root(state: &AppState, folder: &Path) {
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "INSERT INTO scan_root(path) VALUES(?1)",
                        params![folder.to_string_lossy()],
                    )?;
                    Ok(())
                })
                .unwrap();
        }

        /// A backup made earlier into a folder
        /// inside the project (`_backup`) is listed by a later scan. "Delete
        /// permanently, no backup" of the whole project keeps every file of
        /// it, with its own reason, and deletes the rest.
        #[cfg(windows)]
        #[test]
        fn a_delete_keeps_a_live_backup_inside_the_cleaned_folder() {
            let (state, root, sources) = fixture(
                "ch-delete-keeps-backup",
                &[
                    "old/a.txt",
                    "_backup/old/a.txt",
                    "_backup/codehangar-backup-manifest.json",
                    "keep.txt",
                ],
            );
            record_backup_at(&state, 77, &root.join("project").join("_backup"));
            let check = checked(&state, "noBackup");
            let copies = check
                .kept
                .iter()
                .find(|group| group.reason == "codeHangarCopy")
                .unwrap_or_else(|| panic!("the backup's files stay: {:?}", check.kept));
            assert_eq!(copies.count, 2, "{copies:?}");
            assert_eq!(check.ready.files, 2, "{:?}", check.ready);
            for mode in ["recycleBin", "backupThenDelete"] {
                // Every way to delete reads the same list: the backup stays.
                let other =
                    mutation_delete_check(&state, plan(&state), mode.to_string(), None).unwrap();
                // A mode this machine can't offer (no Recycle Bin facts, no
                // backup folder yet) is blocked before any list is built; it
                // must never be blocked by the held copies themselves.
                match &other.blocker {
                    None => assert!(
                        other
                            .kept
                            .iter()
                            .any(|group| group.reason == "codeHangarCopy" && group.count == 2),
                        "{mode}: {:?}",
                        other.kept
                    ),
                    Some(blocker) => assert!(
                        !blocker.message.contains("backups and recovery folders")
                            && !blocker.message.contains("Press Check again"),
                        "{mode}: {}",
                        blocker.message
                    ),
                }
            }

            let (grant, id, digest) = confirmed(&state);
            let summary =
                mutation_delete_start(&state, grant, id, digest, "noBackup".to_string()).unwrap();
            assert_eq!(summary.done_files, 2, "{summary:?}");
            assert!(!sources[0].exists() && !sources[3].exists());
            assert_eq!(
                std::fs::read_to_string(&sources[1]).unwrap(),
                "review delete fixture _backup/old/a.txt",
                "the backup copy stays"
            );
            assert!(sources[2].exists(), "the backup's list of files stays");
            let _ = std::fs::remove_dir_all(root);
        }

        /// A backup recorded as deleted in Recovery no longer protects
        /// its folder: its files are ordinary project files again.
        #[test]
        fn a_deleted_backup_no_longer_keeps_its_folder() {
            let (state, root, _) = fixture(
                "ch-delete-deleted-backup",
                &["_backup/old/a.txt", "keep.txt"],
            );
            record_backup_at(&state, 78, &root.join("project").join("_backup"));
            execute_sql(
                &state,
                "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(78, 'deleted', 't')",
            );
            let check = checked(&state, "noBackup");
            assert!(
                check
                    .kept
                    .iter()
                    .all(|group| group.reason != "codeHangarCopy"),
                "{:?}",
                check.kept
            );
            assert_eq!(check.ready.files, 2);
            let _ = std::fs::remove_dir_all(root);
        }

        /// When Code Hangar can't read its list of backups,
        /// the check offers nothing to delete.
        #[test]
        fn a_delete_check_refuses_when_the_backup_list_cannot_be_read() {
            let (state, root, sources) = fixture("ch-delete-unreadable-backups", &["a.txt"]);
            execute_sql(
                &state,
                "PRAGMA foreign_keys = OFF;
                 ALTER TABLE backup RENAME TO backup_old;
                 CREATE TABLE backup(id INTEGER PRIMARY KEY, other TEXT);",
            );
            let check = mutation_delete_check(&state, plan(&state), "noBackup".to_string(), None);
            match check {
                Ok(check) => {
                    let blocker = check.blocker.expect("a blocker");
                    assert!(
                        blocker
                            .message
                            .contains("list of backups and recovery folders"),
                        "{}",
                        blocker.message
                    );
                    assert_eq!(check.ready, DeleteReady::default());
                }
                Err(error) => assert!(
                    error.contains("list of backups and recovery folders"),
                    "{error}"
                ),
            }
            assert!(sources[0].exists());
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        /// Moving a folder that holds a live backup never carries
        /// the backup away (it would stay listed as verified with its folder
        /// emptied): its files stay where they are and the folder isn't
        /// emptied; every other file moves as before.
        #[cfg(windows)]
        #[test]
        fn a_move_leaves_a_live_backup_inside_the_folder_where_it_is() {
            let (state, root, sources) = fixture(
                "ch-move-keeps-backup",
                &[
                    "a.txt",
                    "_backup/a.txt",
                    "_backup/codehangar-backup-manifest.json",
                ],
            );
            record_backup_at(&state, 79, &root.join("project").join("_backup"));
            let backup = mutation_backup_start(
                &state,
                plan(&state),
                root.join("backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
            )
            .unwrap();
            assert_eq!(
                backup.item_count, 1,
                "the earlier backup isn't copied again"
            );
            let moved = mutation_move_start(
                &state,
                plan(&state),
                root.join("holding").to_string_lossy().to_string(),
                backup.backup_id,
                false,
                enter_token(&state),
            )
            .unwrap();
            assert_eq!((moved.moved, moved.failed), (1, 0), "{moved:?}");
            assert!(moved.retained_content, "the folder keeps the backup");
            assert!(!sources[0].exists());
            assert!(sources[1].exists() && sources[2].exists());
            let _ = std::fs::remove_dir_all(root);
        }

        /// A NEW backup folder inside or around any project in Code
        /// Hangar is refused, not only one inside the folder being cleaned; a
        /// folder outside every project is still accepted.
        #[test]
        fn a_new_backup_folder_inside_or_around_a_project_is_refused() {
            let (state, root, _) = fixture("ch-delete-folder-in-project", &["old/a.txt"]);
            let project = root.join("project");
            // Plans first: a listed root that was never scanned blocks new ones.
            let whole = plan(&state);
            let mut reviewed = whole.clone();
            register_root(&state, &project);
            // The cleanup target is a folder inside the project.
            reviewed.target.path = project.join("old").to_string_lossy().to_string();
            reviewed.target.kind = "directory".to_string();
            for refused in [project.join("_backup"), root.clone()] {
                let check = mutation_backup_folder_check_for(
                    &state,
                    reviewed.clone(),
                    refused.to_string_lossy().to_string(),
                    0,
                )
                .unwrap();
                assert!(!check.ok, "{}", refused.display());
                let refusal = check.refusal.unwrap();
                assert_eq!(refusal.code, "insideProject");
                assert!(
                    refusal.message.contains("outside your projects"),
                    "{}",
                    refusal.message
                );
            }
            // The stateless check alone still accepts the folder beside the
            // target (it knows only the target): the desktop uses `_for`.
            assert!(
                mutation_backup_folder_check(
                    reviewed.clone(),
                    project.join("_backup").to_string_lossy().to_string()
                )
                .unwrap()
                .ok
            );
            let outside =
                std::env::temp_dir().join(format!("ch-backup-outside-{}", std::process::id()));
            let check = mutation_backup_folder_check_for(
                &state,
                reviewed,
                outside.to_string_lossy().to_string(),
                0,
            )
            .unwrap();
            assert!(check.ok, "{:?}", check.refusal);

            // The backup itself refuses it too, before anything is copied.
            let error = mutation_backup_start_for(
                &state,
                whole,
                project.join("_backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap_err();
            assert!(error.contains("outside your projects"), "{error}");
            assert!(!project.join("_backup").exists(), "nothing is created");
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn confirm_no_backup_requires_acknowledgement_and_exact_count() {
            let (state, root, sources) = fixture("ch-delete-confirm", &["a.txt", "b.txt"]);
            let check = checked(&state, "noBackup");
            let id = check.preview_id.clone().unwrap();
            let digest = check.digest.clone().unwrap();
            assert_eq!(check.ready.files, 2);
            let native_facts =
                mutation_delete_confirmation_facts(&state, &id, &digest, "noBackup", 2, true)
                    .unwrap();
            assert_eq!(native_facts.ready_files, 2);
            assert_eq!(native_facts.mode, "noBackup");
            assert_eq!(native_facts.digest, digest);
            assert_eq!(native_facts.sample_paths.len(), 2);
            assert_eq!(
                mutation_delete_confirmation_facts(&state, &id, &digest, "noBackup", 2, false)
                    .unwrap_err(),
                "Tick the box to confirm these files can't be recovered. Nothing was deleted."
            );
            assert_eq!(
                mutation_delete_confirmation_facts(&state, &id, &digest, "noBackup", 3, true)
                    .unwrap_err(),
                COUNT_MISMATCH
            );
            let confirm = |mode: &str, count: u64, ack: bool, digest: &str| {
                mutation_delete_confirm(
                    &state,
                    id.clone(),
                    digest.to_string(),
                    mode.to_string(),
                    count,
                    ack,
                )
            };
            assert_eq!(
                confirm("noBackup", 2, false, &digest).unwrap_err(),
                "Tick the box to confirm these files can't be recovered. Nothing was deleted."
            );
            assert_eq!(
                confirm("noBackup", 1, true, &digest).unwrap_err(),
                COUNT_MISMATCH
            );
            assert_eq!(
                confirm("noBackup", 3, true, &digest).unwrap_err(),
                COUNT_MISMATCH
            );
            assert_eq!(
                confirm("noBackup", 2, true, "v2:other").unwrap_err(),
                REVIEW_GONE
            );
            assert_eq!(
                confirm("backupThenDelete", 2, true, &digest).unwrap_err(),
                REVIEW_GONE
            );
            // Refusals spend nothing: the list is still there.
            assert!(state.review_delete.holds_list());
            let grant = confirm("noBackup", 2, true, &digest).unwrap();
            assert_eq!(grant.grant.len(), 64);
            // The check itself is still valid for a later start, and nothing changed.
            assert!(sources.iter().all(|source| source.exists()));
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn confirm_after_backup_requires_covering_verified_backup() {
            let (state, root, sources) = fixture("ch-delete-after-backup", &["a.txt", ".env"]);
            // Before its backup, "Back up, then delete" shows counts only.
            let before = checked(&state, "backupThenDelete");
            assert!(before.needs_backup);
            assert!(before.preview_id.is_none() && before.digest.is_none());
            assert_eq!(before.ready.files, 1);
            assert!(before.kept.iter().any(|group| group.reason == "private"));
            assert!(!state.review_delete.holds_list());

            let backup = mutation_backup_start_for(
                &state,
                plan(&state),
                root.join("backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap();
            let check = mutation_delete_check(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                Some(backup.backup_id),
            )
            .unwrap();
            assert!(check.blocker.is_none(), "{:?}", check.blocker);
            assert_eq!(check.ready.files, 1);
            let coverage = check.backup.clone().expect("the backup is named");
            assert_eq!(coverage.id, backup.backup_id);
            assert_eq!(coverage.covered_files, 1);
            assert!(coverage.folder.ends_with("backup"), "{}", coverage.folder);

            // A backup that is no longer verified can't authorize the delete.
            execute_sql(
                &state,
                &format!(
                    "UPDATE backup SET verified = 0 WHERE id = {}",
                    backup.backup_id
                ),
            );
            let error = mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "backupThenDelete".to_string(),
                1,
                false,
            )
            .unwrap_err();
            assert_eq!(error, BACKUP_NO_LONGER_COVERS);
            execute_sql(
                &state,
                &format!(
                    "UPDATE backup SET verified = 1 WHERE id = {}",
                    backup.backup_id
                ),
            );
            mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "backupThenDelete".to_string(),
                1,
                false,
            )
            .unwrap();

            // Without a backup the mode never gets a list at all.
            let unrelated = mutation_delete_check(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                Some(9_999),
            )
            .unwrap_err();
            assert!(!unrelated.is_empty());
            assert!(sources.iter().all(|source| source.exists()));
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn backup_then_delete_yes_counts_once_for_its_own_backup_and_files() {
            let (state, root, sources) = fixture("ch-delete-preapproved", &["a.txt", ".env"]);
            let target = plan(&state).target.node_id;
            let backup_dir = root.join("backup");
            std::fs::create_dir_all(&backup_dir).unwrap();
            // What the one Windows question read, exactly as the native command reads it.
            let facts = crate::mutation_transfer_native_facts(
                &state,
                "backup",
                &plan(&state),
                crate::pin_local_user_path(&backup_dir.to_string_lossy())
                    .unwrap()
                    .facts()
                    .clone(),
                Some("standard".to_string()),
                Some(true),
                false,
                Some("delete".to_string()),
                UnlistedInclude::default(),
                None,
            )
            .unwrap();
            assert_eq!(facts.file_count, 1);
            let backup = mutation_backup_start_for(
                &state,
                plan(&state),
                backup_dir.to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap();
            let check = mutation_delete_check(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                Some(backup.backup_id),
            )
            .unwrap();
            assert_eq!(check.ready.files, 1);
            let held = state
                .review_delete
                .peek(
                    check.preview_id.as_deref().unwrap(),
                    check.digest.as_deref().unwrap(),
                    ReviewDeleteMode::BackupThenDelete,
                )
                .unwrap();
            let store = &state.review_delete;
            let files = facts.delete_set_blake3.clone();

            // Nothing held: the delete asks its own Windows question.
            assert_eq!(store.take_preapproval_for(&held.preview), Preapproval::None);
            // Another backup, another target or other files: refused without asking, and spent.
            for (node, digest, backup_id) in [
                (target, files.clone(), backup.backup_id + 1),
                (target + 1, files.clone(), backup.backup_id),
                (target, "0".repeat(64), backup.backup_id),
            ] {
                backup_then_delete_preapprove(&state, node, digest, backup_id);
                assert_eq!(
                    store.take_preapproval_for(&held.preview),
                    Preapproval::Differs
                );
                assert_eq!(store.take_preapproval_for(&held.preview), Preapproval::None);
            }
            // A Yes older than a check: refused.
            backup_then_delete_preapprove(&state, target, files.clone(), backup.backup_id);
            if let Some(held) = store.preapproval_lock().as_mut() {
                held.created = held.created.checked_sub(REVIEW_TTL).unwrap_or(held.created);
            }
            assert_eq!(
                store.take_preapproval_for(&held.preview),
                Preapproval::Differs
            );
            // In the app's own order: the Yes is held when the backup ends, and the
            // check made right after it (which drops any earlier list) still finds it.
            // That check must not drop the Yes, or Windows would ask twice.
            backup_then_delete_preapprove(&state, target, files.clone(), backup.backup_id);
            let recheck = mutation_delete_check(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                Some(backup.backup_id),
            )
            .unwrap();
            let rechecked = state
                .review_delete
                .peek(
                    recheck.preview_id.as_deref().unwrap(),
                    recheck.digest.as_deref().unwrap(),
                    ReviewDeleteMode::BackupThenDelete,
                )
                .unwrap();
            assert_eq!(
                store.take_preapproval_for(&rechecked.preview),
                Preapproval::Matches
            );
            assert_eq!(
                store.take_preapproval_for(&rechecked.preview),
                Preapproval::None
            );
            // The list held from here on is the re-check's.
            let check = recheck;
            // Forgotten (a new backup starts) or cleared: none held.
            backup_then_delete_preapprove(&state, target, files.clone(), backup.backup_id);
            backup_then_delete_forget(&state);
            assert_eq!(store.take_preapproval_for(&held.preview), Preapproval::None);
            // The files read for the question are exactly the files the check lists: once.
            backup_then_delete_preapprove(&state, target, files.clone(), backup.backup_id);
            assert_eq!(
                store.take_preapproval_for(&held.preview),
                Preapproval::Matches
            );
            assert_eq!(store.take_preapproval_for(&held.preview), Preapproval::None);

            // A file changed after the question: the real confirm refuses without asking.
            backup_then_delete_preapprove(&state, target, "f".repeat(64), backup.backup_id);
            assert_eq!(
                super::mutation_delete_confirm(
                    &state,
                    check.preview_id.clone().unwrap(),
                    check.digest.clone().unwrap(),
                    "backupThenDelete".to_string(),
                    1,
                    false,
                )
                .unwrap_err(),
                PREAPPROVAL_DIFFERS
            );
            // The real confirm uses a matching Yes instead of a Windows question, and still
            // runs every after-Yes check (the backup must still cover the file).
            backup_then_delete_preapprove(&state, target, files, backup.backup_id);
            let grant = super::mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "backupThenDelete".to_string(),
                1,
                false,
            )
            .unwrap();
            assert_eq!(grant.grant.len(), 64);
            assert!(sources.iter().all(|source| source.exists()));
            let _ = std::fs::remove_dir_all(root);
        }

        /// Adds a named stream to a fixture file after it was recorded, and records
        /// the file's new last-changed time, as a re-scan would.
        #[cfg(windows)]
        fn add_stream(state: &AppState, source: &Path, stream: &str, bytes: &[u8]) {
            std::fs::write(format!("{}:{stream}", source.display()), bytes).unwrap();
            let facts = hangar_mutation::inspect_review_delete_file(source).unwrap();
            state
                .db()
                .unwrap()
                .with_recovery_writer(|conn| {
                    conn.execute(
                        "UPDATE node SET mtime = ?1 WHERE path = ?2",
                        params![
                            facts.stamp.modified_unix_seconds.unwrap().to_string(),
                            source.to_string_lossy().as_ref()
                        ],
                    )?;
                    Ok(())
                })
                .unwrap();
        }

        /// One downloaded file (a Zone.Identifier download mark) never fails the whole "Back up,
        /// then delete" backup. The backup copies it; the delete then takes it with its mark, and a
        /// file with any other hidden stream is left out of the backup and kept.
        #[cfg(windows)]
        #[test]
        fn back_up_then_delete_takes_a_download_marked_file() {
            let (state, root, sources) = fixture(
                "ch-delete-download-mark",
                &["plain.txt", "downloaded.zip", "tagged.txt"],
            );
            add_stream(
                &state,
                &sources[1],
                "Zone.Identifier",
                b"[ZoneTransfer]\r\nZoneId=3\r\n",
            );
            add_stream(&state, &sources[2], "extra", b"hidden data");

            let backup = mutation_backup_start_for(
                &state,
                plan(&state),
                root.join("backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
                Some("delete".to_string()),
            )
            .unwrap();
            assert!(backup.verified);
            assert_eq!(
                backup.item_count, 2,
                "the file with extra data isn't copied"
            );
            assert!(
                backup.not_backed_up.is_empty(),
                "{:?}",
                backup.not_backed_up
            );

            let check = mutation_delete_check(
                &state,
                plan(&state),
                "backupThenDelete".to_string(),
                Some(backup.backup_id),
            )
            .unwrap();
            assert!(check.blocker.is_none(), "{:?}", check.blocker);
            assert_eq!(check.ready.files, 2);
            assert!(check.kept.iter().any(|group| group.reason == "extraData"));
            let grant = mutation_delete_confirm(
                &state,
                check.preview_id.clone().unwrap(),
                check.digest.clone().unwrap(),
                "backupThenDelete".to_string(),
                2,
                false,
            )
            .unwrap()
            .grant;
            let summary = mutation_delete_start(
                &state,
                grant,
                check.preview_id.unwrap(),
                check.digest.unwrap(),
                "backupThenDelete".to_string(),
            )
            .unwrap();
            assert_eq!(summary.done_files, 2, "{summary:?}");
            assert!(!sources[0].exists() && !sources[1].exists());
            assert!(sources[2].exists(), "the file with extra data stays");
            assert_eq!(
                std::fs::read(format!("{}:extra", sources[2].display())).unwrap(),
                b"hidden data"
            );
            let copy = root.join("backup").join("downloaded.zip");
            assert_eq!(
                std::fs::read(copy).unwrap(),
                b"review delete fixture downloaded.zip"
            );
            let _ = std::fs::remove_dir_all(root);
        }

        /// The same download mark no longer stops a move: the backup copies the
        /// contents and the move is a rename, so the mark goes with the file.
        #[cfg(windows)]
        #[test]
        fn move_takes_a_download_marked_file_with_its_mark() {
            let (state, root, sources) =
                fixture("ch-move-download-mark", &["plain.txt", "downloaded.zip"]);
            let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
            add_stream(&state, &sources[1], "Zone.Identifier", mark);
            let backup = mutation_backup_start(
                &state,
                plan(&state),
                root.join("backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
            )
            .unwrap();
            assert_eq!(backup.item_count, 2);
            let moved = mutation_move_start(
                &state,
                plan(&state),
                root.join("holding").to_string_lossy().to_string(),
                backup.backup_id,
                false,
                enter_token(&state),
            )
            .unwrap();
            assert_eq!((moved.moved, moved.failed), (2, 0), "{moved:?}");
            assert!(!sources[1].exists());
            let held = moved
                .entries
                .iter()
                .find(|entry| entry.original_path.ends_with("downloaded.zip"))
                .and_then(|entry| entry.stored_path.clone())
                .expect("the marked file is in the recovery folder");
            assert_eq!(
                std::fs::read(format!("{held}:Zone.Identifier")).unwrap(),
                mark,
                "the download mark travels with the file"
            );
            let _ = std::fs::remove_dir_all(root);
        }

        fn confirmed(state: &AppState) -> (String, String, String) {
            let check = checked(state, "noBackup");
            let id = check.preview_id.unwrap();
            let digest = check.digest.unwrap();
            let grant = mutation_delete_confirm(
                state,
                id.clone(),
                digest.clone(),
                "noBackup".to_string(),
                check.ready.files,
                true,
            )
            .unwrap()
            .grant;
            (grant, id, digest)
        }

        #[test]
        fn start_refused_for_wrong_digest_other_mode_or_expired_list() {
            let (state, root, sources) = fixture("ch-delete-start-refusals", &["a.txt"]);
            let (grant, id, digest) = confirmed(&state);
            let start = |grant: &str, id: &str, digest: &str, mode: &str| {
                mutation_delete_start(&state, grant.into(), id.into(), digest.into(), mode.into())
            };
            assert_eq!(
                start(&grant, &id, "v2:other", "noBackup").unwrap_err(),
                REVIEW_GONE
            );
            assert_eq!(
                start(&grant, &id, &digest, "backupThenDelete").unwrap_err(),
                REVIEW_GONE
            );
            assert_eq!(
                start(&grant, "other-id", &digest, "noBackup").unwrap_err(),
                REVIEW_GONE
            );
            assert!(sources[0].exists());
            assert_eq!(operation_count(&state), 0);

            state
                .review_delete
                .age_for_test(REVIEW_TTL + Duration::from_secs(1));
            assert_eq!(
                start(&grant, &id, &digest, "noBackup").unwrap_err(),
                REVIEW_GONE
            );
            assert!(
                !state.review_delete.holds_list(),
                "an expired list is dropped"
            );
            assert!(sources[0].exists(), "nothing is deleted");
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn start_refuses_a_grant_for_another_list() {
            let (state, root, sources) = fixture("ch-delete-start-grant", &["a.txt"]);
            let (_grant, id, digest) = confirmed(&state);
            let error =
                mutation_delete_start(&state, "0".repeat(64), id, digest, "noBackup".to_string())
                    .unwrap_err();
            assert_eq!(error, GRANT_USED_OR_EXPIRED);
            assert!(sources[0].exists());
            assert_eq!(operation_count(&state), 0);
            let _ = std::fs::remove_dir_all(root);
        }

        /// The whole flow, once: the grant and the reviewed list are spent by
        /// the first start, so a second start with the same grant deletes
        /// nothing more.
        #[cfg(windows)]
        #[test]
        fn start_consumes_grant_once() {
            let (state, root, sources) = fixture("ch-delete-start-once", &["a.txt", ".env"]);
            let (grant, id, digest) = confirmed(&state);
            let summary = mutation_delete_start(
                &state,
                grant.clone(),
                id.clone(),
                digest.clone(),
                "noBackup".to_string(),
            )
            .unwrap();
            assert_eq!(summary.mode, "noBackup");
            assert_eq!(summary.done_files, 1, "{summary:?}");
            assert!(!sources[0].exists(), "the reviewed file is deleted");
            assert!(sources[1].exists(), "the private file stays");
            assert!(!summary.folder_empty, "a kept file keeps the folder");
            assert!(summary.recycle_items.is_none());
            assert!(summary.put_back.is_none() && summary.backup.is_none());
            let operations = operation_count(&state);
            assert_eq!(operations, 1);

            let error = mutation_delete_start(&state, grant, id, digest, "noBackup".to_string())
                .unwrap_err();
            assert!(
                error == GRANT_USED_OR_EXPIRED || error == REVIEW_GONE,
                "{error}"
            );
            assert_eq!(
                operation_count(&state),
                operations,
                "nothing more is journaled"
            );
            assert!(sources[1].exists());

            // Past actions carry what the delete recorded.
            let log = crate::mutation_activity_log(&state, Some(10)).unwrap();
            let entry = log
                .operations
                .iter()
                .find(|operation| operation.id == summary.operation_id)
                .unwrap();
            assert_eq!(entry.kind, "delete_no_backup");
            let detail = entry.review_delete.as_ref().expect("delete detail");
            assert_eq!(detail.mode, "noBackup");
            assert_eq!(detail.done_files, 1);
            assert!(detail.backup.is_none() && detail.recycle_items.is_none());
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn interrupted_delete_blocks_backup_move_and_check_until_resolved() {
            let (state, root, sources) = fixture("ch-delete-interrupted", &["a.txt"]);
            let reviewed = plan(&state);
            let (grant, id, digest) = confirmed(&state);
            execute_sql(
                &state,
                "INSERT INTO operation(kind, status, plan_json, created_at)
                 VALUES('delete_no_backup', 'executing', '{}', '2026-01-01T00:00:00Z')",
            );
            let pending = "An earlier action didn't finish, so Code Hangar didn't start this.";
            let error =
                mutation_delete_start(&state, grant, id, digest, "noBackup".into()).unwrap_err();
            assert!(error.starts_with(pending), "{error}");
            assert!(
                state.review_delete.holds_list(),
                "a refused start spends nothing"
            );

            let check =
                mutation_delete_check(&state, reviewed.clone(), "noBackup".into(), None).unwrap();
            assert_blocked(&check, "recoveryPending");
            let error = mutation_backup_start(
                &state,
                reviewed.clone(),
                root.join("backup").to_string_lossy().to_string(),
                "standard".to_string(),
                Some(true),
                false,
                enter_token(&state),
            )
            .unwrap_err();
            assert!(error.starts_with(pending), "{error}");
            let error = mutation_move_start(
                &state,
                reviewed.clone(),
                root.join("holding").to_string_lossy().to_string(),
                1,
                false,
                enter_token(&state),
            )
            .unwrap_err();
            assert!(error.starts_with(pending), "{error}");
            assert!(sources[0].exists());

            let resolved = recovery_resolve(&state, "rollback".to_string()).unwrap();
            assert!(!resolved.message.contains("Undid"), "{}", resolved.message);
            assert_eq!(resolved.recovered_operations, 0);
            let check = mutation_delete_check(&state, reviewed, "noBackup".into(), None).unwrap();
            assert!(check.blocker.is_none(), "{:?}", check.blocker);
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn check_reports_busy_while_another_action_runs() {
            let (state, root, _) = fixture("ch-delete-busy", &["a.txt"]);
            let reviewed = plan(&state);
            let held = state.inventory_mutation_gate.read().unwrap();
            let check = mutation_delete_check(&state, reviewed, "noBackup".into(), None).unwrap();
            drop(held);
            assert_blocked(&check, "busy");
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn mutation_token_issue_refuses_delete_actions() {
            let state = AppState::memory().unwrap();
            for action in [
                "delete_after_backup",
                "delete_no_backup",
                "delete_without_backup",
                "DeleteWithoutBackup",
                "send_to_recycle_bin",
                "recycle",
                "backupThenDelete",
                "noBackup",
                "recycleBin",
            ] {
                assert!(
                    mutation_token_issue(&state, action.to_string()).is_err(),
                    "{action} must not issue an action-only grant"
                );
            }
            for action in [
                hangar_mutation::ConfirmAction::DeleteAfterBackup,
                hangar_mutation::ConfirmAction::SendToRecycleBin,
                hangar_mutation::ConfirmAction::DeleteWithoutBackup,
            ] {
                assert!(state.mutation_tokens.issue(action).is_err());
            }
        }

        /// A stuck Recycle Bin send closes only by the person's choice;
        /// the message never says "Undid" and says when actions stay paused.
        #[test]
        fn recycle_resolve_message_reports_the_persons_choice() {
            use hangar_mutation::RecycleResolveOutcome;
            assert_eq!(
                crate::recycle_resolve_message(&[]),
                "No unfinished Recycle Bin send was waiting for a choice."
            );
            let kept = RecycleResolveOutcome {
                settled: true,
                safety_names_left: vec![std::path::PathBuf::from("safety-copy")],
                ..Default::default()
            };
            assert_eq!(
                crate::recycle_resolve_message(&[(7, kept)]),
                "Kept 1 safety copy on disk; file actions are no longer paused."
            );
            let open = RecycleResolveOutcome {
                put_back: 2,
                ..Default::default()
            };
            let message = crate::recycle_resolve_message(&[(8, open)]);
            assert!(message.starts_with("Put back 2 files."), "{message}");
            assert!(message.contains("stay paused"), "{message}");
            assert!(!message.contains("Undid"));
        }

        #[test]
        fn recovery_resolve_never_says_undid_for_deletes() {
            let deletes = hangar_mutation::RecoveryReport {
                delete_operations_settled: 1,
                delete_files_deleted: 600,
                delete_files_kept: 40,
                delete_files_not_reached: 600,
                ..Default::default()
            };
            assert_eq!(
                crate::recovery_resolve_message(&deletes),
                "Checked: 600 files were deleted and 640 are still in the project. Nothing else changed."
            );
            let sends = hangar_mutation::RecoveryReport {
                recycle_operations_settled: 1,
                recycle_items_in_bin: 5,
                recycle_items_stayed: 7,
                recycle_items_put_back: 1,
                ..Default::default()
            };
            assert_eq!(
                crate::recovery_resolve_message(&sends),
                "Checked: 5 items are in the Recycle Bin and 7 are still in the project. Windows had deleted 1 item, so Code Hangar put its files back. Nothing else changed."
            );
            let unknown = hangar_mutation::RecoveryReport {
                delete_operations_unresolved: 1,
                delete_files_unknown: 2,
                ..Default::default()
            };
            let message = crate::recovery_resolve_message(&unknown);
            assert!(
                message.contains("can't confirm how the delete ended"),
                "{message}"
            );
            for report in [deletes, sends, unknown] {
                let message = crate::recovery_resolve_message(&report);
                assert!(
                    !message.contains("Undid") && !message.contains("undo"),
                    "{message}"
                );
            }
            // Moves keep their exact wording.
            let moves = hangar_mutation::RecoveryReport {
                recovered_operations: 1,
                ..Default::default()
            };
            assert_eq!(
                crate::recovery_resolve_message(&moves),
                "Undid the unfinished action."
            );
            assert_eq!(
                crate::recovery_resolve_message(&Default::default()),
                "There was no unfinished action to undo."
            );
        }

        #[test]
        fn wire_shapes_match_the_frontend_contract() {
            let check = blocked(ReviewDeleteMode::NoBackup, "busy", "Wait.".to_string());
            let value = serde_json::to_value(&check).unwrap();
            for key in [
                "previewId",
                "digest",
                "mode",
                "expiresAt",
                "needsBackup",
                "ready",
                "kept",
                "drives",
                "folderWouldEmpty",
                "backup",
                "blocker",
                "stayingLinks",
                "stayingLinksTotal",
            ] {
                assert!(value.get(key).is_some(), "DeleteCheck.{key}");
            }
            assert_eq!(value["mode"], "noBackup");
            assert_eq!(value["blocker"]["code"], "busy");
            let summary = DeleteSummary {
                operation_id: 1,
                mode: "recycleBin".into(),
                done_files: 0,
                done_bytes: 0,
                recycle_items: Some(0),
                kept: Vec::new(),
                failed: Vec::new(),
                stopped: false,
                outcome_unknown: false,
                folder_empty: false,
                folder_removed: false,
                freed_by_drive: Vec::new(),
                backup: None,
                put_back: Some(DeletePutBack {
                    item: "src".into(),
                    count: 2,
                }),
                not_reached: 3,
                unreviewed_sent: Some(DeleteUnreviewedSent {
                    count: 1,
                    examples: vec!["new.txt".into()],
                }),
            };
            let value = serde_json::to_value(&summary).unwrap();
            for key in [
                "operationId",
                "mode",
                "doneFiles",
                "doneBytes",
                "recycleItems",
                "kept",
                "failed",
                "stopped",
                "outcomeUnknown",
                "folderEmpty",
                "folderRemoved",
                "freedByDrive",
                "backup",
                "putBack",
                "notReached",
                "unreviewedSent",
            ] {
                assert!(value.get(key).is_some(), "DeleteSummary.{key}");
            }
            let folder = serde_json::to_value(BackupFolderCheck {
                ok: true,
                same_drive: false,
                drive: "D:".into(),
                free_bytes: 1,
                needed_bytes: 1,
                refusal: None,
            })
            .unwrap();
            for key in [
                "ok",
                "sameDrive",
                "drive",
                "freeBytes",
                "neededBytes",
                "refusal",
            ] {
                assert!(folder.get(key).is_some(), "BackupFolderCheck.{key}");
            }
            let grant = serde_json::to_value(DeleteGrant {
                grant: "g".into(),
                expires_at: "t".into(),
            })
            .unwrap();
            assert!(grant.get("grant").is_some() && grant.get("expiresAt").is_some());
        }

        #[test]
        fn reason_groups_hold_at_most_eight_last_segments() {
            let paths: Vec<PathBuf> = (0..11)
                .map(|index| PathBuf::from(format!(r"C:\Projects\Payments\secret-{index}.env")))
                .collect();
            let groups = group_by_reason(paths.iter().map(|path| ("private", path.as_path())));
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].count, 11);
            assert_eq!(groups[0].examples.len(), MAX_EXAMPLES);
            assert!(groups[0].examples.iter().all(|name| !name.contains('\\')));
            assert_eq!(display_drive(Path::new(r"\\?\d:\x")), "D:");
            assert_eq!(display_drive(Path::new(r"relative")), "");
        }

        #[cfg(feature = "agent_automation")]
        #[test]
        fn agent_request_resolve_cannot_reach_delete_modes() {
            let state = AppState::memory().unwrap();
            let db = state.db().unwrap();
            for kind in [
                "delete_after_backup",
                "delete_no_backup",
                "recycle",
                "review_delete",
                "send_to_recycle_bin",
                "mutation_delete_start",
                "Delete",
            ] {
                let request = db
                    .agent_request_create(&hangar_db::NewAgentRequest {
                        agent_id: None,
                        agent_name: "some app".to_string(),
                        kind: kind.to_string(),
                        ..Default::default()
                    })
                    .unwrap();
                let error = crate::agent_request_resolve(
                    &state,
                    request.id,
                    true,
                    crate::ResolveInputs {
                        cross_scope_authorized: true,
                        ..Default::default()
                    },
                )
                .unwrap_err();
                assert_eq!(error, crate::AGENT_REVIEW_DELETE_REFUSAL, "{kind}");
                let stored = db.agent_request_get(request.id).unwrap().unwrap();
                assert_eq!(stored.status, "rejected", "{kind}");
            }
            assert_eq!(operation_count(&state), 0);
        }
    }
}
