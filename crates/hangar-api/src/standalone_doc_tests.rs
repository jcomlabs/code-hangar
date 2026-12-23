//! Tests for the Viewer's database-free reading, listing, links and editing.

use super::*;
use crate::{AppState, DbSlot};
use hangar_core::PreviewPolicy;
use std::sync::Arc;

#[cfg(feature = "mutation")]
fn state_with_data_dir(dir: &Path) -> AppState {
    AppState {
        db_path: dir.join("codehangar.sqlite3"),
        ..AppState::memory().unwrap()
    }
}

#[cfg(feature = "mutation")]
mod native_removal_tests {
    use super::*;
    use crate::viewer_versions::{DraftStore, VersionStore, DRAFTS_FOLDER, REASON_BEFORE_EDIT};

    fn drafts(state: &AppState) -> DraftStore {
        DraftStore::new(state.db_path().parent().unwrap().join(DRAFTS_FOLDER))
    }

    #[test]
    fn native_version_removal_rechecks_exact_records_and_keeps_unfinished_saves() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());
        let file = temp.path().join("viewer.md");
        let pending_file = temp.path().join("unfinished.md");
        std::fs::write(&file, "current\n").unwrap();
        std::fs::write(&pending_file, "current\n").unwrap();
        let store = VersionStore::new(versions_root(&state).unwrap());
        let key = legacy_key_text(&file);
        let first = store
            .lock(&key)
            .unwrap()
            .keep(b"first\n", &hash(b"first\n"), REASON_BEFORE_EDIT)
            .unwrap();
        let stale = standalone_removal_facts(
            &state,
            StandaloneRemovalRequest::Version {
                path: text(&file),
                version_id: Some(first.id),
            },
        )
        .unwrap();
        assert_eq!((stale.files, stale.items, stale.bytes), (1, 1, 6));
        store
            .lock(&key)
            .unwrap()
            .keep(b"second\n", &hash(b"second\n"), REASON_BEFORE_EDIT)
            .unwrap();
        assert!(standalone_removal_apply(&state, stale).is_err());
        assert_eq!(standalone_versions(&state, text(&file)).unwrap().len(), 2);

        let fresh = standalone_removal_facts(
            &state,
            StandaloneRemovalRequest::Version {
                path: text(&file),
                version_id: Some(first.id),
            },
        )
        .unwrap();
        assert_eq!(standalone_removal_apply(&state, fresh).unwrap(), 1);
        assert_eq!(standalone_versions(&state, text(&file)).unwrap().len(), 1);

        let pending_key = legacy_key_text(&pending_file);
        let pending = {
            let versions = store.lock(&pending_key).unwrap();
            let copy = versions
                .keep(b"before\n", &hash(b"before\n"), REASON_BEFORE_EDIT)
                .unwrap();
            versions
                .mark_pending(copy.id, &hash(b"before\n"), &hash(b"current\n"))
                .unwrap();
            copy
        };
        let global =
            standalone_removal_facts(&state, StandaloneRemovalRequest::AllVersions).unwrap();
        assert_eq!((global.files, global.items), (1, 1));
        store
            .lock(&key)
            .unwrap()
            .keep(b"third\n", &hash(b"third\n"), REASON_BEFORE_EDIT)
            .unwrap();
        assert!(standalone_removal_apply(&state, global).is_err());
        assert_eq!(standalone_versions(&state, text(&file)).unwrap().len(), 2);

        let global =
            standalone_removal_facts(&state, StandaloneRemovalRequest::AllVersions).unwrap();
        assert_eq!((global.files, global.items), (1, 2));
        assert_eq!(standalone_removal_apply(&state, global).unwrap(), 2);
        assert!(standalone_versions(&state, text(&file)).unwrap().is_empty());
        assert_eq!(
            standalone_versions(&state, text(&pending_file)).unwrap()[0].id,
            pending.id
        );
    }

    #[test]
    fn native_draft_removal_rechecks_text_and_discloses_copied_older_draft() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());
        let file = temp.path().join("viewer.md");
        std::fs::write(&file, "file\n").unwrap();
        standalone_draft_save(&state, text(&file), hash(b"file\n"), "one\n".into()).unwrap();
        let stale = standalone_removal_facts(
            &state,
            StandaloneRemovalRequest::Draft { path: text(&file) },
        )
        .unwrap();
        assert_eq!((stale.items, stale.bytes), (1, 4));
        standalone_draft_save(&state, text(&file), hash(b"file\n"), "two\n".into()).unwrap();
        assert!(standalone_removal_apply(&state, stale).is_err());
        assert_eq!(
            standalone_draft_read(&state, text(&file))
                .unwrap()
                .unwrap()
                .text,
            "two\n"
        );
        let fresh = standalone_removal_facts(
            &state,
            StandaloneRemovalRequest::Draft { path: text(&file) },
        )
        .unwrap();
        assert_eq!(standalone_removal_apply(&state, fresh).unwrap(), 1);
        assert!(standalone_draft_read(&state, text(&file))
            .unwrap()
            .is_none());

        let letter_key = legacy_key_text(&file);
        let drive_key = key_text(&file).unwrap();
        let store = drafts(&state);
        store
            .save(&letter_key, &hash(b"file\n"), "older\n")
            .unwrap();
        let stale_older = standalone_removal_facts(
            &state,
            StandaloneRemovalRequest::OlderDraft { path: text(&file) },
        )
        .unwrap();
        store
            .save(&letter_key, &hash(b"file\n"), "changed\n")
            .unwrap();
        assert!(standalone_removal_apply(&state, stale_older).is_err());
        assert_eq!(store.read(&letter_key).unwrap().unwrap().text, "changed\n");

        let copied = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
        assert_eq!(copied.text, "changed\n");
        let pair = standalone_removal_facts(
            &state,
            StandaloneRemovalRequest::Draft { path: text(&file) },
        )
        .unwrap();
        assert_eq!(pair.items, 2);
        assert!(pair.includes_older_copy);
        assert_eq!(standalone_removal_apply(&state, pair).unwrap(), 1);
        assert!(store.read(&letter_key).unwrap().is_none());
        assert!(store.read(&drive_key).unwrap().is_none());
    }
}

/// A state whose project list is still opening: nothing can use the database.
fn starting_state(dir: &Path) -> AppState {
    AppState {
        db: Arc::new(DbSlot::starting("Opening your project list…")),
        db_path: dir.join("codehangar.sqlite3"),
        ..AppState::memory().unwrap()
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[cfg(windows)]
fn junction(target: &Path, link: &Path) -> bool {
    use std::process::{Command, Stdio};
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return true;
    }
    Command::new("cmd.exe")
        .arg("/d")
        .arg("/c")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

// --- encodings and line endings -------------------------------------------------

#[test]
fn encodings_are_named_the_way_the_reader_and_editor_share_them() {
    assert_eq!(detect_encoding(b"plain", true), "utf-8");
    assert_eq!(detect_encoding(b"\xEF\xBB\xBFwith bom", true), "utf-8-bom");
    assert_eq!(detect_encoding(b"\xFF\xFEh\x00i\x00", true), "utf-16le");
    assert_eq!(detect_encoding(b"\xFE\xFF\x00h\x00i", true), "utf-16be");
    assert_eq!(
        detect_encoding("Gr\u{f6}\u{df}enangabe".as_bytes(), true),
        "utf-8"
    );
    // A legacy file is named after this PC's own code page (windows-1252 on a
    // Western European PC).
    let ansi = hangar_db::ansi_encoding_name();
    assert_eq!(detect_encoding(b"Gr\xF6\xDFenangabe", true), ansi);
    let mut mixed = "caf\u{e9} and ".as_bytes().to_vec();
    mixed.push(0xE7);
    assert_eq!(detect_encoding(&mixed, true), "not-utf-8");
    // A read cut in the middle of the last character is still UTF-8.
    let cut = &"a\u{e9}".as_bytes()[..2];
    assert_eq!(detect_encoding(cut, false), "utf-8");
    assert_eq!(detect_encoding(cut, true), ansi);
}

#[test]
fn line_endings_are_counted_by_kind() {
    let endings = count_line_endings(b"a\r\nb\nc\rd\r\n");
    assert_eq!((endings.crlf, endings.lf, endings.cr), (2, 1, 1));
}

// --- opening a file ---------------------------------------------------------------

#[test]
fn a_file_opens_with_no_database_at_all() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("notes.md");
    std::fs::write(&file, "# Notes\r\n\r\nPlain text.\r\n").unwrap();
    let state = starting_state(temp.path());
    let document =
        standalone_open(&state, text(&file), PreviewMode::Source, false).expect("DB-free open");
    assert_eq!(document.preview.state, PreviewState::Ready);
    assert_eq!(document.preview.project_id, -1);
    assert_eq!(document.preview.node_id, -1);
    assert_eq!(
        document.content_hash.as_deref(),
        Some(hash(b"# Notes\r\n\r\nPlain text.\r\n").as_str())
    );
    assert_eq!(document.facts.encoding.as_deref(), Some("utf-8"));
    assert_eq!(
        document.facts.line_endings.as_ref().map(|e| e.crlf),
        Some(3)
    );
    assert_eq!(document.facts.other_names, 0);
    assert!(!document.facts.read_only_attribute);
    if cfg!(feature = "mutation") {
        assert!(document.editable, "{:?}", document.not_editable_reason);
    } else {
        assert_eq!(document.not_editable_reason.as_deref(), Some(EDIT_EDITION));
    }
    assert!(document.interrupted_save.is_none());
    // The first frame never offers editing: the check isn't done yet.
    let first = standalone_open(&state, text(&file), PreviewMode::Source, true).unwrap();
    assert!(!first.editable);
    assert!(first.content_hash.is_none());
    // A folder is listed, not opened.
    assert_eq!(
        standalone_open(&state, text(temp.path()), PreviewMode::Source, false).unwrap_err(),
        FOLDER_NOT_A_FILE
    );
}

/// Two spellings of one file (a folder that doesn't tell letter case apart)
/// give one identity, read from the opened handle: the Viewer shows one tab.
/// The draft key agrees: both spellings keep one draft.
#[cfg(windows)]
#[test]
fn two_spellings_of_one_file_have_one_identity() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("Docs");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("Notes.md");
    std::fs::write(&file, "# Notes\n\n## Setup\n").unwrap();
    let respelled = temp.path().join("DOCS").join("notes.MD");
    if std::fs::read_to_string(&respelled).ok().as_deref() != Some("# Notes\n\n## Setup\n") {
        // This temp folder tells case apart: nothing to test here.
        return;
    }
    let state = starting_state(temp.path());
    let open = |path: &Path, first_frame: bool| {
        standalone_open(&state, text(path), PreviewMode::Source, first_frame)
            .unwrap()
            .identity
            .expect("an identity for a file that is shown")
    };
    let exact = open(&file, false);
    assert_eq!(open(&respelled, false), exact);
    // The first frame carries it too, so the tab merges as early as it can.
    assert_eq!(open(&respelled, true), exact);
    // The final path has each name as it is on disk, without `\\?\`.
    assert!(
        exact.final_path.ends_with(r"\Docs\Notes.md"),
        "{}",
        exact.final_path
    );
    assert!(!exact.final_path.starts_with(r"\\?\"));
    assert!(!exact.volume_serial.is_empty() && !exact.file_id.is_empty());
    // The folder doesn't tell case apart, and the identity says so: the draft
    // key folds case here too, so the Viewer treats the spellings as maybe one.
    assert!(!exact.case_sensitive_folder);
    assert!(!keys_keep_letter_case(&file));
    assert_eq!(exact.case_sensitive_folder, identity_case_sensitive(&file));
    // A link spelled another way names the same file.
    let link =
        standalone_resolve_link(text(&folder), text(&file), "NOTES.md#setup".into()).unwrap();
    assert_eq!(link.identity.as_ref(), Some(&exact));
    // A folder and a fragment of the same document carry none.
    assert!(
        standalone_resolve_link(text(&folder), text(&file), "#setup".into())
            .unwrap()
            .identity
            .is_none()
    );
    // Another file is another identity.
    let other = folder.join("other.md");
    std::fs::write(&other, "# Other\n").unwrap();
    assert_ne!(open(&other, false), exact);
    #[cfg(feature = "mutation")]
    {
        use crate::viewer_versions::path_key;
        assert_eq!(
            path_key(&key_text(&file).unwrap()),
            path_key(&key_text(&respelled).unwrap())
        );
    }
}

/// In a folder that tells letter case apart, `Notes.md` and `notes.md` are two
/// files with two identities (and two draft keys). Needs a folder Windows can
/// make case-sensitive (fsutil); skipped where it can't.
#[cfg(windows)]
#[test]
fn two_files_that_differ_only_in_case_have_two_identities() {
    use std::process::{Command, Stdio};
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("cs");
    std::fs::create_dir_all(&folder).unwrap();
    let made = Command::new("fsutil.exe")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&folder)
        .arg("enable")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        eprintln!("skipped: this folder can't be made case-sensitive here");
        return;
    }
    let upper = folder.join("Notes.md");
    let lower = folder.join("notes.md");
    std::fs::write(&upper, "upper\n").unwrap();
    std::fs::write(&lower, "lower\n").unwrap();
    if std::fs::read_to_string(&upper).unwrap() != "upper\n" {
        return;
    }
    let state = starting_state(temp.path());
    let identity = |path: &Path| {
        standalone_open(&state, text(path), PreviewMode::Source, false)
            .unwrap()
            .identity
            .expect("an identity for a file that is shown")
    };
    let (a, b) = (identity(&upper), identity(&lower));
    assert_ne!(a, b);
    assert_ne!(a.file_id, b.file_id);
    assert!(a.final_path.ends_with(r"\cs\Notes.md"), "{}", a.final_path);
    assert!(b.final_path.ends_with(r"\cs\notes.md"), "{}", b.final_path);
    // The folder SAID it tells case apart: the identity says so, and the
    // draft key keeps letter case there too, so two tabs the Viewer lets
    // edit never share a kept draft.
    assert_eq!(a.case_sensitive_folder, identity_case_sensitive(&upper));
    assert_eq!(b.case_sensitive_folder, identity_case_sensitive(&lower));
    assert!(!a.case_sensitive_folder || keys_keep_letter_case(&upper));
    assert!(!b.case_sensitive_folder || keys_keep_letter_case(&lower));
    #[cfg(feature = "mutation")]
    {
        use crate::viewer_versions::path_key;
        assert!(a.case_sensitive_folder && b.case_sensitive_folder);
        assert_ne!(
            path_key(&key_text(&upper).unwrap()),
            path_key(&key_text(&lower).unwrap())
        );
    }
}

