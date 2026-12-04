//! Adversarial edge-case integration tests for the reversible file pipeline.
//!
//! Targets the backup/quarantine/restore/purge pipeline through the crate's public API,
//! mirroring the fixture patterns of the unit tests in `restore.rs` / `quarantine.rs` /
//! `purge.rs`.
//!
//! Run:
//!   cargo test -p hangar-mutation --all-features --test adversarial_battery -- --nocapture
//!
//! Filesystem writes stay strictly under:
//!   - `tempfile::tempdir()` (auto-cleaned),
//!   - the repo-local `.local/adversarial-qa` scratch area (guard-cleaned per test), and
//!   - for the cross-volume test only, a self-cleaning `D:\codehangar-adv-qa-<pid>` dir
//!     (skipped when D:\ is absent/unwritable or temp already lives on D:).
//!
//! No real user data is ever touched.
#![cfg(feature = "mutation")]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hangar_test_fixtures::scratch::{ensure_plain_child, ScratchDir};
use rusqlite::Connection;

use hangar_mutation::{
    create_backup, ensure_journal_schema, inspect_local_mutation_file, load_verified_backup,
    permanent_delete_entry, quarantine, restore_entry, BackupItem, BackupLevel, BackupRequest,
    ConfirmAction, ConfirmTokenStore, ItemOutcome, PurgeError, QuarantineItem, QuarantineRequest,
    RestoreOutcome,
};

// ---------------------------------------------------------------------------
// Shared fixtures / helpers (same shape as the crate's own unit tests)
// ---------------------------------------------------------------------------

fn journaled_conn() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    ensure_journal_schema(&conn).unwrap();
    conn
}

fn item(source: &Path, relative: &str) -> QuarantineItem {
    let (expected_source_stamp, backup_hash) = inspect_local_mutation_file(source).unwrap();
    QuarantineItem {
        source: source.to_path_buf(),
        relative: relative.to_string(),
        expected_source_stamp,
        backup_hash,
    }
}

fn basic_request(quarantine_root: &Path, items: Vec<QuarantineItem>) -> QuarantineRequest<'_> {
    QuarantineRequest {
        quarantine_root,
        items,
        plan_json: "{}".to_string(),
        target_node_id: None,
        target_fingerprint: None,
        backup_id: 0,
        cleanup_root: None,
        include_protected: false,
        reparse_links: Vec::new(),
    }
}

/// Per-test scratch dir inside the repo-local `.local/adversarial-qa` area — the only
/// non-tempdir write location this battery is allowed to use (besides the sanctioned
/// D:\ cross-volume probe).
fn adversarial_scratch(name: &str) -> ScratchDir {
    let repo =
        fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")).unwrap();
    let local = ensure_plain_child(&repo, ".local").unwrap();
    let root = ensure_plain_child(&local, "adversarial-qa").unwrap();
    ScratchDir::in_root(&root, name).unwrap()
}

fn entries_for_op(conn: &Connection, operation_id: i64) -> Vec<(i64, String, String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT id, original_path, quarantine_path, status FROM quarantine_entry
             WHERE operation_id = ?1 ORDER BY id",
        )
        .unwrap();
    let rows = stmt
        .query_map([operation_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

fn entry_status(conn: &Connection, entry_id: i64) -> String {
    conn.query_row(
        "SELECT status FROM quarantine_entry WHERE id = ?1",
        [entry_id],
        |row| row.get(0),
    )
    .unwrap()
}

fn op_status(conn: &Connection, operation_id: i64) -> String {
    conn.query_row(
        "SELECT status FROM operation WHERE id = ?1",
        [operation_id],
        |row| row.get(0),
    )
    .unwrap()
}

fn item_status_counts(conn: &Connection, operation_id: i64, action: &str) -> (i64, i64) {
    let done: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM operation_item WHERE operation_id = ?1 AND action = ?2 AND status = 'done'",
            rusqlite::params![operation_id, action],
            |row| row.get(0),
        )
        .unwrap();
    let failed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM operation_item WHERE operation_id = ?1 AND action = ?2 AND status = 'failed'",
            rusqlite::params![operation_id, action],
            |row| row.get(0),
        )
        .unwrap();
    (done, failed)
}

