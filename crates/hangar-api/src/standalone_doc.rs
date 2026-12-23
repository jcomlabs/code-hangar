//! The Viewer: reading, listing and editing a file or folder opened from outside
//! your projects, with no catalog rows at all.
//!
//! Nothing in this module writes to the database. It never creates a scan root,
//! project, node, nav, Recent, pinned, comment, search or previous-version row,
//! and never starts a scan. Reading reuses the database-free shell preview with
//! the default policy (no reveal, no relaxed preview). A folder is listed one
//! level at a time on request, from names and metadata only. A local link
//! resolves only inside the folder the person opened. Editing (editions with
//! local file actions) keeps drafts in Code Hangar's own `viewer-drafts` folder
//! while the person types, and a real save writes in place through one verified
//! handle after keeping the text from before as an old copy `<stem>.old<ext>`
//! (see `inplace_write`), journaled in `viewer-versions`. Old copies go to Code
//! Hangar's own `old-copies` folder, mirrored by the file's full path, unless
//! the person turns on "Keep the old copy next to the file" (never for a file
//! in a folder AI tools load by themselves).

use hangar_core::{
    display_path_for_path, normalize_path, FileKind, FilePreview, PreviewMode, PreviewState,
};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

use super::AppState;

/// The largest file the Viewer edits (the same limit as the project editor).
pub(crate) const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;
const MAX_LISTED_ENTRIES: usize = 2_000;
/// A folder with more entries than this is read only this far; the listing
/// says it is incomplete.
const MAX_SCANNED_ENTRIES: usize = 50_000;

pub(crate) const FOLDER_NOT_A_FILE: &str = "That's a folder. Open it in Viewer to see its files.";
pub(crate) const FOLDER_NEVER_SHOWN: &str = "Code Hangar never shows what's inside this folder.";
pub(crate) const FOLDER_TOOL_NOT_LISTED: &str =
    "Code Hangar doesn't list what's inside tool folders like this one.";
pub(crate) const FOLDER_OUTSIDE: &str = "Code Hangar lists only folders inside the one you opened.";
pub(crate) const LINK_OUTSIDE: &str = "This link leads outside the folder you opened, so Code Hangar doesn't follow it. To read that file, use Open another file.";
pub(crate) const ROW_PRIVATE: &str = "Hidden to protect private data";
pub(crate) const ROW_NEVER_SHOWN: &str = "Never shown";
pub(crate) const ROW_LINK: &str = "Link: Code Hangar doesn't follow links";
pub(crate) const ROW_ONLINE_ONLY: &str = "Online-only: not downloaded";
pub(crate) const ROW_TOOL_FOLDER: &str = "Tool folder: not listed";
pub(crate) const ROW_IN_PROJECT: &str = "In your projects: open it there";

pub(crate) const EDIT_WHILE_CHECKING: &str =
    "Edit text turns on once Code Hangar has checked that this file isn't in one of your projects.";
pub(crate) const EDIT_READ_ONLY: &str = "This file is marked read-only. To edit it, clear Read-only in the file's Properties, then open it again.";
pub(crate) const EDIT_UTF16: &str =
    "This UTF-16 file has a damaged character, so Code Hangar can show it but not edit it.";
pub(crate) const EDIT_NOT_UTF8: &str = "Code Hangar can't read this file's text exactly (it isn't UTF-8, UTF-16 or this PC's own code page), so it can show it but not edit it.";
pub(crate) const EDIT_NO_ROUND_TRIP: &str = "Saving this file's text again wouldn't give back exactly the same bytes, so Code Hangar can show it but not edit it.";

/// Why an old copy kept next to a file isn't edited itself.
pub(crate) fn edit_old_copy(base: &str) -> String {
    format!("This is an old copy of {base}, kept next to it when it was saved. To change the text, edit {base}, or put this copy back from there.")
}
/// Why an old copy in Code Hangar's own folder isn't edited itself.
pub(crate) const EDIT_KEPT_COPY: &str = "This is an old copy Code Hangar keeps in its own folder. To change the text, edit the file it was kept for, or put this copy back from there.";
/// Why a file whose name leaves no room for `.old` isn't edited here.
pub(crate) const EDIT_NAME_TOO_LONG: &str = "This file's name is too long for Code Hangar to keep an old copy of it when you save (Windows allows 255 characters in a name). To edit it here, give it a shorter name.";
pub(crate) const EDIT_TOO_LONG: &str = "This file is longer than Code Hangar can edit here (2 MB).";
/// Old copies, drafts and the save record are kept per drive: a file on
/// a drive Code Hangar can't tell apart from another isn't edited here.
pub(crate) const EDIT_DRIVE_UNKNOWN: &str = "Code Hangar can't tell which drive this file is on, so it can't keep its old copies and drafts apart from another drive's. It can show the file but not edit it.";
pub(crate) const EDIT_PRIVATE: &str = "Code Hangar doesn't change private or protected files.";
pub(crate) const EDIT_LINK: &str =
    "This is a link or an online-only file, so Code Hangar won't change it.";
pub(crate) const EDIT_EDITION: &str = "This version of Code Hangar only reads files.";
#[cfg(feature = "mutation")]
pub(crate) const EDIT_OTHER_NAMES_UNKNOWN: &str = "This file has other names (hard links) that Code Hangar can't check, so it doesn't change it here.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_OTHER_NAMES_UNKNOWN: &str = "Not saved: this file has other names (hard links) that Code Hangar can't check, so it won't change it. Nothing was changed.";
pub(crate) const EDIT_UNREADABLE: &str =
    "Code Hangar couldn't read this file as text, so it can't edit it.";

#[cfg(feature = "mutation")]
pub(crate) const SAVE_PRIVATE: &str = "Not saved: this is a private or protected file, so Code Hangar won't change it. Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_LINK: &str = "Not saved: this is a link, a folder or an online-only file, so Code Hangar won't change it. Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_LIST_NOT_READY: &str =
    "Code Hangar is still opening your project list. Try again in a moment. Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_CHANGED_ON_DISK: &str =
    "Not saved: the file changed on disk. Reload it before applying this edit.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_DRAFT_CHANGED: &str =
    "Not saved: the draft changed after review. Review the current draft again.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_NOT_EDITABLE_TEXT: &str = "Not saved: Code Hangar can't read this file's text exactly, so it can't edit it here. Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_IDENTICAL: &str =
    "Not saved: the new content is identical to the file on disk.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_TOO_LONG: &str =
    "Not saved: this file is longer than Code Hangar can edit here (2 MB). Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const SAVE_INTERRUPTED: &str = "Not saved: an earlier save of this file didn't finish. Put back the text from before, or keep the file as it is, then save again. Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const PUT_BACK_ALREADY_CURRENT: &str =
    "This version is already the file's current text. Nothing was changed.";
#[cfg(feature = "mutation")]
pub(crate) const REVIEW_CHANGED_ON_DISK: &str =
    "Change review stopped: the file changed on disk. Reload it before reviewing your draft.";

/// A file opened in the Viewer, read without the database.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneDocument {
    pub input_path: String,
    /// The file's own folder: the boundary for its links and its sibling list.
    pub folder: String,
    pub preview: FilePreview,
    /// blake3 of the exact file bytes, present only when the shown text is the
    /// complete file, decoded exactly (Ready, not truncated, an editable
    /// encoding). An edit binds to it.
    pub content_hash: Option<String>,
    pub facts: StandaloneFacts,
    pub editable: bool,
    pub not_editable_reason: Option<String>,
    pub interrupted_save: Option<StandaloneInterruptedSave>,
    /// Which file this is, whatever spelling opened it (see
    /// [`StandaloneFileIdentity`]). None when Windows couldn't say, or for a
    /// file that isn't shown.
    pub identity: Option<StandaloneFileIdentity>,
}

/// Which file a path opened, read from the opened handle: two spellings of
/// one file (`notes.md` and `NOTES.MD` in a folder that doesn't tell letter
/// case apart) give the same identity, while `Notes.md` and `notes.md` in a
/// folder that does are two files with two identities. The Viewer shows one
/// tab per identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneFileIdentity {
    /// The path Windows gives the opened handle (`GetFinalPathNameByHandle`,
    /// normalised, without `\\?\`): each name in it as it is on disk.
    pub final_path: String,
    /// The volume's serial number and the file's ID on it (hex).
    pub volume_serial: String,
    pub file_id: String,
    /// True only when this file's folder is KNOWN to tell letter case apart
    /// ([`identity_case_sensitive`]); the Viewer then treats two tabs whose
    /// paths differ only in case, with different final paths, as two files,
    /// both editable. False whenever it isn't known: the Viewer treats two
    /// such tabs as maybe one file even when their identities differ (one
    /// may be stale: a tool replaced the file by a rename since it was read),
    /// and edits are blocked in the second tab.
    ///
    /// True implies the records (kept draft, save journal) are kept under
    /// the exact letter case ([`keys_keep_letter_case`]), so two tabs the
    /// Viewer lets edit never share a draft. The converse doesn't hold: a
    /// network share that can't say keeps exact-case records (so two files
    /// there never share one) but is false here. That combination is safe:
    /// the second tab only loses editing, and its records stay its own.
    pub case_sensitive_folder: bool,
}

/// Whether a file's records (drafts, the save journal, old copies) are kept
/// under its exact letter case, because a folder on the way to it tells
/// `Notes.md` from `notes.md` (or, on a network share, can't say). The one
/// place this is decided: [`key_text`] and [`legacy_key_text`] ask here, and
/// [`identity_case_sensitive`] is never true where this is false.
#[cfg(feature = "mutation")]
pub(crate) fn keys_keep_letter_case(target: &Path) -> bool {
    super::inplace_write::exact_case_path(target)
}

/// Without editing there are no records: the Viewer keeps the careful rule.
#[cfg(not(feature = "mutation"))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn keys_keep_letter_case(_target: &Path) -> bool {
    false
}

/// [`StandaloneFileIdentity::case_sensitive_folder`]: true only when a folder
/// on the way to the file SAID it tells letter case apart, and the records
/// keep letter case too. Unknown (a network share that can't say) is false,
/// the side on which two spellings are treated as maybe one file.
/// Without editing, [`keys_keep_letter_case`] is false: the careful rule.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn identity_case_sensitive(target: &Path) -> bool {
    #[cfg(feature = "mutation")]
    {
        keys_keep_letter_case(target) && super::inplace_write::case_sensitivity_known(target)
    }
    #[cfg(not(feature = "mutation"))]
    {
        keys_keep_letter_case(target)
    }
}

/// The identity of the file at `path`, read from a handle opened without
/// following a link or recalling an online-only file. None when it can't be
/// read: the Viewer then treats spellings carefully, as possibly one file.
#[cfg(windows)]
pub(crate) fn file_identity(path: &Path) -> Option<StandaloneFileIdentity> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION,
    };

    let file = hangar_fs::open_local_file_no_recall(path).ok()?;
    let handle = file.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` is open for the life of `file`; `info` is writable.
    if unsafe { GetFileInformationByHandle(handle as _, &mut info) } == 0 {
        return None;
    }
    let mut buffer = vec![0_u16; 32_768];
    // SAFETY: as above; `buffer` holds `buffer.len()` writable UTF-16 units.
    // Flags 0: FILE_NAME_NORMALIZED | VOLUME_NAME_DOS.
    let length = unsafe {
        GetFinalPathNameByHandleW(handle as _, buffer.as_mut_ptr(), buffer.len() as u32, 0)
    } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let full = std::ffi::OsString::from_wide(&buffer[..length])
        .to_string_lossy()
        .into_owned();
    let final_path = if let Some(rest) = full.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = full.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        full
    };
    let file_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    Some(StandaloneFileIdentity {
        final_path,
        volume_serial: format!("{:08X}", info.dwVolumeSerialNumber),
        file_id: format!("{file_id:016X}"),
        case_sensitive_folder: identity_case_sensitive(path),
    })
}

#[cfg(not(windows))]
pub(crate) fn file_identity(_path: &Path) -> Option<StandaloneFileIdentity> {
    None
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneFacts {
    /// `utf-8`, `utf-8-bom`, `utf-16le`, `utf-16be`, `windows-<code page>`
    /// (this PC's own code page, `windows-1252` on a Western European PC) or
    /// `not-utf-8`; None when the text wasn't read.
    pub encoding: Option<String>,
    pub line_endings: Option<StandaloneLineEndings>,
    pub size_bytes: Option<u64>,
    pub read_only_attribute: bool,
    /// How many other names (hard links) the file has.
    pub other_names: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneLineEndings {
    pub crlf: u64,
    pub lf: u64,
    pub cr: u64,
}

/// A save that started (its previous text is kept) and never finished.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneInterruptedSave {
    /// A save by an older Code Hangar: the previous version it kept.
    pub version_id: Option<i64>,
    pub started_at: String,
    /// blake3 of the file as it is now; pass it as the expected hash to put
    /// the text from before back. None when the file couldn't be read.
    pub current_hash: Option<String>,
    /// The old copy holding the text from before (`notes.old.md`), how deep
    /// it is in its chain (1) and where that chain is (`appFolder`: Code
    /// Hangar's old copies folder; `nextToFile`).
    pub old_copy_path: Option<String>,
    pub old_copy_depth: Option<u32>,
    pub old_copy_location: Option<String>,
    /// blake3 of the text from before that save.
    pub before_hash: String,
    /// The record was kept by an earlier Code Hangar under the drive letter,
    /// before it told drives apart: it may be about another drive that used
    /// the same letter. Only its hashes tie it to this file.
    #[serde(default)]
    pub older_layout: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneFolderListing {
    /// The folder the person opened.
    pub root: String,
    /// The listed folder (the root or a folder inside it).
    pub folder: String,
    /// The listed folder relative to the root, with `/`; empty for the root.
    pub relative_path: String,
    pub entries: Vec<StandaloneFolderEntry>,
    /// Files that aren't listed because they aren't Markdown or text.
    pub hidden_count: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneFolderEntry {
    pub name: String,
    pub relative_path: String,
    pub path: String,
    /// `folder`, `file` or `link`.
    pub kind: String,
    pub openable: bool,
    pub expandable: bool,
    pub reason: Option<String>,
    pub size_bytes: Option<u64>,
    pub modified_at: Option<String>,
    pub markdown: bool,
    /// Lower is more important (README first). None for non-context files.
    pub context_priority: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneLinkTarget {
    pub path: String,
    /// `file`, `folder`, or `fragment` (a `#section` of the same file).
    pub kind: String,
    pub relative_path: String,
    pub fragment: Option<String>,
    /// For a file: which file it is (see [`StandaloneFileIdentity`]), so a link
    /// to the document already shown, spelled another way, scrolls it.
    pub identity: Option<StandaloneFileIdentity>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneProjectSuggestion {
    /// Already one of your projects: the root that contains the path.
    pub known_project_root: Option<String>,
    /// The nearest folder that looks like a project, or the file's folder.
    pub suggested_root: Option<String>,
    /// Set instead of a suggestion when that folder is too broad to add.
    pub broad_folder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneSaveResult {
    /// blake3 of the file's bytes now: the next edit binds to it.
    pub after_hash: String,
    pub message: String,
    /// The old copy that now holds the text from before.
    pub old_copy_path: Option<String>,
    pub old_copy_name: Option<String>,
    /// blake3 of that copy: Undo last change binds to it.
    pub old_copy_hash: Option<String>,
    /// Where that copy is: `appFolder` (Code Hangar's old copies folder) or
    /// `nextToFile`.
    pub old_copy_location: Option<String>,
    /// Set when "Keep the old copy next to the file" is on but this file is in
    /// a folder AI tools load by themselves, so its copy went to Code Hangar's
    /// folder instead. Says why, in words the Viewer shows as they are.
    pub old_copy_note: Option<String>,
    /// Set by a real save when this file still has a draft kept in Code
    /// Hangar: one the Viewer hadn't read or continued, or that changed since.
    /// It is the person's text and is never deleted by the save; the Viewer
    /// reads it again. False after a put back (which never deletes a draft).
    #[serde(default)]
    pub draft_kept: bool,
}

/// One old copy of a file (`notes.old.md` is depth 1 of its chain).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneOldCopy {
    pub depth: u32,
    pub name: String,
    pub path: String,
    /// `appFolder` (Code Hangar's old copies folder, by drive),
    /// `appFolderEarlier` (the same folder as an earlier Code Hangar laid it
    /// out, by drive letter: two drives that used one letter share it) or
    /// `nextToFile` (kept there by the setting, or by an earlier Code Hangar).
    pub location: String,
    /// The folder that holds it, as Code Hangar shows it.
    pub folder: String,
    pub bytes: u64,
    pub modified_at: Option<String>,
    /// blake3 of its bytes (None above the edit limit): Compare and Put back
    /// bind to it.
    pub blake3: Option<String>,
}

