//! Kept notes from removed projects (Settings › Project folders).
//!
//! When a project leaves Code Hangar's list, the person can keep its notes and
//! comments. They come back when exactly the same folder is added again and
//! their item is listed. Code Hangar never deletes a kept note by itself (owner
//! decision of 2026-09-24): the ones still waiting are listed here, read-only,
//! and deleted only when the person asks, one note or one folder at a time.
//! None of this touches a file on disk or a live note.

use hangar_db::{KeptNoteDeleteTarget, KeptNoteKind, KeptNoteWaitReason, WaitingKeptNote};
use serde::{Deserialize, Serialize};

use super::{to_message, AppState};

/// How much of a note's text the list shows. The full text stays kept.
pub const KEPT_NOTE_PREVIEW_CHARS: usize = 280;

/// One kept note that hasn't come back, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptNoteInfo {
    /// `"comment"` or `"codeNote"`; sent back unchanged to delete it.
    pub kind: String,
    pub id: i64,
    /// Groups the notes of one folder; sent back to delete a whole folder.
    pub folder_key: String,
    /// The folder as it was in the list when the project was removed.
    pub folder: String,
    /// The item's place inside the folder, `""` for the project itself.
    pub item_path: String,
    /// The start of the note, whitespace folded to single spaces. Plain text.
    pub preview: String,
    /// The note is longer than the preview.
    pub truncated: bool,
    /// Lines of a code note.
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub created_at: String,
    pub kept_at: String,
    /// `"folderNotAdded"` or `"itemNotInList"`.
    pub reason: String,
}

/// Complete server-derived identity bound to one native delete question. The
/// digest covers the full kept text even when Settings shows only a preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptNoteDeleteFacts {
    pub note: KeptNoteInfo,
    pub record_digest: String,
}

/// Exact set of notes one folder-level native question authorizes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptNotesFolderDeleteFacts {
    pub folder_key: String,
    pub folder: String,
    pub notes: Vec<KeptNoteDeleteFacts>,
}

fn kind_name(kind: KeptNoteKind) -> &'static str {
    match kind {
        KeptNoteKind::Comment => "comment",
        KeptNoteKind::CodeNote => "codeNote",
    }
}

fn parse_kind(kind: &str) -> Result<KeptNoteKind, String> {
    match kind {
        "comment" => Ok(KeptNoteKind::Comment),
        "codeNote" => Ok(KeptNoteKind::CodeNote),
        other => Err(format!(
            "Code Hangar didn't delete anything: it doesn't know the kind of note \"{other}\". Nothing changed."
        )),
    }
}

/// Fold whitespace and cut at a character boundary.
pub fn kept_note_preview(text: &str) -> (String, bool) {
    let folded = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = folded.char_indices();
    match chars.nth(KEPT_NOTE_PREVIEW_CHARS) {
        Some((cut, _)) => (folded[..cut].trim_end().to_string(), true),
        None => (folded, false),
    }
}

fn info(note: WaitingKeptNote) -> KeptNoteInfo {
    let (preview, truncated) = kept_note_preview(&note.text);
    KeptNoteInfo {
        kind: kind_name(note.kind).to_string(),
        id: note.id,
        folder_key: note.folder_key,
        folder: note.folder,
        item_path: note.item_path,
        preview,
        truncated,
        line_start: note.lines.map(|(start, _)| start),
        line_end: note.lines.map(|(_, end)| end),
        created_at: note.created_at,
        kept_at: note.kept_at,
        reason: match note.reason {
            KeptNoteWaitReason::FolderNotAdded => "folderNotAdded",
            KeptNoteWaitReason::ItemNotInList => "itemNotInList",
        }
        .to_string(),
    }
}

fn delete_facts(note: WaitingKeptNote) -> KeptNoteDeleteFacts {
    let target = note.delete_target();
    KeptNoteDeleteFacts {
        note: info(note),
        record_digest: target.record_digest,
    }
}