/// Backup-then-quarantine fixture (the Gate-3 shape used by purge unit tests): returns
/// (entry_id, held_path, backup_payload_path) per relative, in input order.
fn backed_quarantine(
    conn: &Connection,
    root: &Path,
    rels: &[&str],
) -> Vec<(i64, PathBuf, PathBuf)> {
    let project = root.join("project");
    for rel in rels {
        let src = project.join(rel);
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, format!("payload-{rel}")).unwrap();
    }
    let backup = create_backup(
        conn,
        BackupRequest {
            level: BackupLevel::Standard,
            source_root: &project,
            destination_root: &root.join("backup"),
            items: rels
                .iter()
                .map(|rel| {
                    let source = project.join(rel);
                    let (expected_source_stamp, expected_source_hash) =
                        inspect_local_mutation_file(&source).unwrap();
                    BackupItem {
                        source,
                        relative: (*rel).to_string(),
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
    .unwrap();
    let verified = load_verified_backup(conn, backup.backup_id).unwrap();
    let items = rels
        .iter()
        .map(|rel| {
            let src = project.join(rel);
            let copy = verified.copy_for(&src.to_string_lossy()).unwrap();
            QuarantineItem {
                source: src.clone(),
                relative: (*rel).to_string(),
                expected_source_stamp: copy.source_stamp().unwrap().clone(),
                backup_hash: copy.blake3.clone(),
            }
        })
        .collect();
    let holding = root.join("holding");
    let mut request = basic_request(&holding, items);
    request.backup_id = backup.backup_id;
    let result = quarantine(conn, request).unwrap();
    assert_eq!(result.failed, 0, "fixture quarantine must not fail");

    rels.iter()
        .map(|rel| {
            let original = project.join(rel).to_string_lossy().to_string();
            let (id, held): (i64, String) = conn
                .query_row(
                    "SELECT id, quarantine_path FROM quarantine_entry WHERE original_path = ?1",
                    [original],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            (id, PathBuf::from(held), root.join("backup").join(rel))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 1. Long paths (> 260 chars, non-verbatim) — quarantine + cleanup + restore
// ---------------------------------------------------------------------------

#[test]
fn t01_long_path_round_trip_survives() {
    let guard = adversarial_scratch("t01-longpath");
    let scratch = guard.path().to_path_buf();
    // Normalize to a clean absolute path WITHOUT the \\?\ prefix so this test exercises
    // the realistic user-visible long-path form (relies on LongPathsEnabled + the
    // longPathAware manifest rustc links into test binaries).
    let canon = fs::canonicalize(&scratch).unwrap();
    let base = PathBuf::from(
        canon
            .to_string_lossy()
            .strip_prefix(r"\\?\")
            .map(str::to_string)
            .unwrap_or_else(|| canon.to_string_lossy().to_string()),
    );

    let project = base.join("project");
    let seg = "abcdefghijklmnopqrstuvwxyz";
    let mut deep = project.clone();
    let mut relative = String::new();
    for _ in 0..10 {
        deep.push(seg);
        relative.push_str(seg);
        relative.push('/');
    }
    relative.push_str("payload.bin");
    let file = deep.join("payload.bin");
    assert!(
        file.as_os_str().len() > 260,
        "fixture must exceed MAX_PATH, got {} chars",
        file.as_os_str().len()
    );

    // Long-path support is environment-dependent (needs LongPathsEnabled + the
    // longPathAware manifest). Where it is off, a >260-char create fails cleanly —
    // skip rather than fail, so this permanent battery is portable to CI/other machines.
    if fs::create_dir_all(&deep).is_err() {
        println!(
            "t01 SKIPPED: cannot create a >260-char tree without \\\\?\\ (LongPathsEnabled off here)"
        );
        return;
    }
    fs::write(&file, b"long path payload").unwrap();

    let holding = base.join("holding");
    let conn = journaled_conn();
    let mut request = basic_request(&holding, vec![item(&file, &relative)]);
    request.cleanup_root = Some(project.clone());
    let result = quarantine(&conn, request).unwrap();

    assert_eq!(
        result.failed, 0,
        "long-path quarantine failed: {:?}",
        result.entries
    );
    assert_eq!(result.moved, 1);
    assert!(!file.exists(), "source must be moved out");
    assert!(
        !project.exists(),
        "cleanup_root should remove the emptied deep tree"
    );

    let entries = entries_for_op(&conn, result.operation_id);
    assert_eq!(entries.len(), 1);
    let held = PathBuf::from(&entries[0].2);
    assert!(
        held.as_os_str().len() > 260,
        "held path should itself be a long path ({} chars)",
        held.as_os_str().len()
    );
    assert_eq!(fs::read(&held).unwrap(), b"long path payload");

    let outcome = restore_entry(&conn, entries[0].0).unwrap();
    assert!(
        matches!(outcome, RestoreOutcome::Restored { .. }),
        "long-path restore outcome: {outcome:?}"
    );
    assert_eq!(fs::read(&file).unwrap(), b"long path payload");
    assert_eq!(entry_status(&conn, entries[0].0), "restored");
    println!(
        "t01 OK: {}-char source and {}-char held path round-tripped",
        file.as_os_str().len(),
        held.as_os_str().len()
    );
}

// ---------------------------------------------------------------------------
// 2. Unicode / emoji / Windows-hostile names
// ---------------------------------------------------------------------------

#[test]
fn t02a_unicode_emoji_and_combining_names_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    // NFC vs NFD spellings of "café.txt" are DISTINCT files on NTFS (no normalization).
    let names: [(&str, &[u8]); 4] = [
        ("\u{1F680}\u{1F525}\u{1F4BE}.bin", b"emoji payload"), // 🚀🔥💾.bin
        ("caf\u{e9}.txt", b"precomposed"),                     // café (NFC)
        ("cafe\u{301}.txt", b"decomposed!"),                   // café (NFD)
        (
            "\u{30D5}\u{30A1}\u{30A4}\u{30EB} \u{540D}\u{524D}.txt",
            b"cjk + space",
        ),
    ];
    for (name, bytes) in &names {
        fs::write(project.join(name), bytes).unwrap();
    }
    // Sanity: NFC and NFD really are two files.
    assert_eq!(fs::read_dir(&project).unwrap().count(), 4);

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let items = names
        .iter()
        .map(|(name, _)| item(&project.join(name), name))
        .collect();
    let result = quarantine(&conn, basic_request(&holding, items)).unwrap();
    assert_eq!(
        result.moved, 4,
        "all unicode names should move: {:?}",
        result.entries
    );
    assert_eq!(result.failed, 0);

    for entry in entries_for_op(&conn, result.operation_id) {
        let outcome = restore_entry(&conn, entry.0).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    }
    for (name, bytes) in &names {
        assert_eq!(
            fs::read(project.join(name)).unwrap(),
            *bytes,
            "content mismatch after round-trip for {name:?}"
        );
    }
    println!("t02a OK: emoji, NFC/NFD pair, and CJK-with-space names all round-tripped");
}

#[cfg(windows)]
#[test]
fn t02b_trailing_dot_and_space_names_round_trip_or_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    // Names with trailing dot/space can only be CREATED through the \\?\ verbatim form;
    // fs::canonicalize returns exactly that form.
    let vroot = fs::canonicalize(dir.path()).unwrap();
    let project = vroot.join("project");
    fs::create_dir_all(&project).unwrap();

    let hostile = [
        ("trail.", b"dotted".as_slice()),
        ("spaced ", b"spaced".as_slice()),
    ];
    for (name, bytes) in &hostile {
        fs::write(project.join(name), bytes).unwrap();
    }

    let holding = vroot.join("holding");
    let conn = journaled_conn();
    let items = hostile
        .iter()
        .map(|(name, _)| item(&project.join(name), name))
        .collect();
    let result = quarantine(&conn, basic_request(&holding, items)).unwrap();

    // Safety invariant first: whatever happened, no bytes may be lost.
    for (idx, (name, bytes)) in hostile.iter().enumerate() {
        let source = project.join(name);
        match result.entries[idx].outcome {
            ItemOutcome::Moved | ItemOutcome::Copied => {
                assert!(
                    !source.exists(),
                    "{name:?} reported moved but still at source"
                );
            }
            _ => {
                assert_eq!(
                    fs::read(&source).unwrap(),
                    *bytes,
                    "{name:?} failed to move AND source bytes were damaged"
                );
            }
        }
    }
    assert_eq!(
        result.moved, 2,
        "expected both Windows-hostile names to quarantine; got {:?}",
        result.entries
    );

    // The HELD file lands under a NON-verbatim path, so Win32 strips the trailing
    // dot/space in the holding area; the journal remembers the hostile spelling.
    for entry in entries_for_op(&conn, result.operation_id) {
        let outcome = restore_entry(&conn, entry.0).unwrap();
        assert!(
            matches!(outcome, RestoreOutcome::Restored { .. }),
            "restore of hostile-named entry: {outcome:?}"
        );
    }
    for (name, bytes) in &hostile {
        assert_eq!(
            fs::read(project.join(name)).unwrap(),
            *bytes,
            "hostile name {name:?} not faithfully restored (checked via verbatim path)"
        );
    }
    println!("t02b OK: trailing-dot and trailing-space names round-tripped via \\\\?\\ originals");
}

#[test]
fn t02c_case_only_collision_in_one_op_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a/x.txt");
    let b = dir.path().join("b/X.TXT");
    fs::create_dir_all(a.parent().unwrap()).unwrap();
    fs::create_dir_all(b.parent().unwrap()).unwrap();
    fs::write(&a, b"AAAA").unwrap();
    fs::write(&b, b"BBBB").unwrap();

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let result = quarantine(
        &conn,
        basic_request(&holding, vec![item(&a, "x.txt"), item(&b, "X.TXT")]),
    )
    .unwrap();

    let entries = entries_for_op(&conn, result.operation_id);
    let first_held = PathBuf::from(&entries[0].2);
    assert_eq!(
        fs::read(&first_held).unwrap(),
        b"AAAA",
        "first held copy must never be clobbered by a case-variant sibling"
    );
    if result.failed == 1 {
        // Case-insensitive NTFS (the default): the second move must fail closed.
        assert_eq!(result.moved, 1);
        assert_eq!(result.entries[1].outcome, ItemOutcome::Failed);
        let detail = result.entries[1].detail.clone().unwrap_or_default();
        assert!(
            detail.contains("occupied"),
            "expected DestinationOccupied semantics, got: {detail}"
        );
        assert_eq!(
            fs::read(&b).unwrap(),
            b"BBBB",
            "failed item's source must be intact"
        );
        assert_eq!(op_status(&conn, result.operation_id), "failed");
        println!("t02c OK: case-insensitive collision refused (DestinationOccupied), no overwrite");
    } else {
        // Case-sensitive filesystem (e.g. Dev Drive): both may move; they must be distinct.
        assert_eq!(result.moved, 2);
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].2, entries[1].2);
        assert_eq!(fs::read(PathBuf::from(&entries[1].2)).unwrap(), b"BBBB");
        println!("t02c OK (case-sensitive volume): both case-variants held distinctly");
    }
}

// ---------------------------------------------------------------------------
// 3. Read-only attribute preservation
// ---------------------------------------------------------------------------

#[test]
fn t03_readonly_file_round_trips_with_attribute() {
    let dir = ScratchDir::in_root(&std::env::temp_dir(), "ch-adversarial-").unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("frozen.txt");
    fs::write(&file, b"read only payload").unwrap();
    let mut perms = fs::metadata(&file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&file, perms).unwrap();

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let result = quarantine(
        &conn,
        basic_request(&holding, vec![item(&file, "frozen.txt")]),
    )
    .unwrap();
    assert_eq!(
        result.moved, 1,
        "read-only file should quarantine: {:?}",
        result.entries
    );
    assert_eq!(result.failed, 0);

    let entries = entries_for_op(&conn, result.operation_id);
    let held = PathBuf::from(&entries[0].2);
    assert!(
        fs::metadata(&held).unwrap().permissions().readonly(),
        "ReadOnly attribute lost on the held copy"
    );

    let outcome = restore_entry(&conn, entries[0].0).unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    assert_eq!(fs::read(&file).unwrap(), b"read only payload");
    assert!(
        fs::metadata(&file).unwrap().permissions().readonly(),
        "ReadOnly attribute lost after restore"
    );
    println!("t03 OK: ReadOnly attribute survived quarantine and restore (same-volume rename)");
}

// ---------------------------------------------------------------------------
// 4. Locked file in a multi-item op — per-item isolation
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[test]
fn t04_locked_file_fails_cleanly_others_proceed() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let f1 = project.join("one.bin");
    let f2 = project.join("two.bin");
    let f3 = project.join("three.bin");
    fs::write(&f1, b"one").unwrap();
    fs::write(&f2, b"two locked").unwrap();
    fs::write(&f3, b"three").unwrap();
    let reviewed = vec![
        item(&f1, "one.bin"),
        item(&f2, "two.bin"),
        item(&f3, "three.bin"),
    ];

    // Exclusive handle (share_mode 0): rename must fail with a sharing violation.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&f2)
        .unwrap();

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let result = quarantine(&conn, basic_request(&holding, reviewed)).unwrap();

    assert_eq!(
        result.moved, 2,
        "unlocked items must proceed: {:?}",
        result.entries
    );
    assert_eq!(result.failed, 1, "locked item must fail, not abort the op");
    assert_eq!(result.entries[1].outcome, ItemOutcome::Failed);
    assert!(
        !f1.exists() && !f3.exists(),
        "unlocked items should be held"
    );
    // While the exclusive handle is open we can only assert presence (share_mode 0
    // blocks our own verification read as well); content is checked after drop(lock).
    assert!(
        f2.exists(),
        "locked source must still be at its original path"
    );

    // Journal consistency: op failed, 2 done + 1 failed move items, exactly 2 entries
    // (no phantom quarantine_entry for the failed item).
    assert_eq!(op_status(&conn, result.operation_id), "failed");
    let (done, failed) = item_status_counts(&conn, result.operation_id, "move");
    assert_eq!((done, failed), (2, 1));
    let entries = entries_for_op(&conn, result.operation_id);
    assert_eq!(
        entries.len(),
        2,
        "failed item must not get a quarantine_entry"
    );
    assert!(entries.iter().all(|e| e.3 == "quarantined"));

    // Release the lock; the locked source must be byte-identical, and the two held
    // entries restore cleanly.
    drop(lock);
    assert_eq!(
        fs::read(&f2).unwrap(),
        b"two locked",
        "locked source must be untouched"
    );
    for entry in &entries {
        let outcome = restore_entry(&conn, entry.0).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    }
    assert_eq!(fs::read(&f1).unwrap(), b"one");
    assert_eq!(fs::read(&f3).unwrap(), b"three");
    println!("t04 OK: locked item isolated (1 failed, 2 moved+restored), journal consistent");
}

// ---------------------------------------------------------------------------
// 5. Big fan-out: 500 files quarantine → full restore
// ---------------------------------------------------------------------------

#[test]
fn t05_fanout_500_files_round_trip_with_consistent_journal() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let mut items = Vec::with_capacity(500);
    for i in 0..500 {
        let rel = format!("bucket{:02}/file{:03}.bin", i % 20, i);
        let src = project.join(&rel);
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, format!("payload-{i}")).unwrap();
        items.push(item(&src, &rel));
    }

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let started = Instant::now();
    let mut request = basic_request(&holding, items);
    request.cleanup_root = Some(project.clone());
    let result = quarantine(&conn, request).unwrap();
    let quarantine_elapsed = started.elapsed();

    assert_eq!(result.moved, 500);
    assert_eq!(result.failed, 0);
    assert!(
        !project.exists(),
        "500-file cleanup should empty the project tree"
    );
    let entries = entries_for_op(&conn, result.operation_id);
    assert_eq!(entries.len(), 500);
    let (done, failed) = item_status_counts(&conn, result.operation_id, "move");
    assert_eq!((done, failed), (500, 0));

    let started = Instant::now();
    for entry in &entries {
        let outcome = restore_entry(&conn, entry.0).unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    }
    let restore_elapsed = started.elapsed();

    for i in 0..500 {
        let rel = format!("bucket{:02}/file{:03}.bin", i % 20, i);
        assert_eq!(
            fs::read(project.join(&rel)).unwrap(),
            format!("payload-{i}").as_bytes(),
            "content mismatch for {rel}"
        );
    }
    let restored: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM quarantine_entry WHERE operation_id = ?1 AND status = 'restored'",
            [result.operation_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(restored, 500);
    println!(
        "t05 OK: 500 files quarantined in {quarantine_elapsed:?}, restored in {restore_elapsed:?}"
    );
    assert!(
        quarantine_elapsed.as_secs() < 60 && restore_elapsed.as_secs() < 120,
        "pathological fan-out time: quarantine {quarantine_elapsed:?}, restore {restore_elapsed:?}"
    );
}

// ---------------------------------------------------------------------------
// 6. Deep tree: 35 nested levels
// ---------------------------------------------------------------------------

#[test]
fn t06_deep_tree_35_levels_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let mut deep = project.clone();
    let mut relative = String::new();
    for level in 0..35 {
        let seg = format!("d{level:02}");
        deep.push(&seg);
        relative.push_str(&seg);
        relative.push('/');
    }
    relative.push_str("deep.txt");
    let file = deep.join("deep.txt");
    fs::create_dir_all(&deep).unwrap();
    fs::write(&file, b"deep payload").unwrap();

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let mut request = basic_request(&holding, vec![item(&file, &relative)]);
    request.cleanup_root = Some(project.clone());
    let result = quarantine(&conn, request).unwrap();

    assert_eq!(
        result.moved, 1,
        "deep-tree quarantine: {:?}",
        result.entries
    );
    assert_eq!(result.failed, 0);
    assert!(
        result.removed_dirs >= 35,
        "expected the 35 emptied levels removed, got {}",
        result.removed_dirs
    );
    assert!(!project.exists(), "emptied deep project should be gone");

    let entries = entries_for_op(&conn, result.operation_id);
    let outcome = restore_entry(&conn, entries[0].0).unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    assert_eq!(fs::read(&file).unwrap(), b"deep payload");
    println!(
        "t06 OK: 35-level tree emptied ({} dirs) and restored",
        result.removed_dirs
    );
}

// ---------------------------------------------------------------------------
// 7. Same-name different-dir collision inside ONE op (relative flattening)
// ---------------------------------------------------------------------------

#[test]
fn t07_same_relative_in_one_op_never_overwrites_held_copy() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a/x.txt");
    let b = dir.path().join("b/x.txt");
    fs::create_dir_all(a.parent().unwrap()).unwrap();
    fs::create_dir_all(b.parent().unwrap()).unwrap();
    fs::write(&a, b"AAAA").unwrap();
    fs::write(&b, b"BBBB").unwrap();

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    // Both items carry the SAME flattened relative — an adversarial plan.
    let result = quarantine(
        &conn,
        basic_request(&holding, vec![item(&a, "x.txt"), item(&b, "x.txt")]),
    )
    .unwrap();

    // The first item wins the slot; the second must be refused (DestinationOccupied),
    // never a silent clobber of the first entry's only held copy.
    assert_eq!(result.moved, 1);
    assert_eq!(result.failed, 1);
    assert_eq!(result.entries[0].outcome, ItemOutcome::Moved);
    assert_eq!(result.entries[1].outcome, ItemOutcome::Failed);
    let detail = result.entries[1].detail.clone().unwrap_or_default();
    assert!(
        detail.contains("occupied"),
        "expected DestinationOccupied semantics, got: {detail}"
    );

    let entries = entries_for_op(&conn, result.operation_id);
    assert_eq!(entries.len(), 1);
    assert_eq!(fs::read(PathBuf::from(&entries[0].2)).unwrap(), b"AAAA");
    assert_eq!(
        fs::read(&b).unwrap(),
        b"BBBB",
        "refused item's source must be intact"
    );
    assert_eq!(op_status(&conn, result.operation_id), "failed");

    // And the held copy restores to ITS original home.
    let outcome = restore_entry(&conn, entries[0].0).unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    assert_eq!(fs::read(&a).unwrap(), b"AAAA");
    println!("t07 OK: flattened-relative collision refused; both byte-sets safe");
}