/// The Viewer's own settings, kept in Code Hangar's data folder.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneViewerSettings {
    /// "Keep the old copy next to the file" (off by default). Files in
    /// folders AI tools load by themselves keep theirs in Code Hangar's
    /// folder even when it is on.
    #[serde(default)]
    pub keep_old_copy_next_to_file: bool,
}

/// The latest soft save of an edit, kept in Code Hangar's data folder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneDraft {
    /// blake3 of the file's bytes the edit started from.
    pub base_hash: String,
    pub text: String,
    pub saved_at: String,
    /// The file on disk now is exactly the text the draft started from
    /// (its blake3 equals `base_hash`).
    #[serde(default)]
    pub file_matches: bool,
    /// Kept by an earlier Code Hangar under the drive letter, before it told
    /// drives apart. Set only while it waits under that older key: when the
    /// file doesn't match it, it may be another drive's draft, so the Viewer
    /// doesn't bring it back on its own.
    #[serde(default)]
    pub older_layout: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneVersion {
    pub id: i64,
    pub created_at: String,
    pub bytes: u64,
    pub blake3: String,
    /// `before_edit` or `before_put_back`.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneInterruptedFile {
    pub path: String,
    pub name: String,
    pub started_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneVersionsSummary {
    pub files: u64,
    pub versions: u64,
    pub bytes: u64,
    pub interrupted: Vec<StandaloneInterruptedFile>,
}

/// A Viewer removal request from the page. The backend derives the actual
/// records and their digest before a native Windows question is shown.
#[cfg(feature = "mutation")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum StandaloneRemovalRequest {
    Version {
        path: String,
        version_id: Option<i64>,
    },
    AllVersions,
    Draft {
        path: String,
    },
    OlderDraft {
        path: String,
    },
}

#[cfg(feature = "mutation")]
#[derive(Debug, Clone)]
pub struct StandaloneRemovalFacts {
    pub request: StandaloneRemovalRequest,
    /// A validated path from the backend, never the raw string from the page.
    pub display_path: Option<String>,
    pub files: u64,
    pub items: u64,
    pub bytes: u64,
    /// The exact selected records, without exporting draft text.
    pub digest: String,
    /// Discarding a copied draft may remove its identical older-layout copy.
    pub includes_older_copy: bool,
    pub sample_paths: Vec<String>,
    snapshot: StandaloneRemovalSnapshot,
}

#[cfg(feature = "mutation")]
#[derive(Debug, Clone, Serialize)]
enum StandaloneRemovalSnapshot {
    Nothing,
    Versions {
        keys: Vec<String>,
        manifests: Vec<Option<crate::viewer_versions::Manifest>>,
        files: Vec<crate::viewer_versions::VersionFileProofs>,
        version_id: Option<i64>,
    },
    AllVersions(crate::viewer_versions::EraseAllSnapshot),
    Draft {
        key: String,
        current: crate::viewer_versions::Draft,
        current_file: crate::viewer_versions::OwnedFileProof,
        older: Option<Box<crate::viewer_versions::Draft>>,
        older_file: Option<crate::viewer_versions::OwnedFileProof>,
    },
    OlderDraft {
        key: String,
        current: crate::viewer_versions::Draft,
        current_file: crate::viewer_versions::OwnedFileProof,
    },
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn display_text(path: &Path) -> String {
    display_path_for_path(&path.to_string_lossy())
}

/// The one-time startup notice when the startup sweep removed temporary looks
/// (hidden roots) left by an older version or an earlier session. None when
/// nothing was removed.
pub(crate) fn tidied_looks_notice(removed: usize) -> Option<hangar_core::StartupNotice> {
    if removed == 0 {
        return None;
    }
    let detail = if removed == 1 {
        "Code Hangar tidied up a temporary look at a folder left over from an older version or an earlier session. Its notes are kept.".to_string()
    } else {
        format!("Code Hangar tidied up {removed} temporary looks at folders left over from an older version or an earlier session. Their notes are kept.")
    };
    Some(hangar_core::StartupNotice {
        code: TIDIED_LOOKS_NOTICE.to_string(),
        tone: "info".to_string(),
        title: "Code Hangar tidied up".to_string(),
        detail,
        technical: None,
    })
}

/// The code of [`tidied_looks_notice`], shared with the interface.
pub(crate) const TIDIED_LOOKS_NOTICE: &str = "leftover_looks_removed";

/// Built-in private/protected classification of the FULL path, so a file
/// inside `.ssh` or `.git` stays protected whatever folder was opened.
fn is_private_path(full: &str) -> bool {
    let normalized = normalize_path(full);
    hangar_protect::is_sensitive_path(&normalized)
        || hangar_protect::protected_level_for_path(&normalized).is_some()
        || hangar_protect::is_strong_protected_path(&normalized)
}

/// Refusal for a location written in a way Windows reads as another name:
/// `notes.md.`, `notes.md::$DATA`, `CON`, or a short name it can't expand.
pub(crate) const UNUSUAL_SPELLING: &str = "Code Hangar can't open this location because it's written in an unusual way. Open the file from File Explorer instead.";

/// Windows device names, which name a device rather than a file in any folder.
fn is_reserved_device_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
}

/// A name with `~` followed by a digit may be a short (8.3) alias of a longer
/// name, which private-file checks would not recognise.
fn may_be_short_name(part: &str) -> bool {
    part.as_bytes()
        .windows(2)
        .any(|pair| pair[0] == b'~' && pair[1].is_ascii_digit())
}

/// The spelling problems Windows would silently "fix" when it opens the path,
/// so every check by name sees the same name Windows opens.
fn spelling_problem(path: &Path) -> bool {
    let text = path.to_string_lossy();
    // After the `X:` drive, a colon names a stream of the file (`a.md::$DATA`).
    if text.char_indices().any(|(index, c)| c == ':' && index != 1) {
        return true;
    }
    path.components().any(|component| match component {
        std::path::Component::Normal(part) => {
            let part = part.to_string_lossy();
            // Windows drops trailing dots and spaces: `.env.` opens `.env`.
            part.ends_with('.') || part.ends_with(' ') || is_reserved_device_name(&part)
        }
        _ => false,
    })
}

#[cfg(windows)]
fn long_path_name(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: `wide` is NUL-terminated and outlives the call; `buffer` holds
    // `buffer.len()` writable UTF-16 units.
    let written =
        unsafe { GetLongPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
    if written == 0 || written as usize >= buffer.len() {
        return None;
    }
    buffer.truncate(written as usize);
    Some(PathBuf::from(std::ffi::OsString::from_wide(&buffer)))
}

#[cfg(not(windows))]
fn long_path_name(path: &Path) -> Option<PathBuf> {
    Some(path.to_path_buf())
}

/// The one spelling every check runs on. Refuses stream names, trailing dots
/// and spaces and device names, and expands short (8.3) names to the real long
/// name, so `C:\proj\.env.`, `.env::$DATA` or `PROJEC~1\README.md` can't slip
/// past a check that compares names. Called by `validated_shell_path`, so it
/// covers every location opened from outside Code Hangar.
pub(crate) fn plain_spelling(candidate: PathBuf) -> Result<PathBuf, String> {
    if spelling_problem(&candidate) {
        return Err(UNUSUAL_SPELLING.to_string());
    }
    let short = candidate.components().any(|component| match component {
        std::path::Component::Normal(part) => may_be_short_name(&part.to_string_lossy()),
        _ => false,
    });
    if !short {
        return Ok(candidate);
    }
    let long = long_path_name(&candidate).ok_or_else(|| UNUSUAL_SPELLING.to_string())?;
    if spelling_problem(&long) || !long.is_absolute() {
        return Err(UNUSUAL_SPELLING.to_string());
    }
    Ok(long)
}

/// True when Windows reads `path` under exactly this name (letter case aside).
fn keeps_its_spelling(path: &Path) -> bool {
    plain_spelling(path.to_path_buf()).is_ok_and(|plain| {
        plain.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()
    })
}

/// `keeps_its_spelling` may ask Windows to expand an 8.3 component. Prove the
/// existing parents and final entry without following a reparse point first.
/// A missing final entry is left to the caller's usual missing-path handling.
fn preflight_spelling_probe(path: &Path) -> std::io::Result<()> {
    hangar_fs::validate_local_content_ancestors(path)?;
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            let identity = hangar_fs::inspect_path_identity(path);
            if hangar_fs::identity_allows_local_content(&identity) {
                Ok(())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "the entry is linked, a junction or online-only",
                ))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Adding a file's folder as a project from outside the list never registers
/// a folder too broad to be one project (a drive, the profile, Desktop,
/// Documents, Downloads, the OneDrive roots). The frontend asks first; this is
/// the boundary.
pub(crate) fn refuse_broad_automatic_root(root: &Path) -> Result<(), String> {
    if hangar_discovery::is_known_broad_container_path(&PathBuf::from(display_text(root))) {
        return Err(BROAD_FOLDER_REFUSED.to_string());
    }
    Ok(())
}

pub(crate) const BROAD_FOLDER_REFUSED: &str = "This folder is too broad to add as one project. Choose the project folder inside it instead. Nothing was added.";

#[cfg_attr(not(feature = "mutation"), allow(dead_code))]
fn name_of(path: &str) -> String {
    let trimmed = path.trim_end_matches(['\\', '/']);
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

/// Read a local file's bytes through the no-recall, identity-checked opener,
/// at most `max + 1` bytes. The bool says whether the whole file fit.
fn read_local_bounded(path: &Path, max: usize) -> std::io::Result<(Vec<u8>, bool)> {
    let file = hangar_fs::open_local_file_no_recall(path)?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    let complete = bytes.len() <= max;
    if !complete {
        bytes.truncate(max);
    }
    Ok((bytes, complete))
}

/// How the bytes are encoded, in the names the reader and editor share.
pub(crate) fn detect_encoding(bytes: &[u8], complete: bool) -> String {
    hangar_db::detect_encoding_name(bytes, complete)
}

/// The file an old copy was kept for, when `target` is one and that file is
/// next to it (`notes.old.md` beside `notes.md`). An old copy isn't edited
/// itself: it is put back from its file.
#[cfg(feature = "mutation")]
fn old_copy_base_beside(target: &Path) -> Option<String> {
    let name = target.file_name()?.to_str()?;
    let base = super::inplace_write::old_copy_base(name)?;
    std::fs::symlink_metadata(target.with_file_name(&base))
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map(|_| base)
}

#[cfg(not(feature = "mutation"))]
fn old_copy_base_beside(_target: &Path) -> Option<String> {
    None
}

/// True when `target` is inside Code Hangar's own old copies folder.
#[cfg(feature = "mutation")]
fn is_kept_copy(state: &AppState, target: &Path) -> bool {
    let db_path = state.db_path();
    let Some(data_dir) = db_path.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
        return false;
    };
    let root = data_dir.join(super::inplace_write::OLD_COPIES_FOLDER);
    super::local_path_is_within(target, &root)
}

#[cfg(not(feature = "mutation"))]
fn is_kept_copy(_state: &AppState, _target: &Path) -> bool {
    false
}

/// True when Windows can name an old copy of `target` (its name leaves room
/// for `.old`).
fn leaves_room_for_old_copy(target: &Path) -> bool {
    #[cfg(feature = "mutation")]
    {
        target
            .file_name()
            .and_then(|name| name.to_str())
            .is_none_or(super::inplace_write::name_leaves_room_for_old_copy)
    }
    #[cfg(not(feature = "mutation"))]
    {
        let _ = target;
        true
    }
}

/// True when Code Hangar can't tell which drive `target` is on, so it keeps
/// nothing for it and doesn't edit it.
#[cfg(feature = "mutation")]
fn drive_unknown(target: &Path) -> bool {
    key_text(target).is_err()
}

#[cfg(not(feature = "mutation"))]
fn drive_unknown(_target: &Path) -> bool {
    false
}

/// The key Code Hangar keeps a file's records under (drafts, the save
/// journal): the file's drive and its path on that drive
/// (`drive:<ID>|\notes\plan.md`, see `viewer_volume`), marked exact when a
/// folder on the way tells letter case apart, so `Notes.md` and `notes.md`
/// never share one, and two drives Windows gave the same letter never do
/// either. Refused (fail closed) when Code Hangar can't tell the drive.
#[cfg(feature = "mutation")]
pub(crate) fn key_text(target: &Path) -> Result<String, String> {
    let exact = keys_keep_letter_case(target);
    let spelled = if exact {
        super::inplace_write::exact_case_spelling(target)
    } else {
        display_text(target)
    };
    let mark = exact.then_some(super::viewer_versions::EXACT_CASE_MARK);
    super::viewer_volume::drive_key(Path::new(&spelled), mark)
        .ok_or_else(|| format!("{}.", super::viewer_volume::DRIVE_UNKNOWN))
}

/// The key an earlier Code Hangar kept a file's records under: the path as it
/// shows it, drive letter included. Records under it are still found.
#[cfg(feature = "mutation")]
pub(crate) fn legacy_key_text(target: &Path) -> String {
    if keys_keep_letter_case(target) {
        // One key whichever way the path was typed (drive letter case, `/`,
        // the case of folders above the one that tells case apart).
        let spelled = super::inplace_write::exact_case_spelling(target);
        format!(
            "{}{}",
            super::viewer_versions::EXACT_CASE_MARK,
            display_path_for_path(&spelled)
        )
    } else {
        display_text(target)
    }
}

fn count_line_endings(bytes: &[u8]) -> StandaloneLineEndings {
    let mut endings = StandaloneLineEndings::default();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                endings.crlf += 1;
                index += 1;
            }
            b'\r' => endings.cr += 1,
            b'\n' => endings.lf += 1,
            _ => {}
        }
        index += 1;
    }
    endings
}

// ---------------------------------------------------------------------------
// Opening a file
// ---------------------------------------------------------------------------

