//! Reading files correctly and safely, whether they belong to a project or not:
//! Markdown extensions, text encodings, the Protected Zone by full path and the
//! private-file rules for files outside the projects.

use crate::*;
use hangar_core::{FileKind, PreviewMode, PreviewPolicy, PreviewState, ScannedFile};
use std::fs;
use std::path::Path;
use tempfile::tempdir;

const FULL_POLICY: PreviewPolicy = PreviewPolicy {
    allow_sensitive_reveal: true,
    relax_non_strong_protected_preview: true,
};

fn transient(
    path: &Path,
    project_id: i64,
    mode: PreviewMode,
    policy: PreviewPolicy,
) -> FilePreview {
    transient_limited(path, project_id, mode, policy, PREVIEW_LIMIT_BYTES)
}

fn transient_limited(
    path: &Path,
    project_id: i64,
    mode: PreviewMode,
    policy: PreviewPolicy,
    limit: u64,
) -> FilePreview {
    let identity = hangar_fs::inspect_path_identity(path);
    let absolute = path.to_string_lossy().to_string();
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    Db::transient_file_preview_with_limit(
        TransientPreviewTarget {
            node_id: -1,
            project_id,
            absolute_path: &absolute,
            relative_path: &name,
            policy_path: &absolute,
            identity: &identity,
            // Project -1 is outside the projects by itself; real ids test both.
            outside_projects: false,
        },
        mode,
        policy,
        limit,
    )
}

/// A temporary look has a real (ad-hoc) project id. Its first frame must not
/// tell the reader to change a Settings option that does nothing there, then
/// switch to the outside-the-projects message once the scan catches up.
#[test]
fn a_temporary_look_first_frame_gives_the_outside_projects_reason() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(".env");
    fs::write(&path, "SYNTHETIC_SECRET=not-real").unwrap();
    let identity = hangar_fs::inspect_path_identity(&path);
    let absolute = path.to_string_lossy().to_string();
    let target = |outside_projects| TransientPreviewTarget {
        node_id: -1,
        project_id: 7,
        absolute_path: &absolute,
        relative_path: ".env",
        policy_path: &absolute,
        identity: &identity,
        outside_projects,
    };

    let outside = Db::transient_file_preview(target(true), PreviewMode::Source, FULL_POLICY);
    assert_eq!(outside.state, PreviewState::Blocked);
    assert!(outside.source.is_none());
    assert_eq!(
        outside.blocked_reason.as_deref(),
        Some(OUTSIDE_PROJECTS_PRIVATE_REASON)
    );

    let default =
        Db::transient_file_preview(target(true), PreviewMode::Source, PreviewPolicy::default());
    assert_eq!(
        default.blocked_reason.as_deref(),
        Some(OUTSIDE_PROJECTS_PRIVATE_REASON)
    );

    // The same file inside a registered project still follows the settings.
    let in_project = Db::transient_file_preview(target(false), PreviewMode::Source, FULL_POLICY);
    assert_eq!(in_project.state, PreviewState::Ready);
}

/// A preview reads until the limit or the end of the file, never trusting one
/// read() call. A file bigger than any single read, with a multi-byte
/// character on every line, comes back whole and still UTF-8.
#[test]
fn a_preview_reads_the_whole_file_not_one_read_call() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.md");
    let line = "Größenangabe für Öl — ✓\n";
    let text = line.repeat((PREVIEW_LIMIT_BYTES as usize / 2) / line.len());
    assert!(text.len() > 64 * 1024);
    fs::write(&path, &text).unwrap();

    match read_disk_text_limited(&path.to_string_lossy(), PREVIEW_LIMIT_BYTES) {
        TextReadResult::Text(read) => {
            assert!(!read.truncated);
            assert_eq!(read.source.len(), text.len());
            assert_eq!(read.source, text);
            assert_eq!(read.encoding.as_str(), "utf-8");
        }
        _ => panic!("expected text"),
    }

    // Past the limit it says so, and the cut is never mid-character.
    let bigger = line.repeat(PREVIEW_LIMIT_BYTES as usize / line.len() + 10);
    fs::write(&path, &bigger).unwrap();
    match read_disk_text_limited(&path.to_string_lossy(), PREVIEW_LIMIT_BYTES) {
        TextReadResult::Text(read) => {
            assert!(read.truncated);
            assert!(!read.source.contains('\u{fffd}'));
            assert_eq!(read.encoding.as_str(), "utf-8");
        }
        _ => panic!("expected text"),
    }
}