// ---------------------------------------------------------------------------
// 8. Cross-volume (C: temp → D: holding): refuse before creating a held copy
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[test]
fn t08_cross_volume_quarantine_fails_closed_without_metadata_complete_backup() {
    let dir = tempfile::tempdir().unwrap();
    let temp_drive = dir
        .path()
        .to_string_lossy()
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase());
    if temp_drive == Some('D') {
        println!("t08 SKIPPED: temp dir already lives on D:, no second volume to cross");
        return;
    }
    let d_guard = match ScratchDir::in_root(Path::new("D:\\"), "codehangar-adv-qa-") {
        Ok(dir) => dir,
        Err(_) => {
            println!("t08 SKIPPED: D:\\ is not a safe writable local scratch volume");
            return;
        }
    };

    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("cross.bin");
    let payload: Vec<u8> = (0..64 * 1024u32).map(|i| (i % 251) as u8).collect();
    fs::write(&file, &payload).unwrap();

    let holding = d_guard.path().join("holding");
    let conn = journaled_conn();
    let result = quarantine(
        &conn,
        basic_request(&holding, vec![item(&file, "cross.bin")]),
    )
    .unwrap();

    assert_eq!(result.moved, 0, "cross-volume request must not move bytes");
    assert_eq!(
        result.sources_changed, 0,
        "the source still matches, so its backup can serve a same-drive retry"
    );
    assert_eq!(result.failed, 1, "the refused item must be explicit");
    assert_eq!(result.space_recovered, 0);
    assert_eq!(result.entries[0].outcome, ItemOutcome::Failed);
    assert!(result.entries[0]
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("metadata-complete backup")));
    assert_eq!(
        fs::read(&file).unwrap(),
        payload,
        "source bytes must survive"
    );
    assert!(
        entries_for_op(&conn, result.operation_id).is_empty(),
        "a refused cross-volume request must not invent a restorable held entry"
    );
    assert_eq!(op_status(&conn, result.operation_id), "failed");
    assert!(
        !holding.exists(),
        "the destination volume must remain untouched when the safety precondition is absent"
    );
    // The refusal is kept for Recovery (native QA 2026-09-24 showed "Failed"
    // with no reason): on the item, and as the operation's first reason.
    let (item_detail, operation_error): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT (SELECT detail FROM operation_item WHERE operation_id = ?1), error
             FROM operation WHERE id = ?1",
            [result.operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(item_detail
        .as_deref()
        .is_some_and(|detail| detail.contains("metadata-complete backup")));
    assert_eq!(operation_error, item_detail);
    // The read-only volume probe the API uses to refuse this before any journal
    // sees the same two drives, and creates nothing on the destination.
    let source_volume = hangar_mutation::nearest_directory_volume_id(&project).unwrap();
    let holding_volume = hangar_mutation::nearest_directory_volume_id(&holding).unwrap();
    assert_ne!(source_volume, holding_volume);
    assert_eq!(
        hangar_mutation::nearest_directory_volume_id(d_guard.path()).unwrap(),
        holding_volume
    );
    assert!(
        !holding.exists(),
        "the volume probe must not create anything"
    );
    println!(
        "t08 OK: cross-volume quarantine refused without metadata-complete backup; source intact"
    );
}