/// Open one file in the Viewer. Database-free: the list may still be opening.
/// Always the default preview policy, so nothing private is ever shown here.
pub fn standalone_open(
    state: &AppState,
    path: String,
    mode: PreviewMode,
    first_frame: bool,
) -> Result<StandaloneDocument, String> {
    let rendered = mode == PreviewMode::Rendered;
    let direct = super::open_local_file_preview_with_budget(path.clone(), mode, None, first_frame)?
        .ok_or_else(|| FOLDER_NOT_A_FILE.to_string())?;
    let requested = super::validated_shell_path(&path)?;
    let full = display_text(&requested);
    let private = is_private_path(&full);
    let preview = direct.preview;
    let readable_text = preview.state == PreviewState::Ready
        && matches!(preview.file_kind, FileKind::Text | FileKind::Markdown);

    let mut facts = StandaloneFacts::default();
    let mut content_hash = None;
    let mut current_hash = None;
    let mut decode_problem = None;
    let mut too_long = preview.truncated;
    if readable_text {
        // Ready means the ancestor chain and the final entry passed the proof,
        // so this metadata read and the bounded no-recall read below are safe.
        let identity = hangar_fs::inspect_path_identity(&requested);
        facts.size_bytes = identity.size_apparent;
        facts.read_only_attribute = identity.readonly;
        facts.other_names = identity.link_count.unwrap_or(1).saturating_sub(1);
        if identity
            .size_apparent
            .is_some_and(|size| size > MAX_EDIT_BYTES as u64)
        {
            too_long = true;
        }
        if !first_frame {
            if let Ok((bytes, complete)) = read_local_bounded(&requested, MAX_EDIT_BYTES) {
                if !complete {
                    too_long = true;
                }
                let encoding = detect_encoding(&bytes, complete);
                if !complete && matches!(encoding.as_str(), "utf-8" | "utf-8-bom") {
                    facts.line_endings = Some(count_line_endings(&bytes));
                }
                facts.encoding = Some(encoding);
                if complete {
                    let hash = blake3::hash(&bytes).to_hex().to_string();
                    match hangar_db::decode_for_edit(&bytes) {
                        Ok((text, _)) => {
                            facts.line_endings = Some(count_line_endings(text.as_bytes()));
                            // Bind edits only to the file's exact bytes. When
                            // a source is shown it must be exactly their text;
                            // the rendered view shows no source, and editing
                            // loads the source view.
                            let shown_is_file = !preview.truncated
                                && preview
                                    .source
                                    .as_deref()
                                    .map_or(rendered, |source| source == text);
                            if shown_is_file {
                                content_hash = Some(hash.clone());
                            }
                        }
                        Err(problem) => decode_problem = Some(problem),
                    }
                    current_hash = Some(hash);
                }
            }
        }
    }

    // A file with other names (hard links) changes under all of them, so
    // every name must be one the Viewer may change.
    let other_names_reason = if readable_text && !first_frame && facts.other_names > 0 {
        other_names_refusal(state, &requested)
    } else {
        None
    };

    let not_editable_reason: Option<String> = if !cfg!(feature = "mutation") {
        Some(EDIT_EDITION.to_string())
    } else if private {
        Some(EDIT_PRIVATE.to_string())
    } else if let Some(reason) = other_names_reason {
        Some(reason)
    } else if matches!(
        preview.file_kind,
        FileKind::Symlink | FileKind::CloudPlaceholder
    ) || preview.state == PreviewState::Blocked
    {
        Some(EDIT_LINK.to_string())
    } else if !readable_text {
        Some(EDIT_UNREADABLE.to_string())
    } else if first_frame {
        Some(EDIT_WHILE_CHECKING.to_string())
    } else if too_long {
        Some(EDIT_TOO_LONG.to_string())
    } else if let Some(problem) = decode_problem {
        Some(
            match problem {
                hangar_db::EditDecodeProblem::BrokenUtf16 => EDIT_UTF16,
                hangar_db::EditDecodeProblem::NoRoundTrip => EDIT_NO_ROUND_TRIP,
                hangar_db::EditDecodeProblem::Unreadable => EDIT_NOT_UTF8,
            }
            .to_string(),
        )
    } else if let Some(base) = old_copy_base_beside(&requested) {
        Some(edit_old_copy(&base))
    } else if is_kept_copy(state, &requested) {
        Some(EDIT_KEPT_COPY.to_string())
    } else if !leaves_room_for_old_copy(&requested) {
        Some(EDIT_NAME_TOO_LONG.to_string())
    } else if drive_unknown(&requested) {
        Some(EDIT_DRIVE_UNKNOWN.to_string())
    } else if facts.read_only_attribute {
        Some(EDIT_READ_ONLY.to_string())
    } else if content_hash.is_none() {
        // Nothing to bind a review or save to: the shown text isn't exactly
        // the file's bytes, or they couldn't be read.
        Some(EDIT_UNREADABLE.to_string())
    } else {
        None
    };

    // The first frame can't tell a settled save from an unfinished one (it
    // reads no bytes); the full frame that follows reports it.
    let interrupted_save = if first_frame {
        None
    } else {
        interrupted_save_for(state, &requested, current_hash.as_deref())
    };

    // Which file this is, read from its handle: Ready means the path passed
    // the no-follow proof, and the handle is opened without recall.
    let identity = if readable_text {
        file_identity(&requested)
    } else {
        None
    };

    Ok(StandaloneDocument {
        input_path: direct.input_path,
        folder: direct.viewer_root,
        preview,
        content_hash,
        facts,
        editable: not_editable_reason.is_none(),
        not_editable_reason,
        interrupted_save,
        identity,
    })
}

/// Why a hard-linked file can't be edited here, if it can't: one of its other
/// names is private or protected, or inside one of your projects, or the names
/// can't be listed.
#[cfg(feature = "mutation")]
fn other_names_refusal(state: &AppState, requested: &Path) -> Option<String> {
    let names = match hangar_fs::open_local_file_no_recall(requested)
        .and_then(|file| super::inplace_write::file_names(&file))
    {
        Ok(names) => names,
        Err(_) => return Some(EDIT_OTHER_NAMES_UNKNOWN.to_string()),
    };
    let db = state.db().ok();
    for name in &names {
        if is_private_path(&display_text(name)) {
            return Some(EDIT_PRIVATE.to_string());
        }
        if let Some(db) = db.as_ref() {
            if let Ok(Some(root)) = registered_root_for(db, name) {
                return Some(format!(
                    "This file is also in your project {}. Open it there to edit it.",
                    name_of(&display_text(&root))
                ));
            }
        }
    }
    None
}

#[cfg(not(feature = "mutation"))]
fn other_names_refusal(_state: &AppState, _requested: &Path) -> Option<String> {
    None
}

/// The registered folder (scanned, paused or not scanned yet) that contains
/// `target`, if any.
#[cfg_attr(not(feature = "mutation"), allow(dead_code))]
fn registered_root_for(db: &hangar_db::Db, target: &Path) -> Result<Option<PathBuf>, String> {
    let discovery_target = PathBuf::from(display_text(target));
    if let Some(root) = super::known_project_root_for_target(db, &discovery_target)? {
        return Ok(Some(root));
    }
    Ok(db
        .roots_list()
        .map_err(super::to_message)?
        .into_iter()
        .map(|root| PathBuf::from(display_path_for_path(&root.path)))
        .find(|root| super::local_path_is_within(&discovery_target, root)))
}

#[cfg(feature = "mutation")]
fn interrupted_save_for(
    state: &AppState,
    requested: &Path,
    current_hash: Option<&str>,
) -> Option<StandaloneInterruptedSave> {
    let root = versions_root(state).ok()?;
    let store = super::viewer_versions::VersionStore::new(root);
    // The journal kept under the file's drive first, then one an earlier
    // Code Hangar kept under the drive letter (never lost, said as such).
    if let Ok(key) = key_text(requested) {
        if let Some(found) = interrupted_save_in(&store, &key, requested, current_hash) {
            return Some(found);
        }
    }
    interrupted_save_in(&store, &legacy_key_text(requested), requested, current_hash)
}

#[cfg(feature = "mutation")]
fn interrupted_save_in(
    store: &super::viewer_versions::VersionStore,
    key: &str,
    requested: &Path,
    current_hash: Option<&str>,
) -> Option<StandaloneInterruptedSave> {
    use super::inplace_write::{chain_folder, CopyPlace};
    let pending = store.read(key).ok()??.pending?;
    // The file already holds one side of the save: settle the journal (under
    // the lock, against the file read again) so it isn't reported forever.
    if current_hash.is_some_and(|hash| hash == pending.after_hash || hash == pending.before_hash)
        && settle_pending(store, key, requested)
    {
        return None;
    }
    let by_drive = super::viewer_volume::is_drive_key(key);
    let place = CopyPlace::of_journal(pending.old_copy_place.as_deref(), by_drive);
    let old_copy_path = pending
        .old_copy
        .as_deref()
        .zip(place)
        .and_then(|(name, place)| {
            let name = Path::new(name).file_name()?;
            let folder = chain_folder(requested, place, store.data_dir()).ok()?;
            Some(display_text(&folder.join(name)))
        });
    Some(StandaloneInterruptedSave {
        version_id: pending.version_id,
        started_at: pending.started_at,
        current_hash: current_hash.map(str::to_string),
        old_copy_depth: old_copy_path.as_ref().map(|_| 1),
        old_copy_location: old_copy_path
            .as_ref()
            .and(place)
            .map(|place| place.tag().to_string()),
        old_copy_path,
        before_hash: pending.before_hash,
        older_layout: !by_drive,
    })
}

/// Forget an unfinished-save journal whose file already holds one side of the
/// save: the new text (the save finished but the journal wasn't cleared) or
/// the text from before (nothing was written). The file is read again under
/// the lock, so a save running now can't be mistaken for a settled one. True
/// when no journal is left.
#[cfg(feature = "mutation")]
pub(crate) fn settle_pending(
    store: &super::viewer_versions::VersionStore,
    key: &str,
    requested: &Path,
) -> bool {
    use super::viewer_versions::path_key;
    // A journal kept under a drive is settled only against a file on that
    // drive: the letter it was saved under may be another drive's now.
    if super::viewer_volume::is_drive_key(key)
        && key_text(requested).map(|found| path_key(&found)) != Ok(path_key(key))
    {
        return false;
    }
    let Ok(versions) = store.lock(key) else {
        return false;
    };
    let pending = match versions.manifest() {
        Ok(Some(manifest)) => manifest.pending,
        Ok(None) => None,
        Err(_) => return false,
    };
    let Some(pending) = pending else {
        return true;
    };
    let Ok((bytes, true)) = read_local_bounded(requested, MAX_EDIT_BYTES) else {
        return false;
    };
    let hash = blake3::hash(&bytes).to_hex().to_string();
    if hash != pending.after_hash && hash != pending.before_hash {
        return false;
    }
    settle_with(
        &versions,
        &pending,
        requested,
        store.data_dir(),
        hash == pending.before_hash,
    )
    .is_ok()
}

/// Close a save's journal. A temporary copy it may have left is settled, never
/// deleted unchecked: when it is the only copy of the text from before (the
/// file no longer holds that text) it joins the chain as the newest old copy,
/// otherwise it is removed (see `inplace_write::settle_temp_copy`); one that
/// can't be settled is left where it is. When nothing reached the file
/// (`nothing_written`) the version an older Code Hangar kept for it goes too.
/// An old copy that already got its name stays.
///
/// A journal an earlier Code Hangar kept under the drive letter may be about
/// another drive that used the same letter, whose file only looks the same:
/// its kept version is never deleted, and its temporary copy is never removed
/// (it joins the old-copies chain, see `inplace_write::keep_temp_copy`).
#[cfg(feature = "mutation")]
pub(crate) fn settle_with(
    versions: &super::viewer_versions::FileVersions<'_>,
    pending: &super::viewer_versions::Pending,
    target: &Path,
    data_dir: &Path,
    nothing_written: bool,
) -> std::io::Result<()> {
    use super::inplace_write::{keep_temp_copy, settle_temp_copy, CopyPlace};
    let by_drive = super::viewer_volume::is_drive_key(versions.key());
    if let (Some(temp), Some(place)) = (
        pending.temp_copy.as_deref(),
        CopyPlace::of_journal(pending.old_copy_place.as_deref(), by_drive),
    ) {
        let _ = if by_drive {
            settle_temp_copy(
                target,
                place,
                data_dir,
                temp,
                &pending.before_hash,
                nothing_written,
            )
        } else {
            keep_temp_copy(target, place, data_dir, temp)
        };
    }
    versions.clear_pending()?;
    if nothing_written && by_drive {
        if let Some(version_id) = pending.version_id {
            let _ = versions.delete(Some(version_id));
        }
    }
    Ok(())
}

#[cfg(not(feature = "mutation"))]
fn interrupted_save_for(
    _state: &AppState,
    _requested: &Path,
    _current_hash: Option<&str>,
) -> Option<StandaloneInterruptedSave> {
    None
}

// ---------------------------------------------------------------------------
// Listing a folder, one level at a time
// ---------------------------------------------------------------------------

fn relative_components(relative: Option<&str>) -> Result<Vec<String>, String> {
    let Some(relative) = relative.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(Vec::new());
    };
    if relative.starts_with(['/', '\\']) || relative.contains(':') {
        return Err(FOLDER_OUTSIDE.to_string());
    }
    let mut parts = Vec::new();
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return Err(FOLDER_OUTSIDE.to_string()),
            other => parts.push(other.to_string()),
        }
    }
    Ok(parts)
}

fn safe_folder(path: &Path) -> Result<PathBuf, String> {
    hangar_fs::validate_local_scan_root(path)
        .map_err(|error| format!("Code Hangar can't safely show this folder ({error})."))
}

fn is_listed_file_name(name: &str, relative: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    hangar_protect::is_renderable_markdown_path(&lower)
        || lower.ends_with(".txt")
        || hangar_protect::is_context_path(relative)
}

fn natural_key(name: &str) -> Vec<(bool, u64, String)> {
    // Digit runs compare as numbers, everything else case-insensitively.
    let mut key = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    for character in name.chars() {
        if character.is_ascii_digit() {
            if !text.is_empty() {
                key.push((false, 0, std::mem::take(&mut text)));
            }
            digits.push(character);
        } else {
            if !digits.is_empty() {
                key.push((
                    true,
                    digits.parse().unwrap_or(u64::MAX),
                    std::mem::take(&mut digits),
                ));
            }
            text.extend(character.to_lowercase());
        }
    }
    if !text.is_empty() {
        key.push((false, 0, text));
    }
    if !digits.is_empty() {
        key.push((true, digits.parse().unwrap_or(u64::MAX), digits));
    }
    key
}

#[cfg(windows)]
fn entry_attributes(metadata: &std::fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes()
}

#[cfg(not(windows))]
fn entry_attributes(_metadata: &std::fs::Metadata) -> u32 {
    0
}

fn modified_text(metadata: &std::fs::Metadata) -> Option<String> {
    metadata
        .modified()
        .ok()
        .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339())
}

