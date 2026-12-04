//! Review & clean › Delete: a link hold.
//!
//! A readable link in the reviewed list that points to the reviewed folder
//! itself, or to a folder above it, keeps the whole list: deleting the files
//! would also empty what that link shows. The Delete dialog explains it in
//! plain words, in both editions, and nothing is deleted.
//!
//! In the AI Connector only, the person can ask a second opinion about this
//! exact situation (the link facts are in the evidence). That answer stays
//! advisory. Independently, the person can tick "I understand", press the
//! local check-again button and answer a default-No native Windows question
//! built from backend-retained facts. Only native Yes followed by a fresh
//! exact-context check records the approval used by mutation code. An ordinary
//! or automatic recheck cannot create or renew it. Advisory answers and local
//! approvals live in separate `AppState` stores, and mutation code reads only
//! the approval store.
//!
//! The approval is bound to the list: the target and its fingerprint, the way
//! to delete, every link that holds the list with where it points
//! ([`hangar_mutation::LinkTargetKeeps::link_hold_subject`]), and every file of
//! the list by path, with its size and last change (`plan_items_list`). The
//! check, confirm, start and a backup's claim read the list again and use the
//! approval only for exactly that list. Every file in the list can then go
//! except the links, which are never followed. The person still confirms the
//! delete as usual.
//!
//! A local approval is valid for 5 minutes and is used once: the delete that
//! passes the hold takes it. "Back up, then delete" claims it when its backup starts (a
//! long backup can't expire it) and binds it to that backup when it finishes;
//! the delete then accepts it only with that exact backup. The delete's own
//! record names the local decision and when it happened. A link Code Hangar couldn't read is never passed (it could
//! point anywhere); nor is a list whose links, targets or files changed.
//! The approval is recorded under exactly the links the local check read and
//! keeps that link subject; confirm and start read the kept links again and use
//! the approval only when they give that same subject.
//! Any other readable link of the list that points outside the project
//! ([`OutwardLinks`], owner direction of 2026-09-26) is kept like every link,
//! never followed or deleted, and the approval keeps it too: with what it names,
//! read from its own data. The check, confirm, a backup's claim and start use
//! the approval only while each such link still names exactly that and still
//! points outside the project.
//! The Local edition has none of this: without `agent_automation`, a request
//! to pass a hold is refused and nothing is recorded anywhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use hangar_mutation::{KeptReason, LinkTargetKeeps, ReviewDeleteKept};

/// Keep line breaks and Unicode direction controls in server-read paths from
/// changing the meaning or layout of the native link-hold question.
#[cfg(feature = "agent_automation")]
fn dialog_safe_text(value: &str) -> String {
    use std::fmt::Write;

    let mut safe = String::new();
    for character in value.chars() {
        if character.is_control()
            || matches!(character, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{206F}')
        {
            let _ = write!(safe, "\\u{{{:X}}}", character as u32);
        } else {
            safe.push(character);
        }
    }
    safe
}

#[cfg(feature = "agent_automation")]
fn dialog_safe_bounded(value: &str, max_chars: usize) -> String {
    let safe = dialog_safe_text(value);
    if safe.chars().count() <= max_chars {
        return safe;
    }
    let keep = max_chars.saturating_sub(1);
    let mut bounded: String = safe.chars().take(keep).collect();
    bounded.push('…');
    bounded
}

/// Build the exact bounded text shown by Windows from backend-retained facts.
/// No field in this question is accepted from the renderer request.
#[cfg(feature = "agent_automation")]
fn native_link_hold_confirmation_message(
    facts: &crate::delete_flow::LinkHoldNativeFacts,
) -> String {
    use std::fmt::Write;

    let mode = match facts.mode.as_str() {
        "noBackup" => "Delete permanently, no backup",
        "backupThenDelete" => "Back up, then delete",
        "recycleBin" => "Send to the Recycle Bin",
        _ => "a way Code Hangar doesn't know, so it will refuse it",
    };
    // The list and the link stay bound by `list_digest` and `link_subject`; the person reads
    // the folder, the way to delete and every link by its path.
    let one = facts.held_links == 1;
    let mut message = format!(
        "Check the files in this list, keeping only the {}?\n\nFolder: {}\nWay to delete: {mode}\nFiles in the list: {}\nLinks that keep the whole list: {}",
        if one { "link" } else { "links" },
        dialog_safe_bounded(&facts.target_root, 320),
        facts.list_files,
        facts.held_links,
    );
    if !facts.held_link_samples.is_empty() {
        let _ = write!(
            message,
            "\n\nLinks (first {} of {}):",
            facts.held_link_samples.len().min(5),
            facts.held_links
        );
        for link in facts.held_link_samples.iter().take(5) {
            let relation = match link.levels_above {
                0 => "this folder itself",
                _ => "a folder that holds this one",
            };
            let _ = write!(
                message,
                "\n- {} points to {} ({relation})",
                dialog_safe_bounded(&link.path, 180),
                dialog_safe_bounded(&link.target, 180),
            );
        }
    }
    let _ = write!(
        message,
        "\n\nYes records your decision for this list and {these}, then checks the files again. {the} {stay} where {they} {are} and {is_not} followed: Code Hangar never follows or deletes a link. Every other file in the list can then be deleted. Nothing is deleted now: Windows asks again before the final delete.\n\nNo records nothing and leaves every file where it is.",
        these = if one { "this link" } else { "these links" },
        the = if one { "The link" } else { "The links" },
        stay = if one { "stays" } else { "stay" },
        they = if one { "it" } else { "they" },
        are = if one { "is" } else { "are" },
        is_not = if one { "isn't" } else { "aren't" },
    );
    message
}

/// The only production transition from a consumed link-hold capability to
/// the post-Yes check. The default button is No and only `IDYES` authorizes.
#[cfg(all(feature = "agent_automation", windows))]
pub(crate) fn confirm_native_link_hold(
    facts: &crate::delete_flow::LinkHoldNativeFacts,
) -> Result<bool, String> {
    let _slot = hangar_core::NativeQuestionSlot::acquire().map_err(|_| {
        "Another Windows question is open. Answer it first. Nothing was changed.".to_string()
    })?;
    let title = if facts.held_links == 1 {
        "Code Hangar: check the files, keeping only the link?"
    } else {
        "Code Hangar: check the files, keeping only the links?"
    };
    crate::native_question::ask_yes_no(title, &native_link_hold_confirmation_message(facts))?
        .ok_or_else(|| "Windows couldn't show the question. Nothing was changed.".to_string())
}

#[cfg(all(feature = "agent_automation", not(windows)))]
pub(crate) fn confirm_native_link_hold(
    _facts: &crate::delete_flow::LinkHoldNativeFacts,
) -> Result<bool, String> {
    Err("Native confirmation is available only on Windows. Nothing was changed.".to_string())
}

/// At most this many holding links are listed by path.
pub(crate) const MAX_HELD_LINKS: usize = 50;

/// One link that keeps the whole list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldLink {
    /// Project-relative, `\` separators, as the scan named it.
    pub relative: String,
    /// The link itself, as the scan recorded it (never followed). The second opinion's live
    /// check names it as kept rather than unverified (decision_provider.rs).
    #[cfg_attr(not(feature = "agent_automation"), allow(dead_code))]
    pub path: PathBuf,
    /// Where it points (never opened).
    pub target: PathBuf,
    /// 0: the folder being cleaned; 1: the folder holding it; and so on.
    pub levels_above: usize,
}

/// What the links of one reviewed list hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LinkHold {
    /// Readable links pointing to the reviewed folder or above, sorted.
    pub links: Vec<HeldLink>,
    /// Links whose target couldn't be read.
    pub unread: usize,
    /// What a pass is bound to; `None` when there is nothing that may be
    /// passed (no holding link, or any link couldn't be read).
    pub subject: Option<String>,
}

impl LinkHold {
    /// Read the kept links (`KeptReason::Link` entries) of a list under
    /// `target_root`, without following any of them.
    pub(crate) fn read(target_root: &Path, kept: &[ReviewDeleteKept]) -> Self {
        Self::from_keeps(&LinkTargetKeeps::read(target_root, kept), kept)
    }