// ---------------------------------------------------------------------------
// 9. Legacy purge authority stays fail-closed
// ---------------------------------------------------------------------------

#[test]
fn t09_legacy_purge_authority_stays_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let conn = journaled_conn();
    let tokens = ConfirmTokenStore::default();
    let backed = backed_quarantine(&conn, dir.path(), &["cache/a.bin", "cache/b.bin"]);
    let (entry_a, held_a, _payload_a) = &backed[0];
    let (entry_b, held_b, _payload_b) = &backed[1];

    // (a) No token / bogus token → refused, nothing touched.
    for bad in ["", "bogus-token"] {
        assert!(matches!(
            permanent_delete_entry(&conn, &tokens, bad, *entry_a),
            Err(PurgeError::ConfirmRequired)
        ));
    }
    assert!(held_a.exists());
    assert_eq!(entry_status(&conn, *entry_a), "quarantined");

    // (b) A token for the WRONG action must not authorize a purge.
    let wrong_action = tokens.issue(ConfirmAction::EnterMutationMode).unwrap();
    assert!(matches!(
        permanent_delete_entry(&conn, &tokens, &wrong_action, *entry_a),
        Err(PurgeError::ConfirmRequired)
    ));
    assert!(held_a.exists());

    // (c) Action-only permanent-delete grants are deliberately impossible.
    // The shipping executor requires a fresh immutable preview plus exact
    // topology-group binding, which this compatibility command cannot carry.
    assert!(tokens.issue(ConfirmAction::PermanentDelete).is_err());
    assert!(matches!(
        permanent_delete_entry(&conn, &tokens, "unscoped-token-was-never-issued", *entry_b),
        Err(PurgeError::ConfirmRequired)
    ));
    assert!(held_a.exists());
    assert!(held_b.exists());
    assert_eq!(entry_status(&conn, *entry_a), "quarantined");
    assert_eq!(entry_status(&conn, *entry_b), "quarantined");

    // The already-authorized historical body's backup/identity/exact-handle
    // invariants remain covered inside purge.rs unit tests. It is intentionally
    // private so an integration or production caller cannot bypass the batch grant.
    println!(
        "t09 OK: missing, wrong-action and action-only permanent-delete grants all fail closed"
    );
}