fn unflagged(path: &Path, relative: &str) -> ScannedFile {
    ScannedFile {
        absolute_path: path.to_string_lossy().to_string(),
        relative_path: relative.to_string(),
        display_path: relative.to_string(),
        display_name: relative.to_string(),
        item_kind: "file".to_string(),
        is_markdown: false,
        is_context: false,
        is_sensitive: false,
        protected_level: None,
        child_count: 0,
        fully_scanned: true,
        collapse_default: false,
        scan_error: None,
        identity: None,
        body: None,
        body_unchanged: false,
    }
}

fn node_id_for(db: &Db, absolute: &Path) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT id FROM node WHERE path = ?1",
            params![absolute.to_string_lossy()],
            |row| row.get(0),
        )?)
    })
    .unwrap()
}

fn utf16(text: &str, little_endian: bool, with_mark: bool) -> Vec<u8> {
    let mut bytes = match (with_mark, little_endian) {
        (false, _) => Vec::new(),
        (true, true) => vec![0xFF, 0xFE],
        (true, false) => vec![0xFE, 0xFF],
    };
    for unit in text.encode_utf16() {
        bytes.extend(if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        });
    }
    bytes
}

/// Code Hangar registers itself in Windows for .markdown and .mdx, and Cursor
/// rules are .mdc: each must render, not arrive as one monospace block.
#[test]
fn every_registered_markdown_extension_renders_as_markdown() {
    let dir = tempdir().unwrap();
    for name in [
        "CHANGELOG.markdown",
        "README.mdx",
        "style.mdc",
        "UPPER.MARKDOWN",
    ] {
        let path = dir.path().join(name);
        fs::write(&path, "# Title\n\nSome *text*.\n\n<Widget prop=\"x\" />\n").unwrap();
        let preview = transient(&path, -1, PreviewMode::Rendered, PreviewPolicy::default());
        assert_eq!(preview.state, PreviewState::Ready, "{name}");
        assert_eq!(preview.file_kind, FileKind::Markdown, "{name}");
        let html = preview.rendered_html.unwrap();
        assert!(html.contains("<h1>Title</h1>"), "{name}: {html}");
        assert!(html.contains("<em>text</em>"), "{name}: {html}");
        // JSX and raw HTML stay inert text.
        assert!(html.contains("&lt;Widget"), "{name}: {html}");
        assert_eq!(preview.headings, ["Title"]);
    }
    // A plain text file is still shown as text.
    let text = dir.path().join("notes.txt");
    fs::write(&text, "# Not a heading here").unwrap();
    let preview = transient(&text, -1, PreviewMode::Rendered, PreviewPolicy::default());
    assert!(preview.rendered_html.unwrap().starts_with("<pre><code>"));
    assert_eq!(preview.file_kind, FileKind::Text);
}

#[test]
fn utf16_with_a_mark_is_read_in_both_byte_orders() {
    let dir = tempdir().unwrap();
    for (little_endian, expected) in [(true, "utf-16le"), (false, "utf-16be")] {
        let path = dir.path().join(format!("todo-{expected}.md"));
        fs::write(
            &path,
            utf16("# Notes\r\n\r\nLeçon.\r\n", little_endian, true),
        )
        .unwrap();
        let source = transient(&path, -1, PreviewMode::Source, PreviewPolicy::default());
        assert_eq!(source.state, PreviewState::Ready);
        assert_eq!(source.source.as_deref(), Some("# Notes\r\n\r\nLeçon.\r\n"));
        assert_eq!(source.text_encoding.as_deref(), Some(expected));
        let rendered = transient(&path, -1, PreviewMode::Rendered, PreviewPolicy::default());
        assert!(rendered.rendered_html.unwrap().contains("<h1>Notes</h1>"));
    }
}

