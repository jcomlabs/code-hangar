//! Restore all: one Windows question for the whole list.
//!
//! Before this, Restore all asked one Windows question per file, so a group of
//! 500 files meant 500 questions. Now the person answers once for the exact
//! list. Each file is still restored on its own, through the same restore
//! command, and its facts are read again just before it goes back: a file whose
//! copy, size or destination changed since the question is refused, not restored.
//! An approval covers each file once and expires after `APPROVAL_TTL`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hangar_api::MutationRestoreNativeFacts;

use crate::native_destructive_confirmation::{dialog_safe_text, size_text};

/// Long enough for a large group restored one file at a time.
const APPROVAL_TTL: Duration = Duration::from_secs(30 * 60);
/// Files named in the question; the rest are counted.
const LISTED: usize = 20;

struct Approval {
    issued_at: Instant,
    entries: HashMap<i64, MutationRestoreNativeFacts>,
}

#[derive(Clone, Default)]
pub struct RestoreBatchApprovals {
    approvals: Arc<Mutex<HashMap<String, Approval>>>,
}

impl RestoreBatchApprovals {
    /// Record the facts the person approved. Only native code calls this, after Yes.
    pub fn issue(&self, facts: Vec<MutationRestoreNativeFacts>) -> Result<String, String> {
        let mut approvals = self
            .approvals
            .lock()
            .map_err(|_| "Restore approvals are unavailable. Nothing was restored.")?;
        let now = Instant::now();
        approvals.retain(|_, approval| now.duration_since(approval.issued_at) <= APPROVAL_TTL);
        let token = format!(
            "restore-batch-{}",
            crate::native_action_grants::random_token()?
        );
        approvals.insert(
            token.clone(),
            Approval {
                issued_at: now,
                entries: facts
                    .into_iter()
                    .map(|fact| (fact.entry_id, fact))
                    .collect(),
            },
        );
        Ok(token)
    }

    /// The approved facts for this file, removed so they can't be used twice.
    /// `None` means the token isn't a live batch approval for this file.
    pub fn take(&self, token: &str, entry_id: i64) -> Option<MutationRestoreNativeFacts> {
        self.take_at(token, entry_id, Instant::now())
    }

    /// `take` as of `now`. Tests move `now` forward to age an approval: moving an
    /// `Instant` back can fall before the PC started and panic just after a restart.
    fn take_at(
        &self,
        token: &str,
        entry_id: i64,
        now: Instant,
    ) -> Option<MutationRestoreNativeFacts> {
        let mut approvals = self.approvals.lock().ok()?;
        let approval = approvals.get_mut(token)?;
        if now.saturating_duration_since(approval.issued_at) > APPROVAL_TTL {
            approvals.remove(token);
            return None;
        }
        let facts = approval.entries.remove(&entry_id);
        if approval.entries.is_empty() {
            approvals.remove(token);
        }
        facts
    }
}

pub fn question(facts: &[MutationRestoreNativeFacts]) -> String {
    use std::fmt::Write;

    let total = facts.len();
    let bytes = facts
        .iter()
        .fold(0u64, |sum, fact| sum.saturating_add(fact.held_bytes));
    let mut message = if total == 1 {
        "Restore 1 file from the recovery folder?".to_string()
    } else {
        format!("Restore {total} files from the recovery folder?")
    };
    let _ = write!(message, "\n\nSize: {}", size_text(bytes));
    let occupied = facts
        .iter()
        .filter(|fact| fact.destination_occupied)
        .count();
    if occupied > 0 {
        let _ = write!(
            message,
            "\n{occupied} of them already have a file in their place. Code Hangar skips those and overwrites nothing."
        );
    }
    let _ = write!(
        message,
        "\n\nGoing back to (first {} of {total}):",
        total.min(LISTED)
    );
    for fact in facts.iter().take(LISTED) {
        let _ = write!(message, "\n- {}", dialog_safe_text(&fact.destination_path));
    }
    message.push_str("\n\nEach file goes back to where it was, one at a time. Just before each one, Code Hangar checks its copy again; a file that changed stays in the recovery folder. No restores nothing.");
    message
}

#[cfg(windows)]
pub fn confirm(facts: &[MutationRestoreNativeFacts]) -> Result<bool, String> {
    crate::native_destructive_confirmation::windows_yes_no(
        "Code Hangar: restore files?",
        &question(facts),
    )
}

#[cfg(not(windows))]
pub fn confirm(_facts: &[MutationRestoreNativeFacts]) -> Result<bool, String> {
    Err("Native confirmation is available only on Windows. Nothing was restored.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(entry_id: i64, path: &str, occupied: bool) -> MutationRestoreNativeFacts {
        MutationRestoreNativeFacts {
            entry_id,
            original_path: path.to_string(),
            held: hangar_api::LocalPathAuthorizationFacts {
                path: format!("C:\\recovery\\{entry_id}"),
                kind: "file".to_string(),
                volume_id: "1".to_string(),
                inode_key: entry_id.to_string(),
                size_bytes: Some(100),
                readonly: false,
            },
            held_content_blake3: "h".to_string(),
            held_bytes: 1_000,
            backup_id: Some(3),
            manifest_blake3: "m".to_string(),
            destination_path: path.to_string(),
            destination_root: None,
            destination_occupied: occupied,
        }
    }

    #[test]
    fn one_question_names_the_files_size_and_skips() {
        let facts = vec![
            fact(1, "C:\\p\\a.txt", false),
            fact(2, "C:\\p\\b\u{202E}txt.exe", true),
        ];
        let text = question(&facts);
        assert!(text.starts_with("Restore 2 files from the recovery folder?"));
        assert!(text.contains("Size: 2.0 KB"));
        assert!(text.contains("1 of them already have a file in their place"));
        assert!(text.contains("- C:\\p\\a.txt"));
        // Direction controls in a name can't reorder the question.
        assert!(text.contains("\\u{202E}"));
        assert!(!text.contains('\u{202E}'));
        assert!(!text.to_lowercase().contains("digest"));
    }

    #[test]
    fn an_approval_covers_each_listed_file_once() {
        let approvals = RestoreBatchApprovals::default();
        let token = approvals
            .issue(vec![fact(1, "C:\\p\\a", false), fact(2, "C:\\p\\b", false)])
            .unwrap();
        assert_eq!(approvals.take(&token, 1).unwrap().entry_id, 1);
        assert!(approvals.take(&token, 1).is_none(), "used twice");
        assert!(approvals.take(&token, 9).is_none(), "never approved");
        assert!(approvals.take("restore-batch-guess", 2).is_none());
        assert_eq!(approvals.take(&token, 2).unwrap().entry_id, 2);
        assert!(approvals.take(&token, 2).is_none());
    }

    #[test]
    fn an_old_approval_restores_nothing() {
        let approvals = RestoreBatchApprovals::default();
        let token = approvals.issue(vec![fact(1, "C:\\p\\a", false)]).unwrap();
        let later = Instant::now() + APPROVAL_TTL + Duration::from_secs(1);
        assert!(approvals.take_at(&token, 1, later).is_none());
    }
}