// ---------------------------------------------------------------------------
// 10. Restore conflict: occupied destination → Conflict, nothing overwritten
// ---------------------------------------------------------------------------

#[test]
fn t10_restore_conflict_overwrites_nothing_and_stays_restorable() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let file = project.join("report.txt");
    fs::write(&file, b"held bytes").unwrap();

    let holding = dir.path().join("holding");
    let conn = journaled_conn();
    let result = quarantine(
        &conn,
        basic_request(&holding, vec![item(&file, "report.txt")]),
    )
    .unwrap();
    assert_eq!(result.moved, 1);
    let entries = entries_for_op(&conn, result.operation_id);
    let (entry_id, held) = (entries[0].0, PathBuf::from(&entries[0].2));

    // A third party races a NEW file into the original slot.
    fs::write(&file, b"newer third-party bytes").unwrap();

    let outcome = restore_entry(&conn, entry_id).unwrap();
    assert!(
        matches!(outcome, RestoreOutcome::Conflict { .. }),
        "occupied destination must surface a Conflict, got {outcome:?}"
    );
    assert_eq!(
        fs::read(&file).unwrap(),
        b"newer third-party bytes",
        "conflicting file must be untouched"
    );
    assert_eq!(
        fs::read(&held).unwrap(),
        b"held bytes",
        "held copy must be untouched"
    );
    assert_eq!(entry_status(&conn, entry_id), "quarantined");

    // Once the blocker clears, the same entry restores fine.
    fs::remove_file(&file).unwrap();
    let outcome = restore_entry(&conn, entry_id).unwrap();
    assert!(matches!(outcome, RestoreOutcome::Restored { .. }));
    assert_eq!(fs::read(&file).unwrap(), b"held bytes");
    println!("t10 OK: Conflict surfaced, nothing overwritten, entry stayed restorable");
}