#[test]
fn utf16_without_a_mark_and_utf32_stay_binary() {
    let dir = tempdir().unwrap();
    let no_mark = dir.path().join("no-mark.md");
    fs::write(&no_mark, utf16("# Notes", true, false)).unwrap();
    let utf32 = dir.path().join("utf32.md");
    fs::write(&utf32, [0xFF, 0xFE, 0, 0, b'#', 0, 0, 0, b' ', 0, 0, 0]).unwrap();
    for path in [&no_mark, &utf32] {
        let preview = transient(path, -1, PreviewMode::Source, PreviewPolicy::default());
        assert_eq!(preview.state, PreviewState::Unsupported);
        assert_eq!(preview.file_kind, FileKind::Binary);
        assert_eq!(preview.text_encoding, None);
    }
}

#[test]
fn a_legacy_ansi_file_is_shown_as_windows_1252() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.md");
    fs::write(&path, b"# Gr\xF6\xDFenangabe im Projekt\r\n").unwrap();
    let preview = transient(&path, -1, PreviewMode::Source, PreviewPolicy::default());
    assert_eq!(preview.state, PreviewState::Ready);
    assert_eq!(
        preview.source.as_deref(),
        Some("# Größenangabe im Projekt\r\n")
    );
    assert_eq!(preview.text_encoding.as_deref(), Some("windows-1252"));
}

#[test]
fn damaged_utf8_is_reported_as_not_utf8() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("mixed.md");
    fs::write(&path, b"Gr\xC3\xB6\xC3\x9Fenangabe \xE7 x").unwrap();
    let preview = transient(&path, -1, PreviewMode::Source, PreviewPolicy::default());
    assert_eq!(preview.text_encoding.as_deref(), Some("not-utf-8"));
    assert!(preview.source.unwrap().contains('\u{FFFD}'));
}

#[test]
fn a_read_cut_in_the_middle_of_a_character_is_trimmed() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("accents.md");
    fs::write(&path, "é".repeat(64)).unwrap();
    // 11 bytes: five whole characters and half of the sixth.
    let preview = transient_limited(&path, -1, PreviewMode::Source, PreviewPolicy::default(), 11);
    assert!(preview.truncated);
    assert_eq!(preview.source.as_deref(), Some("ééééé"));
    assert_eq!(preview.text_encoding.as_deref(), Some("utf-8"));
}

#[test]
fn utf8_encodings_are_named_and_the_bom_stays_in_the_source() {
    let dir = tempdir().unwrap();
    let plain = dir.path().join("plain.md");
    fs::write(&plain, "# Plain").unwrap();
    let bom = dir.path().join("bom.md");
    fs::write(&bom, b"\xEF\xBB\xBF# With mark\r\n").unwrap();
    let plain_preview = transient(&plain, -1, PreviewMode::Source, PreviewPolicy::default());
    assert_eq!(plain_preview.text_encoding.as_deref(), Some("utf-8"));
    let bom_source = transient(&bom, -1, PreviewMode::Source, PreviewPolicy::default());
    assert_eq!(bom_source.text_encoding.as_deref(), Some("utf-8-bom"));
    assert_eq!(
        bom_source.source.as_deref(),
        Some("\u{feff}# With mark\r\n")
    );
    // The rendered view drops the mark, so the heading is a heading.
    let bom_rendered = transient(&bom, -1, PreviewMode::Rendered, PreviewPolicy::default());
    assert_eq!(bom_rendered.headings, ["With mark"]);
    // A preview that read no text has no encoding.
    let missing = transient(
        &dir.path().join("gone.md"),
        -1,
        PreviewMode::Source,
        PreviewPolicy::default(),
    );
    assert_eq!(missing.text_encoding, None);
}