/// A `\\` path whose folders can't say whether they tell letter case apart
/// (as a WSL or Linux share can't): the kept-draft key still keeps letter
/// case, so two files there never share a draft (unchanged, so no stored
/// draft is orphaned), but the identity does NOT claim a case-sensitive
/// folder: the Viewer treats two tabs whose paths differ only in case as
/// maybe one file and blocks edits in the second, the safe side. Uses a
/// device path that names nothing, so nothing is ever looked up on a network.
#[cfg(all(windows, feature = "mutation"))]
#[test]
fn a_share_that_cannot_say_keeps_exact_keys_but_never_claims_two_files() {
    let unknown = Path::new(r"\\.\code-hangar-no-such-device\share\Notes.md");
    assert!(keys_keep_letter_case(unknown), "the draft key is unchanged");
    assert!(!crate::inplace_write::case_sensitivity_known(unknown));
    assert!(
        !identity_case_sensitive(unknown),
        "unknown is never reported as case-sensitive"
    );
    // A local folder that says it doesn't: neither.
    let temp = tempfile::tempdir().unwrap();
    let local = temp.path().join("Notes.md");
    assert!(!keys_keep_letter_case(&local));
    assert!(!identity_case_sensitive(&local));
}

#[test]
fn private_files_use_the_default_policy_even_when_reveal_and_relax_are_on() {
    let temp = tempfile::tempdir().unwrap();
    let relaxed = Some(PreviewPolicy {
        allow_sensitive_reveal: true,
        relax_non_strong_protected_preview: true,
    });
    for name in [".env", "api-token.txt"] {
        let file = temp.path().join(name);
        std::fs::write(&file, "API_KEY=do-not-show\n").unwrap();
        for first_frame in [true, false] {
            let direct = if first_frame {
                crate::open_local_file_preview(text(&file), PreviewMode::Source, relaxed.clone())
            } else {
                crate::open_local_file_preview_full(
                    text(&file),
                    PreviewMode::Source,
                    relaxed.clone(),
                )
            }
            .unwrap()
            .unwrap();
            assert_eq!(direct.preview.state, PreviewState::Blocked, "{name}");
            assert!(direct.preview.source.is_none(), "{name}");
            assert!(!direct.preview.was_revealed, "{name}");
        }
        let state = starting_state(temp.path());
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        assert_eq!(document.preview.state, PreviewState::Blocked, "{name}");
        assert!(document.preview.source.is_none());
        assert!(document.content_hash.is_none());
        assert!(!document.editable);
    }
}

#[test]
fn a_file_below_ssh_stays_protected_by_its_full_path() {
    let temp = tempfile::tempdir().unwrap();
    let ssh = temp.path().join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    let file = ssh.join("innocent.md");
    std::fs::write(&file, "# secret\n").unwrap();
    let state = starting_state(temp.path());
    let document = standalone_open(&state, text(&file), PreviewMode::Rendered, false).unwrap();
    assert_eq!(document.preview.state, PreviewState::Blocked);
    assert!(document.preview.rendered_html.is_none());
    assert_eq!(
        document.not_editable_reason.as_deref(),
        Some(if cfg!(feature = "mutation") {
            EDIT_PRIVATE
        } else {
            EDIT_EDITION
        })
    );
    assert_eq!(
        standalone_list_folder(text(&ssh), None).unwrap_err(),
        FOLDER_NEVER_SHOWN
    );
}

#[cfg(windows)]
#[test]
fn a_file_below_a_junction_is_neither_shown_nor_listed() {
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    let root = temp.path().join("root");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(real.join("inside.md"), "# behind a junction\n").unwrap();
    let linked = root.join("linked");
    if !junction(&real, &linked) {
        return;
    }
    let state = starting_state(temp.path());
    let document = standalone_open(
        &state,
        text(&linked.join("inside.md")),
        PreviewMode::Rendered,
        false,
    )
    .unwrap();
    assert_eq!(document.preview.state, PreviewState::Blocked);
    assert!(document.preview.rendered_html.is_none());
    assert!(!document.editable);

    let listing = standalone_list_folder(text(&root), None).unwrap();
    let row = listing
        .entries
        .iter()
        .find(|entry| entry.name == "linked")
        .expect("link row");
    assert_eq!(row.kind, "link");
    assert!(!row.expandable && !row.openable);
    assert_eq!(row.reason.as_deref(), Some(ROW_LINK));
    assert!(standalone_list_folder(text(&root), Some("linked".to_string())).is_err());
    assert_eq!(
        standalone_resolve_link(
            text(&root),
            text(&root.join("a.md")),
            "linked/inside.md".to_string()
        )
        .unwrap_err(),
        LINK_OUTSIDE
    );
    std::fs::remove_dir(&linked).unwrap();
}

// --- listing a folder -------------------------------------------------------------

#[test]
fn a_subfolder_that_is_one_of_your_projects_says_so_and_no_other_folder_does() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(root.join("loose-note.md"), "# Loose\n").unwrap();
    std::fs::create_dir_all(root.join("m1")).unwrap();
    std::fs::write(root.join("m1").join("README.md"), "# M1\n").unwrap();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::fs::write(root.join("outside").join("shared.bin"), [0u8, 1]).unwrap();
    let state = AppState::memory().unwrap();
    crate::roots_add(&state, text(&root.join("m1"))).unwrap();

    let listing = standalone_list_folder_in(&state, text(root), None).unwrap();
    let row = |name: &str| {
        listing
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(row("m1").reason.as_deref(), Some(ROW_IN_PROJECT));
    assert!(!row("m1").expandable);
    // A folder that holds only a file that isn't text is a plain folder.
    assert_eq!(row("outside").reason, None);
    assert!(row("outside").expandable);
    assert!(row("loose-note.md").openable);

    // Listed from inside the project, nothing is marked.
    let inside = standalone_list_folder_in(&state, text(&root.join("m1")), None).unwrap();
    assert!(inside.entries.iter().all(|entry| entry.reason.is_none()));
    // Without the project list, the listing is the plain one.
    let starting = starting_state(root);
    let plain = standalone_list_folder_in(&starting, text(root), None).unwrap();
    assert!(plain.entries.iter().all(|entry| entry.reason.is_none()));
}

#[test]
fn a_folder_is_listed_one_level_at_a_time() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(root.join("README.md"), "# Read me\n").unwrap();
    std::fs::write(root.join("notes.txt"), "notes\n").unwrap();
    std::fs::write(root.join("rules.mdc"), "rule\n").unwrap();
    std::fs::write(root.join("photo.png"), [0u8, 1, 2]).unwrap();
    std::fs::write(root.join("secrets.md"), "hidden\n").unwrap();
    std::fs::create_dir_all(root.join("docs").join("deeper")).unwrap();
    std::fs::write(root.join("docs").join("guide.md"), "# Guide\n").unwrap();
    std::fs::write(root.join("docs").join("deeper").join("far.md"), "# Far\n").unwrap();
    std::fs::create_dir_all(root.join(".ssh")).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::create_dir_all(root.join("node_modules")).unwrap();

    let listing = standalone_list_folder(text(root), None).unwrap();
    let names = listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    // Folders first, then files in natural order; nothing from inside docs.
    assert_eq!(
        names,
        [
            ".git",
            ".ssh",
            "docs",
            "node_modules",
            "notes.txt",
            "README.md",
            "rules.mdc",
            "secrets.md"
        ]
    );
    assert_eq!(listing.hidden_count, 1);
    assert!(!listing.truncated);
    assert_eq!(listing.relative_path, "");
    let row = |name: &str| {
        listing
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap()
    };
    assert!(row("docs").expandable);
    assert_eq!(row(".ssh").reason.as_deref(), Some(ROW_NEVER_SHOWN));
    assert!(!row(".ssh").expandable);
    assert_eq!(row(".git").reason.as_deref(), Some(ROW_TOOL_FOLDER));
    assert_eq!(row("node_modules").reason.as_deref(), Some(ROW_TOOL_FOLDER));
    assert!(row("README.md").openable && row("README.md").markdown);
    assert_eq!(row("README.md").context_priority, Some(-100));
    assert!(row("rules.mdc").markdown);
    assert!(!row("notes.txt").markdown && row("notes.txt").openable);
    assert_eq!(row("secrets.md").reason.as_deref(), Some(ROW_PRIVATE));
    assert!(!row("secrets.md").openable);

    let docs = standalone_list_folder(text(root), Some("docs".to_string())).unwrap();
    assert_eq!(docs.relative_path, "docs");
    let names = docs
        .entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry.relative_path.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [("deeper", "docs/deeper"), ("guide.md", "docs/guide.md")]
    );

    assert_eq!(
        standalone_list_folder(text(root), Some("../elsewhere".to_string())).unwrap_err(),
        FOLDER_OUTSIDE
    );
    assert_eq!(
        standalone_list_folder(text(root), Some("C:/Windows".to_string())).unwrap_err(),
        FOLDER_OUTSIDE
    );
    assert_eq!(
        standalone_list_folder(text(root), Some(".ssh".to_string())).unwrap_err(),
        FOLDER_NEVER_SHOWN
    );
    assert_eq!(
        standalone_list_folder(text(root), Some("node_modules".to_string())).unwrap_err(),
        FOLDER_TOOL_NOT_LISTED
    );
}

#[test]
fn a_large_folder_is_listed_up_to_two_thousand_entries() {
    let temp = tempfile::tempdir().unwrap();
    for index in 0..(MAX_LISTED_ENTRIES + 5) {
        std::fs::write(temp.path().join(format!("note-{index}.md")), "x").unwrap();
    }
    let listing = standalone_list_folder(text(temp.path()), None).unwrap();
    assert_eq!(listing.entries.len(), MAX_LISTED_ENTRIES);
    assert!(listing.truncated);
    assert_eq!(listing.entries[0].name, "note-0.md");
    assert_eq!(listing.entries[2].name, "note-2.md");
}

// --- links ------------------------------------------------------------------------

#[test]
fn links_resolve_only_inside_the_opened_folder() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let docs = root.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(root.join("README.md"), "# Root\n").unwrap();
    std::fs::write(docs.join("a.md"), "# A\n").unwrap();
    std::fs::write(docs.join("b.md"), "# B\n").unwrap();
    std::fs::write(docs.join("my notes.md"), "# Notes\n").unwrap();
    std::fs::write(temp.path().join("outside.md"), "# Outside\n").unwrap();
    let from = text(&docs.join("a.md"));
    let resolve =
        |target: &str| standalone_resolve_link(text(&root), from.clone(), target.to_string());

    let sibling = resolve("b.md").unwrap();
    assert_eq!(sibling.kind, "file");
    assert_eq!(sibling.relative_path, "docs/b.md");
    assert_eq!(PathBuf::from(&sibling.path), docs.join("b.md"));
    assert_eq!(
        resolve("./b.md#setup").unwrap().fragment.as_deref(),
        Some("setup")
    );
    assert_eq!(resolve("../README.md").unwrap().relative_path, "README.md");
    assert_eq!(resolve("/README.md").unwrap().relative_path, "README.md");
    assert_eq!(
        resolve("my%20notes.md").unwrap().relative_path,
        "docs/my notes.md"
    );
    assert_eq!(resolve("..").unwrap().kind, "folder");
    let fragment = resolve("#top").unwrap();
    assert_eq!(
        (fragment.kind.as_str(), fragment.fragment.as_deref()),
        ("fragment", Some("top"))
    );

    for escape in [
        "../../outside.md",
        "..%2F..%2Foutside.md",
        "C:/Windows/win.ini",
        "c:outside.md",
        "https://example.com/a.md",
        "file:///C:/Windows/win.ini",
        r"\\server\share\a.md",
        "//server/share/a.md",
        "b.md:secret",
    ] {
        assert_eq!(resolve(escape).unwrap_err(), LINK_OUTSIDE, "{escape}");
    }
    assert_eq!(
        resolve("nope.md").unwrap_err(),
        "Couldn't follow the link: nope.md isn't in this folder."
    );
    // The document must be inside the folder it resolves from.
    assert_eq!(
        standalone_resolve_link(
            text(&docs),
            text(&root.join("README.md")),
            "a.md".to_string()
        )
        .unwrap_err(),
        LINK_OUTSIDE
    );
}

// --- "Add its folder to my projects" -----------------------------------------------