/// Kept notes still waiting to come back. Reads only.
pub fn kept_notes_waiting(state: &AppState) -> Result<Vec<KeptNoteInfo>, String> {
    let notes = state.db()?.kept_notes_waiting().map_err(to_message)?;
    Ok(notes.into_iter().map(info).collect())
}

pub fn kept_note_delete_facts(
    state: &AppState,
    kind: &str,
    id: i64,
) -> Result<KeptNoteDeleteFacts, String> {
    let wanted_kind = parse_kind(kind)?;
    state
        .db()?
        .kept_notes_waiting()
        .map_err(to_message)?
        .into_iter()
        .find(|note| note.kind == wanted_kind && note.id == id)
        .map(delete_facts)
        .ok_or_else(|| "That kept note is no longer waiting. Nothing was changed.".to_string())
}

pub fn kept_notes_folder_delete_facts(
    state: &AppState,
    folder_key: &str,
) -> Result<KeptNotesFolderDeleteFacts, String> {
    if folder_key.trim().is_empty() {
        return Err(
            "Code Hangar didn't delete anything: no folder was named. Nothing changed.".to_string(),
        );
    }
    let mut notes = state
        .db()?
        .kept_notes_waiting()
        .map_err(to_message)?
        .into_iter()
        .filter(|note| note.folder_key == folder_key)
        .map(delete_facts)
        .collect::<Vec<_>>();
    notes.sort_by(|left, right| {
        left.note
            .kind
            .cmp(&right.note.kind)
            .then(left.note.id.cmp(&right.note.id))
    });
    let folder = notes
        .first()
        .map(|facts| facts.note.folder.clone())
        .ok_or_else(|| {
            "That removed project has no kept notes waiting. Nothing was changed.".to_string()
        })?;
    Ok(KeptNotesFolderDeleteFacts {
        folder_key: folder_key.to_string(),
        folder,
        notes,
    })
}

/// Delete one kept note for good. Returns 0 when it had already come back or
/// was already deleted. Live notes and files are never touched.
pub fn kept_note_delete(state: &AppState, kind: &str, id: i64) -> Result<u64, String> {
    let kind = parse_kind(kind)?;
    state.db()?.kept_note_delete(kind, id).map_err(to_message)
}

pub fn kept_note_delete_confirmed(
    state: &AppState,
    expected: &KeptNoteDeleteFacts,
) -> Result<u64, String> {
    let target = KeptNoteDeleteTarget {
        kind: parse_kind(&expected.note.kind)?,
        id: expected.note.id,
        record_digest: expected.record_digest.clone(),
    };
    state
        .db()?
        .kept_note_delete_exact(&target)
        .map_err(to_message)
}

/// Delete, for good, every waiting kept note of one folder. Returns how many.
pub fn kept_notes_delete_folder(state: &AppState, folder_key: &str) -> Result<u64, String> {
    if folder_key.trim().is_empty() {
        return Err(
            "Code Hangar didn't delete anything: no folder was named. Nothing changed.".to_string(),
        );
    }
    state
        .db()?
        .kept_notes_delete_folder(folder_key)
        .map_err(to_message)
}