#[test]
fn a_fixture_body_reports_utf8() {
    let db = Db::open_memory().unwrap();
    let hit = db
        .quick_open("AGENTS.md", 10)
        .unwrap()
        .into_iter()
        .find(|result| result.label == "AGENTS.md")
        .unwrap();
    let preview = db
        .file_preview(hit.node_id, PreviewMode::Source, false)
        .unwrap();
    assert_eq!(preview.state, PreviewState::Ready);
    assert_eq!(preview.text_encoding.as_deref(), Some("utf-8"));
}

/// A file with no project behind it (project -1: the Viewer) never gets the
/// private-file settings, even when the caller sends them.
#[test]
fn a_file_outside_the_projects_is_never_auto_previewed_or_revealed() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("api-token.txt");
    fs::write(&path, "SYNTHETIC-NOT-A-TOKEN").unwrap();

    let outside = transient(&path, -1, PreviewMode::Source, FULL_POLICY);
    assert_eq!(outside.state, PreviewState::Blocked);
    assert!(outside.source.is_none());
    assert!(!outside.was_revealed);
    assert_eq!(
        outside.blocked_reason.as_deref(),
        Some(OUTSIDE_PROJECTS_PRIVATE_REASON)
    );

    // The same file with a project behind it still follows the settings.
    let in_project = transient(&path, 7, PreviewMode::Source, FULL_POLICY);
    assert_eq!(in_project.state, PreviewState::Ready);
    assert!(in_project.was_revealed);
}

fn load_env_root(db: &Db, adhoc: bool) -> (tempfile::TempDir, i64) {
    let dir = tempdir().unwrap();
    let root = dir.path().to_string_lossy().to_string();
    if adhoc {
        db.roots_add_adhoc(&root).unwrap();
    } else {
        db.roots_add(&root).unwrap();
    }
    let env = dir.path().join(".env");
    fs::write(&env, "SYNTHETIC_SECRET=not-real").unwrap();
    let mut file = unflagged(&env, ".env");
    file.is_sensitive = true;
    file.protected_level = Some("no_preview".to_string());
    db.load_scanned_root(&root, &[file], None).unwrap();
    let node_id = node_id_for(db, &env);
    (dir, node_id)
}

/// SECURITY_INVARIANTS: reveal is only for private files already inside a
/// registered project. A temporary look (ad-hoc root) is not one.
#[test]
fn a_temporary_look_blocks_reveal_and_relaxed_preview_with_the_outside_reason() {
    let db = Db::open_memory().unwrap();
    let (_dir, node_id) = load_env_root(&db, true);

    let revealed = db
        .file_reveal_with_policy(node_id, PreviewMode::Source, FULL_POLICY)
        .unwrap();
    assert_eq!(revealed.state, PreviewState::Blocked);
    assert!(revealed.source.is_none());
    assert!(!revealed.was_revealed);
    assert_eq!(
        revealed.blocked_reason.as_deref(),
        Some(OUTSIDE_PROJECTS_PRIVATE_REASON)
    );

    let relaxed = db
        .file_preview_with_policy(node_id, PreviewMode::Source, false, FULL_POLICY)
        .unwrap();
    assert_eq!(relaxed.state, PreviewState::Blocked);
    assert!(relaxed.source.is_none());
    assert_eq!(
        relaxed.blocked_reason.as_deref(),
        Some(OUTSIDE_PROJECTS_PRIVATE_REASON)
    );
}

#[test]
fn a_registered_project_still_allows_an_explicit_reveal() {
    let db = Db::open_memory().unwrap();
    let (_dir, node_id) = load_env_root(&db, false);
    let revealed = db
        .file_reveal_with_policy(node_id, PreviewMode::Source, FULL_POLICY)
        .unwrap();
    assert_eq!(revealed.state, PreviewState::Ready);
    assert!(revealed.was_revealed);
    let default = db
        .file_preview_with_policy(
            node_id,
            PreviewMode::Source,
            false,
            PreviewPolicy::default(),
        )
        .unwrap();
    assert_eq!(default.state, PreviewState::Blocked);
    assert_ne!(
        default.blocked_reason.as_deref(),
        Some(OUTSIDE_PROJECTS_PRIVATE_REASON)
    );
}