/// List one level of a folder opened in the Viewer. Names and metadata only:
/// no file is opened, nothing is recursed into and nothing is recorded.
pub fn standalone_list_folder(
    root: String,
    relative_path: Option<String>,
) -> Result<StandaloneFolderListing, String> {
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

    let root_path = safe_folder(&super::validated_shell_path(&root)?)?;
    if hangar_protect::is_strong_protected_path(&normalize_path(&display_text(&root_path))) {
        return Err(FOLDER_NEVER_SHOWN.to_string());
    }
    let parts = relative_components(relative_path.as_deref())?;
    let relative_text = parts.join("/");
    let mut folder = root_path.clone();
    for part in &parts {
        folder.push(part);
    }
    // A part written so Windows reads another name (`.ssh.`, `.git `, a short
    // name) would slip past the checks by name below.
    if !parts.is_empty() {
        preflight_spelling_probe(&folder)
            .map_err(|error| format!("Code Hangar can't safely show this folder ({error})."))?;
        if !keeps_its_spelling(&folder) {
            return Err(FOLDER_OUTSIDE.to_string());
        }
    }
    let folder = safe_folder(&folder)?;
    let folder_full = normalize_path(&display_text(&folder));
    if hangar_protect::is_strong_protected_path(&folder_full) {
        return Err(FOLDER_NEVER_SHOWN.to_string());
    }
    if !relative_text.is_empty()
        && hangar_protect::is_heavy_or_protected_container_path(&relative_text)
    {
        return Err(FOLDER_TOOL_NOT_LISTED.to_string());
    }

    let reader = std::fs::read_dir(&folder)
        .map_err(|error| format!("Code Hangar couldn't list this folder ({error})."))?;
    let mut entries = Vec::new();
    let mut hidden_count = 0u64;
    let mut truncated = false;
    for (scanned, entry) in reader.enumerate() {
        if scanned >= MAX_SCANNED_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        // DirEntry metadata comes from the directory listing itself on
        // Windows: nothing is opened and no link is followed.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let attributes = entry_attributes(&metadata);
        if attributes & FILE_ATTRIBUTE_SYSTEM != 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let child_relative = if relative_text.is_empty() {
            name.clone()
        } else {
            format!("{relative_text}/{name}")
        };
        let child_path = folder.join(&name);
        let child_full = normalize_path(&display_text(&child_path));
        let mut is_dir = metadata.is_dir();
        let reparse =
            metadata.file_type().is_symlink() || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let mut row = StandaloneFolderEntry {
            name: name.clone(),
            relative_path: child_relative.clone(),
            path: display_text(&child_path),
            kind: if is_dir { "folder" } else { "file" }.to_string(),
            openable: false,
            expandable: false,
            reason: None,
            size_bytes: (!is_dir).then_some(metadata.len()),
            modified_at: modified_text(&metadata),
            markdown: false,
            context_priority: None,
        };
        if reparse {
            let identity = hangar_fs::inspect_path_identity(&child_path);
            if identity.reparse_kind.as_deref() == Some("cloud_placeholder") {
                if !is_dir && !is_listed_file_name(&name, &child_relative) {
                    hidden_count += 1;
                    continue;
                }
                row.reason = Some(ROW_ONLINE_ONLY.to_string());
                entries.push(row);
                continue;
            }
            if !hangar_fs::identity_allows_local_content(&identity) {
                row.kind = "link".to_string();
                row.reason = Some(ROW_LINK.to_string());
                row.size_bytes = None;
                entries.push(row);
                continue;
            }
            // A downloaded (local) cloud file or folder reads like any other.
            is_dir = metadata.is_dir();
        }
        if is_dir {
            if hangar_protect::is_strong_protected_path(&child_full) {
                row.reason = Some(ROW_NEVER_SHOWN.to_string());
            } else if hangar_protect::is_heavy_or_protected_container_path(&child_relative) {
                row.reason = Some(ROW_TOOL_FOLDER.to_string());
            } else {
                row.expandable = true;
            }
            entries.push(row);
            continue;
        }
        if !metadata.is_file() || !is_listed_file_name(&name, &child_relative) {
            hidden_count += 1;
            continue;
        }
        row.markdown = hangar_protect::is_renderable_markdown_path(&name);
        row.context_priority = hangar_protect::is_context_path(&child_relative)
            .then(|| hangar_protect::context_priority(&child_relative));
        if hangar_protect::is_strong_protected_path(&child_full) {
            row.reason = Some(ROW_NEVER_SHOWN.to_string());
        } else if is_private_path(&child_full) {
            row.reason = Some(ROW_PRIVATE.to_string());
        } else {
            row.openable = true;
        }
        entries.push(row);
    }
    entries.sort_by(|left, right| {
        let left_folder = left.kind == "folder";
        let right_folder = right.kind == "folder";
        right_folder
            .cmp(&left_folder)
            .then_with(|| natural_key(&left.name).cmp(&natural_key(&right.name)))
            .then_with(|| left.name.cmp(&right.name))
    });
    if entries.len() > MAX_LISTED_ENTRIES {
        entries.truncate(MAX_LISTED_ENTRIES);
        truncated = true;
    }
    Ok(StandaloneFolderListing {
        root: display_text(&root_path),
        folder: display_text(&folder),
        relative_path: relative_text,
        entries,
        hidden_count,
        truncated,
    })
}

// ---------------------------------------------------------------------------
// Following a local link, inside the opened folder only
// ---------------------------------------------------------------------------

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = value.get(index + 1..index + 3)?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn looks_like_scheme_or_drive(value: &str) -> bool {
    value.contains(':') || value.starts_with("\\\\") || value.starts_with("//")
}

/// Resolve a local link in a Viewer document. `root` is the folder the person
/// opened (or the opened file's own folder); the result never leaves it.
pub fn standalone_resolve_link(
    root: String,
    from_path: String,
    target: String,
) -> Result<StandaloneLinkTarget, String> {
    let root_path = safe_folder(&super::validated_shell_path(&root)?)?;
    let from = super::validated_shell_path(&from_path)?;
    if !super::local_path_is_within(&from, &root_path) {
        return Err(LINK_OUTSIDE.to_string());
    }
    let written = target.trim();
    let (path_part, fragment) = match written.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment.to_string()).filter(|f| !f.is_empty())),
        None => (written, None),
    };
    let path_part = path_part
        .split_once('?')
        .map_or(path_part, |(path, _)| path);
    if path_part.is_empty() {
        return Ok(StandaloneLinkTarget {
            path: display_text(&from),
            kind: "fragment".to_string(),
            relative_path: super::relative_shell_path(&root_path, &from).unwrap_or_default(),
            fragment,
            identity: None,
        });
    }
    if looks_like_scheme_or_drive(path_part) {
        return Err(LINK_OUTSIDE.to_string());
    }
    let decoded = percent_decode(path_part).ok_or_else(|| LINK_OUTSIDE.to_string())?;
    if looks_like_scheme_or_drive(&decoded) {
        return Err(LINK_OUTSIDE.to_string());
    }
    let mut parts: Vec<String> = if decoded.starts_with(['/', '\\']) {
        Vec::new()
    } else {
        let from_relative =
            super::relative_shell_path(&root_path, &from).map_err(|_| LINK_OUTSIDE.to_string())?;
        let mut base: Vec<String> = from_relative.split('/').map(str::to_string).collect();
        base.pop();
        base
    };
    for part in decoded.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(LINK_OUTSIDE.to_string());
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    let mut candidate = root_path.clone();
    for part in &parts {
        candidate.push(part);
    }
    let missing = || format!("Couldn't follow the link: {written} isn't in this folder.");
    if parts.is_empty() {
        return Ok(StandaloneLinkTarget {
            path: display_text(&root_path),
            kind: "folder".to_string(),
            relative_path: String::new(),
            fragment,
            identity: None,
        });
    }
    // A target Windows would read as another name (`.env.`, `id_rsa `, a
    // short name) is never offered: checks by name must see the real name.
    // The spelling check can expand an 8.3 name. Check the parents and the
    // final entry without following a link before asking Windows to expand it.
    preflight_spelling_probe(&candidate).map_err(|_| LINK_OUTSIDE.to_string())?;
    if !keeps_its_spelling(&candidate) {
        return Err(LINK_OUTSIDE.to_string());
    }
    let metadata = match std::fs::symlink_metadata(&candidate) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(missing()),
        Err(_) => return Err(missing()),
    };
    let identity = hangar_fs::inspect_path_identity(&candidate);
    if metadata.file_type().is_symlink() || !hangar_fs::identity_allows_local_content(&identity) {
        return Err(LINK_OUTSIDE.to_string());
    }
    let kind = if metadata.is_dir() {
        "folder"
    } else if metadata.is_file() {
        "file"
    } else {
        return Err(missing());
    };
    // The candidate passed the no-follow, no-recall checks above.
    let identity = if kind == "file" {
        file_identity(&candidate)
    } else {
        None
    };
    Ok(StandaloneLinkTarget {
        path: display_text(&candidate),
        kind: kind.to_string(),
        relative_path: parts.join("/"),
        fragment,
        identity,
    })
}

// ---------------------------------------------------------------------------
// "Add its folder to my projects"
// ---------------------------------------------------------------------------

/// Which folder to offer when the person adds a Viewer file or folder to their
/// projects: the nearest folder that looks like a project, never a broad one
/// such as a drive, the profile, Desktop, Documents or Downloads.
pub fn standalone_project_suggestion(
    state: &AppState,
    path: String,
) -> Result<StandaloneProjectSuggestion, String> {
    let target = super::canonical_shell_path(&path)?;
    let (_, is_folder) = super::shell_target_kind(&target)?;
    let discovery_target = PathBuf::from(display_text(&target));
    let known_project_root = match state.db() {
        Ok(db) => super::known_project_root_for_target(&db, &discovery_target)?
            .map(|root| display_text(&root)),
        Err(_) => None,
    };
    if known_project_root.is_some() {
        return Ok(StandaloneProjectSuggestion {
            known_project_root,
            suggested_root: None,
            broad_folder: None,
        });
    }
    let candidate = super::automatic_project_root_for_target(&discovery_target, is_folder)?;
    if hangar_discovery::is_known_broad_container_path(&candidate) {
        return Ok(StandaloneProjectSuggestion {
            known_project_root: None,
            suggested_root: None,
            broad_folder: Some(display_text(&candidate)),
        });
    }
    Ok(StandaloneProjectSuggestion {
        known_project_root: None,
        suggested_root: Some(display_text(&candidate)),
        broad_folder: None,
    })
}

/// `standalone_list_folder`, with each subfolder that is one of your projects
/// (or inside one) labelled so: it's read and edited in its project. A folder
/// listed from inside a project marks nothing (everything there is in it).
/// When the project list can't be read, the listing comes back unmarked.
pub fn standalone_list_folder_in(
    state: &AppState,
    root: String,
    relative_path: Option<String>,
) -> Result<StandaloneFolderListing, String> {
    let mut listing = standalone_list_folder(root, relative_path)?;
    // The same list "is this file in one of your projects?" asks, read once.
    let Some(projects) = state
        .db()
        .ok()
        .and_then(|db| db.registered_project_paths().ok())
    else {
        return Ok(listing);
    };
    let in_a_project = |path: &str| {
        let target = PathBuf::from(path);
        projects
            .iter()
            .any(|root| super::local_path_is_within(&target, Path::new(root)))
    };
    if in_a_project(&listing.folder) {
        return Ok(listing);
    }
    for entry in &mut listing.entries {
        if entry.kind == "folder" && entry.expandable && in_a_project(&entry.path) {
            entry.expandable = false;
            entry.reason = Some(ROW_IN_PROJECT.to_string());
        }
    }
    Ok(listing)
}

// ---------------------------------------------------------------------------
// Editing (editions with local file actions)
// ---------------------------------------------------------------------------

// Two levels of saving:
// - Drafts (soft saves) keep the text being edited in Code Hangar's own
//   `viewer-drafts` folder while the person works, so an edit survives a close
//   or a crash. They never touch the file.
// - A real save writes the reviewed text into the file, after keeping the text
//   from before as an old copy `<stem>.old<ext>` (`notes.old.md`; an existing
//   one moves to `notes.old.old.md`, and so on, with no limit), in Code
//   Hangar's own `old-copies` folder unless the person keeps copies next to
//   their files. The save is journaled in `viewer-versions` before anything
//   changes, so one cut short by a crash is detected and can be put back from
//   its old copy. The draft of that file is deleted once the file holds the
//   text of that draft, and only when it is still the draft the Viewer read
//   and continued (or last kept itself); nothing else ever deletes a draft
//   but the person (Discard changes, Delete draft).

#[cfg(feature = "mutation")]
pub use editing::*;

#[cfg(feature = "mutation")]
mod editing {
    use super::*;
    use crate::inplace_write::{self, CopyPlace, CopySource, OldCopyPlan};
    use crate::viewer_versions::{DraftStore, SavedDraft, VersionStore, DRAFTS_FOLDER};
    use hangar_core::{EditGitContext, EditSnapshotComparison, FileEditPreview};
    use hangar_db::{decode_for_edit, encode_for_edit, EditEncoding};

    #[cfg(test)]
    thread_local! {
        static AFTER_WRITE_ANCESTRY_PINNED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            std::cell::RefCell::new(None);
    }

    /// Install one deterministic adversarial swap attempt at the boundary
    /// after the complete source ancestry is pinned and before any journal,
    /// mirror or old-copy pathname operation.
    #[cfg(test)]
    pub(crate) fn set_after_write_ancestry_pinned_hook(hook: impl FnOnce() + 'static) {
        AFTER_WRITE_ANCESTRY_PINNED.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    #[cfg(test)]
    fn run_after_write_ancestry_pinned_hook() {
        AFTER_WRITE_ANCESTRY_PINNED.with(|slot| {
            if let Some(hook) = slot.borrow_mut().take() {
                hook();
            }
        });
    }

    #[cfg(not(test))]
    fn run_after_write_ancestry_pinned_hook() {}

    /// Code Hangar's own stores for Viewer edits.
    pub(crate) struct ViewerStores {
        pub(crate) versions: VersionStore,
        pub(crate) drafts: DraftStore,
        /// Code Hangar's data folder: its `old-copies` folder and the Viewer's
        /// settings live there.
        pub(crate) data_dir: PathBuf,
    }

    impl ViewerStores {
        pub(crate) fn for_state(state: &AppState) -> Result<Self, String> {
            let data_dir = data_dir(state)?;
            Ok(Self {
                versions: VersionStore::new(versions_root(state)?),
                drafts: DraftStore::new(data_dir.join(DRAFTS_FOLDER)),
                data_dir,
            })
        }

        fn keep_next_to_file(&self) -> bool {
            read_settings(&self.data_dir).keep_old_copy_next_to_file
        }
    }

    /// The Viewer's settings file in Code Hangar's data folder.
    const SETTINGS_FILE: &str = "viewer-settings.json";

    /// The Viewer's settings. A missing or unreadable file means the
    /// defaults: old copies in Code Hangar's folder.
    fn read_settings(data_dir: &Path) -> StandaloneViewerSettings {
        let path = data_dir.join(SETTINGS_FILE);
        let bytes = (|| {
            let file = hangar_fs::open_local_file_pinned_no_recall(&path).ok()?;
            let mut bytes = Vec::new();
            file.take(64 * 1024 + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() <= 64 * 1024).then_some(bytes)
        })();
        bytes
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_settings(data_dir: &Path, settings: &StandaloneViewerSettings) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
        crate::viewer_versions::write_durably(&data_dir.join(SETTINGS_FILE), &bytes)
    }

    /// The Viewer's settings (Settings › Project folders).
    pub fn standalone_viewer_settings(
        state: &AppState,
    ) -> Result<StandaloneViewerSettings, String> {
        Ok(read_settings(&data_dir(state)?))
    }

    /// Turn "Keep the old copy next to the file" on or off. It changes where
    /// the next saves keep their old copies; copies already kept stay where
    /// they are.
    pub fn standalone_set_keep_old_copy_next_to_file(
        state: &AppState,
        on: bool,
    ) -> Result<StandaloneViewerSettings, String> {
        let data_dir = data_dir(state)?;
        let mut settings = read_settings(&data_dir);
        settings.keep_old_copy_next_to_file = on;
        write_settings(&data_dir, &settings).map_err(|error| {
            format!("Code Hangar couldn't verify this setting was saved ({error}). Check its current value before retrying.")
        })?;
        Ok(settings)
    }

    fn data_dir(state: &AppState) -> Result<PathBuf, String> {
        let db_path = state.db_path();
        if db_path.as_os_str().is_empty() {
            return Err(
                "Saving needs Code Hangar's saved data file, which isn't available here."
                    .to_string(),
            );
        }
        db_path
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "Code Hangar can't find its data folder.".to_string())
    }

    pub(crate) fn versions_root(state: &AppState) -> Result<PathBuf, String> {
        Ok(data_dir(state)?.join(crate::start_over::VIEWER_VERSIONS_FOLDER))
    }

    fn keep_failed(error: impl std::fmt::Display) -> String {
        format!("Not saved: Code Hangar couldn't record this save in its data folder ({error}). Nothing was changed.")
    }