#[test]
fn the_suggested_project_folder_is_the_nearest_project_and_never_a_broad_one() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("app");
    let nested = project.join("docs");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(project.join("Cargo.toml"), "[package]\nname='app'\n").unwrap();
    std::fs::write(nested.join("plan.md"), "# Plan\n").unwrap();
    let state = AppState::memory().unwrap();
    let suggestion = standalone_project_suggestion(&state, text(&nested.join("plan.md"))).unwrap();
    assert_eq!(suggestion.known_project_root, None);
    assert_eq!(
        PathBuf::from(suggestion.suggested_root.unwrap())
            .canonicalize()
            .unwrap(),
        project.canonicalize().unwrap()
    );
    assert!(hangar_discovery::is_known_broad_container_path(Path::new(
        "C:\\"
    )));

    crate::roots_add(&state, text(&project)).unwrap();
    let known = standalone_project_suggestion(&state, text(&nested.join("plan.md"))).unwrap();
    assert!(known.known_project_root.is_some());
    assert!(known.suggested_root.is_none());
}

#[test]
fn a_broad_folder_is_never_added_automatically() {
    assert_eq!(
        refuse_broad_automatic_root(Path::new("C:\\")).unwrap_err(),
        BROAD_FOLDER_REFUSED
    );
    let temp = tempfile::tempdir().unwrap();
    assert!(refuse_broad_automatic_root(temp.path()).is_ok());
    // The API boundary, not only the frontend, refuses it, and nothing is added.
    let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) else {
        return;
    };
    let downloads = home.join("Downloads");
    if !downloads.is_dir() {
        return;
    }
    let state = AppState::memory().unwrap();
    let roots_before = state.db().unwrap().roots_list().unwrap().len();
    let refused = crate::prepare_open_target(
        &state,
        text(&downloads),
        "automatic".to_string(),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(refused, BROAD_FOLDER_REFUSED);
    assert_eq!(
        state.db().unwrap().roots_list().unwrap().len(),
        roots_before
    );
}

// --- spellings Windows reads as another name ------------------------------------

#[test]
fn names_windows_reads_as_another_name_are_refused_everywhere() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(root.join(".env"), "API_KEY=do-not-show\n").unwrap();
    std::fs::write(root.join("README.md"), "# Read me\n").unwrap();
    let ssh = root.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(ssh.join("config"), "Host secret\n").unwrap();
    let git_hooks = root.join(".git").join("hooks");
    std::fs::create_dir_all(&git_hooks).unwrap();
    std::fs::write(git_hooks.join("pre-commit"), "#!/bin/sh\n").unwrap();
    let state = starting_state(root);

    let root_text = text(root);
    for spelling in [
        format!(r"{root_text}\.env."),
        format!(r"{root_text}\.env::$DATA"),
        format!(r"{root_text}\.env:secret"),
        format!(r"{root_text}\.ssh.\config"),
        format!(r"{root_text}\.git.\hooks\pre-commit"),
        format!(r"{root_text}\CON"),
        format!(r"{root_text}\nul.md"),
        format!(r"{root_text}\COM1.txt"),
    ] {
        assert_eq!(
            standalone_open(&state, spelling.clone(), PreviewMode::Source, false)
                .err()
                .as_deref(),
            Some(UNUSUAL_SPELLING),
            "{spelling}"
        );
        assert_eq!(
            crate::open_local_file_preview_full(spelling.clone(), PreviewMode::Source, None)
                .err()
                .as_deref(),
            Some(UNUSUAL_SPELLING),
            "{spelling}"
        );
    }
    // Listing: `.ssh.` as the opened folder and as a folder inside it.
    assert_eq!(
        standalone_list_folder(format!(r"{root_text}\.ssh."), None).unwrap_err(),
        UNUSUAL_SPELLING
    );
    for relative in [".ssh.", ".git./hooks", ".git /hooks"] {
        assert_eq!(
            standalone_list_folder(root_text.clone(), Some(relative.to_string())).unwrap_err(),
            FOLDER_OUTSIDE,
            "{relative}"
        );
    }
    // Links: a downloaded README can't put `.env.` or `.env ` in front of you.
    let from = text(&root.join("README.md"));
    for target in [
        ".env.",
        "%2Eenv.",
        ".env%20",
        ".ssh./config",
        ".git./hooks/pre-commit",
        "CON",
    ] {
        assert_eq!(
            standalone_resolve_link(root_text.clone(), from.clone(), target.to_string())
                .unwrap_err(),
            LINK_OUTSIDE,
            "{target}"
        );
    }
    // Plain spellings are unchanged.
    let plain = root.join("README.md");
    assert_eq!(plain_spelling(plain.clone()).unwrap(), plain);
    assert!(!is_reserved_device_name("console.md"));
    assert!(is_reserved_device_name("lpt9.log"));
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
    (short != path).then_some(short)
}

#[cfg(windows)]
#[test]
fn spelling_probe_refuses_a_final_link_and_short_name_below_a_junction() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let real = temp.path().join("real");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    let file = real.join("A very long document name.md");
    std::fs::write(&file, "# Local\n").unwrap();
    let link = root.join("linked");
    if !junction(&real, &link) {
        return;
    }

    // The final component itself must be classified before Windows expands a
    // possible short name. A junction is never an eligible spelling target.
    assert!(preflight_spelling_probe(&link).is_err());

    // Some volumes have 8.3 creation disabled. When an alias is available,
    // the linked parent must be rejected before its child name is expanded.
    let Some(alias) =
        short_path(&file).and_then(|short| short.file_name().map(|name| name.to_os_string()))
    else {
        return;
    };
    if file.file_name() == Some(alias.as_os_str()) {
        return;
    }
    let candidate = link.join(&alias);
    assert!(preflight_spelling_probe(&candidate).is_err());
    assert!(standalone_list_folder(
        text(&root),
        Some(format!("linked/{}", alias.to_string_lossy()))
    )
    .is_err());
    assert_eq!(
        standalone_resolve_link(
            text(&root),
            text(&root.join("from.md")),
            format!("linked/{}", alias.to_string_lossy()),
        )
        .unwrap_err(),
        LINK_OUTSIDE
    );
}

#[cfg(windows)]
#[test]
fn a_short_name_is_read_as_its_real_long_name() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("A long project folder");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("README.md");
    std::fs::write(&file, "# Long\n").unwrap();
    // 8.3 names can be turned off for a drive; nothing to check then.
    let Some(short) = short_path(&file) else {
        return;
    };
    let long = plain_spelling(short.clone()).unwrap();
    assert_eq!(
        long.to_string_lossy().to_lowercase(),
        file.to_string_lossy().to_lowercase()
    );
    let state = starting_state(temp.path());
    let document = standalone_open(&state, text(&short), PreviewMode::Source, false).unwrap();
    assert_eq!(
        document.input_path.to_lowercase(),
        text(&file).to_lowercase(),
        "the Viewer shows and keys the real name"
    );
}

// --- editing ----------------------------------------------------------------------

#[cfg(feature = "mutation")]
mod editing_tests {
    use super::*;
    use crate::viewer_versions::{DraftStore, VersionStore, DRAFTS_FOLDER, REASON_BEFORE_EDIT};

    const TABLES: [&str; 12] = [
        "scan_root",
        "node",
        "nav_item",
        "recent_item",
        "pinned_item",
        "comment",
        "document_fts",
        "document_index",
        "edit_snapshot",
        "backup",
        "change_ledger",
        "git_repo",
    ];