/// Rows stored before the scanner checked the full path carry no flags. A
/// root inside `.ssh` or `.git` must still block every one of them.
#[test]
fn rows_under_a_protected_root_block_even_without_stored_flags() {
    let db = Db::open_memory().unwrap();
    let dir = tempdir().unwrap();
    let ssh = dir.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    let key = ssh.join("id_ecdsa");
    fs::write(&key, "SYNTHETIC-NOT-A-KEY").unwrap();
    let git = dir.path().join("repo").join(".git");
    fs::create_dir_all(&git).unwrap();
    let config = git.join("config");
    fs::write(&config, "[remote]\n  url = synthetic\n").unwrap();

    for (root, file, relative, strong) in [
        (&ssh, &key, "id_ecdsa", true),
        (&git, &config, "config", false),
    ] {
        let root_path = root.to_string_lossy().to_string();
        db.roots_add(&root_path).unwrap();
        db.load_scanned_root(&root_path, &[unflagged(file, relative)], None)
            .unwrap();
        let node_id = node_id_for(&db, file);
        let preview = db
            .file_preview_with_policy(
                node_id,
                PreviewMode::Source,
                false,
                PreviewPolicy::default(),
            )
            .unwrap();
        assert_eq!(preview.state, PreviewState::Blocked, "{relative}");
        assert!(preview.source.is_none());
        let revealed = db
            .file_reveal_with_policy(node_id, PreviewMode::Source, FULL_POLICY)
            .unwrap();
        if strong {
            assert_eq!(revealed.state, PreviewState::Blocked);
            assert_eq!(revealed.blocked_reason.as_deref(), Some(NEVER_SHOWN_REASON));
        }
        let relaxed = db
            .file_preview_with_policy(node_id, PreviewMode::Source, false, FULL_POLICY)
            .unwrap();
        if strong {
            assert_eq!(relaxed.state, PreviewState::Blocked);
        }
    }
}

/// End to end: a temporary look at `.ssh` scanned by the real scanner stores
/// protected flags, blocks the preview and puts nothing in search.
#[test]
fn a_temporary_look_at_ssh_is_protected_and_never_indexed() {
    let db = Db::open_memory().unwrap();
    let dir = tempdir().unwrap();
    let ssh = dir.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    fs::write(ssh.join("notes.md"), "# Synthetic zyxwvutsrq notes").unwrap();
    fs::write(ssh.join("id_ecdsa"), "SYNTHETIC-NOT-A-KEY").unwrap();
    let root_path = ssh.to_string_lossy().to_string();
    db.roots_add_adhoc(&root_path).unwrap();
    let outcome = hangar_fs::scan_markdown_context_root(&ssh).unwrap();
    assert_eq!(outcome.indexed_documents, 0);
    db.load_scanned_root(&root_path, &outcome.files, None)
        .unwrap();

    let (flagged, fts_rows): (i64, i64) = db
        .with_conn(|conn| {
            let flagged = conn.query_row(
                "SELECT COUNT(*) FROM nav_item ni JOIN node n ON n.id = ni.node_id
                 WHERE n.path LIKE ?1 AND ni.protected_level IS NOT NULL AND ni.is_sensitive = 1",
                params![format!("{}%", root_path)],
                |row| row.get(0),
            )?;
            let fts_rows = conn.query_row(
                "SELECT COUNT(*) FROM document_fts WHERE body LIKE '%zyxwvutsrq%'",
                [],
                |row| row.get(0),
            )?;
            Ok((flagged, fts_rows))
        })
        .unwrap();
    assert_eq!(flagged, 2);
    assert_eq!(fts_rows, 0);
    assert!(db.search_documents("zyxwvutsrq", 10).unwrap().is_empty());

    for name in ["notes.md", "id_ecdsa"] {
        let node_id = node_id_for(&db, &ssh.join(name));
        let preview = db
            .file_preview_with_policy(node_id, PreviewMode::Source, false, FULL_POLICY)
            .unwrap();
        assert_eq!(preview.state, PreviewState::Blocked, "{name}");
        assert_eq!(preview.blocked_reason.as_deref(), Some(NEVER_SHOWN_REASON));
    }
}