// ---------------------------------------------------------------------------
// T11 — Review & clean "Delete permanently, no backup" through the public API
// ---------------------------------------------------------------------------

/// The public surface the app uses: check → grant → delete → reconcile. A
/// file changed after the check, a file held open and a second name all stay;
/// the rest go; a grant works once; the reconciler finds nothing to redo and
/// never deletes anything itself.
#[cfg(windows)]
#[test]
fn t11_review_delete_public_surface_keeps_what_changed_and_never_redoes() {
    use hangar_mutation::{
        execute_review_delete, inspect_review_delete_file, preview_review_delete,
        recover_interrupted, KeptReason, ReviewDeleteFile, ReviewDeleteMode,
        ReviewDeletePreviewRequest, ReviewDeleteRequest, SilentWatcher,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    let names = [
        "gone-1.txt",
        "gone-2.txt",
        "changed.txt",
        "open.txt",
        "linked.txt",
    ];
    fs::create_dir_all(root.join("sub")).unwrap();
    for name in names {
        fs::write(root.join("sub").join(name), format!("payload {name}")).unwrap();
    }
    let candidates: Vec<ReviewDeleteFile> = names
        .iter()
        .map(|name| {
            let path = root.join("sub").join(name);
            let facts = inspect_review_delete_file(&path).unwrap();
            ReviewDeleteFile {
                path,
                relative: format!("sub/{name}"),
                stamp: facts.stamp,
                blake3: facts.blake3,
                recycle_item: None,
            }
        })
        .collect();
    let preview = preview_review_delete(ReviewDeletePreviewRequest {
        mode: ReviewDeleteMode::NoBackup,
        target_node_id: 7,
        target_fingerprint: "fp-7",
        target_root: &root,
        backup_id: None,
        candidates,
        kept: Vec::new(),
        recycle_facts: None,
        held_copies: None,
    })
    .unwrap();
    assert_eq!(preview.count().unwrap(), 5);

    // After the check: one file changes, one is held open, one gains a name.
    fs::write(root.join("sub").join("changed.txt"), b"edited later").unwrap();
    let holder = fs::File::open(root.join("sub").join("open.txt")).unwrap();
    fs::hard_link(
        root.join("sub").join("linked.txt"),
        dir.path().join("second-name.txt"),
    )
    .unwrap();

    let conn = journaled_conn();
    let store = ConfirmTokenStore::default();
    let binding = preview.binding().unwrap();
    let action = ConfirmAction::DeleteWithoutBackup;
    let token = store.issue_review_delete(action, binding.clone()).unwrap();
    let authority = store
        .consume_review_delete(&token, action, &binding)
        .unwrap();
    assert!(
        store
            .consume_review_delete(&token, action, &binding)
            .is_none(),
        "a grant works once"
    );
    let summary = execute_review_delete(
        &conn,
        authority,
        ReviewDeleteRequest {
            preview: &preview,
            acknowledged: true,
            link_hold_pass: None,
        },
        &SilentWatcher,
    )
    .unwrap();
    drop(holder);

    assert_eq!(summary.done_files, 2);
    assert!(!summary.outcome_unknown);
    let mut kept: Vec<(String, KeptReason)> = summary
        .kept
        .iter()
        .map(|kept| (kept.relative.clone(), kept.reason))
        .collect();
    kept.sort();
    assert_eq!(
        kept,
        [
            ("sub/changed.txt".to_string(), KeptReason::ChangedSinceCheck),
            ("sub/linked.txt".to_string(), KeptReason::MultiName),
            ("sub/open.txt".to_string(), KeptReason::InUse),
        ]
    );
    assert!(!root.join("sub").join("gone-1.txt").exists());
    assert!(!root.join("sub").join("gone-2.txt").exists());
    assert_eq!(
        fs::read(root.join("sub").join("changed.txt")).unwrap(),
        b"edited later"
    );
    assert!(root.join("sub").join("open.txt").is_file());
    assert!(dir.path().join("second-name.txt").is_file());
    assert_eq!(op_status(&conn, summary.operation_id), "failed");

    // Nothing is left for the reconciler, and it never deletes by itself.
    let report = recover_interrupted(&conn).unwrap();
    assert_eq!(report.delete_operations_unresolved, 0);
    assert_eq!(report.delete_files_deleted, 0);
    assert_eq!(report.recovered_operations, 0);
    assert!(root.join("sub").join("open.txt").is_file());
    println!("t11 OK: 2 deleted, 3 kept with their reasons, grant single-use");
}