    pub(crate) fn from_keeps(keeps: &LinkTargetKeeps, kept: &[ReviewDeleteKept]) -> Self {
        let relative: HashMap<&Path, &str> = kept
            .iter()
            .filter(|entry| entry.reason == KeptReason::Link)
            .map(|entry| (entry.path.as_path(), entry.relative.as_str()))
            .collect();
        let links = keeps
            .whole_list_links()
            .iter()
            .map(|held| HeldLink {
                relative: relative
                    .get(held.link.as_path())
                    .map(|relative| relative.replace('/', "\\"))
                    .unwrap_or_else(|| held.link.to_string_lossy().to_string()),
                path: held.link.clone(),
                target: held.target.clone(),
                levels_above: held.levels_above,
            })
            .collect();
        Self {
            links,
            unread: keeps.unread_count(),
            subject: keeps.link_hold_subject(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.links.is_empty()
    }
}

/// The link subject of a checked list, read again now from its kept links
/// (none is followed): `None` when no readable link holds the whole list any
/// more, or any link can't be read. Confirm and start compare it with the
/// subject the list and local approval were checked with.
#[cfg(feature = "agent_automation")]
pub(crate) fn subject_now(target_root: &Path, kept: &[ReviewDeleteKept]) -> Option<String> {
    LinkTargetKeeps::read(target_root, kept).link_hold_subject()
}

/// The key a link-hold record and a pass of the hold are both bound to: the
/// target, its fingerprint, the way to delete, the link subject and which
/// folders the scan keeps as one item were listed too (unlisted.rs).
#[cfg(feature = "agent_automation")]
pub(crate) fn pass_key(
    target_node_id: i64,
    target_fingerprint: &str,
    mode: &str,
    subject: &str,
    include: crate::UnlistedInclude,
) -> String {
    let mut hasher = blake3::Hasher::new();
    let mut put = |bytes: &[u8]| {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    put(b"codehangar/link-hold-pass/1");
    put(&target_node_id.to_le_bytes());
    put(target_fingerprint.as_bytes());
    put(mode.as_bytes());
    put(subject.as_bytes());
    put(include.key().as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// How long an advisory answer or local approval record can be used. A
/// local approval bound to a finished backup is valid for 5 minutes from
/// the end of that backup. Both editions read it: the delete check tells the
/// dialog how long a list checked past a link hold stays current.
pub(crate) const RECORD_VALID_FOR: std::time::Duration = std::time::Duration::from_secs(300);

#[cfg(feature = "agent_automation")]
pub(crate) use connector::*;

// Keep the delete flow's internal shape identical in the Local build. These
// zero-sized placeholders can never be constructed from a wire capability;
// that build rejects the capability before gathering a list.
#[cfg(not(feature = "agent_automation"))]
#[derive(Debug)]
pub(crate) struct PendingLinkHoldApproval;

#[cfg(not(feature = "agent_automation"))]
#[derive(Debug)]
pub(crate) struct LinkHoldApprovalContext;

#[cfg(feature = "agent_automation")]
mod connector {
    use std::path::{Component, Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use hangar_core::OperationPlan;
    use hangar_db::DbError;
    use hangar_mutation::{
        ConfirmAction, ConfirmTokenStore, KeptReason, LinkTargetKeeps, ReviewDeleteKept,
    };

    use super::{LinkHold, RECORD_VALID_FOR};
    use crate::review_evidence::{at_or_inside, path_key};
    use crate::{concrete_items_for_plan_including, to_message, AppState, ProtectedPolicy};

    /// A readable link of the list, other than one that holds it, whose target lies outside
    /// the project: kept like every link, never followed or deleted.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct OutwardLink {
        /// The link, as the scan or the listing named it.
        pub path: PathBuf,
        /// What the link itself names, read from its own data (never followed).
        pub names: PathBuf,
    }

    /// The other readable links of a list that point outside its project (owner direction of
    /// 2026-09-26), and that project's root. They don't make a question about the list's link
    /// hold incomplete, and an approval for the hold keeps them: it is used only while each one still
    /// names exactly what it named and still points outside the project, the way a holding link
    /// must still point where it did.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub(crate) struct OutwardLinks {
        pub project_root: Option<PathBuf>,
        pub links: Vec<OutwardLink>,
    }

    impl OutwardLinks {
        /// Read the kept links (`KeptReason::Link` entries) of a list, following none of them.
        /// Without the project's root, none can be told apart.
        pub(crate) fn read(project_root: Option<&Path>, kept: &[ReviewDeleteKept]) -> Self {
            let Some(root) = project_root else {
                return Self::default();
            };
            let mut links: Vec<OutwardLink> = kept
                .iter()
                .filter(|entry| entry.reason == KeptReason::Link)
                .filter_map(|entry| {
                    outward_names(root, &entry.path).map(|names| OutwardLink {
                        path: entry.path.clone(),
                        names,
                    })
                })
                .collect();
            links.sort_by_key(|link| path_key(&link.path));
            links.dedup_by(|a, b| path_key(&a.path) == path_key(&b.path));
            Self {
                project_root: Some(root.to_path_buf()),
                links,
            }
        }

        /// `path` is one of these links, still naming exactly what it named and still pointing
        /// outside the project.
        pub(crate) fn still_outward(&self, path: &Path) -> bool {
            let Some(root) = &self.project_root else {
                return false;
            };
            self.links.iter().any(|link| {
                link.path == path && outward_names(root, path).as_ref() == Some(&link.names)
            })
        }

        /// Every one of these links still names exactly what it named and still points outside
        /// the project.
        pub(crate) fn unchanged(&self) -> bool {
            let Some(root) = &self.project_root else {
                return self.links.is_empty();
            };
            self.links
                .iter()
                .all(|link| outward_names(root, &link.path).as_ref() == Some(&link.names))
        }

        /// The links and what each names, bound into the identity of a question's findings.
        pub(crate) fn digest(&self) -> String {
            let mut hasher = blake3::Hasher::new();
            let mut put = |bytes: &[u8]| {
                hasher.update(&(bytes.len() as u64).to_le_bytes());
                hasher.update(bytes);
            };
            put(b"codehangar/outward-links/1");
            put(self
                .project_root
                .as_deref()
                .map(path_key)
                .unwrap_or_default()
                .as_bytes());
            for link in &self.links {
                put(path_key(&link.path).as_bytes());
                put(link.names.to_string_lossy().as_bytes());
            }
            hasher.finalize().to_hex().to_string()
        }
    }

    /// Every fact the native link-hold question is allowed to approve. The
    /// wire capability carries none of this: the backend retains it in memory,
    /// consumes the capability before Windows asks, and compares a fresh digest
    /// after native Yes.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct LinkHoldApprovalContext {
        pub target_node_id: i64,
        pub target_fingerprint: String,
        pub target_path: String,
        pub mode: String,
        pub backup_id: Option<i64>,
        pub include: String,
        pub subject: String,
        pub list: String,
        pub list_files: u64,
        pub held_links: u64,
        pub held_link_samples: Vec<crate::DeleteHeldLink>,
        pub outward_digest: String,
    }

    impl LinkHoldApprovalContext {
        /// Bind the backend generation as well as the complete current
        /// context. Length prefixes keep every field boundary unambiguous.
        fn digest(&self, generation: u64) -> String {
            let mut hasher = blake3::Hasher::new();
            let mut put = |bytes: &[u8]| {
                hasher.update(&(bytes.len() as u64).to_le_bytes());
                hasher.update(bytes);
            };
            put(b"codehangar/link-hold-local-capability/1");
            put(&generation.to_le_bytes());
            put(&self.target_node_id.to_le_bytes());
            put(self.target_fingerprint.as_bytes());
            put(self.target_path.as_bytes());
            put(self.mode.as_bytes());
            put(&self.backup_id.unwrap_or(i64::MIN).to_le_bytes());
            put(self.include.as_bytes());
            put(self.subject.as_bytes());
            put(self.list.as_bytes());
            put(&self.list_files.to_le_bytes());
            put(&self.held_links.to_le_bytes());
            for link in &self.held_link_samples {
                put(link.path.as_bytes());
                put(link.target.as_bytes());
                put(&link.levels_above.to_le_bytes());
            }
            put(self.outward_digest.as_bytes());
            hasher.finalize().to_hex().to_string()
        }

        fn native_facts(&self) -> crate::delete_flow::LinkHoldNativeFacts {
            crate::delete_flow::LinkHoldNativeFacts {
                target_root: self.target_path.clone(),
                mode: self.mode.clone(),
                list_files: self.list_files,
                list_digest: self.list.clone(),
                held_links: self.held_links,
                held_link_samples: self.held_link_samples.clone(),
                link_subject: self.subject.clone(),
            }
        }
    }

    #[derive(Clone, Debug)]
    struct CapabilityRecord {
        challenge: String,
        generation: u64,
        target_node_id: i64,
        context_digest: String,
        context: LinkHoldApprovalContext,
    }

    #[derive(Default)]
    struct CapabilityState {
        records: Vec<CapabilityRecord>,
        generation: u64,
        current_generations: Vec<(i64, u64)>,
    }

    /// The result of spending a wire capability. It contains only the digest
    /// retained by the backend; the caller still has to rebuild and match the
    /// complete context before it may record a local approval.
    #[derive(Debug)]
    pub(crate) struct PendingLinkHoldApproval {
        generation: u64,
        target_node_id: i64,
        context_digest: String,
        context: LinkHoldApprovalContext,
        opened: Instant,
    }

    #[derive(Clone, Debug)]
    pub(crate) struct PendingLinkHoldGeneration {
        generation: u64,
        target_node_id: i64,
        opened: Instant,
    }

    impl PendingLinkHoldApproval {
        pub(crate) fn fits(&self, current: &LinkHoldApprovalContext) -> bool {
            self.opened.elapsed() < RECORD_VALID_FOR
                && self.context == *current
                && self.context_digest == current.digest(self.generation)
        }

        pub(crate) fn native_facts(&self) -> crate::delete_flow::LinkHoldNativeFacts {
            self.context.native_facts()
        }

        pub(crate) fn generation(&self) -> PendingLinkHoldGeneration {
            PendingLinkHoldGeneration {
                generation: self.generation,
                target_node_id: self.target_node_id,
                opened: self.opened,
            }
        }
    }

    /// Backend-issued OS-random, short-lived, single-use capabilities. A new
    /// completed check for a target revokes every older generation for that
    /// target, including capabilities for another mode or another set of
    /// ticked folders. Nothing is persisted across a restart.
    #[derive(Clone)]
    pub(crate) struct LinkHoldApprovalCapabilities {
        state: Arc<Mutex<CapabilityState>>,
        tokens: Arc<ConfirmTokenStore>,
    }

    impl Default for LinkHoldApprovalCapabilities {
        fn default() -> Self {
            Self {
                state: Arc::new(Mutex::new(CapabilityState::default())),
                tokens: Arc::new(ConfirmTokenStore::default()),
            }
        }
    }

    impl LinkHoldApprovalCapabilities {
        const MAX_OUTSTANDING: usize = 32;
        const MAX_CURRENT_GENERATIONS: usize = 64;

        pub(crate) fn issue(
            &self,
            context: LinkHoldApprovalContext,
        ) -> Result<crate::LinkHoldApprovalCapability, String> {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);

            // Rechecking or changing mode/list is a new generation. Revoke
            // all older callbacks for this target before minting the new one.
            let mut revoked = Vec::new();
            state.records.retain(|record| {
                let keep = record.target_node_id != context.target_node_id;
                if !keep {
                    revoked.push(record.challenge.clone());
                }
                keep
            });
            if state.records.len() >= Self::MAX_OUTSTANDING {
                revoked.push(state.records.remove(0).challenge);
            }
            for challenge in revoked {
                let _ = self
                    .tokens
                    .consume(&challenge, ConfirmAction::EnterMutationMode);
            }

            state.generation = state.generation.wrapping_add(1).max(1);
            let generation = state.generation;
            state
                .current_generations
                .retain(|(target, _)| *target != context.target_node_id);
            if state.current_generations.len() >= Self::MAX_CURRENT_GENERATIONS {
                state.current_generations.remove(0);
            }
            state
                .current_generations
                .push((context.target_node_id, generation));
            let challenge = self
                .tokens
                .issue(ConfirmAction::EnterMutationMode)
                .map_err(|error| {
                    format!(
                        "Code Hangar couldn't record your choice about the link. Nothing was deleted. {error}"
                    )
                })?;
            state.records.push(CapabilityRecord {
                challenge: challenge.clone(),
                generation,
                target_node_id: context.target_node_id,
                context_digest: context.digest(generation),
                context,
            });
            Ok(crate::LinkHoldApprovalCapability {
                challenge,
                generation,
            })
        }

        /// Spend a capability before a check can wait, fail or be retried.
        /// A wrong generation spends the random challenge too; callers never
        /// get several guesses at one native-confirmed attempt.
        pub(crate) fn take(
            &self,
            capability: &crate::LinkHoldApprovalCapability,
        ) -> Option<PendingLinkHoldApproval> {
            let record = {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let index = state
                    .records
                    .iter()
                    .position(|record| record.challenge == capability.challenge)?;
                state.records.remove(index)
            };
            let token_valid = self
                .tokens
                .consume(&record.challenge, ConfirmAction::EnterMutationMode);
            (token_valid && record.generation == capability.generation).then_some(
                PendingLinkHoldApproval {
                    generation: record.generation,
                    target_node_id: record.target_node_id,
                    context_digest: record.context_digest,
                    context: record.context,
                    opened: Instant::now(),
                },
            )
        }

        /// A native question can remain open while another completed check
        /// replaces its target's capability. The post-Yes continuation accepts
        /// only the still-current generation and the byte-for-byte fresh
        /// context, so a concurrent replacement invalidates the open question.
        pub(crate) fn pending_fits_current(
            &self,
            pending: &PendingLinkHoldApproval,
            current: &LinkHoldApprovalContext,
        ) -> bool {
            self.generation_is_current(&pending.generation()) && pending.fits(current)
        }

        pub(crate) fn generation_is_current(&self, pending: &PendingLinkHoldGeneration) -> bool {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            Self::generation_is_current_in(&state, pending)
        }

        /// Check the native generation and record its local decision as one
        /// critical section with respect to capability issuance. Listed checks
        /// can briefly share the inventory read lock, so a separate check must
        /// not replace the generation between the final check and the record.
        pub(crate) fn commit_if_current(
            &self,
            pending: &PendingLinkHoldGeneration,
            commit: impl FnOnce(),
        ) -> bool {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if !Self::generation_is_current_in(&state, pending) {
                return false;
            }
            commit();
            true
        }

        fn generation_is_current_in(
            state: &CapabilityState,
            pending: &PendingLinkHoldGeneration,
        ) -> bool {
            pending.opened.elapsed() < RECORD_VALID_FOR
                && state
                    .current_generations
                    .iter()
                    .any(|(target, generation)| {
                        *target == pending.target_node_id && *generation == pending.generation
                    })
        }

        #[cfg(test)]
        pub(crate) fn outstanding_for_test(&self) -> usize {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .records
                .len()
        }
    }

    /// Resolve `.` and `..` by name only (nothing is read).
    fn lexical(path: &Path) -> PathBuf {
        let mut out: Vec<Component<'_>> = Vec::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    if matches!(out.last(), Some(Component::Normal(_))) {
                        out.pop();
                    }
                }
                other => out.push(other),
            }
        }
        out.iter().map(|part| part.as_os_str()).collect()
    }

    /// What `link` names when it points outside the project at `root`: read from the link's own
    /// data (never followed), and placed the way the delete places a link, through every link
    /// on the way (`LinkTargetKeeps`). `None` when it points into the project or to a folder
    /// that holds it, can't be read, or isn't a junction or symbolic link Windows can read
    /// that way (a WSL link, for example: it stays one Code Hangar couldn't check).
    pub(crate) fn outward_names(root: &Path, link: &Path) -> Option<PathBuf> {
        let names = std::fs::read_link(link).ok()?;
        let named = if names.is_absolute() {
            names.clone()
        } else {
            link.parent()?.join(&names)
        };
        // Most links in a package folder point inside the project: nothing more to read.
        if at_or_inside(&path_key(&lexical(&named)), &path_key(root)) {
            return None;
        }
        let keeps = LinkTargetKeeps::read(
            root,
            &[ReviewDeleteKept {
                path: link.to_path_buf(),
                relative: String::new(),
                reason: KeptReason::Link,
            }],
        );
        (keeps.is_empty() && keeps.unread_count() == 0).then_some(names)
    }

    /// A local approval claimed by a running "Back up, then delete" backup lasts at most
    /// this long, however long the backup takes (then it is dropped).
    pub(crate) const CLAIM_VALID_FOR: Duration = Duration::from_secs(24 * 60 * 60);
    /// The most records kept at once; the oldest goes first.
    const RECORDS_KEPT: usize = 16;

    /// The origin and time copied into a delete's own link-hold record.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct LinkHoldRecordFacts {
        pub answered_by: String,
        pub answered_at: String,
        pub answer_id: String,
        pub links: u32,
    }

    impl LinkHoldRecordFacts {
        #[cfg(test)]
        pub(crate) fn for_test() -> Self {
            Self {
                answered_by: "Jev".into(),
                answered_at: "2026-09-25T20:00:00+00:00".into(),
                answer_id: "evidence".into(),
                links: 1,
            }
        }

        pub(crate) fn record(&self) -> hangar_mutation::LinkHoldPassRecord {
            hangar_mutation::LinkHoldPassRecord {
                links_kept: self.links,
                answered_by: self.answered_by.clone(),
                answered_at: self.answered_at.clone(),
                answer_id: self.answer_id.clone(),
            }
        }
    }

    /// Where a retained advisory answer or local approval is in its life.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Stage {
        /// Available; usable for 5 minutes.
        Available,
        /// Claimed by a "Back up, then delete" backup that is running.
        Claimed { claim: u64 },
        /// Bound to the backup that claimed it, once it finished.
        Bound { backup_id: i64 },
    }

    #[derive(Clone, Debug)]
    struct Answer {
        key: String,
        /// The link subject this record was about: every link that holds the list
        /// with where it points (`LinkTargetKeeps::link_hold_subject`). A pass
        /// is used only when the links, read again, give exactly this.
        subject: String,
        /// The list this record was about ([`plan_items_list`]): every file of it
        /// with its size and last change. A pass is used only when the list,
        /// read again, gives exactly this. `None` only for a test record that
        /// records without a list.
        list: Option<String>,
        /// The list's other readable links that pointed outside the project
        /// when the answer was checked, with what each named. A pass is used
        /// only while each still names exactly that, outside the project.
        outward: OutwardLinks,
        at: Instant,
        stage: Stage,
        facts: LinkHoldRecordFacts,
    }

    impl Answer {
        fn valid(&self) -> bool {
            let limit = match self.stage {
                Stage::Claimed { .. } => CLAIM_VALID_FOR,
                _ => RECORD_VALID_FOR,
            };
            self.at.elapsed() < limit
        }

        /// `list`, read again now, is exactly the list the record was about. Only
        /// tests create a record without a list or ask about any list (`None`):
        /// those fit every list, and only in tests.
        fn list_fits(&self, list: Option<&str>) -> bool {
            match (self.list.as_deref(), list) {
                (Some(yes), Some(now)) => yes == now,
                _ => cfg!(test),
            }
        }
    }

    /// A local approval a running backup claimed: bound to that backup when it finishes,
    /// or put back as it was when it fails.
    #[derive(Debug)]
    pub(crate) struct BackupClaim {
        key: String,
        subject: String,
        claim: u64,
        available_at: Instant,
    }

    /// Short-lived link-hold records, by pass key, and the number of the last
    /// backup claim. `AppState` keeps advisory model answers and local approvals
    /// in separate instances; mutation code reads only the latter. In memory
    /// only; a restart forgets them.
    #[derive(Clone, Default)]
    pub(crate) struct LinkHoldAnswers {
        inner: Arc<Mutex<(Vec<Answer>, u64)>>,
    }

    impl LinkHoldAnswers {
        fn lock(&self) -> std::sync::MutexGuard<'_, (Vec<Answer>, u64)> {
            let mut answers = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            answers.0.retain(Answer::valid);
            answers
        }

        /// Record a Yes for `key` about the links `subject`, the files `list`
        /// ([`plan_items_list`]) and the other links `outward`, replacing
        /// anything recorded for that key before.
        pub(crate) fn record_yes_from(
            &self,
            key: &str,
            subject: &str,
            list: &str,
            outward: OutwardLinks,
            facts: LinkHoldRecordFacts,
        ) {
            self.record(key, subject, Some(list.to_string()), outward, facts);
        }

        /// Record the person's explicit local approval to check this exact list past its
        /// link hold. This is deliberately separate from [`Self::record_yes_from`], which
        /// stores advisory model output. Mutation code reads only the AppState approval store.
        pub(crate) fn record_local_approval_from(
            &self,
            key: &str,
            subject: &str,
            list: &str,
            outward: OutwardLinks,
            links: u32,
        ) {
            self.record(
                key,
                subject,
                Some(list.to_string()),
                outward,
                LinkHoldRecordFacts {
                    answered_by: "You (local decision)".into(),
                    answered_at: chrono::Utc::now().to_rfc3339(),
                    answer_id: format!("local:{key}"),
                    links,
                },
            );
        }

        fn record(
            &self,
            key: &str,
            subject: &str,
            list: Option<String>,
            outward: OutwardLinks,
            facts: LinkHoldRecordFacts,
        ) {
            let mut answers = self.lock();
            answers.0.retain(|answer| answer.key != key);
            if answers.0.len() >= RECORDS_KEPT {
                answers.0.remove(0);
            }
            answers.0.push(Answer {
                key: key.to_string(),
                subject: subject.to_string(),
                list,
                outward,
                at: Instant::now(),
                stage: Stage::Available,
                facts,
            });
        }

        /// A Yes about the links `subject` and any list (tests only).
        #[cfg(test)]
        pub(crate) fn record_yes(&self, key: &str, subject: &str) {
            self.record(
                key,
                subject,
                None,
                OutwardLinks::default(),
                LinkHoldRecordFacts::for_test(),
            );
        }

        /// Any other answer (No, Check this yourself) removes the Yes, however
        /// far along it is.
        pub(crate) fn forget(&self, key: &str) {
            self.lock().0.retain(|answer| answer.key != key);
        }

        /// A record is available for `key` (about any links), still valid and
        /// not claimed. Mutation tests use this name for local approvals.
        #[cfg(test)]
        pub(crate) fn has_available(&self, key: &str) -> bool {
            self.lock()
                .0
                .iter()
                .any(|answer| answer.key == key && stage_fits(&answer.stage, None))
        }

        /// An advisory Yes is recorded for `key` (test vocabulary for the
        /// model-answer store only).
        #[cfg(test)]
        pub(crate) fn has_yes(&self, key: &str) -> bool {
            self.has_available(key)
        }

        /// The subject the record for `key` was about.
        #[cfg(test)]
        pub(crate) fn subject_of(&self, key: &str) -> Option<String> {
            self.lock()
                .0
                .iter()
                .find(|answer| answer.key == key)
                .map(|answer| answer.subject.clone())
        }

        /// The pass mutation may use: a local approval for `key` about
        /// exactly the links `subject` and the files `list` (both as read
        /// again now); without a backup, an unclaimed one; with one, the local approval
        /// bound to exactly that backup.
        pub(crate) fn has_pass_for(
            &self,
            key: &str,
            subject: &str,
            list: &str,
            backup_id: Option<i64>,
        ) -> bool {
            self.lock()
                .0
                .iter()
                .any(|answer| answer.fits(key, subject, Some(list), backup_id))
        }

        /// Use the pass once, and return the local approval's audit facts.
        pub(crate) fn take_pass_for(
            &self,
            key: &str,
            subject: &str,
            list: &str,
            backup_id: Option<i64>,
        ) -> Option<LinkHoldRecordFacts> {
            self.take(key, subject, Some(list), backup_id)
        }

        fn take(
            &self,
            key: &str,
            subject: &str,
            list: Option<&str>,
            backup_id: Option<i64>,
        ) -> Option<LinkHoldRecordFacts> {
            let mut answers = self.lock();
            let index = answers
                .0
                .iter()
                .position(|answer| answer.fits(key, subject, list, backup_id))?;
            Some(answers.0.remove(index).facts)
        }

        /// [`Self::has_pass_for`] about any list (tests only).
        #[cfg(test)]
        pub(crate) fn has_pass(&self, key: &str, subject: &str, backup_id: Option<i64>) -> bool {
            self.lock()
                .0
                .iter()
                .any(|answer| answer.fits(key, subject, None, backup_id))
        }

        /// [`Self::take_pass_for`] about any list (tests only).
        #[cfg(test)]
        pub(crate) fn take_pass(
            &self,
            key: &str,
            subject: &str,
            backup_id: Option<i64>,
        ) -> Option<LinkHoldRecordFacts> {
            self.take(key, subject, None, backup_id)
        }

        /// A "Back up, then delete" backup starts past the link hold: it claims
        /// the local approval, which then can't expire while the backup runs. `None` when
        /// there is no valid, unclaimed local approval for `key` about exactly the files
        /// `list` (read again now), or its other links changed.
        pub(crate) fn claim_for_backup(
            &self,
            key: &str,
            subject: &str,
            list: &str,
        ) -> Option<BackupClaim> {
            let mut answers = self.lock();
            answers.1 += 1;
            let claim = answers.1;
            let answer = answers.0.iter_mut().find(|answer| {
                answer.key == key
                    && answer.subject == subject
                    && answer.list_fits(Some(list))
                    && answer.stage == Stage::Available
                    && answer.outward.unchanged()
            })?;
            let available_at = answer.at;
            answer.stage = Stage::Claimed { claim };
            answer.at = Instant::now();
            Some(BackupClaim {
                key: key.to_string(),
                subject: subject.to_string(),
                claim,
                available_at,
            })
        }

        /// The backup finished: the local approval is bound to it, valid 5 minutes from now.
        pub(crate) fn bind_backup(&self, claim: BackupClaim, backup_id: i64) {
            let mut answers = self.lock();
            if let Some(answer) = answers.0.iter_mut().find(|answer| {
                answer.key == claim.key
                    && answer.subject == claim.subject
                    && answer.stage == (Stage::Claimed { claim: claim.claim })
            }) {
                answer.stage = Stage::Bound { backup_id };
                answer.at = Instant::now();
            }
        }

        /// The backup failed or stopped: the local approval goes back as it was (and
        /// expires when it would have).
        pub(crate) fn release(&self, claim: BackupClaim) {
            let mut answers = self.lock();
            if let Some(answer) = answers.0.iter_mut().find(|answer| {
                answer.key == claim.key && answer.stage == (Stage::Claimed { claim: claim.claim })
            }) {
                answer.stage = Stage::Available;
                answer.at = claim.available_at;
            }
            answers.0.retain(Answer::valid);
        }

        #[cfg(test)]
        pub(crate) fn age_for_test(&self, by: Duration) {
            for answer in self.inner.lock().unwrap().0.iter_mut() {
                answer.at = answer.at.checked_sub(by).unwrap_or(answer.at);
            }
        }
    }

    impl Answer {
        /// The list's other links are read again last, and only for the record
        /// that fits otherwise.
        fn fits(
            &self,
            key: &str,
            subject: &str,
            list: Option<&str>,
            backup_id: Option<i64>,
        ) -> bool {
            self.key == key
                && self.subject == subject
                && self.list_fits(list)
                && stage_fits(&self.stage, backup_id)
                && self.outward.unchanged()
        }
    }

    fn stage_fits(stage: &Stage, backup_id: Option<i64>) -> bool {
        match (stage, backup_id) {
            (Stage::Available, None) => true,
            (Stage::Bound { backup_id: bound }, Some(id)) => *bound == id,
            _ => false,
        }
    }

    /// Refused when a backup past a link hold has no local human approval to claim.
    pub(crate) const BACKUP_NO_APPROVAL: &str = "Every file here stays: there is no recent local approval for this exact list, or it was already used. Nothing was backed up. Review the link warning and choose again.";

    /// "Back up, then delete" starts its backup past the link hold: claim the
    /// local approval recorded for this exact list (its links read again now, the fresh
    /// target and fingerprint, "Back up, then delete", and `list`: the files
    /// gathered for this backup, [`plan_items_list`]). Anything that doesn't
    /// match refuses the backup before a byte is copied.
    pub(crate) fn claim_for_backup(
        state: &AppState,
        links: &[crate::PlanKeptItem],
        plan: &OperationPlan,
        include: crate::UnlistedInclude,
        list: &str,
    ) -> Result<BackupClaim, String> {
        let kept: Vec<hangar_mutation::ReviewDeleteKept> = links
            .iter()
            .map(|link| hangar_mutation::ReviewDeleteKept {
                path: link.source.clone(),
                relative: link.relative.clone(),
                reason: link.reason,
            })
            .collect();
        let hold = LinkHold::read(std::path::Path::new(&plan.target.path), &kept);
        let subject = hold
            .subject
            .filter(|_| !hold.links.is_empty())
            .ok_or_else(|| BACKUP_NO_APPROVAL.to_string())?;
        let key = super::pass_key(
            plan.target.node_id,
            &plan.target_fingerprint,
            "backupThenDelete",
            &subject,
            include,
        );
        state
            .link_hold_approvals
            .claim_for_backup(&key, &subject, list)
            .ok_or_else(|| BACKUP_NO_APPROVAL.to_string())
    }

    /// A cleanup check's list, gathered the way the delete check gathers it
    /// (no hashing, nothing followed), and its kept links.
    fn gather(
        state: &AppState,
        plan: &OperationPlan,
        include: crate::UnlistedInclude,
    ) -> Result<(crate::PlanItems, Vec<ReviewDeleteKept>), String> {
        let gathered = state
            .db()?
            .with_recovery_writer(|conn| {
                concrete_items_for_plan_including(conn, plan, ProtectedPolicy::Keep, false, include)
                    .map_err(|refusal| DbError::Message(to_message(refusal.error)))
            })
            .map_err(to_message)?;
        let kept = gathered
            .links
            .iter()
            .map(|link| ReviewDeleteKept {
                path: link.source.clone(),
                relative: link.relative.clone(),
                reason: link.reason,
            })
            .collect();
        Ok((gathered, kept))
    }

    /// The link hold of a cleanup check's plan, read the way the delete check
    /// reads it (no hashing, nothing followed), with the plan's fresh target
    /// id and fingerprint, and what listing the ticked folders the scan keeps
    /// as one item found (unlisted.rs). Read-only. The Second opinion reads
    /// the same list through [`plan_link_facts`]; tests read the hold here.
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) fn plan_link_hold(
        state: &AppState,
        plan: &OperationPlan,
        include: crate::UnlistedInclude,
    ) -> Result<(LinkHold, i64, String, Vec<crate::DeleteUnlistedFolder>), String> {
        let (gathered, kept) = gather(state, plan, include)?;
        let current = &gathered.current_plan;
        Ok((
            LinkHold::read(Path::new(&current.target.path), &kept),
            current.target.node_id,
            current.target_fingerprint.clone(),
            gathered.unlisted,
        ))
    }

    /// One file of a check's list, as the check found it: its size and last change (metadata
    /// only; nothing is opened, hashed or followed).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct ListFile {
        pub path: PathBuf,
        pub bytes: u64,
        pub modified_unix: Option<i64>,
    }

    impl ListFile {
        /// A file the list's gathering read, as it read it.
        fn of_item(item: &crate::ConcreteMutationItem) -> Self {
            Self::stamped(&item.source, &item.expected_source_stamp)
        }

        fn stamped(path: &Path, stamp: &hangar_mutation::FileStamp) -> Self {
            Self {
                path: path.to_path_buf(),
                bytes: stamp.bytes,
                modified_unix: stamp.modified_unix_seconds,
            }
        }
    }

    /// A check's list, file by file, the way the delete would treat it: the files it would take
    /// and the files that stay (private, protected, shared, with more than one name, or kept
    /// because a link points to them), those listed now inside the ticked folders the scan keeps
    /// as one item included. A file the index records below a kept link is left out: it is
    /// reached through the link, not held in the folder being cleaned.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub(crate) struct ListFiles {
        pub taken: Vec<ListFile>,
        pub staying: Vec<(ListFile, KeptReason)>,
        /// Files in `taken` whose number of names couldn't be read from their metadata: the
        /// delete may keep them, so the list isn't completely checked.
        pub unchecked: u64,
    }

    impl ListFiles {
        /// Sort the gathered list the way the delete check does: a file private or protected by
        /// its name now stays (delete_flow.rs `keep_private_by_name`), what a kept link points to
        /// stays, and with `past_hold` the whole-list hold of the links is passed (a question
        /// about deleting past it); a file with more than one name (a hard link) stays too, its
        /// number of names read from its metadata. Whether another program has a file open
        /// can't be read without opening it, and no file is opened here: the delete keeps such
        /// a file, so it may take fewer (the questions say so). Reads only link data and file
        /// metadata.
        pub(crate) fn from_gathered(
            gathered: &crate::PlanItems,
            kept_links: &[ReviewDeleteKept],
            past_hold: bool,
        ) -> Self {
            let mut keeps =
                LinkTargetKeeps::read(Path::new(&gathered.current_plan.target.path), kept_links);
            if past_hold {
                if let Some(subject) = keeps.link_hold_subject() {
                    keeps.lift_whole_list(&subject);
                }
            }
            let mut list = Self::default();
            let mut read = ReadNow::default();
            for item in &gathered.items {
                let file = ListFile::of_item(item);
                let kept = crate::delete_flow::kept_by_name(&item.source, gathered.include)
                    .or_else(|| keeps.reason_for(&item.source));
                if let Some(reason) = kept {
                    list.staying.push((file, reason));
                    continue;
                }
                match read.names(&item.source) {
                    Some(names) if names > 1 => {
                        list.staying.push((file, KeptReason::MultiName));
                    }
                    Some(_) => list.taken.push(file),
                    None => {
                        list.unchecked += 1;
                        list.taken.push(file);
                    }
                }
            }
            for kept in gathered.kept.iter().chain(&gathered.shared) {
                if in_list(kept.reason) {
                    list.staying.push((read.file(&kept.source), kept.reason));
                }
            }
            list
        }

        /// The list a second opinion Yes about it is bound to ([`list_digest`]): every file of
        /// it, taken or staying, whatever keeps it.
        pub(crate) fn pass_digest(&self) -> String {
            list_digest(
                self.taken
                    .iter()
                    .chain(self.staying.iter().map(|(file, _)| file))
                    .cloned(),
            )
        }

        /// Every file of the list with its size, last change and what the delete does with it,
        /// bound into the identity of a question's findings.
        pub(crate) fn digest(&self) -> String {
            let mut rows: Vec<String> = self
                .taken
                .iter()
                .map(|file| (file, "taken"))
                .chain(
                    self.staying
                        .iter()
                        .map(|(file, reason)| (file, reason.as_str())),
                )
                .map(|(file, what)| {
                    format!(
                        "{}\u{1f}{}\u{1f}{:?}\u{1f}{what}",
                        path_key(&file.path),
                        file.bytes,
                        file.modified_unix
                    )
                })
                .collect();
            rows.sort();
            let mut hasher = blake3::Hasher::new();
            hasher.update(b"codehangar/delete-list/1");
            for row in rows {
                hasher.update(&(row.len() as u64).to_le_bytes());
                hasher.update(row.as_bytes());
            }
            hasher.finalize().to_hex().to_string()
        }
    }

    /// Metadata read now, only on this PC and only when no folder on the way is a link (never
    /// followed; no file is opened for its contents). Each folder on the way is checked once per
    /// reading, for every file in it.
    #[derive(Default)]
    struct ReadNow {
        folders: std::collections::HashMap<PathBuf, bool>,
    }

    impl ReadNow {
        /// Every folder on the way to `path` is on this PC and isn't a link.
        fn local(&mut self, path: &Path) -> bool {
            let Some(folder) = path.parent() else {
                return false;
            };
            *self.folders.entry(folder.to_path_buf()).or_insert_with(|| {
                hangar_fs::local_metadata_probe_allowed(path)
                    && hangar_fs::validate_local_content_ancestors(path).is_ok()
            })
        }

        /// A file that stays, with its size and last change read now from its own metadata.
        fn file(&mut self, path: &Path) -> ListFile {
            let metadata = self
                .local(path)
                .then(|| std::fs::symlink_metadata(path).ok())
                .flatten()
                .filter(std::fs::Metadata::is_file);
            ListFile {
                path: path.to_path_buf(),
                bytes: metadata.as_ref().map_or(0, std::fs::Metadata::len),
                modified_unix: metadata
                    .and_then(|metadata| metadata.modified().ok())
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|since| i64::try_from(since.as_secs()).ok()),
            }
        }

        /// How many names a file has (more than one: a hard link), from its metadata, read
        /// through a handle that reads attributes only (never contents, never following it).
        /// `None` when that can't be read.
        fn names(&mut self, path: &Path) -> Option<u64> {
            if !self.local(path) {
                return None;
            }
            let identity = hangar_fs::inspect_path_identity(path);
            if identity.inaccessible || identity.is_reparse || identity.is_symlink {
                return None;
            }
            identity.link_count
        }
    }

    /// A kept entry that is a file of the list: not a link or cloud-synced entry itself (the link
    /// subject and the links outside the project bind those), nor a file reached through one.
    fn in_list(reason: KeptReason) -> bool {
        !matches!(
            reason,
            KeptReason::Link
                | KeptReason::UnreadLink
                | KeptReason::CloudOnly
                | KeptReason::InsideLink
        )
    }

    /// The list a second opinion Yes is about, as one digest (adversarial review of 2026-09-26):
    /// every file of it by path, with its size and last change, whatever the delete does with
    /// it. What keeps a file isn't part of it: the question reads the list without opening a
    /// file and the delete check opens each one, so a file can stay at one and not at the other
    /// (open in another program, not in the backup). A file added, removed or changed makes
    /// another list.
    fn list_identity(files: impl IntoIterator<Item = ListFile>) -> (String, u64) {
        let mut rows: Vec<String> = files
            .into_iter()
            .map(|file| {
                format!(
                    "{}\u{1f}{}\u{1f}{:?}",
                    path_key(&file.path),
                    file.bytes,
                    file.modified_unix
                )
            })
            .collect();
        rows.sort();
        rows.dedup();
        let count = rows.len() as u64;
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"codehangar/link-hold-list/1");
        for row in rows {
            hasher.update(&(row.len() as u64).to_le_bytes());
            hasher.update(row.as_bytes());
        }
        (hasher.finalize().to_hex().to_string(), count)
    }

    fn list_digest(files: impl IntoIterator<Item = ListFile>) -> String {
        list_identity(files).0
    }

    /// [`list_digest`] of a gathered list, as the delete check and a backup's claim read it:
    /// each file it may take as the gathering read it, each file that stays read now from its
    /// own metadata (the question reads its list the same way, [`ListFiles::pass_digest`]).
    pub(crate) fn plan_items_list_identity(gathered: &crate::PlanItems) -> (String, u64) {
        let mut read = ReadNow::default();
        let mut files: Vec<ListFile> = gathered.items.iter().map(ListFile::of_item).collect();
        files.extend(
            gathered
                .kept
                .iter()
                .chain(&gathered.shared)
                .filter(|kept| in_list(kept.reason))
                .map(|kept| read.file(&kept.source)),
        );
        list_identity(files)
    }

    pub(crate) fn plan_items_list(gathered: &crate::PlanItems) -> String {
        plan_items_list_identity(gathered).0
    }

    /// [`list_digest`] of a checked list, at confirm and start: each file it takes as the check
    /// read it, each file that stays read now from its own metadata.
    pub(crate) fn preview_list(preview: &hangar_mutation::ReviewDeletePreview) -> String {
        let mut read = ReadNow::default();
        let mut files: Vec<ListFile> = preview
            .ready
            .iter()
            .map(|file| ListFile::stamped(&file.path, &file.stamp))
            .collect();
        files.extend(
            preview
                .kept
                .iter()
                .filter(|kept| in_list(kept.reason))
                .map(|kept| read.file(&kept.path)),
        );
        list_digest(files)
    }

    /// What a question about a cleanup check's list is built from.
    pub(crate) struct PlanLinkFacts {
        /// The list's link hold, read the way the delete check reads it.
        pub hold: LinkHold,
        /// The plan's fresh target, its id and its fingerprint.
        pub target: hangar_core::OperationPlanTarget,
        pub node_id: i64,
        pub fingerprint: String,
        /// The folders the scan keeps as one item, as listed now.
        pub unlisted: Vec<crate::DeleteUnlistedFolder>,
        /// The list's other readable links that point outside the project.
        pub outward: OutwardLinks,
        /// The project's root, while Code Hangar still lists the project.
        pub project_root: Option<PathBuf>,
        /// The list, file by file, as the delete would treat it.
        pub files: ListFiles,
    }

    /// A cleanup check's list, gathered the way the delete check gathers it (no hashing,
    /// nothing followed), and what a question about it is built from: its link hold with the
    /// plan's fresh target id and fingerprint, the folders the scan keeps as one item as listed
    /// now (unlisted.rs), the list's other links that point outside the project, the project's
    /// root and the list file by file (`past_hold`: as a delete past the list's link hold would
    /// treat it). Read-only.
    pub(crate) fn plan_link_facts(
        state: &AppState,
        plan: &OperationPlan,
        include: crate::UnlistedInclude,
        past_hold: bool,
    ) -> Result<PlanLinkFacts, String> {
        let (gathered, kept) = gather(state, plan, include)?;
        let current = &gathered.current_plan;
        let project_root = state
            .db()?
            .project_path(current.target.project_id)
            .map_err(to_message)?
            .map(PathBuf::from);
        Ok(PlanLinkFacts {
            hold: LinkHold::read(Path::new(&current.target.path), &kept),
            target: current.target.clone(),
            node_id: current.target.node_id,
            fingerprint: current.target_fingerprint.clone(),
            outward: OutwardLinks::read(project_root.as_deref(), &kept),
            project_root,
            files: ListFiles::from_gathered(&gathered, &kept, past_hold),
            unlisted: gathered.unlisted,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn approval_context(mode: &str, list: &str) -> LinkHoldApprovalContext {
            LinkHoldApprovalContext {
                target_node_id: 41,
                target_fingerprint: "fingerprint".to_string(),
                target_path: r"c:\project".to_string(),
                mode: mode.to_string(),
                backup_id: None,
                include: "rebuildable".to_string(),
                subject: "holding-links".to_string(),
                list: list.to_string(),
                list_files: 2,
                held_links: 1,
                held_link_samples: vec![crate::DeleteHeldLink {
                    path: "up".to_string(),
                    target: r"c:\project".to_string(),
                    levels_above: 0,
                }],
                outward_digest: "outward-links".to_string(),
            }
        }

        #[test]
        fn a_capability_is_single_use_and_matches_the_complete_context_digest() {
            let capabilities = LinkHoldApprovalCapabilities::default();
            let context = approval_context("noBackup", "list-a");
            let capability = capabilities.issue(context.clone()).unwrap();
            assert_eq!(capabilities.outstanding_for_test(), 1);
            let pending = capabilities.take(&capability).expect("valid once");
            assert!(pending.fits(&context));
            assert!(capabilities.pending_fits_current(&pending, &context));
            assert!(!pending.fits(&approval_context("backupThenDelete", "list-a")));
            assert!(!pending.fits(&approval_context("noBackup", "list-b")));
            assert!(capabilities.take(&capability).is_none(), "spent once");
        }

        #[test]
        fn a_new_generation_revokes_an_old_callback_and_a_wrong_generation_is_spent() {
            let capabilities = LinkHoldApprovalCapabilities::default();
            let context = approval_context("noBackup", "list-a");
            let old = capabilities.issue(context.clone()).unwrap();
            let current = capabilities.issue(context.clone()).unwrap();
            assert!(current.generation > old.generation);
            assert!(capabilities.take(&old).is_none(), "recheck revoked it");

            let mut wrong = current.clone();
            wrong.generation = wrong.generation.saturating_add(1);
            assert!(capabilities.take(&wrong).is_none());
            assert!(
                capabilities.take(&current).is_none(),
                "a bad generation does not get another guess"
            );
        }

        #[test]
        fn a_new_generation_invalidates_a_capability_already_waiting_on_native_yes() {
            let capabilities = LinkHoldApprovalCapabilities::default();
            let context = approval_context("noBackup", "list-a");
            let offered = capabilities.issue(context.clone()).unwrap();
            let pending = capabilities.take(&offered).expect("opened native question");
            assert!(capabilities.pending_fits_current(&pending, &context));

            let replacement = capabilities.issue(context.clone()).unwrap();
            assert!(replacement.generation > offered.generation);
            assert!(
                !capabilities.pending_fits_current(&pending, &context),
                "a question for the replaced generation cannot approve after Yes"
            );
        }

        #[test]
        fn a_replacement_generation_prevents_the_old_decision_from_committing() {
            let capabilities = LinkHoldApprovalCapabilities::default();
            let context = approval_context("noBackup", "list-a");
            let offered = capabilities.issue(context.clone()).unwrap();
            let pending = capabilities.take(&offered).expect("opened native question");
            let generation = pending.generation();

            let replacement = capabilities.issue(context).unwrap();
            assert!(replacement.generation > offered.generation);
            let mut committed = false;
            assert!(!capabilities.commit_if_current(&generation, || {
                committed = true;
            }));
            assert!(!committed, "the stale approval closure must never run");
        }

        #[test]
        fn a_native_question_cannot_keep_a_consumed_capability_alive_past_five_minutes() {
            let capabilities = LinkHoldApprovalCapabilities::default();
            let context = approval_context("noBackup", "list-a");
            let offered = capabilities.issue(context.clone()).unwrap();
            let mut pending = capabilities.take(&offered).expect("opened native question");
            pending.opened = pending
                .opened
                .checked_sub(RECORD_VALID_FOR)
                .unwrap_or(pending.opened);
            assert!(!capabilities.pending_fits_current(&pending, &context));
            assert!(!capabilities.generation_is_current(&pending.generation()));
        }

        #[test]
        fn a_yes_is_used_once_forgotten_by_another_answer_and_expires() {
            let answers = LinkHoldAnswers::default();
            assert!(!answers.has_yes("a"));
            answers.record_yes("a", "s");
            answers.record_yes("b", "s");
            assert!(answers.has_yes("a"));
            assert_eq!(
                answers.take_pass("a", "s", None),
                Some(LinkHoldRecordFacts::for_test())
            );
            assert!(answers.take_pass("a", "s", None).is_none());
            answers.forget("b");
            assert!(!answers.has_yes("b"));
            answers.record_yes("c", "s");
            answers.age_for_test(RECORD_VALID_FOR);
            assert!(!answers.has_yes("c"));
            for n in 0..(RECORDS_KEPT + 3) {
                answers.record_yes(&n.to_string(), "s");
            }
            assert!(!answers.has_yes("0"));
            assert!(answers.has_yes(&(RECORDS_KEPT + 2).to_string()));
        }

        /// A2: a local approval is used only for the links it was about, read again at
        /// confirm and start; a pass, a claim or a take for other links finds
        /// nothing and leaves the approval as it was.
        #[test]
        fn a_local_approval_is_used_only_for_the_links_it_was_about() {
            let answers = LinkHoldAnswers::default();
            answers.record_local_approval_from(
                "k",
                "links then",
                "list",
                OutwardLinks::default(),
                1,
            );
            assert!(!answers.has_pass_for("k", "links now", "list", None));
            assert!(answers
                .take_pass_for("k", "links now", "list", None)
                .is_none());
            assert!(answers.claim_for_backup("k", "links now", "list").is_none());
            assert!(answers.has_pass_for("k", "links then", "list", None));
            assert!(answers
                .take_pass_for("k", "links then", "list", None)
                .is_some());
        }

        /// Adversarial review of 2026-09-26: a local approval is bound to the files of the list it was
        /// about, read again at the check, confirm, start and a backup's claim. Another list
        /// (a file added, removed or changed) finds nothing at any of them, and the approval stays as
        /// it was for its own list.
        #[test]
        fn a_local_approval_is_used_only_for_the_list_it_was_about() {
            let answers = LinkHoldAnswers::default();
            let approve = |key: &str| {
                answers.record_local_approval_from(
                    key,
                    "s",
                    "list then",
                    OutwardLinks::default(),
                    1,
                )
            };
            approve("k");
            assert!(!answers.has_pass_for("k", "s", "list now", None));
            assert!(answers.take_pass_for("k", "s", "list now", None).is_none());
            assert!(answers.claim_for_backup("k", "s", "list now").is_none());
            assert!(answers.has_pass_for("k", "s", "list then", None));
            assert!(answers.take_pass_for("k", "s", "list then", None).is_some());
            // Claimed by a backup of this list, then bound to it: still only this list.
            approve("b");
            let claim = answers.claim_for_backup("b", "s", "list then").unwrap();
            answers.bind_backup(claim, 7);
            assert!(!answers.has_pass_for("b", "s", "list now", Some(7)));
            assert!(answers
                .take_pass_for("b", "s", "list now", Some(7))
                .is_none());
            assert!(answers
                .take_pass_for("b", "s", "list then", Some(7))
                .is_some());
        }

        /// The list's identity is every file by path (as Windows compares paths), size and last
        /// change, in any order; what keeps a file isn't part of it.
        #[test]
        fn a_list_is_its_files_with_their_sizes_and_last_changes() {
            let file = |path: &str, bytes: u64, modified: Option<i64>| ListFile {
                path: PathBuf::from(path),
                bytes,
                modified_unix: modified,
            };
            let base = [
                file(r"C:\p\node_modules\a\1.js", 10, Some(100)),
                file(r"C:\p\node_modules\a\2.js", 20, Some(200)),
            ];
            let digest = list_digest(base.clone());
            assert_eq!(list_digest(base.iter().rev().cloned()), digest);
            assert_eq!(
                list_digest([
                    file(r"C:\P\NODE_MODULES\A\1.JS", 10, Some(100)),
                    base[1].clone()
                ]),
                digest
            );
            for other in [
                vec![base[0].clone()],
                vec![
                    base[0].clone(),
                    base[1].clone(),
                    file(r"C:\p\node_modules\a\3.js", 1, Some(300)),
                ],
                vec![
                    base[0].clone(),
                    file(r"C:\p\node_modules\a\2.js", 21, Some(200)),
                ],
                vec![
                    base[0].clone(),
                    file(r"C:\p\node_modules\a\2.js", 20, Some(201)),
                ],
                vec![base[0].clone(), file(r"C:\p\node_modules\a\2.js", 20, None)],
            ] {
                assert_ne!(list_digest(other), digest);
            }
            // The same files, taken or staying for whatever reason: the same list.
            let taken = ListFiles {
                taken: base.to_vec(),
                ..ListFiles::default()
            };
            let staying = ListFiles {
                taken: vec![base[0].clone()],
                staying: vec![(base[1].clone(), KeptReason::MultiName)],
                unchecked: 0,
            };
            assert_eq!(taken.pass_digest(), digest);
            assert_eq!(staying.pass_digest(), digest);
            assert_ne!(taken.digest(), staying.digest());
            // Links, cloud-synced entries and files reached through them aren't files of it.
            for reason in [
                KeptReason::Link,
                KeptReason::UnreadLink,
                KeptReason::CloudOnly,
                KeptReason::InsideLink,
            ] {
                assert!(!in_list(reason), "{reason:?}");
            }
            for reason in [
                KeptReason::Private,
                KeptReason::MultiName,
                KeptReason::InUse,
                KeptReason::NotInBackup,
                KeptReason::LinkTarget,
            ] {
                assert!(in_list(reason), "{reason:?}");
            }
        }

        #[test]
        fn a_backup_claims_the_local_approval_and_binds_it_to_itself() {
            let answers = LinkHoldAnswers::default();
            assert!(answers.claim_for_backup("k", "s", "l").is_none());
            answers.record_local_approval_from("k", "s", "l", OutwardLinks::default(), 1);
            let claim = answers.claim_for_backup("k", "s", "l").unwrap();
            // Claimed: no second claim, and no pass without the backup.
            assert!(answers.claim_for_backup("k", "s", "l").is_none());
            assert!(!answers.has_pass_for("k", "s", "l", None));
            // A backup longer than 5 minutes keeps it.
            answers.age_for_test(RECORD_VALID_FOR * 3);
            answers.bind_backup(claim, 7);
            assert!(answers.has_pass_for("k", "s", "l", Some(7)));
            assert!(!answers.has_pass_for("k", "s", "l", Some(8)));
            assert!(!answers.has_pass_for("k", "s", "l", None));
            assert!(answers.take_pass_for("k", "s", "l", Some(8)).is_none());
            assert!(answers.take_pass_for("k", "s", "l", Some(7)).is_some());
            assert!(!answers.has_pass_for("k", "s", "l", Some(7)));
            // Bound, then 5 minutes pass: gone.
            answers.record_local_approval_from("m", "s", "l", OutwardLinks::default(), 1);
            let claim = answers.claim_for_backup("m", "s", "l").unwrap();
            answers.bind_backup(claim, 9);
            answers.age_for_test(RECORD_VALID_FOR);
            assert!(!answers.has_pass_for("m", "s", "l", Some(9)));
            // A failed backup puts the approval back as it was; a local cancellation removes it.
            answers.record_local_approval_from("n", "s", "l", OutwardLinks::default(), 1);
            let claim = answers.claim_for_backup("n", "s", "l").unwrap();
            answers.release(claim);
            assert!(answers.has_available("n"));
            let claim = answers.claim_for_backup("n", "s", "l").unwrap();
            answers.forget("n");
            answers.bind_backup(claim, 3);
            assert!(!answers.has_pass("n", "s", Some(3)));
        }

        #[cfg(windows)]
        fn junction(link: &Path, target: &Path) {
            let _ = std::fs::remove_dir(link);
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

        #[cfg(windows)]
        fn temp_root(name: &str) -> PathBuf {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("ch-outward-{name}-{}-{nonce}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            root
        }

        #[cfg(windows)]
        fn kept_link(path: &Path) -> ReviewDeleteKept {
            ReviewDeleteKept {
                path: path.to_path_buf(),
                relative: String::new(),
                reason: KeptReason::Link,
            }
        }

        /// Owner direction of 2026-09-26: a readable link of the list that points outside the
        /// project is told apart from one that points into it or to a folder holding it (read
        /// from its own data, never followed), and what it names is its identity.
        #[cfg(windows)]
        #[test]
        fn links_outside_the_project_are_told_apart_and_keep_what_they_name() {
            let root = temp_root("read");
            let project = root.join("project");
            let lib = project.join("lib");
            for folder in [
                project.join("src"),
                lib.clone(),
                root.join("elsewhere"),
                root.join("other"),
            ] {
                std::fs::create_dir_all(folder).unwrap();
            }
            let (out, sibling, up) = (lib.join("out"), lib.join("sibling"), lib.join("up"));
            junction(&out, &root.join("elsewhere"));
            junction(&sibling, &project.join("src"));
            junction(&up, &root);
            let mut kept: Vec<ReviewDeleteKept> = [&out, &sibling, &up]
                .into_iter()
                .map(|link| kept_link(link.as_path()))
                .collect();
            kept.push(ReviewDeleteKept {
                path: project.join("a.txt"),
                relative: "a.txt".into(),
                reason: KeptReason::Private,
            });
            let outward = OutwardLinks::read(Some(&project), &kept);
            assert_eq!(outward.links.len(), 1, "{outward:?}");
            assert_eq!(outward.links[0].path, out);
            assert_eq!(
                path_key(&outward.links[0].names),
                path_key(&root.join("elsewhere"))
            );
            assert!(outward.still_outward(&out));
            assert!(!outward.still_outward(&sibling));
            assert!(outward.unchanged());
            let digest = outward.digest();
            assert_eq!(OutwardLinks::read(Some(&project), &kept).digest(), digest);
            // Pointed somewhere else outside the project: not the link that was read.
            junction(&out, &root.join("other"));
            assert!(!outward.still_outward(&out));
            assert!(!outward.unchanged());
            let moved = OutwardLinks::read(Some(&project), &kept);
            assert_eq!(moved.links.len(), 1);
            assert_ne!(moved.digest(), digest);
            // Pointed into the project: not a link outside it any more.
            junction(&out, &project.join("src"));
            assert!(OutwardLinks::read(Some(&project), &kept).links.is_empty());
            assert!(!outward.unchanged());
            // Without the project's root, none can be told apart.
            assert_eq!(OutwardLinks::read(None, &kept), OutwardLinks::default());
            assert!(OutwardLinks::default().unchanged());
            for link in [&out, &sibling, &up] {
                std::fs::remove_dir(link).unwrap();
            }
            std::fs::remove_dir_all(root).unwrap();
        }

        /// A local approval keeps the list's links outside the project with what each named: the check,
        /// confirm, a backup's claim and start use it only while each still names that.
        #[cfg(windows)]
        #[test]
        fn a_local_approval_is_used_only_while_outward_links_name_what_they_did() {
            let root = temp_root("local-approval");
            let project = root.join("project");
            for folder in [project.clone(), root.join("elsewhere"), root.join("other")] {
                std::fs::create_dir_all(folder).unwrap();
            }
            let out = project.join("out");
            junction(&out, &root.join("elsewhere"));
            let outward = OutwardLinks::read(Some(&project), &[kept_link(&out)]);
            assert_eq!(outward.links.len(), 1);
            let answers = LinkHoldAnswers::default();
            answers.record_local_approval_from("k", "s", "l", outward, 1);
            assert!(answers.has_pass_for("k", "s", "l", None));
            junction(&out, &root.join("other"));
            assert!(!answers.has_pass_for("k", "s", "l", None));
            assert!(answers.take_pass_for("k", "s", "l", None).is_none());
            assert!(answers.claim_for_backup("k", "s", "l").is_none());
            // Back where it pointed: the same local approval can be used.
            junction(&out, &root.join("elsewhere"));
            assert!(answers.has_pass_for("k", "s", "l", None));
            // Claimed by a backup and bound to it; a link changed before the delete voids it.
            let claim = answers.claim_for_backup("k", "s", "l").unwrap();
            answers.bind_backup(claim, 7);
            assert!(answers.has_pass_for("k", "s", "l", Some(7)));
            junction(&out, &root.join("other"));
            assert!(!answers.has_pass_for("k", "s", "l", Some(7)));
            assert!(answers.take_pass_for("k", "s", "l", Some(7)).is_none());
            junction(&out, &root.join("elsewhere"));
            assert!(answers.take_pass_for("k", "s", "l", Some(7)).is_some());
            std::fs::remove_dir(&out).unwrap();
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[cfg(all(test, feature = "agent_automation"))]
mod tests {
    use super::*;

    #[test]
    fn native_question_uses_bounded_server_facts_and_says_delete_is_separate() {
        let facts = crate::delete_flow::LinkHoldNativeFacts {
            target_root: format!("C:\\project\\{}\nspoof", "x".repeat(600)),
            mode: "noBackup".to_string(),
            list_files: 17,
            list_digest: "list-digest".to_string(),
            held_links: 1,
            held_link_samples: vec![crate::DeleteHeldLink {
                path: "pkg\\up\nnot-a-new-field".to_string(),
                target: "C:\\project\u{202E}target".to_string(),
                levels_above: 0,
            }],
            link_subject: "link-subject".to_string(),
        };
        let message = native_link_hold_confirmation_message(&facts);
        assert!(message.contains("Check the files in this list, keeping only the link?"));
        assert!(message.contains("Way to delete: Delete permanently, no backup"));
        assert!(message.contains("Files in the list: 17"));
        assert!(!message.contains("list-digest"));
        assert!(!message.contains("link-subject"));
        assert!(message.contains("pkg\\up\\u{A}not-a-new-field"));
        assert!(message.contains("C:\\project\\u{202E}target (this folder itself)"));
        assert!(message.contains("The link stays where it is and isn't followed"));
        assert!(message.contains("Code Hangar never follows or deletes a link"));
        assert!(message.contains("Windows asks again before the final delete"));
        assert!(!message.contains("\nspoof"));
        assert!(
            message.chars().count() < 4_000,
            "question must stay bounded"
        );
    }

    #[test]
    fn the_pass_key_binds_target_fingerprint_mode_links_and_listed_folders() {
        let none = crate::UnlistedInclude::default();
        let base = pass_key(1, "fp", "noBackup", "s", none);
        assert_eq!(base, pass_key(1, "fp", "noBackup", "s", none));
        let listed = crate::UnlistedInclude {
            rebuildable: true,
            git: false,
            caches: false,
            private: false,
            protected: false,
        };
        let history = crate::UnlistedInclude {
            rebuildable: true,
            git: true,
            caches: false,
            private: false,
            protected: false,
        };
        // The shared caches have their own tick: local approval for a list without
        // them never passes one with them.
        let caches = crate::UnlistedInclude {
            rebuildable: true,
            git: false,
            caches: true,
            private: false,
            protected: false,
        };
        for other in [
            pass_key(2, "fp", "noBackup", "s", none),
            pass_key(1, "fp2", "noBackup", "s", none),
            pass_key(1, "fp", "recycleBin", "s", none),
            pass_key(1, "fp", "noBackup", "t", none),
            pass_key(1, "fp", "noBackup", "s", listed),
            pass_key(1, "fp", "noBackup", "s", history),
            pass_key(1, "fp", "noBackup", "s", caches),
        ] {
            assert_ne!(base, other);
        }
    }
}