    /// Lexical and on-disk checks shared by review and save: a local path, not
    /// private or protected by its full path, a plain file with no link on the
    /// way, not an old copy (next to its file or in Code Hangar's folder), and
    /// a name that leaves room for an old copy.
    fn validated_edit_target(state: &AppState, path: &str) -> Result<PathBuf, String> {
        let requested = crate::validated_shell_path(path)?;
        if is_private_path(&display_text(&requested)) {
            return Err(SAVE_PRIVATE.to_string());
        }
        hangar_fs::validate_local_content_path(&requested).map_err(|_| SAVE_LINK.to_string())?;
        let metadata = std::fs::symlink_metadata(&requested).map_err(|error| {
            format!(
                "Not saved: Code Hangar can't look at this file ({error}). Nothing was changed."
            )
        })?;
        if !metadata.is_file() {
            return Err(SAVE_LINK.to_string());
        }
        if let Some(base) = old_copy_base_beside(&requested) {
            return Err(format!("Not saved: {}", edit_old_copy(&base)));
        }
        if is_kept_copy(state, &requested) {
            return Err(format!("Not saved: {EDIT_KEPT_COPY}"));
        }
        if !leaves_room_for_old_copy(&requested) {
            return Err(inplace_write::OldCopyError::NameTooLong.not_saved_message());
        }
        Ok(requested)
    }

    /// Files inside a registered project are edited only through the project
    /// (its own previous versions and change record). The list must be open to
    /// know that.
    fn refuse_registered(state: &AppState, target: &Path) -> Result<(), String> {
        let db = state.db().map_err(|_| SAVE_LIST_NOT_READY.to_string())?;
        // Paused folders and folders not scanned yet are registered too.
        match registered_root_for(&db, target)? {
            // It may be one the AI app wasn't given, so the app isn't told which.
            Some(_) if hangar_core::answering_ai_app() => Err(
                "This file is in one of the person's projects. It's edited only there. Nothing was changed."
                    .to_string(),
            ),
            Some(root) => Err(format!(
                "This file is in your project {}. Open it there to edit it. Nothing was changed.",
                name_of(&display_text(&root))
            )),
            None => Ok(()),
        }
    }

    fn not_checked_git() -> EditGitContext {
        EditGitContext {
            state: "not_checked".to_string(),
            label: "Git not checked".to_string(),
            note: "Code Hangar doesn't look at Git for files outside your projects.".to_string(),
            other_changed_files: 0,
        }
    }

    fn hash_hex(bytes: &[u8]) -> String {
        blake3::hash(bytes).to_hex().to_string()
    }

    /// How the person reads an encoding in a refusal.
    fn encoding_label(encoding: EditEncoding) -> String {
        match encoding {
            EditEncoding::Utf8 | EditEncoding::Utf8Bom => "UTF-8".to_string(),
            EditEncoding::Utf16Le | EditEncoding::Utf16Be => "UTF-16".to_string(),
            EditEncoding::Ansi(1252) => "Western European (Windows-1252)".to_string(),
            EditEncoding::Ansi(code_page) => format!("this PC's code page {code_page}"),
        }
    }