    fn catalog_rows(state: &AppState) -> Vec<(String, i64)> {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                let mut counts = Vec::new();
                for table in TABLES {
                    let exists: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                        [table],
                        |row| row.get(0),
                    )?;
                    let count = if exists == 0 {
                        -1
                    } else {
                        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                            row.get(0)
                        })?
                    };
                    counts.push((table.to_string(), count));
                }
                Ok(counts)
            })
            .unwrap()
    }

    fn save(
        state: &AppState,
        file: &Path,
        from: &[u8],
        to: &str,
    ) -> Result<StandaloneSaveResult, String> {
        standalone_save(
            state,
            text(file),
            to.to_string(),
            hash(from),
            hash(to.as_bytes()),
            None,
        )
    }

    /// A real save by a Viewer that read this file's draft and continued it:
    /// it passes that draft's stamp, so the draft may go once the file holds
    /// the text.
    fn save_continuing(
        state: &AppState,
        file: &Path,
        from: &[u8],
        to: &str,
    ) -> Result<StandaloneSaveResult, String> {
        let continued = standalone_draft_read(state, text(file))
            .unwrap()
            .map(|draft| draft.saved_at);
        standalone_save(
            state,
            text(file),
            to.to_string(),
            hash(from),
            hash(to.as_bytes()),
            continued,
        )
    }

    fn data_dir(state: &AppState) -> PathBuf {
        state.db_path().parent().unwrap().to_path_buf()
    }

    /// Where the old copy `depth` of `file` is kept by default: Code Hangar's
    /// old copies folder, mirrored by the file's full path.
    fn old_copy(state: &AppState, file: &Path, depth: usize) -> PathBuf {
        let name = file.file_name().unwrap().to_str().unwrap();
        crate::inplace_write::chain_folder(
            file,
            crate::inplace_write::CopyPlace::AppFolder,
            &data_dir(state),
        )
        .unwrap()
        .join(crate::inplace_write::old_copy_name(name, depth))
    }

    /// Write an old copy in Code Hangar's folder, as a save would have.
    fn put_old_copy(state: &AppState, file: &Path, depth: usize, text: &str) {
        let path = old_copy(state, file, depth);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The old copy `depth` next to the file, where an earlier build kept it.
    fn beside(file: &Path, depth: usize) -> PathBuf {
        let name = file.file_name().unwrap().to_str().unwrap();
        file.with_file_name(crate::inplace_write::old_copy_name(name, depth))
    }

    fn old_copy_names(state: &AppState, file: &Path) -> Vec<String> {
        standalone_old_copies(state, text(file))
            .unwrap()
            .into_iter()
            .map(|copy| copy.name)
            .collect()
    }

    /// Only the file itself is in its folder: no old copy, no temporary copy.
    fn alone_in_its_folder(file: &Path) -> bool {
        std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| entry.path() != file)
            .all(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                !name.contains(".old") && !name.contains("codehangar-copy")
            })
    }

    fn drafts(state: &AppState) -> DraftStore {
        DraftStore::new(state.db_path().parent().unwrap().join(DRAFTS_FOLDER))
    }

    #[cfg(windows)]
    #[test]
    fn a_viewer_save_never_writes_into_a_backup_copy() {
        let temp = tempfile::tempdir().unwrap();
        let backup = temp.path().join("Backups").join("b1");
        std::fs::create_dir_all(backup.join("docs")).unwrap();
        let file = backup.join("docs").join("notes.md");
        std::fs::write(&file, "the backed-up text\n").unwrap();
        let state = state_with_data_dir(temp.path());
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|error| hangar_db::DbError::Message(error.to_string()))?;
                conn.execute(
                    "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                     VALUES(71, 'standard', ?1, ?2, 1, 1, 't')",
                    rusqlite::params![
                        backup.to_string_lossy(),
                        backup.join("codehangar-backup-manifest.json").to_string_lossy()
                    ],
                )?;
                Ok(())
            })
            .unwrap();
        let refused = save(&state, &file, b"the backed-up text\n", "changed\n").unwrap_err();
        assert!(refused.contains("backup or recovery folder"), "{refused}");
        assert_eq!(text_of(&file), "the backed-up text\n");
        // Once the backup is recorded as deleted, it is an ordinary file.
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(
                    "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(71, 'deleted', 't')",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        save(&state, &file, b"the backed-up text\n", "changed\n").unwrap();
        assert_eq!(text_of(&file), "changed\n");
    }

    fn text_of(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn save_pins_the_complete_ancestry_before_legacy_and_old_copy_pathwork() {
        let temp = tempfile::tempdir().unwrap();
        let mutable_ancestor = temp.path().join("mutable-ancestor");
        let folder = mutable_ancestor.join("notes");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("plan.md");
        std::fs::write(&file, "before\n").unwrap();
        let state = state_with_data_dir(temp.path());

        let moved = temp.path().join("wrong-tree");
        let attempted = mutable_ancestor.clone();
        set_after_write_ancestry_pinned_hook(move || {
            assert!(
                std::fs::rename(&attempted, &moved).is_err(),
                "a source ancestor was replaceable after save authorization"
            );
        });

        save(&state, &file, b"before\n", "after\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "after\n");
        assert!(!temp.path().join("wrong-tree").exists());
    }

    #[test]
    fn no_viewer_command_writes_a_catalog_row() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("notes");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("plan.md");
        std::fs::write(&file, "one\n").unwrap();
        std::fs::write(folder.join("other.md"), "other\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let before = catalog_rows(&state);

        standalone_open(&state, text(&file), PreviewMode::Source, true).unwrap();
        standalone_open(&state, text(&file), PreviewMode::Rendered, false).unwrap();
        standalone_list_folder(text(&folder), None).unwrap();
        standalone_resolve_link(text(&folder), text(&file), "other.md".to_string()).unwrap();
        standalone_project_suggestion(&state, text(&file)).unwrap();
        standalone_draft_save(&state, text(&file), hash(b"one\n"), "two\n".to_string()).unwrap();
        standalone_draft_read(&state, text(&file)).unwrap();
        standalone_review(&state, text(&file), "two\n".to_string(), hash(b"one\n")).unwrap();
        let saved = save(&state, &file, b"one\n", "two\n").unwrap();
        let copies = standalone_old_copies(&state, text(&file)).unwrap();
        standalone_old_copy_compare(
            &state,
            text(&file),
            1,
            copies[0].blake3.clone().unwrap(),
            None,
        )
        .unwrap();
        standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            saved.old_copy_hash.unwrap(),
            saved.after_hash,
            None,
        )
        .unwrap();
        standalone_versions(&state, text(&file)).unwrap();
        standalone_versions_summary(&state).unwrap();

        assert_eq!(catalog_rows(&state), before);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
    }

    #[test]
    fn a_save_keeps_the_text_from_before_in_code_hangars_folder_and_undo_puts_it_back() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("notes.md");
        let original = "\u{feff}# Title\r\n\r\nold line\r\n";
        std::fs::write(&file, original).unwrap();
        let state = state_with_data_dir(temp.path());
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        assert_eq!(document.facts.encoding.as_deref(), Some("utf-8-bom"));
        assert_eq!(
            document.content_hash.as_deref(),
            Some(hash(original.as_bytes()).as_str())
        );

        let draft = "\u{feff}# Title\r\n\r\nnew line\r\n";
        let review = standalone_review(
            &state,
            text(&file),
            draft.to_string(),
            document.content_hash.clone().unwrap(),
        )
        .unwrap();
        assert_eq!(review.git_context.state, "not_checked");
        assert_eq!((review.node_id, review.project_id), (-1, -1));
        assert_eq!(review.after_hash, hash(draft.as_bytes()));

        let saved = save(&state, &file, original.as_bytes(), draft).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), draft.as_bytes());
        assert_eq!(
            std::fs::read(old_copy(&state, &file, 1)).unwrap(),
            original.as_bytes()
        );
        assert_eq!(saved.old_copy_name.as_deref(), Some("notes.old.md"));
        assert_eq!(
            saved.old_copy_path.as_deref(),
            Some(display_text(&old_copy(&state, &file, 1)).as_str())
        );
        assert_eq!(saved.old_copy_hash, Some(hash(original.as_bytes())));
        assert!(
            saved
                .message
                .contains("kept in Code Hangar's old copies folder as notes.old.md"),
            "{}",
            saved.message
        );
        assert_eq!(saved.old_copy_location.as_deref(), Some("appFolder"));
        assert_eq!(saved.old_copy_note, None);
        // Nothing is ever written in the person's folder by default.
        assert!(alone_in_its_folder(&file));
        let listed = standalone_old_copies(&state, text(&file)).unwrap();
        assert_eq!(listed[0].location, "appFolder");
        assert_eq!(
            listed[0].folder,
            display_text(old_copy(&state, &file, 1).parent().unwrap())
        );
        // Nothing new is kept in Code Hangar's data folder, and the journal
        // of the finished save is gone.
        let store = VersionStore::new(versions_root(&state).unwrap());
        assert!(store.read(&display_text(&file)).unwrap().is_none());
        assert!(standalone_versions(&state, text(&file)).unwrap().is_empty());

        // Undo = put notes.old.md back; the replaced text becomes the newest
        // old copy, and the one before moves one deeper.
        let undone = standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            saved.old_copy_hash.unwrap(),
            saved.after_hash,
            Some("appFolder".to_string()),
        )
        .unwrap();
        assert!(
            undone.message.starts_with("Put back."),
            "{}",
            undone.message
        );
        assert_eq!(std::fs::read(&file).unwrap(), original.as_bytes());
        assert_eq!(
            std::fs::read(old_copy(&state, &file, 1)).unwrap(),
            draft.as_bytes()
        );
        assert_eq!(
            std::fs::read(old_copy(&state, &file, 2)).unwrap(),
            original.as_bytes()
        );
        assert_eq!(
            old_copy_names(&state, &file),
            ["notes.old.md", "notes.old.old.md"]
        );
        assert!(alone_in_its_folder(&file));
    }

    #[test]
    fn old_copies_have_no_limit_and_the_more_old_the_older() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("busy.md");
        std::fs::write(&file, "v0\n").unwrap();
        let state = state_with_data_dir(temp.path());
        for index in 1..=25 {
            let from = format!("v{}\n", index - 1);
            save(&state, &file, from.as_bytes(), &format!("v{index}\n")).unwrap();
        }
        let copies = standalone_old_copies(&state, text(&file)).unwrap();
        assert_eq!(copies.len(), 25);
        for (position, copy) in copies.iter().enumerate() {
            let depth = position + 1;
            assert_eq!(copy.depth as usize, depth);
            assert_eq!(
                std::fs::read_to_string(&copy.path).unwrap(),
                format!("v{}\n", 25 - depth)
            );
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "v25\n");
        // An old copy is never edited itself: it is put back from its file.
        let kept = old_copy(&state, &file, 1);
        let document = standalone_open(&state, text(&kept), PreviewMode::Source, false).unwrap();
        assert_eq!(
            document.not_editable_reason.as_deref(),
            Some(EDIT_KEPT_COPY)
        );
        assert!(save(&state, &kept, b"v24\n", "changed\n")
            .unwrap_err()
            .contains("old copy Code Hangar keeps"));
        // Nor is one an earlier build kept next to the file.
        let oldest = beside(&file, 1);
        std::fs::write(&oldest, "v24\n").unwrap();
        let document = standalone_open(&state, text(&oldest), PreviewMode::Source, false).unwrap();
        assert_eq!(
            document.not_editable_reason.as_deref(),
            Some(edit_old_copy("busy.md").as_str())
        );
        assert!(save(&state, &oldest, b"v24\n", "changed\n")
            .unwrap_err()
            .contains("old copy of busy.md"));
    }

    #[test]
    fn a_file_that_changed_since_the_edit_started_is_not_saved() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("moving.md");
        std::fs::write(&file, "on disk now\n").unwrap();
        let state = state_with_data_dir(temp.path());
        assert_eq!(
            save(&state, &file, b"what I opened\n", "my edit\n").unwrap_err(),
            SAVE_CHANGED_ON_DISK
        );
        assert_eq!(
            standalone_review(&state, text(&file), "x\n".to_string(), hash(b"stale")).unwrap_err(),
            REVIEW_CHANGED_ON_DISK
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "on disk now\n");
        assert!(old_copy_names(&state, &file).is_empty());
        // A draft that changed after review is refused too.
        assert_eq!(
            standalone_save(
                &state,
                text(&file),
                "edited again\n".to_string(),
                hash(b"on disk now\n"),
                hash(b"reviewed text\n"),
                None,
            )
            .unwrap_err(),
            SAVE_DRAFT_CHANGED
        );
        assert!(old_copy_names(&state, &file).is_empty());
    }

    #[test]
    fn read_only_held_protected_and_oversized_files_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());

        let locked = temp.path().join("locked.md");
        std::fs::write(&locked, "keep\n").unwrap();
        let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&locked, permissions.clone()).unwrap();
        let document = standalone_open(&state, text(&locked), PreviewMode::Source, false).unwrap();
        assert_eq!(
            document.not_editable_reason.as_deref(),
            Some(EDIT_READ_ONLY)
        );
        assert!(save(&state, &locked, b"keep\n", "changed\n")
            .unwrap_err()
            .contains("marked read-only"));
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&locked, permissions).unwrap();
        assert_eq!(std::fs::read_to_string(&locked).unwrap(), "keep\n");

        #[cfg(windows)]
        {
            let held = temp.path().join("held.md");
            std::fs::write(&held, "held\n").unwrap();
            let handle = std::fs::OpenOptions::new().write(true).open(&held).unwrap();
            assert!(save(&state, &held, b"held\n", "changed\n")
                .unwrap_err()
                .contains("another app has this file open"));
            drop(handle);
            assert_eq!(std::fs::read_to_string(&held).unwrap(), "held\n");
        }

        let private = temp.path().join(".env");
        std::fs::write(&private, "KEY=1\n").unwrap();
        assert_eq!(
            save(&state, &private, b"KEY=1\n", "KEY=2\n").unwrap_err(),
            SAVE_PRIVATE
        );
        assert_eq!(
            standalone_review(
                &state,
                text(&private),
                "KEY=2\n".to_string(),
                hash(b"KEY=1\n")
            )
            .unwrap_err(),
            SAVE_PRIVATE
        );
        // No draft of a private file is ever kept.
        assert!(
            standalone_draft_save(&state, text(&private), hash(b"KEY=1\n"), "KEY=2\n".into())
                .is_err()
        );
        let git = temp.path().join(".git");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::write(git.join("config"), "[core]\n").unwrap();
        assert_eq!(
            save(&state, &git.join("config"), b"[core]\n", "[core2]\n").unwrap_err(),
            SAVE_PRIVATE
        );

        // Damaged UTF-8 stays read-only, and is never saved.
        let damaged = temp.path().join("damaged.txt");
        let bytes = b"caf\xC3\xA9 \xE7\n";
        std::fs::write(&damaged, bytes).unwrap();
        let document = standalone_open(&state, text(&damaged), PreviewMode::Source, false).unwrap();
        assert_eq!(document.facts.encoding.as_deref(), Some("not-utf-8"));
        assert_eq!(document.not_editable_reason.as_deref(), Some(EDIT_NOT_UTF8));
        assert!(document.content_hash.is_none());
        assert_eq!(
            save(&state, &damaged, bytes, "fixed\n").unwrap_err(),
            SAVE_NOT_EDITABLE_TEXT
        );
        assert_eq!(std::fs::read(&damaged).unwrap(), bytes);

        let big = temp.path().join("big.md");
        let body = "x".repeat(MAX_EDIT_BYTES + 10);
        std::fs::write(&big, &body).unwrap();
        let document = standalone_open(&state, text(&big), PreviewMode::Source, false).unwrap();
        assert_eq!(document.not_editable_reason.as_deref(), Some(EDIT_TOO_LONG));
        assert_eq!(
            save(&state, &big, body.as_bytes(), "small\n").unwrap_err(),
            SAVE_TOO_LONG
        );
        assert!(standalone_review(
            &state,
            text(&big),
            "y".repeat(MAX_EDIT_BYTES + 1),
            hash(body.as_bytes())
        )
        .is_err());

        assert!(save(&state, &temp.path().join("nul.md"), b"", "a\0b").is_err());
        assert_eq!(standalone_versions_summary(&state).unwrap().versions, 0);
        for file in [&locked, &private, &damaged, &big] {
            assert!(
                old_copy_names(&state, file).is_empty(),
                "{}",
                file.display()
            );
        }
    }

    #[test]
    fn an_old_code_page_file_is_edited_and_saved_in_the_same_code_page() {
        if hangar_db::ansi_code_page() != 1252 {
            return; // The bytes below are Western European text.
        }
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());
        let legacy = temp.path().join("legacy.txt");
        let bytes = b"Gr\xF6\xDFenangabe\r\n";
        std::fs::write(&legacy, bytes).unwrap();
        let document = standalone_open(&state, text(&legacy), PreviewMode::Source, false).unwrap();
        assert_eq!(document.facts.encoding.as_deref(), Some("windows-1252"));
        assert!(document.editable, "{:?}", document.not_editable_reason);
        assert_eq!(document.content_hash, Some(hash(bytes)));
        assert_eq!(
            document.preview.source.as_deref(),
            Some("Gr\u{f6}\u{df}enangabe\r\n")
        );

        let draft = "Gr\u{f6}\u{df}enangabe \u{2014} \u{201C}ready\u{201D} \u{20AC}\r\n";
        standalone_review(&state, text(&legacy), draft.to_string(), hash(bytes)).unwrap();
        let saved = save(&state, &legacy, bytes, draft).unwrap();
        let written = std::fs::read(&legacy).unwrap();
        assert_eq!(written, b"Gr\xF6\xDFenangabe \x97 \x93ready\x94 \x80\r\n");
        assert_eq!(saved.after_hash, hash(&written));
        assert_eq!(std::fs::read(old_copy(&state, &legacy, 1)).unwrap(), bytes);

        // A character the code page has no byte for is named, and nothing
        // is written.
        let refused = save(&state, &legacy, &written, "done \u{2713} \u{3A9}\r\n").unwrap_err();
        assert!(
            refused.contains("Western European (Windows-1252)"),
            "{refused}"
        );
        assert!(
            refused.contains("\"\u{2713}\" (U+2713) and \"\u{3A9}\" (U+03A9)"),
            "{refused}"
        );
        assert!(standalone_review(
            &state,
            text(&legacy),
            "done \u{2713}\r\n".to_string(),
            hash(&written)
        )
        .unwrap_err()
        .contains("U+2713"));
        assert_eq!(std::fs::read(&legacy).unwrap(), written);
        assert_eq!(old_copy_names(&state, &legacy), ["legacy.old.txt"]);
    }

    #[test]
    fn a_utf16_file_is_edited_and_saved_as_utf16_with_its_mark() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());
        let wide = temp.path().join("wide.txt");
        let encode = |text: &str| {
            let mut bytes = vec![0xFF, 0xFE];
            for unit in text.encode_utf16() {
                bytes.extend(unit.to_le_bytes());
            }
            bytes
        };
        let bytes = encode("Ol\u{e1} \u{1F600}\r\n");
        std::fs::write(&wide, &bytes).unwrap();
        let document = standalone_open(&state, text(&wide), PreviewMode::Source, false).unwrap();
        assert_eq!(document.facts.encoding.as_deref(), Some("utf-16le"));
        assert!(document.editable, "{:?}", document.not_editable_reason);
        assert_eq!(document.content_hash, Some(hash(&bytes)));
        let draft = "Ol\u{e1} \u{1F600} \u{2713}\r\n";
        save(&state, &wide, &bytes, draft).unwrap();
        assert_eq!(std::fs::read(&wide).unwrap(), encode(draft));
        assert_eq!(std::fs::read(old_copy(&state, &wide, 1)).unwrap(), bytes);

        // A character whose two halves don't pair stays read-only.
        let broken = temp.path().join("broken.txt");
        std::fs::write(&broken, [0xFF, 0xFE, 0x3D, 0xD8, b'a', 0x00]).unwrap();
        let document = standalone_open(&state, text(&broken), PreviewMode::Source, false).unwrap();
        assert!(!document.editable);
        assert!(matches!(
            document.not_editable_reason.as_deref(),
            Some(EDIT_UTF16 | EDIT_UNREADABLE)
        ));
    }

    #[test]
    fn drafts_are_kept_apart_from_the_file_and_deleted_by_a_real_save() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("draft.md");
        std::fs::write(&file, "one\n").unwrap();
        let state = state_with_data_dir(temp.path());
        assert!(standalone_draft_read(&state, text(&file))
            .unwrap()
            .is_none());
        standalone_draft_save(&state, text(&file), hash(b"one\n"), "on".to_string()).unwrap();
        let saved_at = standalone_draft_save(
            &state,
            text(&file),
            hash(b"one\n"),
            "one and two\n".to_string(),
        )
        .unwrap();
        // The file itself is never touched by a draft.
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
        assert!(old_copy_names(&state, &file).is_empty());
        let draft = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
        assert_eq!(
            draft,
            StandaloneDraft {
                base_hash: hash(b"one\n"),
                text: "one and two\n".to_string(),
                saved_at,
                file_matches: true,
                older_layout: false,
            }
        );
        // The draft outlives a restart: it is read from disk by path.
        let again = state_with_data_dir(temp.path());
        assert!(standalone_draft_read(&again, text(&file))
            .unwrap()
            .is_some());

        let saved = save_continuing(&state, &file, b"one\n", "one and two\n").unwrap();
        assert!(!saved.draft_kept);
        assert!(standalone_draft_read(&state, text(&file))
            .unwrap()
            .is_none());
        assert!(!drafts(&state).discard(&display_text(&file)).unwrap());

        // Discard deletes a draft on request, and only that file's.
        let other = temp.path().join("other.md");
        std::fs::write(&other, "x\n").unwrap();
        standalone_draft_save(&state, text(&file), "h".into(), "a".into()).unwrap();
        standalone_draft_save(&state, text(&other), "h".into(), "b".into()).unwrap();
        assert!(standalone_draft_discard(&state, text(&file)).unwrap());
        assert!(!standalone_draft_discard(&state, text(&file)).unwrap());
        assert!(standalone_draft_read(&state, text(&other))
            .unwrap()
            .is_some());
        // A draft above the edit limit is refused.
        assert!(standalone_draft_save(
            &state,
            text(&file),
            "h".into(),
            "y".repeat(MAX_EDIT_BYTES + 1)
        )
        .is_err());
    }

    /// Viewer drafts are the person's files: a real save deletes
    /// the file's draft only when the Viewer passes the stamp of the draft it
    /// read and continued, and that draft is still the one on disk.
    #[test]
    fn a_real_save_deletes_only_the_draft_the_viewer_read_and_continued() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());

        // Never read (or unreadable in the Viewer): no stamp passed, so the
        // draft stays, and the save still happens.
        let unread = temp.path().join("unread.md");
        std::fs::write(&unread, "one\n").unwrap();
        standalone_draft_save(&state, text(&unread), hash(b"one\n"), "typed\n".into()).unwrap();
        let saved = save(&state, &unread, b"one\n", "saved\n").unwrap();
        assert!(saved.draft_kept);
        assert_eq!(std::fs::read_to_string(&unread).unwrap(), "saved\n");
        let kept = standalone_draft_read(&state, text(&unread))
            .unwrap()
            .expect("an unread draft is never deleted by a save");
        assert_eq!(kept.text, "typed\n");
        assert!(!kept.file_matches);

        // Read and continued, and still the one on disk: it goes.
        let read = temp.path().join("read.md");
        std::fs::write(&read, "one\n").unwrap();
        let stamp =
            standalone_draft_save(&state, text(&read), hash(b"one\n"), "two\n".into()).unwrap();
        let seen = standalone_draft_read(&state, text(&read)).unwrap().unwrap();
        assert_eq!(seen.saved_at, stamp);
        let saved = standalone_save(
            &state,
            text(&read),
            "two\n".to_string(),
            hash(b"one\n"),
            hash(b"two\n"),
            Some(seen.saved_at),
        )
        .unwrap();
        assert!(!saved.draft_kept);
        assert_eq!(std::fs::read_to_string(&read).unwrap(), "two\n");
        assert!(standalone_draft_read(&state, text(&read))
            .unwrap()
            .is_none());

        // Read, then changed since (another window kept newer text): it stays.
        let changed = temp.path().join("changed.md");
        std::fs::write(&changed, "one\n").unwrap();
        standalone_draft_save(&state, text(&changed), hash(b"one\n"), "first\n".into()).unwrap();
        let seen = standalone_draft_read(&state, text(&changed))
            .unwrap()
            .unwrap();
        // Stamps are the save time: make sure the newer draft gets its own.
        std::thread::sleep(std::time::Duration::from_millis(5));
        standalone_draft_save(&state, text(&changed), hash(b"one\n"), "newer\n".into()).unwrap();
        let saved = standalone_save(
            &state,
            text(&changed),
            "first\n".to_string(),
            hash(b"one\n"),
            hash(b"first\n"),
            Some(seen.saved_at),
        )
        .unwrap();
        assert!(saved.draft_kept);
        assert_eq!(std::fs::read_to_string(&changed).unwrap(), "first\n");
        assert_eq!(
            standalone_draft_read(&state, text(&changed))
                .unwrap()
                .expect("a draft changed since it was read is never deleted by a save")
                .text,
            "newer\n"
        );

        // A draft Code Hangar can't read at all stays too, whatever stamp is
        // passed. (Its own data folder, so its draft is the only one there.)
        let other_temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(other_temp.path());
        let broken = other_temp.path().join("broken.md");
        std::fs::write(&broken, "one\n").unwrap();
        let stamp =
            standalone_draft_save(&state, text(&broken), hash(b"one\n"), "mine\n".into()).unwrap();
        let draft_files: Vec<PathBuf> = std::fs::read_dir(data_dir(&state).join(DRAFTS_FOLDER))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(draft_files.len(), 1, "{draft_files:?}");
        let draft_file = &draft_files[0];
        std::fs::write(draft_file, b"not a draft").unwrap();
        assert!(standalone_draft_read(&state, text(&broken)).is_err());
        let saved = standalone_save(
            &state,
            text(&broken),
            "saved\n".to_string(),
            hash(b"one\n"),
            hash(b"saved\n"),
            Some(stamp),
        )
        .unwrap();
        assert!(saved.draft_kept);
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "saved\n");
        assert_eq!(std::fs::read(draft_file).unwrap(), b"not a draft");
    }

    #[test]
    fn a_hard_link_changes_under_every_name_and_keeps_its_link() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("AGENTS.md");
        let second = temp.path().join("CLAUDE.md");
        std::fs::write(&first, "shared\n").unwrap();
        std::fs::hard_link(&first, &second).unwrap();
        let state = state_with_data_dir(temp.path());
        let document = standalone_open(&state, text(&second), PreviewMode::Source, false).unwrap();
        assert_eq!(document.facts.other_names, 1);
        save(&state, &first, b"shared\n", "updated\n").unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "updated\n");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "updated\n");
        let handle = crate::inplace_write::open_in_place(&second).unwrap();
        assert_eq!(handle.link_count, 2);
        // The old copy is a separate file, not another name of the same one.
        assert_eq!(
            std::fs::read_to_string(old_copy(&state, &first, 1)).unwrap(),
            "shared\n"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_download_mark_survives_a_viewer_save() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("downloaded.md");
        std::fs::write(&file, "old\n").unwrap();
        let stream = format!("{}:Zone.Identifier", file.display());
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
        if std::fs::write(&stream, mark).is_err() {
            return;
        }
        let state = state_with_data_dir(temp.path());
        save(&state, &file, b"old\n", "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
        assert_eq!(std::fs::read_to_string(&stream).unwrap(), mark);
    }

    #[test]
    fn a_torn_save_is_detected_and_can_be_put_back_from_its_old_copy_or_kept() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("torn.md");
        let original = "complete original text\n";
        std::fs::write(&file, original).unwrap();
        let state = state_with_data_dir(temp.path());
        let store = VersionStore::new(versions_root(&state).unwrap());
        let key = key_text(&file).unwrap();
        // Simulate a crash in the middle of a save: the journal was written,
        // the old copy got its name, then the file was only half written.
        put_old_copy(&state, &file, 1, original);
        store
            .lock_showing(&key, Some(&text(&file)))
            .unwrap()
            .mark_pending_old_copy(
                &hash(original.as_bytes()),
                &hash(b"the new text\n"),
                "torn.old.md",
                ".torn.md.codehangar-copy-1-2.tmp",
                "appFolder",
            )
            .unwrap();
        std::fs::write(&file, "the new te").unwrap();

        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        let interrupted = document.interrupted_save.expect("torn save detected");
        assert_eq!(interrupted.version_id, None);
        assert_eq!(interrupted.old_copy_depth, Some(1));
        assert_eq!(interrupted.old_copy_location.as_deref(), Some("appFolder"));
        assert_eq!(
            interrupted.old_copy_path.as_deref(),
            Some(display_text(&old_copy(&state, &file, 1)).as_str())
        );
        assert_eq!(interrupted.before_hash, hash(original.as_bytes()));
        assert_eq!(
            interrupted.current_hash.as_deref(),
            Some(hash(b"the new te").as_str())
        );
        let summary = standalone_versions_summary(&state).unwrap();
        assert_eq!(summary.interrupted.len(), 1);
        assert_eq!(summary.interrupted[0].name, "torn.md");

        // Nothing else can be saved over it until it is settled.
        assert_eq!(
            save(&state, &file, b"the new te", "something else\n").unwrap_err(),
            SAVE_INTERRUPTED
        );
        standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            interrupted.before_hash.clone(),
            interrupted.current_hash.unwrap(),
            interrupted.old_copy_location.clone(),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        // The half-written text is kept too, as the newest old copy.
        assert_eq!(
            std::fs::read_to_string(old_copy(&state, &file, 1)).unwrap(),
            "the new te"
        );
        assert_eq!(
            std::fs::read_to_string(old_copy(&state, &file, 2)).unwrap(),
            original
        );
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        assert!(document.interrupted_save.is_none());

        // "Keep the file as it is" forgets the journal; the old copies stay.
        store
            .lock(&key)
            .unwrap()
            .mark_pending_old_copy("x", "y", "torn.old.md", ".t.tmp", "appFolder")
            .unwrap();
        assert!(
            standalone_open(&state, text(&file), PreviewMode::Source, false)
                .unwrap()
                .interrupted_save
                .is_some()
        );
        standalone_interrupted_keep(&state, text(&file)).unwrap();
        assert!(
            standalone_open(&state, text(&file), PreviewMode::Source, false)
                .unwrap()
                .interrupted_save
                .is_none()
        );
        assert_eq!(old_copy_names(&state, &file).len(), 2);
    }

    #[test]
    fn a_torn_save_left_by_an_older_version_is_put_back_from_its_kept_copy() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("legacy.md");
        let original = "complete original text\n";
        std::fs::write(&file, original).unwrap();
        let state = state_with_data_dir(temp.path());
        let store = VersionStore::new(versions_root(&state).unwrap());
        // Kept by an older Code Hangar: under the drive letter.
        let key = display_text(&file);
        let version_id = {
            let versions = store.lock(&key).unwrap();
            let kept = versions
                .keep(
                    original.as_bytes(),
                    &hash(original.as_bytes()),
                    REASON_BEFORE_EDIT,
                )
                .unwrap();
            versions
                .mark_pending(
                    kept.id,
                    &hash(original.as_bytes()),
                    &hash(b"the new text\n"),
                )
                .unwrap();
            kept.id
        };
        std::fs::write(&file, "the new te").unwrap();
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        let interrupted = document.interrupted_save.expect("torn save detected");
        assert_eq!(interrupted.version_id, Some(version_id));
        assert_eq!(interrupted.old_copy_path, None);
        standalone_version_restore(
            &state,
            text(&file),
            version_id,
            interrupted.current_hash.unwrap(),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        assert_eq!(
            std::fs::read_to_string(old_copy(&state, &file, 1)).unwrap(),
            "the new te"
        );
        assert!(
            standalone_open(&state, text(&file), PreviewMode::Source, false)
                .unwrap()
                .interrupted_save
                .is_none()
        );
        // The version it kept is still listed until the person deletes it.
        let versions = standalone_versions(&state, text(&file)).unwrap();
        assert_eq!(versions.len(), 1);
        let comparison = standalone_version_compare(&state, text(&file), version_id).unwrap();
        assert!(comparison.already_current);
        assert_eq!(
            standalone_version_delete(&state, text(&file), None).unwrap(),
            1
        );
    }

    #[test]
    fn a_file_inside_a_registered_folder_is_edited_only_through_its_project() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let file = project.join("README.md");
        std::fs::write(&file, "project\n").unwrap();
        let state = state_with_data_dir(temp.path());
        crate::roots_add(&state, text(&project)).unwrap();
        let refusal = save(&state, &file, b"project\n", "edited\n").unwrap_err();
        assert_eq!(
            refusal,
            "This file is in your project project. Open it there to edit it. Nothing was changed."
        );
        // An AI app may not have been given that project, so it isn't told which one.
        let told = {
            let _app = hangar_core::AiCausedQuestions::begin_for_app("Test");
            save(&state, &file, b"project\n", "edited\n").unwrap_err()
        };
        assert!(told.contains("one of the person's projects"), "{told}");
        // A paused project still owns its files.
        let root_id = state.db().unwrap().roots_list().unwrap()[0].id;
        crate::roots_set_enabled(&state, root_id, false).unwrap();
        assert!(save(&state, &file, b"project\n", "edited\n")
            .unwrap_err()
            .contains("in your project"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "project\n");
        assert!(old_copy_names(&state, &file).is_empty());
    }

    #[test]
    fn nothing_is_saved_while_the_project_list_is_still_opening() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("early.md");
        std::fs::write(&file, "early\n").unwrap();
        let state = starting_state(temp.path());
        assert_eq!(
            save(&state, &file, b"early\n", "edited\n").unwrap_err(),
            SAVE_LIST_NOT_READY
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "early\n");
    }

    #[test]
    fn delete_all_removes_only_what_an_older_version_kept() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("kept.md");
        std::fs::write(&file, "c\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let store = VersionStore::new(versions_root(&state).unwrap());
        {
            let versions = store.lock(&display_text(&file)).unwrap();
            versions
                .keep(b"a\n", &hash(b"a\n"), REASON_BEFORE_EDIT)
                .unwrap();
            versions
                .keep(b"b\n", &hash(b"b\n"), REASON_BEFORE_EDIT)
                .unwrap();
        }
        save(&state, &file, b"c\n", "d\n").unwrap();
        let summary = standalone_versions_summary(&state).unwrap();
        assert_eq!((summary.files, summary.versions), (1, 2));
        assert_eq!(standalone_versions_erase_all(&state).unwrap(), 2);
        assert_eq!(standalone_versions_summary(&state).unwrap().files, 0);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "d\n");
        // An old copy is the person's text: never erased here.
        assert_eq!(old_copy_names(&state, &file), ["kept.old.md"]);
    }

    #[test]
    fn a_save_by_an_unusual_spelling_is_refused_before_anything_is_read() {
        let temp = tempfile::tempdir().unwrap();
        let hooks = temp.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\n").unwrap();
        let env = temp.path().join(".env");
        std::fs::write(&env, "KEY=1\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let root = text(temp.path());
        for (spelling, from) in [
            (format!(r"{root}\.git.\hooks\pre-commit"), "#!/bin/sh\n"),
            (format!(r"{root}\.env."), "KEY=1\n"),
            (format!(r"{root}\.env::$DATA"), "KEY=1\n"),
        ] {
            let refused = standalone_save(
                &state,
                spelling.clone(),
                "changed\n".to_string(),
                hash(from.as_bytes()),
                hash(b"changed\n"),
                None,
            )
            .unwrap_err();
            assert_eq!(refused, UNUSUAL_SPELLING, "{spelling}");
            assert!(standalone_review(
                &state,
                spelling.clone(),
                "changed\n".to_string(),
                hash(from.as_bytes())
            )
            .is_err());
            assert!(standalone_draft_save(
                &state,
                spelling.clone(),
                hash(from.as_bytes()),
                "changed\n".to_string()
            )
            .is_err());
        }
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), "#!/bin/sh\n");
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "KEY=1\n");
        assert_eq!(standalone_versions_summary(&state).unwrap().versions, 0);
    }

    #[cfg(windows)]
    #[test]
    fn a_registered_project_file_reached_by_its_short_name_is_still_refused() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("A long project folder");
        std::fs::create_dir_all(&project).unwrap();
        let file = project.join("README.md");
        std::fs::write(&file, "project\n").unwrap();
        let Some(short) = super::short_path(&file) else {
            return;
        };
        let state = state_with_data_dir(temp.path());
        crate::roots_add(&state, text(&project)).unwrap();
        let refused = standalone_save(
            &state,
            text(&short),
            "edited\n".to_string(),
            hash(b"project\n"),
            hash(b"edited\n"),
            None,
        )
        .unwrap_err();
        assert!(refused.contains("in your project"), "{refused}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "project\n");
    }

    #[test]
    fn a_hard_link_to_a_private_or_project_file_is_not_edited_through_the_viewer() {
        let temp = tempfile::tempdir().unwrap();
        let secrets = temp.path().join("secrets");
        std::fs::create_dir_all(&secrets).unwrap();
        let env = secrets.join(".env");
        std::fs::write(&env, "KEY=1\n").unwrap();
        let downloads = temp.path().join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let notes = downloads.join("notes.md");
        std::fs::hard_link(&env, &notes).unwrap();
        let state = state_with_data_dir(temp.path());

        let document = standalone_open(&state, text(&notes), PreviewMode::Source, false).unwrap();
        assert_eq!(document.facts.other_names, 1);
        assert!(!document.editable);
        assert_eq!(document.not_editable_reason.as_deref(), Some(EDIT_PRIVATE));
        assert_eq!(
            save(&state, &notes, b"KEY=1\n", "KEY=2\n").unwrap_err(),
            SAVE_PRIVATE
        );
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "KEY=1\n");
        assert!(old_copy_names(&state, &notes).is_empty());

        // A link into one of your projects is edited only there.
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let readme = project.join("README.md");
        std::fs::write(&readme, "project\n").unwrap();
        let copy = downloads.join("readme-link.md");
        std::fs::hard_link(&readme, &copy).unwrap();
        crate::roots_add(&state, text(&project)).unwrap();
        let document = standalone_open(&state, text(&copy), PreviewMode::Source, false).unwrap();
        assert!(!document.editable);
        assert!(document
            .not_editable_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("also in your project")));
        assert!(save(&state, &copy, b"project\n", "edited\n")
            .unwrap_err()
            .contains("in your project"));
        assert_eq!(std::fs::read_to_string(&readme).unwrap(), "project\n");
        assert_eq!(standalone_versions_summary(&state).unwrap().versions, 0);
    }

    #[test]
    fn editable_always_comes_with_a_hash_to_bind_the_edit_to() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("plan.md");
        std::fs::write(&file, "# Plan\r\n\r\nText.\r\n").unwrap();
        let state = state_with_data_dir(temp.path());
        for mode in [PreviewMode::Source, PreviewMode::Rendered] {
            for first_frame in [true, false] {
                let document =
                    standalone_open(&state, text(&file), mode.clone(), first_frame).unwrap();
                assert_eq!(
                    document.editable,
                    document.content_hash.is_some() && !first_frame,
                    "{mode:?} first_frame={first_frame}: {:?}",
                    document.not_editable_reason
                );
                if !first_frame {
                    assert_eq!(
                        document.content_hash.as_deref(),
                        Some(hash(b"# Plan\r\n\r\nText.\r\n").as_str()),
                        "{mode:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_journal_whose_file_already_holds_one_side_is_settled_not_reported() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("settled.md");
        std::fs::write(&file, "old\n").unwrap();
        let state = state_with_data_dir(temp.path());
        save(&state, &file, b"old\n", "new\n").unwrap();
        let store = VersionStore::new(versions_root(&state).unwrap());
        let key = key_text(&file).unwrap();
        // A crash after the write but before the journal was cleared, with the
        // temporary copy still there.
        let temp_copy = ".settled.md.codehangar-copy-1-2.tmp";
        let chain = old_copy(&state, &file, 1).parent().unwrap().to_path_buf();
        std::fs::write(chain.join(temp_copy), "old\n").unwrap();
        store
            .lock_showing(&key, Some(&text(&file)))
            .unwrap()
            .mark_pending_old_copy(
                &hash(b"old\n"),
                &hash(b"new\n"),
                "settled.old.md",
                temp_copy,
                "appFolder",
            )
            .unwrap();
        let first = standalone_open(&state, text(&file), PreviewMode::Source, true).unwrap();
        assert!(
            first.interrupted_save.is_none(),
            "the first frame can't tell"
        );
        let summary = standalone_versions_summary(&state).unwrap();
        assert!(summary.interrupted.is_empty(), "{summary:?}");
        assert!(store.read(&key).unwrap().is_none());
        assert!(!chain.join(temp_copy).exists(), "a spare temp copy goes");
        assert_eq!(old_copy_names(&state, &file), ["settled.old.md"]);

        // A crash before anything was written: the file still holds the text
        // from before, so the journal goes and the file stays as it is.
        store
            .lock_showing(&key, Some(&text(&file)))
            .unwrap()
            .mark_pending_old_copy(
                &hash(b"new\n"),
                &hash(b"never written\n"),
                "x",
                "y",
                "appFolder",
            )
            .unwrap();
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        assert!(document.interrupted_save.is_none());
        assert!(store.read(&key).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
    }

    #[test]
    fn a_changed_or_missing_old_copy_is_never_put_back() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("undo.md");
        std::fs::write(&file, "one\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let saved = save(&state, &file, b"one\n", "two\n").unwrap();
        // Another app changed notes.old.md after the save.
        std::fs::write(old_copy(&state, &file, 1), "edited elsewhere\n").unwrap();
        let refused = standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            saved.old_copy_hash.clone().unwrap(),
            saved.after_hash.clone(),
            None,
        )
        .unwrap_err();
        assert!(refused.contains("changed since"), "{refused}");
        assert!(standalone_old_copy_compare(
            &state,
            text(&file),
            1,
            saved.old_copy_hash.unwrap(),
            None
        )
        .unwrap_err()
        .starts_with("Can't compare"));
        assert!(standalone_old_copy_restore(
            &state,
            text(&file),
            5,
            hash(b"x"),
            saved.after_hash,
            None
        )
        .is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
    }

    #[test]
    fn the_startup_notice_says_how_many_looks_were_tidied_and_nothing_when_none() {
        assert!(tidied_looks_notice(0).is_none());
        let one = tidied_looks_notice(1).unwrap();
        assert_eq!(one.code, TIDIED_LOOKS_NOTICE);
        assert!(one.detail.contains("a temporary look at a folder"));
        assert!(one.detail.ends_with("Its notes are kept."));
        let many = tidied_looks_notice(3).unwrap();
        assert!(many
            .detail
            .starts_with("Code Hangar tidied up 3 temporary looks"));
        assert!(many.detail.ends_with("Their notes are kept."));
    }

    /// A save cut short, with a draft already kept for this file.
    fn torn_with_a_draft(state: &AppState, file: &Path, draft: &str) {
        let store = VersionStore::new(versions_root(state).unwrap());
        standalone_draft_save(state, text(file), hash(b"before\n"), draft.to_string()).unwrap();
        put_old_copy(state, file, 1, "before\n");
        store
            .lock(&key_text(file).unwrap())
            .unwrap()
            .mark_pending_old_copy(
                &hash(b"before\n"),
                &hash(draft.as_bytes()),
                "plan.old.md",
                ".codehangar-copy-1-2.tmp",
                "appFolder",
            )
            .unwrap();
        std::fs::write(file, &draft.as_bytes()[..6]).unwrap();
    }

    /// Putting back the text from before an unfinished save never deletes
    /// the draft, which may be the only copy of what the person typed.
    #[test]
    fn a_draft_survives_putting_back_the_text_from_before_an_unfinished_save() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("plan.md");
        std::fs::write(&file, "before\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let typed = "the only copy of what I typed\n";
        torn_with_a_draft(&state, &file, typed);

        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        let interrupted = document
            .interrupted_save
            .expect("the unfinished save is reported");
        let put_back = standalone_old_copy_restore(
            &state,
            text(&file),
            interrupted.old_copy_depth.unwrap(),
            interrupted.before_hash.clone(),
            interrupted.current_hash.clone().unwrap(),
            interrupted.old_copy_location.clone(),
        )
        .unwrap();
        assert!(
            put_back.message.starts_with("Put back."),
            "{}",
            put_back.message
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before\n");
        let draft = standalone_draft_read(&state, text(&file))
            .unwrap()
            .expect("the draft is still there");
        assert_eq!(draft.text, typed);
        assert_eq!(draft.base_hash, hash(b"before\n"));

        // Undo and Put back from the list keep a waiting draft too.
        let saved = save(&state, &file, b"before\n", "saved\n").unwrap();
        standalone_draft_save(
            &state,
            text(&file),
            saved.after_hash.clone(),
            "typed after\n".into(),
        )
        .unwrap();
        standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            saved.old_copy_hash.unwrap(),
            saved.after_hash,
            saved.old_copy_location,
        )
        .unwrap();
        assert_eq!(
            standalone_draft_read(&state, text(&file))
                .unwrap()
                .unwrap()
                .text,
            "typed after\n"
        );
        // Only a real save of the draft, or Discard, deletes it.
        assert!(standalone_draft_discard(&state, text(&file)).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn old_copies_folder_preflight_uses_current_then_legacy_without_opening_explorer() {
        use crate::inplace_write::{chain_folder, CopyPlace};

        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir(&data_dir).unwrap();
        let state = state_with_data_dir(&data_dir);
        let file = temp.path().join("project").join("notes.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "# Notes\n").unwrap();
        let current = chain_folder(&file, CopyPlace::AppFolder, &data_dir).unwrap();
        let legacy = chain_folder(&file, CopyPlace::AppFolderByLetter, &data_dir).unwrap();
        assert_ne!(current, legacy);

        std::fs::create_dir_all(&legacy).unwrap();
        assert_eq!(
            super::super::editing::old_copies_folder_for_open(&state, &text(&file)).unwrap(),
            legacy
        );
        std::fs::create_dir_all(&current).unwrap();
        assert_eq!(
            super::super::editing::old_copies_folder_for_open(&state, &text(&file)).unwrap(),
            current
        );
    }

    #[cfg(windows)]
    #[test]
    fn old_copies_folder_preflight_refuses_a_linked_parent_without_opening_explorer() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir(&data_dir).unwrap();
        let state = state_with_data_dir(&data_dir);
        let file = temp.path().join("project").join("notes.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "# Notes\n").unwrap();
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let old_copies = data_dir.join(crate::inplace_write::OLD_COPIES_FOLDER);
        if !junction(&elsewhere, &old_copies) {
            return;
        }

        let refused =
            super::super::editing::old_copies_folder_for_open(&state, &text(&file)).unwrap_err();
        assert!(
            refused.contains("linked") || refused.contains("junction"),
            "{refused}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn settings_write_never_opens_a_preseeded_old_temp_hardlink() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());
        let victim = temp.path().join("unrelated.txt");
        std::fs::write(&victim, b"never truncate this file").unwrap();
        let old_temp = temp
            .path()
            .join(format!(".viewer-settings.json.tmp-{}", std::process::id()));
        std::fs::hard_link(&victim, &old_temp).unwrap();

        assert!(
            standalone_set_keep_old_copy_next_to_file(&state, true)
                .unwrap()
                .keep_old_copy_next_to_file
        );
        assert_eq!(std::fs::read(&victim).unwrap(), b"never truncate this file");
        assert_eq!(
            std::fs::read(&old_temp).unwrap(),
            b"never truncate this file"
        );
        assert!(
            standalone_viewer_settings(&state)
                .unwrap()
                .keep_old_copy_next_to_file
        );
        assert!(
            !standalone_set_keep_old_copy_next_to_file(&state, false)
                .unwrap()
                .keep_old_copy_next_to_file
        );
        assert_eq!(std::fs::read(&victim).unwrap(), b"never truncate this file");
    }

    /// Product contract: old copies go to Code Hangar's folder; the
    /// switch keeps them next to the file, except in folders AI tools load by
    /// themselves, and the save says why.
    #[test]
    fn old_copies_go_next_to_the_file_only_when_asked_and_never_in_ai_folders() {
        let temp = tempfile::tempdir().unwrap();
        let state = state_with_data_dir(temp.path());
        assert!(
            !standalone_viewer_settings(&state)
                .unwrap()
                .keep_old_copy_next_to_file
        );
        let file = temp.path().join("notes").join("plan.md");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "one\n").unwrap();
        // "Open the old copies folder" before any copy was kept there.
        assert!(standalone_old_copies_folder_open(&state, text(&file))
            .unwrap_err()
            .contains("hasn't kept an old copy"));
        save(&state, &file, b"one\n", "two\n").unwrap();
        assert!(alone_in_its_folder(&file));

        let on = standalone_set_keep_old_copy_next_to_file(&state, true).unwrap();
        assert!(on.keep_old_copy_next_to_file);
        assert!(
            standalone_viewer_settings(&state)
                .unwrap()
                .keep_old_copy_next_to_file
        );
        let saved = save(&state, &file, b"two\n", "three\n").unwrap();
        assert_eq!(saved.old_copy_location.as_deref(), Some("nextToFile"));
        assert_eq!(saved.old_copy_note, None);
        assert!(
            saved.message.contains("next to plan.md as plan.old.md"),
            "{}",
            saved.message
        );
        assert_eq!(std::fs::read_to_string(beside(&file, 1)).unwrap(), "two\n");
        let listed: Vec<(String, u32, String)> = standalone_old_copies(&state, text(&file))
            .unwrap()
            .into_iter()
            .map(|copy| (copy.location, copy.depth, copy.name))
            .collect();
        assert_eq!(
            listed,
            [
                ("appFolder".to_string(), 1, "plan.old.md".to_string()),
                ("nextToFile".to_string(), 1, "plan.old.md".to_string()),
            ]
        );

        // A file in a folder an AI tool loads by itself: the switch is on,
        // yet the copy goes to Code Hangar's folder, and the save says why.
        let command = temp
            .path()
            .join("proj")
            .join(".claude")
            .join("commands")
            .join("deploy.md");
        std::fs::create_dir_all(command.parent().unwrap()).unwrap();
        std::fs::write(&command, "deploy\n").unwrap();
        let saved = save(&state, &command, b"deploy\n", "deploy v2\n").unwrap();
        assert_eq!(saved.old_copy_location.as_deref(), Some("appFolder"));
        let note = saved.old_copy_note.clone().expect("the save says why");
        assert!(
            note.contains("a folder Claude Code loads by itself (.claude/commands)"),
            "{note}"
        );
        assert!(note.contains("not next to it"), "{note}");
        assert!(saved.message.ends_with(&note), "{}", saved.message);
        assert!(alone_in_its_folder(&command), "no deploy.old.md next to it");
        assert_eq!(old_copy_names(&state, &command), ["deploy.old.md"]);

        // Off again: the next save goes back to Code Hangar's folder, and the
        // AI-folder note isn't repeated when there was nothing to explain.
        standalone_set_keep_old_copy_next_to_file(&state, false).unwrap();
        let saved = save(&state, &command, b"deploy v2\n", "deploy v3\n").unwrap();
        assert_eq!(saved.old_copy_note, None);
        let saved = save(&state, &file, b"three\n", "four\n").unwrap();
        assert_eq!(saved.old_copy_location.as_deref(), Some("appFolder"));
        assert!(!beside(&file, 2).exists());
    }

    /// Migration: copies an earlier build made next to a file stay there, are
    /// listed, compared and put back.
    #[test]
    fn copies_an_earlier_build_kept_next_to_the_file_are_still_listed_and_put_back() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("legacy.md");
        std::fs::write(&file, "now\n").unwrap();
        std::fs::write(beside(&file, 1), "older\n").unwrap();
        std::fs::write(beside(&file, 2), "oldest\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let copies = standalone_old_copies(&state, text(&file)).unwrap();
        assert_eq!(copies.len(), 2);
        assert!(copies.iter().all(|copy| copy.location == "nextToFile"));
        assert_eq!(copies[1].name, "legacy.old.old.md");
        let comparison = standalone_old_copy_compare(
            &state,
            text(&file),
            2,
            copies[1].blake3.clone().unwrap(),
            None,
        )
        .unwrap();
        assert!(!comparison.already_current);
        standalone_old_copy_restore(
            &state,
            text(&file),
            2,
            copies[1].blake3.clone().unwrap(),
            hash(b"now\n"),
            Some("nextToFile".to_string()),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "oldest\n");
        // The text it replaced went to Code Hangar's folder; the copies next to
        // the file stay as they were.
        assert_eq!(
            std::fs::read_to_string(old_copy(&state, &file, 1)).unwrap(),
            "now\n"
        );
        assert_eq!(
            std::fs::read_to_string(beside(&file, 1)).unwrap(),
            "older\n"
        );
        assert_eq!(
            std::fs::read_to_string(beside(&file, 2)).unwrap(),
            "oldest\n"
        );
    }

    /// A name of 252 characters or more leaves no room for ".old": editing
    /// is off, and a save says the name is too long, not that the file is its
    /// own oldest copy.
    #[test]
    fn a_name_with_no_room_for_an_old_copy_is_not_edited() {
        let temp = tempfile::tempdir().unwrap();
        let name = format!("{}.md", "n".repeat(249));
        let file = temp.path().join(&name);
        std::fs::write(&file, "now\n").unwrap();
        let state = state_with_data_dir(temp.path());
        if let Ok(document) = standalone_open(&state, text(&file), PreviewMode::Source, false) {
            assert!(!document.editable);
            if document.preview.state == PreviewState::Ready {
                assert_eq!(
                    document.not_editable_reason.as_deref(),
                    Some(EDIT_NAME_TOO_LONG)
                );
            }
        }
        let refused = save(&state, &file, b"now\n", "changed\n").unwrap_err();
        assert!(refused.contains("name is too long"), "{refused}");
        assert!(!refused.contains(&name), "{refused}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "now\n");
    }

    /// "Keep the file as it is" never deletes a temporary copy that holds
    /// the only copy of the text from before: it joins the chain.
    #[test]
    fn keep_the_file_as_it_is_keeps_a_temp_copy_that_is_the_only_copy() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("plan.md");
        std::fs::write(&file, "torn t").unwrap();
        let state = state_with_data_dir(temp.path());
        let store = VersionStore::new(versions_root(&state).unwrap());
        // The crash came after the copy was written, before it got its name.
        let chain = old_copy(&state, &file, 1).parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&chain).unwrap();
        let leftover = ".codehangar-copy-9-9.tmp";
        std::fs::write(chain.join(leftover), "before\n").unwrap();
        store
            .lock(&key_text(&file).unwrap())
            .unwrap()
            .mark_pending_old_copy(
                &hash(b"before\n"),
                &hash(b"after\n"),
                "plan.old.md",
                leftover,
                "appFolder",
            )
            .unwrap();
        standalone_interrupted_keep(&state, text(&file)).unwrap();
        assert!(!chain.join(leftover).exists());
        assert_eq!(
            std::fs::read_to_string(old_copy(&state, &file, 1)).unwrap(),
            "before\n"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "torn t");
    }

    /// In a folder that tells letter case apart, `Notes.md` and `notes.md`
    /// keep their own drafts and old copies. Needs a folder Windows can make
    /// case-sensitive (fsutil); skipped where it can't.
    #[cfg(windows)]
    #[test]
    fn two_files_that_differ_only_in_case_never_share_drafts_or_copies() {
        use std::process::{Command, Stdio};
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("cs");
        std::fs::create_dir_all(&folder).unwrap();
        let made = Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&folder)
            .arg("enable")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            return;
        }
        let upper = folder.join("Notes.md");
        let lower = folder.join("notes.md");
        std::fs::write(&upper, "upper\n").unwrap();
        std::fs::write(&lower, "lower\n").unwrap();
        if std::fs::read_to_string(&upper).unwrap() != "upper\n" {
            return;
        }
        let state = state_with_data_dir(temp.path());
        assert!(crate::inplace_write::exact_case_path(&upper));
        standalone_draft_save(&state, text(&upper), hash(b"upper\n"), "U".into()).unwrap();
        assert!(standalone_draft_read(&state, text(&lower))
            .unwrap()
            .is_none());
        save(&state, &upper, b"upper\n", "upper 2\n").unwrap();
        save(&state, &lower, b"lower\n", "lower 2\n").unwrap();
        let copies = |file: &Path| {
            standalone_old_copies(&state, text(file))
                .unwrap()
                .into_iter()
                .map(|copy| std::fs::read_to_string(&copy.path).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(copies(&upper), ["upper\n"]);
        assert_eq!(copies(&lower), ["lower\n"]);
    }

    // --- Records kept per drive, not per drive letter ------------------------------

    use crate::viewer_volume::{use_provider, Drive, DriveOf, ProviderGuard};

    /// Stand in for Windows: every path is on the drive `id`, whose root is
    /// `root` (the folder the test uses as the drive `E:`). Two calls with one
    /// root and two ids are two drives that Windows gave the same letter.
    fn on_drive(id: &'static str, root: &Path) -> ProviderGuard {
        let root = root.to_path_buf();
        use_provider(move |_| {
            DriveOf::Known(Drive {
                id: id.to_string(),
                root: root.clone(),
            })
        })
    }

    fn old_copy_texts(state: &AppState, file: &Path) -> Vec<(String, String)> {
        standalone_old_copies(state, text(file))
            .unwrap()
            .into_iter()
            .map(|copy| (copy.location, std::fs::read_to_string(&copy.path).unwrap()))
            .collect()
    }

    /// Two removable drives that get the same letter, one after the other:
    /// the second never sees the first one's old copies, draft or unfinished
    /// save, and the first gets all of them back when it returns.
    #[test]
    fn two_drives_that_share_a_letter_never_share_old_copies_drafts_or_journals() {
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().join("drive");
        std::fs::create_dir_all(drive.join("notes")).unwrap();
        let file = drive.join("notes").join("plan.md");
        let state = state_with_data_dir(temp.path());
        let store = VersionStore::new(versions_root(&state).unwrap());

        // Drive A: a save, a draft, and a journal left by a crash after the
        // write (the file already holds its "after").
        let key_a = {
            let _a = on_drive("AAAA1111", &drive);
            std::fs::write(&file, "drive A\n").unwrap();
            let saved = save(&state, &file, b"drive A\n", "A saved\n").unwrap();
            standalone_draft_save(
                &state,
                text(&file),
                saved.after_hash.clone(),
                "A draft\n".into(),
            )
            .unwrap();
            let key = key_text(&file).unwrap();
            assert!(key.starts_with("drive:AAAA1111|"), "{key}");
            store
                .lock_showing(&key, Some(&text(&file)))
                .unwrap()
                .mark_pending_old_copy(
                    &hash(b"drive A\n"),
                    &hash(b"A saved\n"),
                    "plan.old.md",
                    ".codehangar-copy-1-2.tmp",
                    "appFolder",
                )
                .unwrap();
            key
        };

        // Drive B, plugged in later as E: too, with its own plan.md.
        {
            let _b = on_drive("BBBB2222", &drive);
            std::fs::write(&file, "drive B\n").unwrap();
            assert_ne!(key_text(&file).unwrap(), key_a);
            assert!(
                old_copy_names(&state, &file).is_empty(),
                "A's copies shown on B"
            );
            assert!(
                standalone_draft_read(&state, text(&file))
                    .unwrap()
                    .is_none(),
                "A's draft offered for B's file"
            );
            let document =
                standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
            assert!(
                document.interrupted_save.is_none(),
                "A's journal shown on B"
            );
            // The summary lists A's journal, and doesn't settle it against B.
            let summary = standalone_versions_summary(&state).unwrap();
            assert_eq!(summary.interrupted.len(), 1);
            assert_eq!(summary.interrupted[0].path, text(&file));
            // B saves freely, and its chain is its own.
            save(&state, &file, b"drive B\n", "B saved\n").unwrap();
            assert_eq!(
                old_copy_texts(&state, &file),
                [("appFolder".to_string(), "drive B\n".to_string())]
            );
        }

        // Drive A comes back as E: with its own text: everything is there.
        {
            let _a = on_drive("AAAA1111", &drive);
            std::fs::write(&file, "A saved\n").unwrap();
            assert_eq!(
                old_copy_texts(&state, &file),
                [("appFolder".to_string(), "drive A\n".to_string())]
            );
            let draft = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
            assert_eq!(draft.text, "A draft\n");
            assert!(draft.file_matches && !draft.older_layout);
            // Its journal is settled against its own file now.
            let summary = standalone_versions_summary(&state).unwrap();
            assert!(summary.interrupted.is_empty(), "{summary:?}");
            assert!(store.read(&key_a).unwrap().is_none());
        }
    }

    /// A drive Code Hangar can't tell apart keeps nothing: editing is off,
    /// and a save or a draft is refused before anything is written.
    #[test]
    fn a_drive_code_hangar_cant_tell_is_not_edited_and_keeps_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("plan.md");
        std::fs::write(&file, "one\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let _unknown = use_provider(|_| DriveOf::Unknown);
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        assert!(!document.editable);
        assert_eq!(
            document.not_editable_reason.as_deref(),
            Some(EDIT_DRIVE_UNKNOWN)
        );
        let refused = save(&state, &file, b"one\n", "two\n").unwrap_err();
        assert!(
            refused.starts_with("Not saved: Code Hangar can't tell which drive"),
            "{refused}"
        );
        assert!(refused.ends_with("Nothing was changed."), "{refused}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
        assert!(standalone_draft_save(&state, text(&file), hash(b"one\n"), "x".into()).is_err());
        assert!(!data_dir(&state)
            .join(crate::inplace_write::OLD_COPIES_FOLDER)
            .exists());
    }

    /// Records an earlier Code Hangar kept under the drive letter stay listed
    /// and usable, said as such, and nothing of them is lost or overwritten.
    #[test]
    fn records_kept_under_the_drive_letter_are_still_listed_and_used() {
        use crate::inplace_write::{chain_folder, old_copy_name, CopyPlace};
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        let file = drive.join("plan.md");
        std::fs::write(&file, "now\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let _a = on_drive("AAAA1111", &drive);

        // An old copy in the earlier mirror, by drive letter.
        let earlier = chain_folder(&file, CopyPlace::AppFolderByLetter, &data_dir(&state)).unwrap();
        std::fs::create_dir_all(&earlier).unwrap();
        std::fs::write(earlier.join(old_copy_name("plan.md", 1)), "earlier\n").unwrap();
        let copies = standalone_old_copies(&state, text(&file)).unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].location, "appFolderEarlier");
        // Put back from there: the text it replaces goes to the chain by drive.
        standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            hash(b"earlier\n"),
            hash(b"now\n"),
            Some("appFolderEarlier".into()),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "earlier\n");
        let mut texts = old_copy_texts(&state, &file);
        texts.sort();
        assert_eq!(
            texts,
            [
                ("appFolder".to_string(), "now\n".to_string()),
                ("appFolderEarlier".to_string(), "earlier\n".to_string()),
            ]
        );

        // A draft under the drive letter that matches the file: it is taken
        // as this file's and copied under the drive (copied and checked).
        let letter_key = legacy_key_text(&file);
        let drive_key = key_text(&file).unwrap();
        let store = drafts(&state);
        store
            .save(&letter_key, &hash(b"earlier\n"), "mine\n")
            .unwrap();
        let draft = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
        assert_eq!(draft.text, "mine\n");
        assert!(draft.file_matches && !draft.older_layout);
        // Copied only: the older one stays until this copy is saved or discarded.
        assert_eq!(store.read(&letter_key).unwrap().unwrap().text, "mine\n");
        assert_eq!(store.read(&drive_key).unwrap().unwrap().text, "mine\n");
        assert!(standalone_draft_discard(&state, text(&file)).unwrap());
        // Discarding the copy discards the draft it was: both go.
        assert!(store.read(&letter_key).unwrap().is_none());
        assert!(store.read(&drive_key).unwrap().is_none());
    }

    /// A draft under the drive letter is only ever copied when a file
    /// matches it, never moved. Two drives Windows gave the same letter hold
    /// identical files: B opening its file never takes A's draft away, and A
    /// still finds it. The older draft goes only when a copy of it is saved
    /// into the file (or discarded, or chosen with Continue).
    #[test]
    fn an_older_draft_is_copied_not_moved_when_the_file_matches() {
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        let file = drive.join("plan.md");
        std::fs::write(&file, "same\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let letter_key = legacy_key_text(&file);
        let store = drafts(&state);
        store
            .save(&letter_key, &hash(b"same\n"), "A's draft\n")
            .unwrap();

        // Drive B, with an identical file, opens it first.
        {
            let _b = on_drive("BBBB2222", &drive);
            let draft = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
            assert_eq!(draft.text, "A's draft\n");
            assert!(draft.file_matches && !draft.older_layout);
        }
        assert_eq!(
            store.read(&letter_key).unwrap().unwrap().text,
            "A's draft\n",
            "B opening its file took A's draft away"
        );

        // Drive A comes back: its draft is still found.
        let _a = on_drive("AAAA1111", &drive);
        let draft = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
        assert_eq!(draft.text, "A's draft\n");
        assert!(draft.file_matches && !draft.older_layout);
        // Typing on keeps it a copy; the older draft still waits.
        standalone_draft_save(&state, text(&file), hash(b"same\n"), "A typed\n".into()).unwrap();
        assert!(store.read(&letter_key).unwrap().is_some());
        // Saved into the file: the older draft it was goes with it.
        save_continuing(&state, &file, b"same\n", "A typed\n").unwrap();
        assert!(store.read(&letter_key).unwrap().is_none());
        assert!(standalone_draft_read(&state, text(&file))
            .unwrap()
            .is_none());
    }

    /// Before a waiting draft is offered, or an unfinished save is put back,
    /// the file's hash is checked against the one recorded with it. A draft
    /// under the drive letter whose file doesn't match may be another drive's:
    /// it is said so, never brought back on its own and never overwritten.
    #[test]
    fn a_hash_mismatch_keeps_both_and_never_mixes_them() {
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        let file = drive.join("plan.md");
        std::fs::write(&file, "drive B text\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let _b = on_drive("BBBB2222", &drive);
        let letter_key = legacy_key_text(&file);
        let store = drafts(&state);
        store
            .save(&letter_key, &hash(b"drive A text\n"), "A's draft\n")
            .unwrap();

        let draft = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
        assert!(draft.older_layout && !draft.file_matches, "{draft:?}");
        assert_eq!(draft.text, "A's draft\n");
        assert!(
            store.read(&letter_key).unwrap().is_some(),
            "moved without a match"
        );

        // Typing here keeps its own draft; the older one is never written over.
        standalone_draft_save(
            &state,
            text(&file),
            hash(b"drive B text\n"),
            "B typed\n".into(),
        )
        .unwrap();
        assert_eq!(
            store.read(&letter_key).unwrap().unwrap().text,
            "A's draft\n"
        );
        let current = standalone_draft_read(&state, text(&file)).unwrap().unwrap();
        assert_eq!(current.text, "B typed\n");
        assert!(current.file_matches && !current.older_layout);
        // "Continue anyway" never replaces a newer draft: both stay.
        assert!(standalone_draft_continue_older(&state, text(&file))
            .unwrap_err()
            .contains("Both are kept"));
        assert_eq!(
            store.read(&letter_key).unwrap().unwrap().text,
            "A's draft\n"
        );
        // Discard deletes only the newer draft; the older one waits again.
        assert!(standalone_draft_discard(&state, text(&file)).unwrap());
        assert!(
            standalone_draft_read(&state, text(&file))
                .unwrap()
                .unwrap()
                .older_layout
        );
        // The person chooses it: it moves under the drive, keeping the hash
        // it started from, so the Viewer still says the file changed.
        let continued = standalone_draft_continue_older(&state, text(&file)).unwrap();
        assert_eq!(continued.text, "A's draft\n");
        assert_eq!(continued.base_hash, hash(b"drive A text\n"));
        assert!(!continued.older_layout && !continued.file_matches);
        assert!(store.read(&letter_key).unwrap().is_none());
        // Deleting an older draft happens only when asked.
        store.save(&letter_key, "other", "older again\n").unwrap();
        assert!(standalone_draft_delete_older(&state, text(&file)).unwrap());
        assert!(store.read(&letter_key).unwrap().is_none());
        assert_eq!(
            standalone_draft_read(&state, text(&file))
                .unwrap()
                .unwrap()
                .text,
            "A's draft\n"
        );

        // An unfinished save recorded under the drive letter: reported as
        // such, nothing else is saved over it, and only the text from before
        // (bound to its hash) can be put back.
        let letter_versions = VersionStore::new(versions_root(&state).unwrap());
        let earlier = crate::inplace_write::chain_folder(
            &file,
            crate::inplace_write::CopyPlace::AppFolderByLetter,
            &data_dir(&state),
        )
        .unwrap();
        std::fs::create_dir_all(&earlier).unwrap();
        std::fs::write(earlier.join("plan.old.md"), "before\n").unwrap();
        letter_versions
            .lock(&letter_key)
            .unwrap()
            .mark_pending_old_copy(
                &hash(b"before\n"),
                &hash(b"after\n"),
                "plan.old.md",
                ".codehangar-copy-1-2.tmp",
                "appFolder",
            )
            .unwrap();
        let document = standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
        let interrupted = document.interrupted_save.expect("reported");
        assert!(interrupted.older_layout);
        assert_eq!(
            interrupted.old_copy_location.as_deref(),
            Some("appFolderEarlier")
        );
        assert_eq!(
            save(&state, &file, b"drive B text\n", "else\n").unwrap_err(),
            SAVE_INTERRUPTED
        );
        // A copy whose text isn't the one recorded is refused.
        assert!(standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            hash(b"not before\n"),
            hash(b"drive B text\n"),
            interrupted.old_copy_location.clone(),
        )
        .is_err());
        standalone_old_copy_restore(
            &state,
            text(&file),
            1,
            interrupted.before_hash.clone(),
            interrupted.current_hash.clone().unwrap(),
            interrupted.old_copy_location.clone(),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before\n");
        assert!(letter_versions.read(&letter_key).unwrap().is_none());
        assert!(
            standalone_open(&state, text(&file), PreviewMode::Source, false)
                .unwrap()
                .interrupted_save
                .is_none()
        );
        // Nothing was lost: the text it replaced is the newest old copy.
        assert!(old_copy_texts(&state, &file)
            .contains(&("appFolder".to_string(), "drive B text\n".to_string())));
    }

    /// A journal an earlier Code Hangar kept under the drive letter may be
    /// another drive's, whose file only looks the same. Settled on its own
    /// (the file holds one side of that save), it never deletes the version
    /// kept with it, and its temporary copy joins the old copies instead of
    /// being removed.
    #[test]
    fn settling_a_journal_under_the_drive_letter_never_deletes_what_it_kept() {
        use crate::inplace_write::{chain_folder, old_copy_name, CopyPlace};
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().join("drive");
        std::fs::create_dir_all(&drive).unwrap();
        let file = drive.join("plan.md");
        std::fs::write(&file, "before\n").unwrap();
        let state = state_with_data_dir(temp.path());
        let store = VersionStore::new(versions_root(&state).unwrap());
        let _b = on_drive("BBBB2222", &drive);
        let letter_key = legacy_key_text(&file);
        let settled = |store: &VersionStore| {
            let document =
                standalone_open(&state, text(&file), PreviewMode::Source, false).unwrap();
            assert!(document.interrupted_save.is_none());
            assert!(store
                .read(&letter_key)
                .unwrap()
                .is_some_and(|manifest| manifest.pending.is_none()));
        };

        // An older Code Hangar's save with a kept version; the file holds the
        // text from before (nothing was written, as far as this file shows).
        {
            let versions = store.lock(&letter_key).unwrap();
            let kept = versions
                .keep(b"before\n", &hash(b"before\n"), REASON_BEFORE_EDIT)
                .unwrap();
            versions
                .mark_pending(kept.id, &hash(b"before\n"), &hash(b"after\n"))
                .unwrap();
        }
        settled(&store);
        assert_eq!(
            standalone_versions(&state, text(&file)).unwrap().len(),
            1,
            "the version kept with it was deleted"
        );

        // A save whose temporary copy holds text this file never had (another
        // drive's); the file holds that save's "after".
        let earlier = chain_folder(&file, CopyPlace::AppFolderByLetter, &data_dir(&state)).unwrap();
        std::fs::create_dir_all(&earlier).unwrap();
        let leftover = ".codehangar-copy-7-7.tmp";
        std::fs::write(earlier.join(leftover), "another drive's text\n").unwrap();
        store
            .lock(&letter_key)
            .unwrap()
            .mark_pending_old_copy(
                &hash(b"another drive's before\n"),
                &hash(b"before\n"),
                "plan.old.md",
                leftover,
                "appFolder",
            )
            .unwrap();
        settled(&store);
        assert!(!earlier.join(leftover).exists());
        assert_eq!(
            std::fs::read_to_string(earlier.join(old_copy_name("plan.md", 1))).unwrap(),
            "another drive's text\n",
            "the temporary copy was removed instead of kept"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before\n");
    }
}