pub fn kept_notes_delete_folder_confirmed(
    state: &AppState,
    expected: &KeptNotesFolderDeleteFacts,
) -> Result<u64, String> {
    if expected.folder_key.trim().is_empty() || expected.notes.is_empty() {
        return Err(
            "The confirmed kept-note selection is incomplete. Nothing was deleted.".to_string(),
        );
    }
    let targets = expected
        .notes
        .iter()
        .map(|facts| {
            if facts.note.folder_key != expected.folder_key {
                return Err(
                    "The confirmed kept-note selection is inconsistent. Nothing was deleted."
                        .to_string(),
                );
            }
            Ok(KeptNoteDeleteTarget {
                kind: parse_kind(&facts.note.kind)?,
                id: facts.note.id,
                record_digest: facts.record_digest.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    state
        .db()?
        .kept_notes_delete_folder_exact(&expected.folder_key, &targets)
        .map_err(to_message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_is_plain_short_and_cut_on_a_character() {
        assert_eq!(
            kept_note_preview("  Rewrite\n\nthe   intro "),
            ("Rewrite the intro".to_string(), false)
        );
        let long = "é".repeat(KEPT_NOTE_PREVIEW_CHARS + 5);
        let (preview, truncated) = kept_note_preview(&long);
        assert!(truncated);
        assert_eq!(preview.chars().count(), KEPT_NOTE_PREVIEW_CHARS);
        let exact = "a".repeat(KEPT_NOTE_PREVIEW_CHARS);
        assert_eq!(kept_note_preview(&exact), (exact.clone(), false));
    }

    #[test]
    fn waiting_notes_are_listed_until_the_person_deletes_them() {
        let state = AppState::memory().unwrap();
        let first = r"C:\synthetic\kept-notes-a";
        let second = r"C:\synthetic\kept-notes-b";
        let add = |path: &str| {
            let db = state.db().unwrap();
            let root = db.roots_add(path).unwrap();
            let project_id = db.project_id_for_root_path(path).unwrap().unwrap();
            (root.id, project_id)
        };
        let (root_a, project_a) = add(first);
        let (root_b, project_b) = add(second);
        let db = state.db().unwrap();
        db.comment_add(project_a, "  Ship the\nbeta first ", "user", "user")
            .unwrap();
        db.comment_add(project_a, "Ask about pricing", "user", "user")
            .unwrap();
        db.comment_add(project_b, "Second folder note", "user", "user")
            .unwrap();
        drop(db);
        assert!(kept_notes_waiting(&state).unwrap().is_empty());

        crate::roots_remove_from_list(&state, root_a, true).unwrap();
        crate::roots_remove_from_list(&state, root_b, true).unwrap();
        let waiting = kept_notes_waiting(&state).unwrap();
        assert_eq!(waiting.len(), 3);
        let shipped = waiting
            .iter()
            .find(|note| note.preview == "Ship the beta first")
            .unwrap();
        assert_eq!(shipped.kind, "comment");
        assert_eq!(shipped.folder, first);
        assert_eq!(shipped.item_path, "");
        assert_eq!(shipped.reason, "folderNotAdded");
        assert!(!shipped.truncated);
        assert_eq!(shipped.line_start, None);

        // Listing again changes nothing; only an explicit delete removes one.
        assert_eq!(kept_notes_waiting(&state).unwrap().len(), 3);
        assert_eq!(kept_note_delete(&state, "comment", shipped.id).unwrap(), 1);
        assert!(kept_note_delete(&state, "note", shipped.id).is_err());
        let second_key = waiting
            .iter()
            .find(|note| note.folder == second)
            .unwrap()
            .folder_key
            .clone();
        assert_eq!(kept_notes_delete_folder(&state, &second_key).unwrap(), 1);
        assert!(kept_notes_delete_folder(&state, "  ").is_err());
        let left = kept_notes_waiting(&state).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].preview, "Ask about pricing");

        // The note that's left still comes back with its folder.
        let (_, project_a) = add(first);
        assert!(kept_notes_waiting(&state).unwrap().is_empty());
        let bodies: Vec<String> = state
            .db()
            .unwrap()
            .comments_for_node(project_a)
            .unwrap()
            .into_iter()
            .map(|comment| comment.body)
            .collect();
        assert_eq!(bodies, vec!["Ask about pricing"]);
    }

    #[test]
    fn only_the_two_known_kinds_can_be_deleted() {
        assert_eq!(parse_kind("comment").unwrap(), KeptNoteKind::Comment);
        assert_eq!(parse_kind("codeNote").unwrap(), KeptNoteKind::CodeNote);
        let refused = parse_kind("comment; DROP TABLE comment").unwrap_err();
        assert!(refused.contains("Nothing changed"));
    }
}