    /// `"✓" (U+2713), "Ω" (U+03A9) and "😀" (U+1F600)`.
    fn named_characters(characters: &[char]) -> String {
        let named: Vec<String> = characters
            .iter()
            .map(|character| {
                let shown = if character.is_control() || character.is_whitespace() {
                    String::new()
                } else {
                    format!("\"{character}\" ")
                };
                format!("{shown}(U+{:04X})", u32::from(*character))
            })
            .collect();
        match named.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => String::new(),
        }
    }

    /// Why text can't be saved in the file's own encoding, naming the
    /// characters that encoding has no way to write.
    pub(crate) fn cant_hold(encoding: EditEncoding, missing: &[char]) -> String {
        let them = if missing.len() == 1 { "it" } else { "them" };
        format!(
            "this file is saved as {} text, which has no way to write {}. Remove or replace {them}, then try again.",
            encoding_label(encoding),
            named_characters(missing)
        )
    }

    /// Where an old copy of `target` is, in words: "in Code Hangar's old
    /// copies folder" or "next to notes.md".
    fn where_kept(place: CopyPlace, target: &Path) -> String {
        match place {
            CopyPlace::AppFolder | CopyPlace::AppFolderByLetter => {
                "in Code Hangar's old copies folder".to_string()
            }
            CopyPlace::NextToFile => format!("next to {}", name_of(&display_text(target))),
        }
    }

    fn saved_message(target: &Path, written: &Written) -> String {
        let mut message = format!(
            "Saved. The text from before is kept {} as {}. Older copies have more \"old\" in the name.",
            where_kept(written.place, target),
            written.old_copy_name
        );
        if let Some(note) = &written.note {
            message.push(' ');
            message.push_str(note);
        }
        message
    }

    fn put_back_message(target: &Path, written: &Written) -> String {
        let mut message = format!(
            "Put back. The text it replaced is kept {} as {}.",
            where_kept(written.place, target),
            written.old_copy_name
        );
        if let Some(note) = &written.note {
            message.push(' ');
            message.push_str(note);
        }
        message
    }

    fn torn_message(place: CopyPlace, target: &Path, old_copy: &str) -> String {
        format!("Not saved: writing failed and the file may be incomplete. The text from before is kept {} as {old_copy}. Open the file again to put it back.", where_kept(place, target))
    }

    /// Why this file's old copy is in Code Hangar's folder although "Keep the
    /// old copy next to the file" is on: it is in a folder an AI tool loads by
    /// itself. None when that isn't why.
    pub(crate) fn ai_folder_note(target: &Path, keep_next_to_file: bool) -> Option<String> {
        if !keep_next_to_file {
            return None;
        }
        let (folder, tool) = inplace_write::ai_autoloaded_folder(target)?;
        Some(format!("This file is in a folder {tool} loads by itself ({folder}), so its old copy is in Code Hangar's old copies folder, not next to it. A copy next to it would become a live command or rule."))
    }

    /// Review a Viewer draft against the file as it is now.
    pub fn standalone_review(
        state: &AppState,
        path: String,
        content: String,
        expected_hash: String,
    ) -> Result<FileEditPreview, String> {
        crate::edit_snapshot::validate_edit_content(&content)?;
        let target = validated_edit_target(state, &path)?;
        if state.db().is_ok() {
            refuse_registered(state, &target)?;
        }
        if hangar_fs::inspect_path_identity(&target).readonly {
            return Err(EDIT_READ_ONLY.to_string());
        }
        let (bytes, complete) = read_local_bounded(&target, MAX_EDIT_BYTES).map_err(|error| {
            format!("Change review unavailable: the file could not be read ({error}).")
        })?;
        if !complete {
            return Err(format!("Change review unavailable: {EDIT_TOO_LONG}"));
        }
        if hash_hex(&bytes) != expected_hash {
            return Err(REVIEW_CHANGED_ON_DISK.to_string());
        }
        let (previous, encoding) = decode_for_edit(&bytes).map_err(|_| {
            "Change review unavailable: Code Hangar can't read this file's text exactly."
                .to_string()
        })?;
        crate::edit_snapshot::validate_existing_edit_text(&previous)
            .map_err(|error| format!("Change review unavailable: {error}"))?;
        if previous == content {
            return Err("There is no change to review.".to_string());
        }
        encode_for_edit(&content, encoding).map_err(|missing| {
            format!("Change review stopped: {}", cant_hold(encoding, &missing))
        })?;
        let validation = crate::edit_review::validation_summary(&target, &previous, &content)?;
        let diff = crate::edit_review::build_diff(&previous, &content);
        Ok(FileEditPreview {
            node_id: -1,
            project_id: -1,
            before_hash: hash_hex(&bytes),
            // Binds the reviewed draft text, whatever the file's encoding.
            after_hash: hash_hex(content.as_bytes()),
            added_lines: diff.added_lines,
            removed_lines: diff.removed_lines,
            hunks: diff.hunks,
            diff_truncated: diff.truncated,
            validation,
            git_context: not_checked_git(),
        })
    }

    enum NewText<'a> {
        /// A reviewed draft, saved in the file's own encoding.
        Draft(&'a str),
        /// The exact bytes of a copy being put back.
        PutBack(Vec<u8>),
    }

    /// What a finished write left behind.
    struct Written {
        after_hash: String,
        old_copy: PathBuf,
        old_copy_name: String,
        old_copy_hash: String,
        place: CopyPlace,
        /// Why the copy isn't next to the file although the person asked.
        note: Option<String>,
    }

    struct SaveRequest<'a> {
        path: &'a str,
        content: &'a str,
        expected_hash: &'a str,
        reviewed_after_hash: &'a str,
        draft_saved_at: Option<&'a str>,
        expected_identity: Option<(&'a str, &'a str)>,
    }

    struct OldCopyRestoreRequest<'a> {
        path: &'a str,
        depth: u32,
        old_hash: &'a str,
        expected_hash: &'a str,
        location: Option<&'a str>,
        expected_identity: Option<(&'a str, &'a str)>,
    }

    fn edit_gate(state: &AppState) -> Result<std::sync::RwLockReadGuard<'_, ()>, String> {
        let guard = state
            .start_over_gate
            .read()
            .map_err(|_| crate::INTERNAL_LOCK_ERROR.to_string())?;
        crate::start_over::ensure_recovery_is_back_before_editing(state)?;
        Ok(guard)
    }

    fn result_of(written: Written, message: String) -> StandaloneSaveResult {
        StandaloneSaveResult {
            after_hash: written.after_hash,
            message,
            old_copy_path: Some(display_text(&written.old_copy)),
            old_copy_name: Some(written.old_copy_name),
            old_copy_hash: Some(written.old_copy_hash),
            old_copy_location: Some(written.place.tag().to_string()),
            old_copy_note: written.note,
            draft_kept: false,
        }
    }

    /// Save a reviewed Viewer draft into the file (the real save).
    ///
    /// `draft_saved_at` is the stamp of the file's kept draft the Viewer read
    /// and continued, or last kept itself (None when it did neither). Only
    /// that draft is deleted once the file holds the text; any other draft is
    /// the person's and stays, and the save still succeeds.
    pub fn standalone_save(
        state: &AppState,
        path: String,
        content: String,
        expected_hash: String,
        reviewed_after_hash: String,
        draft_saved_at: Option<String>,
    ) -> Result<StandaloneSaveResult, String> {
        let stores = ViewerStores::for_state(state)?;
        save_with_stores(
            state,
            &stores,
            &path,
            &content,
            &expected_hash,
            &reviewed_after_hash,
            draft_saved_at.as_deref(),
        )
    }

    /// Native-confirmed save variant.  In addition to whole-file content CAS,
    /// require the write-capable handle to be the exact file identity that was
    /// shown in the Windows confirmation.
    pub fn standalone_save_exact(
        state: &AppState,
        path: String,
        content: String,
        expected_hash: String,
        reviewed_after_hash: String,
        draft_saved_at: Option<String>,
        expected_identity: (&str, &str),
    ) -> Result<StandaloneSaveResult, String> {
        let stores = ViewerStores::for_state(state)?;
        save_with_stores_bound(
            state,
            &stores,
            SaveRequest {
                path: &path,
                content: &content,
                expected_hash: &expected_hash,
                reviewed_after_hash: &reviewed_after_hash,
                draft_saved_at: draft_saved_at.as_deref(),
                expected_identity: Some(expected_identity),
            },
        )
    }

    pub(crate) fn save_with_stores(
        state: &AppState,
        stores: &ViewerStores,
        path: &str,
        content: &str,
        expected_hash: &str,
        reviewed_after_hash: &str,
        draft_saved_at: Option<&str>,
    ) -> Result<StandaloneSaveResult, String> {
        save_with_stores_bound(
            state,
            stores,
            SaveRequest {
                path,
                content,
                expected_hash,
                reviewed_after_hash,
                draft_saved_at,
                expected_identity: None,
            },
        )
    }

    fn save_with_stores_bound(
        state: &AppState,
        stores: &ViewerStores,
        request: SaveRequest<'_>,
    ) -> Result<StandaloneSaveResult, String> {
        let _gate = edit_gate(state)?;
        crate::edit_snapshot::validate_edit_content(request.content)?;
        if hash_hex(request.content.as_bytes()) != request.reviewed_after_hash {
            return Err(SAVE_DRAFT_CHANGED.to_string());
        }
        let requested = crate::validated_shell_path(request.path)?;
        refuse_registered(state, &requested)?;
        let target = validated_edit_target(state, request.path)?;
        refuse_held_copy(state, &target)?;
        let written = write_pipeline(
            stores,
            &target,
            request.expected_hash,
            NewText::Draft(request.content),
            request.expected_identity,
            &|name| check_written_name(state, name),
        )?;
        // The file holds the text of the draft the Viewer continued: that soft
        // save has done its job. Any other draft (never read, unreadable, or
        // changed since) is the person's text and stays. A draft an earlier
        // Code Hangar kept under the drive letter goes too only when the
        // deleted draft was copied from it and it is still as copied.
        let draft_kept = match key_text(&target) {
            Ok(key) => {
                stores.drafts.discard_saved(&key, request.draft_saved_at) == SavedDraft::Kept
            }
            Err(_) => false,
        };
        let message = saved_message(&target, &written);
        Ok(StandaloneSaveResult {
            draft_kept,
            ..result_of(written, message)
        })
    }

    /// Every name the in-place write reaches (the real name and each hard
    /// link) gets the same checks as the name that was opened.
    fn check_written_name(state: &AppState, name: &Path) -> Result<(), String> {
        if is_private_path(&display_text(name)) {
            return Err(SAVE_PRIVATE.to_string());
        }
        refuse_registered(state, name)?;
        refuse_held_copy(state, name)
    }

    /// A copy in one of Code Hangar's backups or recovery folders must stay
    /// exactly as recorded, or it can no longer be restored (as
    /// for in-app Edit). Backups usually sit outside every project, where only
    /// the Viewer can open a file.
    fn refuse_held_copy(state: &AppState, name: &Path) -> Result<(), String> {
        let db = state.db().map_err(|_| SAVE_LIST_NOT_READY.to_string())?;
        let held = db
            .with_recovery_writer(|conn| {
                hangar_mutation::HeldCopyRoots::read(conn)
                    .map(|held| held.for_target(name))
                    .map_err(|error| hangar_db::DbError::Message(error.to_string()))
            })
            .map_err(|error| {
                format!("Not saved: Code Hangar couldn't read its list of backups and recovery folders ({error}). Nothing was changed.")
            })?;
        if held.holds(name) {
            return Err(crate::edit_snapshot::HELD_COPY_NOT_SAVED.to_string());
        }
        Ok(())
    }

    /// A journal an earlier Code Hangar kept under the drive letter, for a
    /// save that didn't finish. It may be about another drive that used the
    /// same letter, so only its hashes decide: when the file holds one side
    /// of that save it is settled; putting back exactly the text from before
    /// it may go ahead (true); anything else is refused, as for a journal
    /// kept under the drive.
    fn legacy_journal_check(
        stores: &ViewerStores,
        target: &Path,
        put_back_hash: Option<&str>,
    ) -> Result<bool, String> {
        let legacy = legacy_key_text(target);
        let Some(pending) = stores
            .versions
            .read(&legacy)
            .map_err(keep_failed)?
            .and_then(|manifest| manifest.pending)
        else {
            return Ok(false);
        };
        if settle_pending(&stores.versions, &legacy, target) {
            return Ok(false);
        }
        if put_back_hash != Some(pending.before_hash.as_str()) {
            return Err(SAVE_INTERRUPTED.to_string());
        }
        // Its temporary copy may be another drive's: it joins the chain,
        // never judged against this file, never removed.
        if let (Some(temp), Some(place)) = (
            pending.temp_copy.as_deref(),
            CopyPlace::of_journal(pending.old_copy_place.as_deref(), false),
        ) {
            let _ = inplace_write::keep_temp_copy(target, place, &stores.data_dir, temp);
        }
        Ok(true)
    }

    fn write_pipeline(
        stores: &ViewerStores,
        target: &Path,
        expected_hash: &str,
        new_text: NewText<'_>,
        expected_identity: Option<(&str, &str)>,
        check_name: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<Written, String> {
        // Acquire the complete source ancestry before the legacy journal key,
        // recovery, AI-folder classification, mirror calculation or any other
        // path-based operation. The exact file handle below protects the leaf;
        // these handles keep every ancestor bound to the tree that was checked.
        let _target_ancestor_pins =
            inplace_write::pin_target_ancestor_chain(target).map_err(|_| SAVE_LINK.to_string())?;
        run_after_write_ancestry_pinned_hook();
        let key = key_text(target)
            .map_err(|reason| format!("Not saved: {reason} Nothing was changed."))?;
        let data_dir = stores.data_dir.as_path();
        let put_back = matches!(new_text, NewText::PutBack(_));
        let put_back_hash = match &new_text {
            NewText::PutBack(bytes) => Some(hash_hex(bytes)),
            NewText::Draft(_) => None,
        };
        // A save an earlier Code Hangar recorded under the drive letter and
        // that didn't finish is settled (or refused) the same way first.
        let legacy_resolving = legacy_journal_check(stores, target, put_back_hash.as_deref())?;
        let versions = stores
            .versions
            .lock_showing(&key, Some(&display_text(target)))
            .map_err(keep_failed)?;

        let mut handle = crate::inplace_write::open_in_place(target)
            .map_err(|error| error.not_saved_message())?;
        if expected_identity.is_some_and(|(volume_id, inode_key)| {
            handle.volume_id != volume_id || handle.file_id != inode_key
        }) {
            return Err(
                "Not saved: this path is no longer the exact file approved in Windows. Nothing was changed."
                    .to_string(),
            );
        }
        // The write reaches the file under every name it has. Check them all,
        // as Windows spells them, while the handle keeps them from changing.
        match handle.names() {
            Ok(names) => {
                for name in &names {
                    check_name(name)?;
                }
            }
            // A file with one name was checked by that name already; some
            // drives (FAT, exFAT) can't list names at all.
            Err(_) if handle.link_count <= 1 => {}
            Err(_) => return Err(SAVE_OTHER_NAMES_UNKNOWN.to_string()),
        }
        let before = handle.read_all(MAX_EDIT_BYTES).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                SAVE_TOO_LONG.to_string()
            } else {
                format!(
                    "Not saved: Code Hangar couldn't read the file ({error}). Nothing was changed."
                )
            }
        })?;
        let before_hash = hash_hex(&before);

        // An earlier save that didn't finish is settled first. Only putting
        // back the text from before that save may go ahead while it's open.
        let mut resolving_interrupted = legacy_resolving;
        if let Some(pending) = versions
            .manifest()
            .map_err(keep_failed)?
            .and_then(|manifest| manifest.pending)
        {
            if before_hash == pending.after_hash || before_hash == pending.before_hash {
                settle_with(
                    &versions,
                    &pending,
                    target,
                    data_dir,
                    before_hash == pending.before_hash,
                )
                .map_err(keep_failed)?;
            } else if put_back_hash.as_deref() == Some(pending.before_hash.as_str()) {
                resolving_interrupted = true;
                // A temporary copy that save left behind is settled before the
                // chain moves again: kept as an old copy when it is one.
                if let (Some(temp), Some(place)) = (
                    pending.temp_copy.as_deref(),
                    CopyPlace::of_journal(pending.old_copy_place.as_deref(), true),
                ) {
                    let _ = inplace_write::settle_temp_copy(
                        target,
                        place,
                        data_dir,
                        temp,
                        &pending.before_hash,
                        false,
                    );
                }
            } else {
                return Err(SAVE_INTERRUPTED.to_string());
            }
        }

        if before_hash != expected_hash {
            return Err(SAVE_CHANGED_ON_DISK.to_string());
        }
        let new_bytes = match new_text {
            NewText::Draft(content) => {
                let (previous, encoding) =
                    decode_for_edit(&before).map_err(|_| SAVE_NOT_EDITABLE_TEXT.to_string())?;
                crate::edit_snapshot::validate_existing_edit_text(&previous)?;
                crate::edit_review::enforce_write_validation(target, &previous, content, "manual")?;
                encode_for_edit(content, encoding).map_err(|missing| {
                    format!(
                        "Not saved: {} Nothing was changed.",
                        cant_hold(encoding, &missing)
                    )
                })?
            }
            NewText::PutBack(bytes) => {
                // A file cut short by a crash is put back whatever it holds.
                if !resolving_interrupted {
                    let (previous, _) =
                        decode_for_edit(&before).map_err(|_| SAVE_NOT_EDITABLE_TEXT.to_string())?;
                    crate::edit_snapshot::validate_existing_edit_text(&previous)?;
                }
                bytes
            }
        };
        if before == new_bytes {
            return Err(if put_back {
                PUT_BACK_ALREADY_CURRENT
            } else {
                SAVE_IDENTICAL
            }
            .to_string());
        }
        let new_hash = hash_hex(&new_bytes);

        // Room for the text from before: in Code Hangar's old copies folder,
        // or next to the file when the person asked and the file isn't in a
        // folder AI tools load by themselves.
        let keep_next_to_file = stores.keep_next_to_file();
        let place = CopyPlace::for_new_copy(target, keep_next_to_file);
        let plan = OldCopyPlan::prepare(target, place, data_dir)
            .map_err(|error| error.not_saved_message())?;
        if place == CopyPlace::NextToFile {
            for name in plan.names() {
                if is_private_path(&display_text(&name)) {
                    return Err(SAVE_PRIVATE.to_string());
                }
            }
        }
        let old_name = plan.newest_name();
        let temp_name = plan.temp_name();
        // Journal the save before anything in the chain or in the file changes.
        versions
            .mark_pending_old_copy(&before_hash, &new_hash, &old_name, &temp_name, place.tag())
            .map_err(keep_failed)?;
        let source = CopySource {
            path: target,
            file: handle.file(),
        };
        if let Err(error) = plan.keep(&temp_name, &before, Some(source)) {
            let _ = versions.clear_pending();
            return Err(error.not_saved_message());
        }

        let written = handle
            .replace_contents(&new_bytes)
            .and_then(|()| handle.read_all(MAX_EDIT_BYTES))
            .and_then(|bytes| {
                if hash_hex(&bytes) == new_hash {
                    Ok(())
                } else {
                    Err(std::io::Error::other("the written text didn't match"))
                }
            });
        if let Err(error) = written {
            let put_back_ok = handle
                .replace_contents(&before)
                .and_then(|()| handle.read_all(MAX_EDIT_BYTES))
                .is_ok_and(|bytes| hash_hex(&bytes) == before_hash);
            if put_back_ok {
                let _ = versions.clear_pending();
                return Err(format!(
                    "Not saved: writing failed ({error}). The file was put back as it was, and a copy of it is kept {} as {old_name}.",
                    where_kept(place, target)
                ));
            }
            // The journal and the verified old copy stay.
            return Err(torn_message(place, target, &old_name));
        }
        drop(handle);
        // The file holds the new text. A journal left by a failure here is
        // settled by the next save or open (the file matches its "after").
        let _ = versions.clear_pending();
        drop(versions);
        if legacy_resolving {
            // The unfinished save an earlier Code Hangar recorded under the
            // drive letter is resolved: its record goes, and the version it
            // kept stays listed (it is never deleted with the record).
            if let Ok(legacy) = stores.versions.lock(&legacy_key_text(target)) {
                let _ = legacy.clear_pending();
            }
        }
        Ok(Written {
            after_hash: new_hash,
            old_copy: plan.newest_path(),
            old_copy_name: old_name,
            old_copy_hash: before_hash,
            place: plan.place(),
            note: ai_folder_note(target, keep_next_to_file),
        })
    }

    // --- old copies ---------------------------------------------------------------

    fn file_name_text(target: &Path) -> Result<&str, String> {
        target
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| SAVE_LINK.to_string())
    }

    fn modified_rfc3339(time: Option<std::time::SystemTime>) -> Option<String> {
        time.map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339())
    }

    /// The old copies of a file, newest first: those in Code Hangar's old
    /// copies folder, then those next to the file (kept there by the setting,
    /// or by an earlier Code Hangar, which put every copy there).
    pub fn standalone_old_copies(
        state: &AppState,
        path: String,
    ) -> Result<Vec<StandaloneOldCopy>, String> {
        let requested = crate::validated_shell_path(&path)?;
        let name = file_name_text(&requested)?;
        let looking_failed = |error: std::io::Error| {
            format!("Code Hangar couldn't look for old copies of this file ({error}).")
        };
        let mut listed = Vec::new();
        if let Ok(data_dir) = data_dir(state) {
            // Code Hangar's folder by drive, then as an earlier Code Hangar
            // laid it out by drive letter (never lost; said as such). A drive
            // Code Hangar can't tell has no chain by drive.
            let by_drive =
                inplace_write::chain_folder(&requested, CopyPlace::AppFolder, &data_dir).ok();
            let by_letter =
                inplace_write::chain_folder(&requested, CopyPlace::AppFolderByLetter, &data_dir)
                    .map_err(looking_failed)?;
            let mut chains = Vec::new();
            if let Some(folder) = by_drive {
                chains.push((CopyPlace::AppFolder, folder));
            }
            if chains.iter().all(|(_, folder)| *folder != by_letter) {
                chains.push((CopyPlace::AppFolderByLetter, by_letter));
            }
            for (place, folder) in chains {
                for copy in
                    inplace_write::list_chain(&folder, name, false).map_err(looking_failed)?
                {
                    listed.push((place, folder.clone(), copy));
                }
            }
        }
        let beside = requested.parent().ok_or_else(|| SAVE_LINK.to_string())?;
        let exact = inplace_write::exact_case_path(&requested);
        for copy in inplace_write::list_chain(beside, name, exact).map_err(looking_failed)? {
            if !is_private_path(&display_text(&copy.path)) {
                listed.push((CopyPlace::NextToFile, beside.to_path_buf(), copy));
            }
        }
        Ok(listed
            .into_iter()
            .map(|(place, folder, copy)| {
                let blake3 = match read_copy(place, &copy.path) {
                    Ok((bytes, true)) => Some(hash_hex(&bytes)),
                    _ => None,
                };
                StandaloneOldCopy {
                    depth: copy.depth as u32,
                    path: display_text(&copy.path),
                    name: copy.name,
                    location: place.tag().to_string(),
                    folder: display_text(&folder),
                    bytes: copy.bytes,
                    modified_at: modified_rfc3339(copy.modified),
                    blake3,
                }
            })
            .collect())
    }

    /// Read one old copy, at most the edit limit. A copy next to the file is
    /// read only when no folder on the way is a link.
    fn read_copy(place: CopyPlace, path: &Path) -> std::io::Result<(Vec<u8>, bool)> {
        if place == CopyPlace::NextToFile {
            hangar_fs::validate_local_content_ancestors(path)?;
        }
        inplace_write::read_chain_entry(path, MAX_EDIT_BYTES)
    }

    /// The bytes of one old copy, only if they are still what was listed.
    /// `location` names its chain; without it, Code Hangar's folder is looked
    /// at first, then the file's own folder, and the hash decides.
    fn read_old_copy(
        target: &Path,
        data_dir: &Path,
        depth: u32,
        expected_hash: &str,
        location: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let _target_ancestor_pins =
            inplace_write::pin_target_ancestor_chain(target).map_err(|_| SAVE_LINK.to_string())?;
        let name = file_name_text(target)?;
        let old_name = inplace_write::old_copy_name(name, depth.max(1) as usize);
        let places = match location {
            Some(tag) => vec![CopyPlace::from_tag(Some(tag)).ok_or_else(|| {
                "Not put back: Code Hangar doesn't know where that copy is. Look at the list again. Nothing was changed.".to_string()
            })?],
            None => vec![
                CopyPlace::AppFolder,
                CopyPlace::AppFolderByLetter,
                CopyPlace::NextToFile,
            ],
        };
        let only_one = places.len() == 1;
        let mut first_problem = None;
        for place in places {
            let folder = match inplace_write::chain_folder(target, place, data_dir) {
                Ok(folder) => folder,
                Err(error) => {
                    let problem = format!("Not put back: Code Hangar couldn't find {old_name} ({error}). Nothing was changed.");
                    if only_one {
                        return Err(problem);
                    }
                    first_problem.get_or_insert(problem);
                    continue;
                }
            };
            let old = folder.join(&old_name);
            if place == CopyPlace::NextToFile && is_private_path(&display_text(&old)) {
                return Err(SAVE_PRIVATE.to_string());
            }
            let _chain_ancestor_pins =
                match hangar_fs::open_local_directory_ancestor_chain_pinned_no_recall(&folder) {
                    Ok(pins) => pins,
                    Err(error) => {
                        let problem = format!("Not put back: Code Hangar couldn't safely reach {old_name} ({error}). Nothing was changed.");
                        if only_one {
                            return Err(problem);
                        }
                        first_problem.get_or_insert(problem);
                        continue;
                    }
                };
            let problem = match read_copy(place, &old) {
                Ok((bytes, true)) if hash_hex(&bytes) == expected_hash => return Ok(bytes),
                Ok((_, true)) => format!("Not put back: {old_name} changed since Code Hangar listed it. Look at the list again. Nothing was changed."),
                Ok((_, false)) => format!("Not put back: {old_name} is longer than Code Hangar can edit here (2 MB). Nothing was changed."),
                Err(error) => format!("Not put back: Code Hangar couldn't read {old_name} ({error}). Nothing was changed."),
            };
            let found = !problem.contains("couldn't read");
            if first_problem.is_none() || found {
                first_problem = Some(problem);
            }
        }
        Err(first_problem
            .unwrap_or_else(|| "Not put back: that copy is gone. Nothing was changed.".to_string()))
    }

    /// Find an existing old-copies folder without probing through a linked or
    /// remote ancestor. Walking from the drive root lets a missing mirror
    /// return false for the legacy fallback, before probing below it.
    fn old_copies_folder_exists_locally(folder: &Path) -> Result<bool, String> {
        let mut ancestors = folder.ancestors().collect::<Vec<_>>();
        ancestors.reverse();
        for ancestor in ancestors {
            if ancestor.as_os_str().is_empty() {
                continue;
            }
            // The mirror can exceed MAX_PATH. Keep the existing extended-path
            // metadata behavior while applying the shared local path guard.
            let checked = inplace_write::extended(ancestor);
            match crate::external_local_target(&checked.to_string_lossy()) {
                Ok((_, true)) => {}
                Ok((_, false)) => return Ok(false),
                Err(reason) if reason == "That file or folder no longer exists." => {
                    return Ok(false)
                }
                Err(reason) => return Err(reason),
            }
        }
        Ok(true)
    }

    pub(super) fn old_copies_folder_for_open(
        state: &AppState,
        path: &str,
    ) -> Result<PathBuf, String> {
        // `validated_shell_path` may expand an 8.3 name. Classify the raw drive
        // first so that expansion cannot probe through a mapped or SUBST drive.
        #[cfg(windows)]
        {
            let raw = PathBuf::from(path.trim());
            if raw.is_absolute() {
                crate::validate_external_local_drive(&raw)?;
            }
        }
        let requested = crate::validated_shell_path(path)?;
        let data_dir = data_dir(state)?;
        #[cfg(windows)]
        crate::validate_external_local_drive(&data_dir)?;
        // The folder by drive; when it has none yet, the one an earlier Code
        // Hangar kept by drive letter.
        let by_drive = inplace_write::chain_folder(&requested, CopyPlace::AppFolder, &data_dir);
        let by_letter =
            inplace_write::chain_folder(&requested, CopyPlace::AppFolderByLetter, &data_dir);
        if let Ok(folder) = &by_drive {
            if old_copies_folder_exists_locally(folder)? {
                return Ok(folder.clone());
            }
        }
        if let Ok(folder) = by_letter {
            if old_copies_folder_exists_locally(&folder)? {
                return Ok(folder);
            }
        }
        if let Err(error) = by_drive {
            return Err(format!(
                "Code Hangar couldn't find the old copies folder ({error})."
            ));
        }
        Err("Code Hangar hasn't kept an old copy of this file in its folder yet.".to_string())
    }

    /// Open Code Hangar's old copies folder of one file in File Explorer. The
    /// folder comes from the file's path here; nothing from the screen reaches
    /// the command line.
    pub fn standalone_old_copies_folder_open(state: &AppState, path: String) -> Result<(), String> {
        let folder = old_copies_folder_for_open(state, &path)?;
        #[cfg(windows)]
        {
            crate::reveal_path_external(&folder.to_string_lossy()).map_err(|error| {
                format!("File Explorer couldn't open the old copies folder ({error}).")
            })
        }
        #[cfg(not(windows))]
        {
            Err(format!(
                "Open this folder in your file manager: {}",
                display_text(&folder)
            ))
        }
    }

    /// Put an old copy's text back into the file (Undo last change, Put back,
    /// and "Put back the text from before" after a save that didn't finish).
    /// The text it replaces is kept as the newest old copy.
    pub fn standalone_old_copy_restore(
        state: &AppState,
        path: String,
        depth: u32,
        old_hash: String,
        expected_hash: String,
        location: Option<String>,
    ) -> Result<StandaloneSaveResult, String> {
        let stores = ViewerStores::for_state(state)?;
        old_copy_restore_with(
            state,
            &stores,
            OldCopyRestoreRequest {
                path: &path,
                depth,
                old_hash: &old_hash,
                expected_hash: &expected_hash,
                location: location.as_deref(),
                expected_identity: None,
            },
        )
    }

    /// Native-confirmed put-back variant. Whole-file content CAS is combined
    /// with the exact file identity shown in the Windows dialog.
    pub fn standalone_old_copy_restore_exact(
        state: &AppState,
        path: String,
        depth: u32,
        old_hash: String,
        expected_hash: String,
        location: Option<String>,
        expected_identity: (&str, &str),
    ) -> Result<StandaloneSaveResult, String> {
        let stores = ViewerStores::for_state(state)?;
        old_copy_restore_with(
            state,
            &stores,
            OldCopyRestoreRequest {
                path: &path,
                depth,
                old_hash: &old_hash,
                expected_hash: &expected_hash,
                location: location.as_deref(),
                expected_identity: Some(expected_identity),
            },
        )
    }

    fn old_copy_restore_with(
        state: &AppState,
        stores: &ViewerStores,
        request: OldCopyRestoreRequest<'_>,
    ) -> Result<StandaloneSaveResult, String> {
        let _gate = edit_gate(state)?;
        let requested = crate::validated_shell_path(request.path)?;
        refuse_registered(state, &requested)?;
        let target = validated_edit_target(state, request.path)?;
        let bytes = read_old_copy(
            &target,
            &stores.data_dir,
            request.depth,
            request.old_hash,
            request.location,
        )?;
        put_back_bytes(
            state,
            stores,
            &target,
            bytes,
            request.expected_hash,
            request.expected_identity,
        )
    }

    fn put_back_bytes(
        state: &AppState,
        stores: &ViewerStores,
        target: &Path,
        bytes: Vec<u8>,
        expected_hash: &str,
        expected_identity: Option<(&str, &str)>,
    ) -> Result<StandaloneSaveResult, String> {
        match decode_for_edit(&bytes) {
            Ok((text, _)) => crate::edit_snapshot::validate_edit_content(&text)?,
            Err(_) => return Err("Not put back: Code Hangar can't read that copy's text exactly. Nothing was changed.".to_string()),
        }
        let written = write_pipeline(
            stores,
            target,
            expected_hash,
            NewText::PutBack(bytes),
            expected_identity,
            &|name| check_written_name(state, name),
        )?;
        // A draft of this file is never deleted by a put back: it may be the
        // only copy of text the person typed. It stays waiting, and the
        // Viewer says the file changed after it was saved.
        let message = put_back_message(target, &written);
        Ok(result_of(written, message))
    }

    /// What putting one old copy back would change, against the file now.
    pub fn standalone_old_copy_compare(
        state: &AppState,
        path: String,
        depth: u32,
        old_hash: String,
        location: Option<String>,
    ) -> Result<EditSnapshotComparison, String> {
        let target = validated_edit_target(state, &path)?;
        let data_dir = data_dir(state)?;
        let previous = read_old_copy(&target, &data_dir, depth, &old_hash, location.as_deref())
            .map_err(|error| error.replacen("Not put back", "Can't compare", 1))?;
        compare_bytes(&target, previous, i64::from(depth))
    }

    fn compare_bytes(
        target: &Path,
        previous: Vec<u8>,
        id: i64,
    ) -> Result<EditSnapshotComparison, String> {
        let (current, complete) = read_local_bounded(target, MAX_EDIT_BYTES).map_err(|error| {
            format!("Can't compare: Code Hangar couldn't read the current file ({error}).")
        })?;
        if !complete || previous.len() > MAX_EDIT_BYTES {
            return Err(
                "Can't compare: one of the versions is too large to compare here.".to_string(),
            );
        }
        let (previous, _) = decode_for_edit(&previous).map_err(|_| {
            "Can't compare: Code Hangar can't read the earlier text exactly.".to_string()
        })?;
        let current_hash = blake3::hash(&current).to_hex().to_string();
        let (current, _) = decode_for_edit(&current).map_err(|_| {
            "Can't compare: Code Hangar can't read the current file's text exactly.".to_string()
        })?;
        let diff = crate::edit_review::build_diff(&current, &previous);
        Ok(EditSnapshotComparison {
            current_hash,
            snapshot_id: id,
            node_id: -1,
            added_lines: diff.added_lines,
            removed_lines: diff.removed_lines,
            hunks: diff.hunks,
            diff_truncated: diff.truncated,
            already_current: current == previous,
        })
    }

    // --- drafts (soft saves) ------------------------------------------------------

    const DRAFT_PRIVATE: &str = "Code Hangar doesn't keep drafts of private or protected files.";

    /// The keys of one file's draft: the one by drive (Err when Code Hangar
    /// can't tell the drive: nothing new is kept) and the one an earlier Code
    /// Hangar used, by drive letter.
    struct DraftKeys {
        target: PathBuf,
        by_drive: Result<String, String>,
        by_letter: String,
    }

    fn draft_keys(path: &str) -> Result<DraftKeys, String> {
        let target = crate::validated_shell_path(path)?;
        if is_private_path(&display_text(&target)) {
            return Err(DRAFT_PRIVATE.to_string());
        }
        Ok(DraftKeys {
            by_drive: key_text(&target),
            by_letter: legacy_key_text(&target),
            target,
        })
    }

    fn drafts_failed(error: impl std::fmt::Display) -> String {
        format!("Code Hangar couldn't keep a draft of your changes ({error}). They're still here, but not saved anywhere yet.")
    }

    fn draft_read_failed(error: impl std::fmt::Display) -> String {
        format!("Code Hangar couldn't read the draft of this file ({error}).")
    }

    /// True when the file on disk now is exactly the text `base_hash` names.
    fn file_matches(target: &Path, base_hash: &str) -> bool {
        matches!(read_local_bounded(target, MAX_EDIT_BYTES),
            Ok((bytes, true)) if hash_hex(&bytes) == base_hash)
    }

    fn shown_draft(
        draft: crate::viewer_versions::Draft,
        target: &Path,
        older_layout: bool,
    ) -> StandaloneDraft {
        StandaloneDraft {
            file_matches: file_matches(target, &draft.base_hash),
            base_hash: draft.base_hash,
            text: draft.text,
            saved_at: draft.saved_at,
            older_layout,
        }
    }

    /// Keep the text being edited as this file's draft. The file itself is
    /// never touched. Returns when it was kept.
    pub fn standalone_draft_save(
        state: &AppState,
        path: String,
        base_hash: String,
        text: String,
    ) -> Result<String, String> {
        let stores = ViewerStores::for_state(state)?;
        draft_save_in(&stores.drafts, &path, &base_hash, &text)
    }

    /// A draft is kept only under the file's drive; one an earlier Code
    /// Hangar kept under the drive letter is never written over.
    pub(crate) fn draft_save_in(
        drafts: &DraftStore,
        path: &str,
        base_hash: &str,
        text: &str,
    ) -> Result<String, String> {
        crate::edit_snapshot::validate_edit_content(text)?;
        let key = draft_keys(path)?.by_drive.map_err(drafts_failed)?;
        drafts
            .save(&key, base_hash, text)
            .map(|draft| draft.saved_at)
            .map_err(drafts_failed)
    }

    /// This file's draft, if one was kept, and whether the file on disk is
    /// still the text it started from.
    pub fn standalone_draft_read(
        state: &AppState,
        path: String,
    ) -> Result<Option<StandaloneDraft>, String> {
        let stores = ViewerStores::for_state(state)?;
        draft_read_in(&stores.drafts, &path)
    }

    /// The draft kept under the file's drive first. Without one, a draft an
    /// earlier Code Hangar kept under the drive letter: when the file on disk
    /// is exactly the text it started from, it is taken as this file's and
    /// copied under the drive (copied and checked; the older one is never
    /// removed here: another drive that used the same letter may hold an
    /// identical file). It goes only after the copy is saved into the file or
    /// discarded, or the person chooses it (Continue). When the
    /// file doesn't match, it may be another drive's draft that used the same
    /// letter: it stays where it is, untouched, and is returned marked
    /// `older_layout` so the Viewer says so instead of bringing it back.
    pub(crate) fn draft_read_in(
        drafts: &DraftStore,
        path: &str,
    ) -> Result<Option<StandaloneDraft>, String> {
        let keys = draft_keys(path)?;
        if let Ok(key) = &keys.by_drive {
            if let Some(draft) = drafts.read(key).map_err(draft_read_failed)? {
                return Ok(Some(shown_draft(draft, &keys.target, false)));
            }
        }
        let Some(older) = drafts.read(&keys.by_letter).map_err(draft_read_failed)? else {
            return Ok(None);
        };
        if let Ok(key) = &keys.by_drive {
            if file_matches(&keys.target, &older.base_hash) {
                if let Ok(copy) = drafts.copy_older(&keys.by_letter, key) {
                    return Ok(Some(shown_draft(copy, &keys.target, false)));
                }
            }
        }
        Ok(Some(shown_draft(older, &keys.target, true)))
    }

    /// Delete this file's draft (the one kept under its drive). True when
    /// there was one. A draft an earlier Code Hangar kept under the drive
    /// letter goes too only when this draft was copied from it and it is
    /// still exactly as copied (it was this draft); otherwise only
    /// [`standalone_draft_delete_older`] deletes it.
    pub fn standalone_draft_discard(state: &AppState, path: String) -> Result<bool, String> {
        let stores = ViewerStores::for_state(state)?;
        let Ok(key) = draft_keys(&path)?.by_drive else {
            return Ok(false);
        };
        stores.drafts.discard_with_older(&key).map_err(|error| {
            format!("Code Hangar couldn't delete the draft of this file ({error}).")
        })
    }

    /// "Continue this draft anyway": the person chose a draft an earlier Code
    /// Hangar kept under the drive letter, although the file doesn't match
    /// the text it started from. It moves under the file's drive (copied,
    /// checked, then the older one removed) and keeps the hash it started
    /// from, so the Viewer still says the file changed after it was saved. A
    /// draft already kept under the drive is never replaced: both stay.
    pub fn standalone_draft_continue_older(
        state: &AppState,
        path: String,
    ) -> Result<StandaloneDraft, String> {
        let stores = ViewerStores::for_state(state)?;
        draft_continue_older_in(&stores.drafts, &path)
    }

    pub(crate) fn draft_continue_older_in(
        drafts: &DraftStore,
        path: &str,
    ) -> Result<StandaloneDraft, String> {
        let keys = draft_keys(path)?;
        let key = keys.by_drive.map_err(|reason| {
            format!(
                "Code Hangar can't bring this draft back: {reason}. The draft is kept as it is."
            )
        })?;
        match drafts.adopt(&keys.by_letter, &key) {
            Ok(moved) => Ok(shown_draft(moved, &keys.target, false)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err("Code Hangar can't bring this draft back: a newer draft of this file is already kept. Both are kept; save or discard the newer one first.".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err("That draft is gone. Nothing was changed.".to_string()),
            Err(error) => Err(format!("Code Hangar couldn't bring this draft back ({error}). The draft is kept as it is.")),
        }
    }

    /// Delete the draft an earlier Code Hangar kept under this file's drive
    /// letter (the person asked, from the note that says it may be another
    /// drive's). True when there was one.
    pub fn standalone_draft_delete_older(state: &AppState, path: String) -> Result<bool, String> {
        let stores = ViewerStores::for_state(state)?;
        let keys = draft_keys(&path)?;
        stores
            .drafts
            .discard(&keys.by_letter)
            .map_err(|error| format!("Code Hangar couldn't delete that draft ({error})."))
    }

    // --- previous versions kept by an older Code Hangar ---------------------------

    /// Put a version an older Code Hangar kept back into the file. The text
    /// it replaces is kept as the newest old copy next to the file.
    pub fn standalone_version_restore(
        state: &AppState,
        path: String,
        version_id: i64,
        expected_hash: String,
    ) -> Result<StandaloneSaveResult, String> {
        let stores = ViewerStores::for_state(state)?;
        restore_with_stores(state, &stores, &path, version_id, &expected_hash, None)
    }

    /// Native-confirmed previous-version restore. The executor refuses a
    /// replacement file even when another file happens to have the same bytes.
    pub fn standalone_version_restore_exact(
        state: &AppState,
        path: String,
        version_id: i64,
        expected_hash: String,
        expected_volume_id: &str,
        expected_inode_key: &str,
    ) -> Result<StandaloneSaveResult, String> {
        let stores = ViewerStores::for_state(state)?;
        restore_with_stores(
            state,
            &stores,
            &path,
            version_id,
            &expected_hash,
            Some((expected_volume_id, expected_inode_key)),
        )
    }

    pub(crate) fn restore_with_stores(
        state: &AppState,
        stores: &ViewerStores,
        path: &str,
        version_id: i64,
        expected_hash: &str,
        expected_identity: Option<(&str, &str)>,
    ) -> Result<StandaloneSaveResult, String> {
        let _gate = edit_gate(state)?;
        let requested = crate::validated_shell_path(path)?;
        refuse_registered(state, &requested)?;
        let target = validated_edit_target(state, path)?;
        let bytes = read_version_in(&stores.versions, &target, version_id).map_err(|error| {
            format!(
                "Not put back: that previous version can't be used ({error}). Nothing was changed."
            )
        })?;
        put_back_bytes(
            state,
            stores,
            &target,
            bytes,
            expected_hash,
            expected_identity,
        )
    }

    /// The keys one file's records may be kept under: its drive's first,
    /// then the drive letter's an earlier Code Hangar used (every previous
    /// version an older Code Hangar kept is under that one).
    fn record_keys(target: &Path) -> Vec<String> {
        let mut keys = Vec::with_capacity(2);
        if let Ok(key) = key_text(target) {
            keys.push(key);
        }
        keys.push(legacy_key_text(target));
        keys
    }

    fn validated_keys(path: &str) -> Result<(PathBuf, Vec<String>), String> {
        let requested = crate::validated_shell_path(path)?;
        let keys = record_keys(&requested);
        Ok((requested, keys))
    }

    /// The verified bytes of one kept version, under whichever key has it.
    fn read_version_in(
        store: &VersionStore,
        target: &Path,
        version_id: i64,
    ) -> Result<Vec<u8>, String> {
        let mut last = None;
        for key in record_keys(target) {
            let versions = locked(store, &key)?;
            match versions.read_version(version_id) {
                Ok((_, bytes)) => return Ok(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => last = Some(error),
                Err(error) => return Err(error.to_string()),
            }
        }
        Err(last.map_or_else(
            || "that previous version is gone".to_string(),
            |error| error.to_string(),
        ))
    }

    fn version_from_entry(entry: crate::viewer_versions::VersionEntry) -> StandaloneVersion {
        StandaloneVersion {
            id: entry.id,
            created_at: entry.created_at,
            bytes: entry.bytes,
            blake3: entry.blake3,
            reason: entry.reason,
        }
    }

    /// The versions an older Code Hangar kept for one file, newest first.
    pub fn standalone_versions(
        state: &AppState,
        path: String,
    ) -> Result<Vec<StandaloneVersion>, String> {
        let store = VersionStore::new(versions_root(state)?);
        versions_in(&store, &path)
    }

    pub(crate) fn versions_in(
        store: &VersionStore,
        path: &str,
    ) -> Result<Vec<StandaloneVersion>, String> {
        let (_, keys) = validated_keys(path)?;
        let mut versions = Vec::new();
        for key in keys {
            let manifest = store.read(&key).map_err(|error| {
                format!("Code Hangar couldn't read the previous versions ({error}).")
            })?;
            versions.extend(
                manifest
                    .map(|manifest| manifest.versions)
                    .unwrap_or_default()
                    .into_iter()
                    .map(version_from_entry),
            );
        }
        versions.sort_by_key(|version| std::cmp::Reverse(version.id));
        Ok(versions)
    }

    fn locked<'a>(
        store: &'a VersionStore,
        key: &str,
    ) -> Result<crate::viewer_versions::FileVersions<'a>, String> {
        store
            .lock(key)
            .map_err(|error| format!("Code Hangar couldn't open the previous versions ({error})."))
    }

    /// What putting one older version back would change, against the file now.
    pub fn standalone_version_compare(
        state: &AppState,
        path: String,
        version_id: i64,
    ) -> Result<EditSnapshotComparison, String> {
        let store = VersionStore::new(versions_root(state)?);
        compare_in(&store, &path, version_id)
    }

    pub(crate) fn compare_in(
        store: &VersionStore,
        path: &str,
        version_id: i64,
    ) -> Result<EditSnapshotComparison, String> {
        let requested = crate::validated_shell_path(path)?;
        let previous = read_version_in(store, &requested, version_id).map_err(|error| {
            format!(
                "The previous version can't be used ({error}), so Code Hangar didn't compare it."
            )
        })?;
        compare_bytes(&requested, previous, version_id)
    }

    /// Delete one kept version, or all of them for this file. The version an
    /// unfinished save depends on is never deleted.
    pub fn standalone_version_delete(
        state: &AppState,
        path: String,
        version_id: Option<i64>,
    ) -> Result<u64, String> {
        let store = VersionStore::new(versions_root(state)?);
        delete_in(&store, &path, version_id)
    }

    pub(crate) fn delete_in(
        store: &VersionStore,
        path: &str,
        version_id: Option<i64>,
    ) -> Result<u64, String> {
        let (_, keys) = validated_keys(path)?;
        let mut deleted = 0;
        for key in keys {
            let versions = locked(store, &key)?;
            deleted += versions.delete(version_id).map_err(|error| {
                format!("Code Hangar couldn't delete the previous version ({error}).")
            })?;
            if version_id.is_some() && deleted > 0 {
                break;
            }
        }
        Ok(deleted)
    }

    /// "Keep the file as it is": forget an unfinished save. Its old copy (or
    /// the version an older Code Hangar kept) stays. The record kept under
    /// the file's drive is the one the Viewer shows first; without one, the
    /// record an earlier Code Hangar kept under the drive letter.
    pub fn standalone_interrupted_keep(state: &AppState, path: String) -> Result<(), String> {
        let store = VersionStore::new(versions_root(state)?);
        interrupted_keep_in(&store, &path)
    }

    pub(crate) fn interrupted_keep_in(store: &VersionStore, path: &str) -> Result<(), String> {
        let (requested, keys) = validated_keys(path)?;
        for key in keys {
            let versions = locked(store, &key)?;
            let pending = versions
                .manifest()
                .map_err(|error| {
                    format!("Code Hangar couldn't read its record of this save ({error}).")
                })?
                .and_then(|manifest| manifest.pending);
            let Some(pending) = pending else {
                continue;
            };
            // The file holds neither side of the save: a temporary copy of the
            // text from before joins the chain instead of being deleted.
            return settle_with(&versions, &pending, &requested, store.data_dir(), false).map_err(
                |error| format!("Code Hangar couldn't update its record of this save ({error})."),
            );
        }
        Ok(())
    }

    pub fn standalone_versions_summary(
        state: &AppState,
    ) -> Result<StandaloneVersionsSummary, String> {
        let store = VersionStore::new(versions_root(state)?);
        Ok(summary_in(&store))
    }

    pub(crate) fn summary_in(store: &VersionStore) -> StandaloneVersionsSummary {
        let mut summary = store.summary();
        // A journal whose file already holds one side of its save is settled
        // here, so it isn't listed (and kept from clean-up) forever. One kept
        // under a drive is settled only against a file on that drive.
        let mut settled_any = false;
        for entry in &summary.interrupted {
            if let Ok(requested) = crate::validated_shell_path(&entry.path) {
                if settle_pending(store, &entry.key, &requested) {
                    settled_any = true;
                }
            }
        }
        if settled_any {
            summary = store.summary();
        }
        StandaloneVersionsSummary {
            files: summary.files,
            versions: summary.versions,
            bytes: summary.bytes,
            interrupted: summary
                .interrupted
                .into_iter()
                .map(|entry| StandaloneInterruptedFile {
                    name: name_of(&entry.path),
                    path: entry.path,
                    started_at: entry.started_at,
                })
                .collect(),
        }
    }

    pub fn standalone_versions_erase_all(state: &AppState) -> Result<u64, String> {
        let store = VersionStore::new(versions_root(state)?);
        store.erase_all().map_err(|error| {
            format!("Code Hangar couldn't delete the previous versions ({error}).")
        })
    }

    fn selected_version_entries(
        manifests: &[Option<crate::viewer_versions::Manifest>],
        version_id: Option<i64>,
    ) -> Vec<&crate::viewer_versions::VersionEntry> {
        let mut selected = Vec::new();
        for manifest in manifests.iter().flatten() {
            let pending_id = manifest
                .pending
                .as_ref()
                .and_then(|pending| pending.version_id);
            let here = manifest
                .versions
                .iter()
                .filter(|entry| {
                    version_id.is_none_or(|id| id == entry.id) && pending_id != Some(entry.id)
                })
                .collect::<Vec<_>>();
            if version_id.is_some() && !here.is_empty() {
                return here;
            }
            selected.extend(here);
        }
        selected
    }

    fn checked_removal_store_paths(stores: &ViewerStores) -> Result<(), String> {
        #[cfg(windows)]
        crate::validate_external_local_drive(&stores.data_dir)?;
        hangar_fs::validate_local_scan_root(&stores.data_dir).map_err(|_| {
            "Code Hangar's Viewer data folder is no longer a direct local folder. Nothing was deleted."
                .to_string()
        })?;
        for folder in [
            stores
                .data_dir
                .join(crate::start_over::VIEWER_VERSIONS_FOLDER),
            stores.data_dir.join(DRAFTS_FOLDER),
        ] {
            match std::fs::symlink_metadata(&folder) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    return Err(
                        "Code Hangar couldn't check a Viewer records folder. Nothing was deleted."
                            .into(),
                    );
                }
                Ok(_) => {
                    hangar_fs::validate_local_scan_root(&folder).map_err(|_| {
                        "A Viewer records folder is linked or online-only. Nothing was deleted."
                            .to_string()
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Facts for a native Windows confirmation. The webview supplies only the
    /// request; records, counts, paths and digest are read from local stores.
    pub fn standalone_removal_facts(
        state: &AppState,
        request: StandaloneRemovalRequest,
    ) -> Result<StandaloneRemovalFacts, String> {
        let stores = ViewerStores::for_state(state)?;
        checked_removal_store_paths(&stores)?;
        let (snapshot, display_path, files, items, bytes, includes_older_copy, sample_paths) =
            match &request {
                StandaloneRemovalRequest::Version { path, version_id } => {
                    let (target, keys) = validated_keys(path)?;
                    let manifests = keys
                        .iter()
                        .map(|key| stores.versions.read(key))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|error| {
                            format!("Code Hangar couldn't read the previous versions ({error}).")
                        })?;
                    let files =
                        stores
                            .versions
                            .removal_proofs(&keys, &manifests)
                            .map_err(|error| {
                                format!(
                                "Code Hangar couldn't prove the previous-version files ({error})."
                            )
                            })?;
                    let selected = selected_version_entries(&manifests, *version_id);
                    let items = selected.len() as u64;
                    let bytes = selected.iter().map(|entry| entry.bytes).sum();
                    let shown = display_text(&target);
                    (
                        StandaloneRemovalSnapshot::Versions {
                            keys,
                            manifests,
                            files,
                            version_id: *version_id,
                        },
                        Some(shown.clone()),
                        u64::from(items > 0),
                        items,
                        bytes,
                        false,
                        vec![shown],
                    )
                }
                StandaloneRemovalRequest::AllVersions => {
                    let selected = stores.versions.erase_snapshot().map_err(|error| {
                        format!("Code Hangar couldn't check previous versions ({error}).")
                    })?;
                    let files = selected.records.len() as u64;
                    let items = selected
                        .records
                        .iter()
                        .map(|record| record.manifest.versions.len() as u64)
                        .sum();
                    let bytes = selected
                        .records
                        .iter()
                        .flat_map(|record| &record.manifest.versions)
                        .map(|entry| entry.bytes)
                        .sum();
                    let sample_paths = selected
                        .records
                        .iter()
                        .take(5)
                        .map(|record| {
                            record
                                .manifest
                                .shown_path
                                .clone()
                                .unwrap_or_else(|| record.manifest.path.clone())
                        })
                        .collect();
                    (
                        StandaloneRemovalSnapshot::AllVersions(selected),
                        None,
                        files,
                        items,
                        bytes,
                        false,
                        sample_paths,
                    )
                }
                StandaloneRemovalRequest::Draft { path } => {
                    let keys = draft_keys(path)?;
                    let shown = display_text(&keys.target);
                    let Ok(key) = keys.by_drive else {
                        return empty_removal_facts(request, Some(shown));
                    };
                    let current = stores.drafts.read(&key).map_err(draft_read_failed)?;
                    let Some(current) = current else {
                        return empty_removal_facts(request, Some(shown));
                    };
                    let older = match &current.copied_from {
                        Some(from) => stores.drafts.read(&from.key).map_err(draft_read_failed)?,
                        None => None,
                    };
                    let current_file = stores
                        .drafts
                        .proof_matching(&key, Some(&current))
                        .map_err(draft_read_failed)?;
                    let older_file = current
                        .copied_from
                        .as_ref()
                        .map(|from| {
                            stores
                                .drafts
                                .proof_matching(&from.key, older.as_ref())
                                .map_err(draft_read_failed)
                        })
                        .transpose()?;
                    let includes_older_copy = current
                        .copied_from
                        .as_ref()
                        .zip(older.as_ref())
                        .is_some_and(|(from, older)| from.names(older));
                    let bytes = current.text.len() as u64
                        + older
                            .as_ref()
                            .filter(|_| includes_older_copy)
                            .map_or(0, |older| older.text.len() as u64);
                    (
                        StandaloneRemovalSnapshot::Draft {
                            key,
                            current,
                            current_file,
                            older: older.map(Box::new),
                            older_file,
                        },
                        Some(shown.clone()),
                        1,
                        1 + u64::from(includes_older_copy),
                        bytes,
                        includes_older_copy,
                        vec![shown],
                    )
                }
                StandaloneRemovalRequest::OlderDraft { path } => {
                    let keys = draft_keys(path)?;
                    let shown = display_text(&keys.target);
                    let current = stores
                        .drafts
                        .read(&keys.by_letter)
                        .map_err(draft_read_failed)?;
                    let Some(current) = current else {
                        return empty_removal_facts(request, Some(shown));
                    };
                    let current_file = stores
                        .drafts
                        .proof_matching(&keys.by_letter, Some(&current))
                        .map_err(draft_read_failed)?;
                    let bytes = current.text.len() as u64;
                    (
                        StandaloneRemovalSnapshot::OlderDraft {
                            key: keys.by_letter,
                            current,
                            current_file,
                        },
                        Some(shown.clone()),
                        1,
                        1,
                        bytes,
                        false,
                        vec![shown],
                    )
                }
            };
        let digest = removal_digest(&request, &snapshot)?;
        Ok(StandaloneRemovalFacts {
            request,
            display_path,
            files,
            items,
            bytes,
            digest,
            includes_older_copy,
            sample_paths,
            snapshot,
        })
    }

    fn empty_removal_facts(
        request: StandaloneRemovalRequest,
        display_path: Option<String>,
    ) -> Result<StandaloneRemovalFacts, String> {
        let snapshot = StandaloneRemovalSnapshot::Nothing;
        let digest = removal_digest(&request, &snapshot)?;
        Ok(StandaloneRemovalFacts {
            request,
            display_path,
            files: 0,
            items: 0,
            bytes: 0,
            digest,
            includes_older_copy: false,
            sample_paths: Vec::new(),
            snapshot,
        })
    }

    fn removal_digest(
        request: &StandaloneRemovalRequest,
        snapshot: &StandaloneRemovalSnapshot,
    ) -> Result<String, String> {
        let bytes = serde_json::to_vec(&(request, snapshot))
            .map_err(|_| "Code Hangar couldn't check the selected Viewer records.".to_string())?;
        Ok(blake3::hash(&bytes).to_hex().to_string())
    }

    /// Use only the backend snapshot that the native question displayed. Each
    /// store compares it again under its own deletion lock after native confirmation.
    pub fn standalone_removal_apply(
        state: &AppState,
        facts: StandaloneRemovalFacts,
    ) -> Result<u64, String> {
        if facts.items == 0 {
            return Ok(0);
        }
        let stores = ViewerStores::for_state(state)?;
        checked_removal_store_paths(&stores)?;
        match facts.snapshot {
            StandaloneRemovalSnapshot::Nothing => Ok(0),
            StandaloneRemovalSnapshot::Versions {
                keys,
                manifests,
                files,
                version_id,
            } => stores
                .versions
                .delete_if_snapshots(&keys, &manifests, &files, version_id)
                .map_err(|error| format!("Previous versions changed or could not be deleted ({error}). Review them again.")),
            StandaloneRemovalSnapshot::AllVersions(snapshot) => stores
                .versions
                .erase_all_if_snapshot(&snapshot)
                .map_err(|error| format!("Previous versions changed or could not be deleted ({error}). Review them again.")),
            StandaloneRemovalSnapshot::Draft { key, current, current_file, older, older_file } => stores
                .drafts
                .discard_if_unchanged(&key, &current, older.as_deref(), &current_file, older_file.as_ref(), true)
                .map(u64::from)
                .map_err(|error| format!("The draft changed or could not be deleted ({error}). Review it again.")),
            StandaloneRemovalSnapshot::OlderDraft { key, current, current_file } => stores
                .drafts
                .discard_if_unchanged(&key, &current, None, &current_file, None, false)
                .map(u64::from)
                .map_err(|error| format!("The older draft changed or could not be deleted ({error}). Review it again.")),
        }
    }
}

#[cfg(test)]
#[path = "standalone_doc_tests.rs"]
mod tests;
