use super::*;
use std::fs;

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
        for (relative, bytes) in files {
            let path = root.join(relative.replace('/', "\\"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        Self { dir, conn, root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative.replace('/', "\\"))
    }

    /// A verified backup of `relatives` into `<dir>/<folder>`.
    fn backup_into(&self, folder: &str, relatives: &[&str]) -> i64 {
        crate::create_backup(
            &self.conn,
            crate::BackupRequest {
                level: crate::BackupLevel::Standard,
                source_root: &self.root,
                destination_root: &self.dir.path().join(folder),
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

    fn backup(&self, relatives: &[&str]) -> i64 {
        self.backup_into("backup", relatives)
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("backup")
    }

    /// Journal a finished "Back up, then delete" that deleted `relatives`
    /// with backup `backup_id`, the way the executor records it.
    fn deleted_after_backup(&self, backup_id: i64, relatives: &[&str]) {
        let plan_json = serde_json::json!({
            "schema": "codehangar/review-delete-plan/1",
            "targetRoot": self.root.to_string_lossy(),
        })
        .to_string();
        self.conn
            .execute(
                "INSERT INTO operation(kind, status, plan_json, backup_id, created_at)
                 VALUES ('delete_after_backup', 'done', ?1, ?2, '2026-09-25T00:00:00Z')",
                params![plan_json, backup_id],
            )
            .unwrap();
        let operation_id = self.conn.last_insert_rowid();
        for relative in relatives {
            self.conn
                .execute(
                    "INSERT INTO operation_item(operation_id, action, from_path, status)
                     VALUES (?1, 'review_delete_file', ?2, 'deleted')",
                    params![operation_id, self.path(relative).to_string_lossy()],
                )
                .unwrap();
        }
    }

    fn verified(&self, backup_id: i64) -> i64 {
        self.conn
            .query_row(
                "SELECT verified FROM backup WHERE id = ?1",
                [backup_id],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn deletion_status(&self, backup_id: i64) -> Option<String> {
        self.conn
            .query_row(
                "SELECT status FROM backup_deletion WHERE backup_id = ?1",
                [backup_id],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
    }

    fn delete(&self, backup_id: i64, acknowledged: u64) -> BackupDeleteSummary {
        let facts = inspect(&self.conn, backup_id).unwrap();
        delete(&self.conn, backup_id, &facts.digest, acknowledged).unwrap()
    }
}

#[test]
fn deletes_only_the_listed_files_and_keeps_anything_else_in_the_folder() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta")]);
    let backup_id = fixture.backup(&["a.txt", "sub/b.txt"]);
    let folder = fixture.folder();
    // Something the person put in the backup folder themselves.
    fs::write(folder.join("my-notes.txt"), b"mine").unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(facts.files, 2);
    assert_eq!(facts.bytes, 9);
    assert_eq!(facts.only_copy_files, 0);
    assert!(facts.blocker.is_none());
    assert!(!facts.unfinished && !facts.already_gone);
    assert_eq!(facts.folder, folder.to_string_lossy());

    // EV-7: a tick for only copies that these facts don't have is refused before any
    // file is touched.
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 3),
        Err(BackupDeleteError::Changed)
    ));
    assert!(folder.join("a.txt").exists());
    assert_eq!(fixture.deletion_status(backup_id), None);

    let summary = delete(&fixture.conn, backup_id, &facts.digest, 0).unwrap();
    assert_eq!(summary.deleted_files, 2);
    assert_eq!(summary.deleted_bytes, 9);
    assert!(summary.kept.is_empty());
    assert!(summary.complete);
    assert!(
        !summary.folder_removed,
        "the folder holds the person's own file"
    );
    assert!(!folder.join("a.txt").exists());
    assert!(
        !folder.join("sub").exists(),
        "the emptied subfolder is removed"
    );
    assert!(!folder.join(MANIFEST_NAME).exists());
    assert_eq!(fs::read(folder.join("my-notes.txt")).unwrap(), b"mine");
    // The originals were never touched.
    assert_eq!(fs::read(fixture.path("a.txt")).unwrap(), b"alpha");

    assert_eq!(fixture.verified(backup_id), 0);
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleted")
    );
    assert!(matches!(
        inspect(&fixture.conn, backup_id),
        Err(BackupDeleteError::NotFound)
    ));
    assert!(crate::load_verified_backup(&fixture.conn, backup_id).is_err());
    let (kind, status, items): (String, String, i64) = fixture
        .conn
        .query_row(
            "SELECT kind, status,
                    (SELECT COUNT(*) FROM operation_item WHERE operation_id = operation.id
                       AND action = 'backup_delete_file' AND status = 'deleted')
             FROM operation WHERE id = ?1",
            [summary.operation_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (kind.as_str(), status.as_str(), items),
        ("backup_delete", "done", 2)
    );
}

#[test]
fn a_folder_holding_only_the_backup_is_removed() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let summary = fixture.delete(backup_id, 0);
    assert!(summary.complete && summary.folder_removed);
    assert!(!fixture.folder().exists());
    assert!(fixture.dir.path().is_dir(), "never above the backup folder");
}

/// A backup copy of a downloaded file carries its download mark (live walk of
/// 2026-10-20); deleting that backup deletes the copy and its mark like any
/// other copy, never keeping it as "can't be opened safely".
#[cfg(windows)]
#[test]
fn a_copy_carrying_its_download_mark_is_deleted_with_the_backup() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let marked = fixture.path("downloaded.pdf");
    fs::write(&marked, b"pdf bytes").unwrap();
    fs::write(
        format!("{}:Zone.Identifier", marked.display()),
        b"[ZoneTransfer]\r\nZoneId=3\r\n",
    )
    .unwrap();
    let item = |relative: &str| {
        let source = fixture.path(relative);
        let (expected_source_stamp, expected_source_hash) =
            crate::inspect_local_mutation_file_allowing_download_mark(&source).unwrap();
        crate::BackupItem {
            source,
            relative: relative.to_string(),
            expected_source_stamp,
            expected_source_hash,
        }
    };
    let backup_id = crate::create_backup(
        &fixture.conn,
        crate::BackupRequest {
            level: crate::BackupLevel::Standard,
            source_root: &fixture.root,
            destination_root: &fixture.folder(),
            items: vec![item("a.txt"), item("downloaded.pdf")],
            plan_json: "{}".to_string(),
            allow_same_volume: true,
            allow_download_mark: true,
        },
    )
    .unwrap()
    .backup_id;
    let copy = fixture.folder().join("downloaded.pdf");
    assert!(fs::metadata(format!("{}:Zone.Identifier", copy.display())).is_ok());

    let summary = fixture.delete(backup_id, 0);
    assert!(summary.kept.is_empty(), "{:?}", summary.kept);
    assert_eq!(summary.deleted_files, 2);
    assert!(summary.complete && summary.folder_removed);
    assert!(!copy.exists());
    // The original keeps its own mark.
    assert!(fs::metadata(format!("{}:Zone.Identifier", marked.display())).is_ok());
}

#[test]
fn only_copy_of_deleted_files_needs_the_tick() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let backup_id = fixture.backup(&["a.txt", "b.txt"]);
    fixture.deleted_after_backup(backup_id, &["a.txt", "b.txt"]);

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(facts.only_copy_files, 2);
    assert_eq!(
        facts.only_copy,
        [BackupOnlyCopy {
            folder: fixture.root.to_string_lossy().to_string(),
            name: "project".to_string(),
            files: 2,
            unverified_deleted_versions: 0,
            recycled_files: 0,
        }]
    );
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
    // Refused before anything changed.
    assert!(fixture.folder().join("a.txt").exists());
    assert_eq!(fixture.verified(backup_id), 1);
    assert_eq!(fixture.deletion_status(backup_id), None);

    let summary = delete(&fixture.conn, backup_id, &facts.digest, 2).unwrap();
    assert!(summary.complete);
    let acknowledged: i64 = fixture
        .conn
        .query_row(
            "SELECT acknowledged FROM backup_deletion WHERE backup_id = ?1",
            [backup_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(acknowledged, 1);
}

#[test]
fn another_checked_backup_with_the_same_content_is_another_copy() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let first = fixture.backup(&["a.txt", "b.txt"]);
    let second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt", "b.txt"]);
    let facts = inspect(&fixture.conn, first).unwrap();
    assert_eq!(facts.only_copy_files, 1, "only b.txt has no other copy");

    // Once the other copy is gone from disk, it doesn't count.
    fs::remove_file(fixture.dir.path().join("second").join("a.txt")).unwrap();
    assert_eq!(inspect(&fixture.conn, first).unwrap().only_copy_files, 2);
    let _ = second;
}

#[cfg(windows)]
fn reviewed_delete(
    fixture: &Fixture,
    names: &[&str],
    mode: crate::review_delete::ReviewDeleteMode,
    backup_id: Option<i64>,
) {
    use crate::review_delete::{
        self, ReviewDeleteFile, ReviewDeletePreviewRequest, ReviewDeleteRequest,
    };
    let candidates = names
        .iter()
        .map(|name| {
            let path = fixture.path(name);
            let checked = crate::inspect_review_delete_file(&path).unwrap();
            ReviewDeleteFile {
                path,
                relative: (*name).into(),
                stamp: checked.stamp,
                blake3: checked.blake3,
                recycle_item: None,
            }
        })
        .collect();
    let preview = review_delete::preview_from_items(ReviewDeletePreviewRequest {
        mode,
        target_node_id: 1,
        target_fingerprint: "example-folder",
        target_root: &fixture.root,
        backup_id,
        candidates,
        kept: Vec::new(),
        recycle_facts: None,
        held_copies: None,
    })
    .unwrap();
    let binding = preview.binding().unwrap();
    let store = crate::ConfirmTokenStore::default();
    let token = store
        .issue_review_delete(mode.confirm_action(), binding.clone())
        .unwrap();
    let authority = store
        .consume_review_delete(&token, mode.confirm_action(), &binding)
        .unwrap();
    let reviewed = review_delete::execute(
        &fixture.conn,
        authority,
        ReviewDeleteRequest {
            preview: &preview,
            acknowledged: true,
            link_hold_pass: None,
        },
        &crate::progress::SilentWatcher,
    )
    .unwrap();
    assert_eq!(reviewed.done_files, names.len() as u64);
    assert!(names.iter().all(|name| !fixture.path(name).exists()));
}

#[cfg(windows)]
#[test]
fn permanent_delete_without_new_backup_preserves_the_last_recorded_version() {
    use crate::review_delete::ReviewDeleteMode;
    let fixture = Fixture::new(&[
        ("kept.txt", b"same version"),
        ("changed.txt", b"old version"),
        ("outside.txt", b"outside"),
    ]);
    let backup = fixture.backup(&["kept.txt", "changed.txt", "outside.txt"]);
    fs::write(fixture.path("changed.txt"), b"new version").unwrap();
    // Removing a file outside the app produces no trusted deletion journal.
    fs::remove_file(fixture.path("outside.txt")).unwrap();
    reviewed_delete(
        &fixture,
        &["kept.txt", "changed.txt"],
        ReviewDeleteMode::NoBackup,
        None,
    );
    let last = inspect(&fixture.conn, backup).unwrap();
    assert_eq!(
        last.only_copy_files, 1,
        "only the exact deleted version retained by this manifest counts"
    );
    assert_eq!(last.unverified_deleted_versions, 0);
    assert!(matches!(
        delete(&fixture.conn, backup, &last.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
    assert_eq!(
        fs::read(fixture.folder().join("kept.txt")).unwrap(),
        b"same version"
    );

    // A manually recreated name is outside Code Hangar's verified backup
    // records, whether the bytes match the deleted version or differ from it.
    // The reviewed delete also removes the project folder when it becomes empty.
    fs::create_dir_all(&fixture.root).unwrap();
    for contents in [b"same version".as_slice(), b"replacement".as_slice()] {
        fs::write(fixture.path("kept.txt"), contents).unwrap();
        assert_eq!(inspect(&fixture.conn, backup).unwrap().only_copy_files, 1);
    }
}

/// Exercise both independent backups, a normal reviewed deletion, and both
/// Recovery confirmations on temporary files using the production executors.
#[cfg(windows)]
#[test]
fn deleting_the_linked_backup_does_not_hide_the_last_surviving_copy() {
    use crate::review_delete::ReviewDeleteMode;
    let fixture = Fixture::new(&[("field.txt", b"field notes")]);
    let survivor = fixture.backup(&["field.txt"]);
    let linked = fixture.backup_into("second", &["field.txt"]);
    reviewed_delete(
        &fixture,
        &["field.txt"],
        ReviewDeleteMode::BackupThenDelete,
        Some(linked),
    );
    let initial = inspect(&fixture.conn, survivor).unwrap();
    let redundant = inspect(&fixture.conn, linked).unwrap();
    assert_eq!(redundant.only_copy_files, 0);
    assert!(
        delete(&fixture.conn, linked, &redundant.digest, 0)
            .unwrap()
            .complete
    );
    let last = inspect(&fixture.conn, survivor).unwrap();
    assert_eq!(
        last.only_copy_files, 1,
        "the surviving backup holds the only copy of the deleted version"
    );
    assert_eq!(last.only_copy[0].folder, fixture.root.to_string_lossy());
    assert!(matches!(
        delete(&fixture.conn, survivor, &initial.digest, 0),
        Err(BackupDeleteError::Changed)
    ));
    assert!(matches!(
        delete(&fixture.conn, survivor, &last.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
    assert_eq!(
        fs::read(fixture.folder().join("field.txt")).unwrap(),
        b"field notes"
    );
    assert!(
        delete(&fixture.conn, survivor, &last.digest, 1)
            .unwrap()
            .complete
    );
}

#[test]
fn surviving_backup_matches_deleted_versions_and_discloses_unproved_legacy_versions() {
    let conn = Connection::open_in_memory().unwrap();
    crate::ensure_journal_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO backup(id, level, destination, manifest_path, verified, created_at) VALUES
         (1, 'standard', 'survivor', 'manifest-a', 1, 'example'),
         (2, 'standard', 'removed', 'manifest-b', 0, 'example');
         INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(2,'deleted','example');
         INSERT INTO operation(id, kind, status, plan_json, backup_id, created_at)
         VALUES (1,'delete_after_backup','done','{}',2,'example');
         INSERT INTO operation_item (operation_id,action,from_path,status,expected_blake3) VALUES
         (1,'review_delete_file','folder/confirmed','deleted','same'),
         (1,'review_delete_file','folder/new-version','deleted','different'),
         (1,'review_delete_file','folder/legacy','deleted',NULL),
         (1,'review_delete_file','folder/confirmed','deleted',NULL),
         (1,'review_delete_file','folder/retained','kept','same');
         INSERT INTO quarantine_entry(original_path,quarantine_path,backup_id,status,manifest_json) VALUES
         ('folder/mismatch','held-a',2,'restore_content_mismatch','{\"backup_blake3\":\"same\"}'),
         ('folder/old-move','held-b',2,'permanently_deleted','{\"backup_blake3\":\"different\"}'),
         ('folder/legacy-move','held-c',2,'permanently_deleted','{}'),
         ('folder/restored','held-d',2,'restored','{\"backup_blake3\":\"same\"}');"
    ).unwrap();
    let files = [
        "confirmed",
        "new-version",
        "legacy",
        "retained",
        "mismatch",
        "old-move",
        "legacy-move",
        "restored",
    ]
    .into_iter()
    .map(|name| ManifestFile {
        original_path: format!("folder/{name}"),
        backup_path: format!("survivor/{name}"),
        bytes: Some(4),
        blake3: "same".into(),
        backup_stamp: None,
    })
    .collect();
    let manifest = ReadManifest {
        files,
        hash: "manifest-a-hash".into(),
    };
    let facts = only_copy_groups(&conn, 1, Listed::Manifest(&manifest)).unwrap();
    assert_eq!(facts.groups.len(), 1);
    assert_eq!(
        facts.groups[0].files, 4,
        "two matching deleted versions and two uncertain legacy versions"
    );
    let wire = serde_json::to_value(&facts.groups[0]).unwrap();
    assert_eq!(wire["unverifiedDeletedVersions"], 2);
}

#[test]
fn a_surviving_backup_of_a_different_version_is_not_the_deleted_copy() {
    let fixture = Fixture::new(&[("a.txt", b"first version")]);
    let survivor = fixture.backup(&["a.txt"]);
    fs::write(fixture.path("a.txt"), b"second version").unwrap();
    let linked = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(linked, &["a.txt"]);
    fixture
        .conn
        .execute(
            "UPDATE operation_item SET expected_blake3 = ?1 WHERE action = 'review_delete_file'",
            [blake3::hash(b"second version").to_hex().as_str()],
        )
        .unwrap();
    let linked_facts = inspect(&fixture.conn, linked).unwrap();
    assert_eq!(linked_facts.only_copy_files, 1);
    assert!(
        delete(&fixture.conn, linked, &linked_facts.digest, 1)
            .unwrap()
            .complete
    );
    let survivor_facts = inspect(&fixture.conn, survivor).unwrap();
    assert_eq!(survivor_facts.only_copy_files, 0);
    assert_eq!(
        fs::read(fixture.folder().join("a.txt")).unwrap(),
        b"first version"
    );
}

/// 24 Nov review: a deletion recorded against this very backup used to count whatever its
/// hash said. An old record naming another version must still count, as uncertain, so the
/// last-copy tick is never skipped for it.
#[test]
fn a_linked_deletion_with_another_recorded_version_still_counts_as_uncertain() {
    let fixture = Fixture::new(&[("a.txt", b"backed up version")]);
    let linked = fixture.backup(&["a.txt"]);
    fixture.deleted_after_backup(linked, &["a.txt"]);
    fixture
        .conn
        .execute(
            "UPDATE operation_item SET expected_blake3 = ?1 WHERE action = 'review_delete_file'",
            [blake3::hash(b"some other version").to_hex().as_str()],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, linked).unwrap();
    assert_eq!(facts.only_copy_files, 1);
    assert_eq!(facts.unverified_deleted_versions, 1);
}
/// A file the backup lists as `Notes.md` but that was deleted under another letter case
/// (coverage accepts such an alias by its file stamp) is still the backup's only copy.
#[test]
fn a_deletion_under_another_letter_case_still_counts_as_the_only_copy() {
    let fixture = Fixture::new(&[("Notes.md", b"only version")]);
    let backup = fixture.backup(&["Notes.md"]);
    fixture.deleted_after_backup(backup, &["notes.md"]);
    fixture
        .conn
        .execute(
            "UPDATE operation_item SET expected_blake3 = ?1 WHERE action = 'review_delete_file'",
            [blake3::hash(b"only version").to_hex().as_str()],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, backup).unwrap();
    assert_eq!(facts.only_copy_files, 1);
    assert_eq!(facts.unverified_deleted_versions, 0);
}
/// 24 Nov: a file sent to the Recycle Bin (and maybe emptied since) leaves a backup of that
/// exact version as its last copy. It counts, apart from proved deletions.
#[test]
fn a_file_sent_to_the_recycle_bin_counts_as_a_possible_last_copy() {
    let fixture = Fixture::new(&[("a.txt", b"binned version"), ("b.txt", b"other version")]);
    let backup = fixture.backup(&["a.txt", "b.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO operation(kind, status, plan_json, created_at)
             VALUES ('recycle', 'done', '{}', '2026-11-24T00:00:00Z')",
            [],
        )
        .unwrap();
    let operation_id = fixture.conn.last_insert_rowid();
    for (name, hash) in [
        ("a.txt", blake3::hash(b"binned version")),
        // A different version was binned: this backup is not its copy.
        ("b.txt", blake3::hash(b"something else")),
    ] {
        fixture
            .conn
            .execute(
                "INSERT INTO operation_item(operation_id, action, from_path, expected_blake3, status)
                 VALUES (?1, 'recycle_file', ?2, ?3, 'done')",
                params![
                    operation_id,
                    fixture.path(name).to_string_lossy(),
                    hash.to_hex().as_str()
                ],
            )
            .unwrap();
    }
    let facts = inspect(&fixture.conn, backup).unwrap();
    assert_eq!(facts.only_copy_files, 1);
    assert_eq!(facts.recycled_files, 1);
    assert_eq!(facts.unverified_deleted_versions, 0);
}

#[cfg(windows)]
fn enable_case_sensitive_directory(path: &Path) -> bool {
    std::process::Command::new("fsutil.exe")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(path)
        .arg("enable")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn disable_case_sensitive_directory(path: &Path) -> bool {
    std::process::Command::new("fsutil.exe")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(path)
        .arg("disable")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Daybreak Gate-3 regression: a backup that contains two real case-distinct
/// NTFS siblings must keep two source authorities. A second backup of only the
/// lower-case sibling cannot make the upper-case sibling look recoverable.
#[cfg(windows)]
#[test]
fn case_sensitive_twins_keep_separate_only_copy_authority() {
    let fixture = Fixture::new(&[]);
    if !enable_case_sensitive_directory(&fixture.root) {
        return;
    }
    let first_destination = fixture.dir.path().join("backup");
    fs::create_dir(&first_destination).unwrap();
    if !enable_case_sensitive_directory(&first_destination) {
        return;
    }
    let second_destination = fixture.dir.path().join("second");
    fs::create_dir(&second_destination).unwrap();
    if !enable_case_sensitive_directory(&second_destination) {
        return;
    }

    fs::write(fixture.path("README.md"), b"UPPER-only-copy").unwrap();
    fs::write(fixture.path("readme.md"), b"lower-second-copy").unwrap();
    assert_ne!(
        fs::read(fixture.path("README.md")).unwrap(),
        fs::read(fixture.path("readme.md")).unwrap()
    );

    let first = fixture.backup(&["README.md", "readme.md"]);
    let _second = fixture.backup_into("second", &["readme.md"]);
    let verified = crate::load_verified_backup(&fixture.conn, first).unwrap();
    assert_ne!(
        verified.hash_for(&fixture.path("README.md").to_string_lossy()),
        verified.hash_for(&fixture.path("readme.md").to_string_lossy())
    );

    fixture.deleted_after_backup(first, &["README.md", "readme.md"]);
    let facts = inspect(&fixture.conn, first).unwrap();
    assert_eq!(
        facts.only_copy_files, 1,
        "only README.md lacks an independent exact-path copy"
    );
    assert!(matches!(
        delete(&fixture.conn, first, &facts.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
    assert!(fixture.folder().join("README.md").exists());
    assert!(fixture.folder().join("readme.md").exists());
}

#[cfg(windows)]
#[test]
fn manifest_in_case_sensitive_destination_sibling_is_never_deleted() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let case_parent = fixture.dir.path().join("case-sensitive-backups");
    fs::create_dir(&case_parent).unwrap();
    if !enable_case_sensitive_directory(&case_parent) {
        eprintln!("skipped: this PC cannot make a case-sensitive test folder");
        return;
    }
    let backup_id = fixture.backup_into(r"case-sensitive-backups\Backup", &["a.txt"]);
    let real_destination = case_parent.join("Backup");
    let sibling_destination = case_parent.join("backup");
    fs::create_dir(&sibling_destination).unwrap();
    let sibling_manifest = sibling_destination.join(MANIFEST_NAME);
    fs::copy(real_destination.join(MANIFEST_NAME), &sibling_manifest).unwrap();
    fixture
        .conn
        .execute(
            "UPDATE backup SET manifest_path = ?1 WHERE id = ?2",
            params![sibling_manifest.to_string_lossy(), backup_id],
        )
        .unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable)
    );
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert!(
        sibling_manifest.exists(),
        "the sibling manifest was untouched"
    );
    assert!(
        real_destination.join("a.txt").exists(),
        "the real backup payload was untouched"
    );
    assert_eq!(fixture.verified(backup_id), 1);
}

#[cfg(windows)]
#[test]
fn ordinary_case_alias_manifest_is_accepted_by_native_identity() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let ordinary_parent = fixture.dir.path().join("ordinary-backups");
    fs::create_dir(&ordinary_parent).unwrap();
    if !disable_case_sensitive_directory(&ordinary_parent) {
        eprintln!("skipped: this PC cannot make a case-insensitive test folder");
        return;
    }
    let backup_id = fixture.backup_into(r"ordinary-backups\Backup", &["a.txt"]);
    let alias_manifest = ordinary_parent
        .join("backup")
        .join(MANIFEST_NAME.to_ascii_uppercase());
    assert!(
        alias_manifest.exists(),
        "the test requires case-insensitive aliases"
    );
    fixture
        .conn
        .execute(
            "UPDATE backup SET manifest_path = ?1 WHERE id = ?2",
            params![alias_manifest.to_string_lossy(), backup_id],
        )
        .unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.blocker.is_none());
    let summary = delete(&fixture.conn, backup_id, &facts.digest, 0).unwrap();
    assert!(summary.complete);
    assert_eq!(summary.deleted_files, 1);
}

#[test]
fn duplicate_exact_source_in_manifest_blocks_backup_deletion() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let manifest_path = fixture.folder().join(MANIFEST_NAME);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let duplicate = manifest["files"][0].clone();
    manifest["files"].as_array_mut().unwrap().push(duplicate);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    assert!(crate::load_verified_backup(&fixture.conn, backup_id).is_err());
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable)
    );
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert!(fixture.folder().join("a.txt").exists());
}

/// Overwrite `path` with `bytes` of the same length and put its modified
/// time back: only reading its contents can tell.
fn corrupt_keeping_stamp(path: &Path, bytes: &[u8]) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    fs::write(path, bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

/// CH-P1-02: another backup's copy counts only when its bytes still match.
/// The check reads it in full, including when the same-size file kept its
/// recorded timestamp. If it changes after the check, the delete refuses and
/// requires a fresh disclosure and tick.
#[test]
fn a_corrupted_copy_in_another_backup_is_not_another_copy() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let first = fixture.backup(&["a.txt"]);
    let _second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt"]);
    FULL_PROOFS.with(|count| count.set(0));
    let shown = inspect(&fixture.conn, first).unwrap();
    assert_eq!(shown.only_copy_files, 0);
    assert!(
        FULL_PROOFS.with(std::cell::Cell::get) > 0,
        "the check reads the copy in full"
    );

    let other = fixture.dir.path().join("second").join("a.txt");
    corrupt_keeping_stamp(&other, b"ALPHA");
    let refused = delete(&fixture.conn, first, &shown.digest, 0).unwrap_err();
    assert!(matches!(refused, BackupDeleteError::Changed), "{refused:?}");
    // Refused before anything changed.
    assert!(fixture.folder().join("a.txt").exists());
    assert_eq!(fixture.verified(first), 1);
    assert_eq!(fixture.deletion_status(first), None);

    let updated = inspect(&fixture.conn, first).unwrap();
    assert_eq!(updated.only_copy_files, 1);
    assert_eq!(updated.only_copy[0].folder, fixture.root.to_string_lossy());
    assert_eq!(updated.only_copy[0].files, 1);
    assert_ne!(shown.digest, updated.digest);
    assert!(matches!(
        delete(&fixture.conn, first, &updated.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
    let summary = delete(&fixture.conn, first, &updated.digest, 1).unwrap();
    assert!(summary.complete);
    let recorded: i64 = fixture
        .conn
        .query_row(
            "SELECT only_copy_files FROM backup_deletion WHERE backup_id = ?1",
            [first],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, 1);
}

#[cfg(windows)]
#[test]
fn a_counted_other_backup_keeps_its_manifest_open() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let first = fixture.backup(&["a.txt"]);
    let _second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt"]);

    let inspected = inspect_inner(&fixture.conn, first).unwrap();
    assert_eq!(inspected.facts.only_copy_files, 0);
    assert_eq!(inspected._other_copies.len(), 1);
    assert_eq!(inspected._other_manifests.len(), 1);
    let other_manifest = fixture.dir.path().join("second").join(MANIFEST_NAME);
    assert!(
        fs::remove_file(&other_manifest).is_err(),
        "the counted copy's manifest must not be removable while the delete holds its proof"
    );
    drop(inspected);
    fs::remove_file(&other_manifest).unwrap();
}

/// The tick must match the exact count shown by the full check.
#[test]
fn a_tick_for_fewer_only_copy_files_than_the_delete_finds_is_refused() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let first = fixture.backup(&["a.txt", "b.txt"]);
    let _second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt", "b.txt"]);
    corrupt_keeping_stamp(&fixture.dir.path().join("second").join("a.txt"), b"ALPHA");
    let facts = inspect(&fixture.conn, first).unwrap();
    assert_eq!(
        facts.only_copy_files, 2,
        "the check proves a.txt has no other good copy"
    );

    let refused = delete(&fixture.conn, first, &facts.digest, 1).unwrap_err();
    assert!(
        matches!(refused, BackupDeleteError::NotAcknowledged),
        "{refused:?}"
    );
    assert!(fixture.folder().join("a.txt").exists());
    assert!(fixture.folder().join("b.txt").exists());
    assert_eq!(fixture.verified(first), 1);
    assert_eq!(fixture.deletion_status(first), None);

    // A tick for more than it finds is no tick for this count either.
    assert!(matches!(
        delete(&fixture.conn, first, &facts.digest, 3),
        Err(BackupDeleteError::NotAcknowledged)
    ));

    let summary = delete(&fixture.conn, first, &facts.digest, 2).unwrap();
    assert!(summary.complete);
    assert!(!fixture.folder().join("a.txt").exists());
}

/// A copy that changed in size or time is no copy already at the check.
#[test]
fn a_changed_copy_in_another_backup_shows_at_the_check() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let first = fixture.backup(&["a.txt"]);
    let _second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt"]);
    fs::write(fixture.dir.path().join("second").join("a.txt"), b"alpha!").unwrap();
    let facts = inspect(&fixture.conn, first).unwrap();
    assert_eq!(facts.only_copy_files, 1);
    assert!(matches!(
        delete(&fixture.conn, first, &facts.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
}

/// P3: an older backup's copy (no recorded identity) can't be verified, so
/// it doesn't count, and the check says so.
#[test]
fn an_older_backups_copy_does_not_count_and_the_check_says_why() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let first = fixture.backup(&["a.txt"]);
    let second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt"]);
    assert_eq!(inspect(&fixture.conn, first).unwrap().only_copy_files, 0);
    let manifest_path: String = fixture
        .conn
        .query_row(
            "SELECT manifest_path FROM backup WHERE id = ?1",
            [second],
            |row| row.get(0),
        )
        .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    for file in manifest["files"].as_array_mut().unwrap() {
        file.as_object_mut().unwrap().remove("backup_stamp");
    }
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let facts = inspect(&fixture.conn, first).unwrap();
    assert_eq!(facts.only_copy_files, 1);
    assert_eq!(facts.unverifiable_other_copies, 1);
    let wire = serde_json::to_value(&facts).unwrap();
    assert_eq!(wire["unverifiableOtherCopies"], 1);
}

/// While a delete counts another backup's copy, that copy is held open: it
/// can't be removed until the delete is done.
#[cfg(windows)]
#[test]
fn another_copy_is_held_while_it_counts() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let first = fixture.backup(&["a.txt"]);
    let _second = fixture.backup_into("second", &["a.txt"]);
    fixture.deleted_after_backup(first, &["a.txt"]);
    let inspected = inspect_inner(&fixture.conn, first).unwrap();
    assert_eq!(inspected.facts.only_copy_files, 0);
    let other = fixture.dir.path().join("second").join("a.txt");
    assert!(fs::remove_file(&other).is_err(), "the counted copy is held");
    drop(inspected);
    fs::remove_file(&other).unwrap();
}

#[test]
fn moved_then_permanently_deleted_files_count() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta"), ("c.txt", b"gamma")]);
    let backup_id = fixture.backup(&["a.txt", "b.txt", "c.txt"]);
    for (relative, status) in [
        ("a.txt", "permanently_deleted"),
        ("b.txt", "restored"),
        // Restored, but with other contents: the backup holds the only good copy.
        ("c.txt", "restore_content_mismatch"),
    ] {
        fixture
            .conn
            .execute(
                "INSERT INTO quarantine_entry(original_path, quarantine_path, backup_id, status,
                                              manifest_json)
                 VALUES (?1, 'C:\\held\\x', ?2, ?3, '{}')",
                params![fixture.path(relative).to_string_lossy(), backup_id, status],
            )
            .unwrap();
    }
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.blocker.is_none(), "{:?}", facts.blocker);
    assert_eq!(facts.only_copy_files, 2, "restored files are back in place");
    assert_eq!(facts.only_copy[0].folder, fixture.root.to_string_lossy());
}

/// Review round 2, L2: a safety archive kept by permanent delete is not a copy
/// Code Hangar can put back, so the file still counts as having this backup as
/// its only copy.
#[test]
fn a_permanent_delete_safety_archive_is_not_another_copy() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let original = fixture.path("a.txt").to_string_lossy().to_string();
    fixture
        .conn
        .execute(
            "INSERT INTO quarantine_entry(original_path, quarantine_path, backup_id, status,
                                          manifest_json)
             VALUES (?1, 'C:\\held\\a.txt', ?2, 'permanently_deleted', '{}')",
            params![original, backup_id],
        )
        .unwrap();
    let entry = fixture.conn.last_insert_rowid();
    fixture
        .conn
        .execute(
            "INSERT INTO object_archive(backup_id, quarantine_entry_id, original_path, archive_path,
                 source_volume_id, source_file_id, source_bytes, source_content_blake3,
                 archive_volume_id, archive_file_id, archive_bytes, archive_blake3,
                 raw_backup_blake3, semantic_blake3, roundtrip_blake3, stream_count,
                 security_stream_present, cleanup_complete, proof_schema, status)
             VALUES (?1, ?2, ?3, 'C:\\archive\\a.bin', 'v', 'f', 5, 'h', 'v', 'g', 5, 'h',
                     'h', 'h', 'h', 1, 0, 1, 'p', 'ready')",
            params![backup_id, entry, original],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(facts.only_copy_files, 1, "the safety archive doesn't count");
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
}

/// Review round 2, L3: a backup folder moved or renamed outside Code Hangar
/// isn't "already gone": the journal still says which deleted files it held,
/// so they count and the tick is required.
#[test]
fn a_moved_backup_folder_still_counts_its_only_copies() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let backup_id = fixture.backup(&["a.txt", "b.txt"]);
    fixture.deleted_after_backup(backup_id, &["a.txt", "b.txt"]);
    fs::rename(fixture.folder(), fixture.dir.path().join("renamed")).unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.already_gone && facts.folder_missing, "{facts:?}");
    assert!(!facts.unfinished);
    assert!(facts.blocker.is_none());
    assert_eq!(facts.only_copy_files, 2);
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::NotAcknowledged)
    ));
    assert_eq!(fixture.verified(backup_id), 1, "refused before any change");

    let summary = delete(&fixture.conn, backup_id, &facts.digest, 2).unwrap();
    assert!(summary.complete);
    // The renamed folder is never looked for, let alone touched.
    assert!(fixture.dir.path().join("renamed").join("a.txt").is_file());
    let (only_copy, acknowledged): (i64, i64) = fixture
        .conn
        .query_row(
            "SELECT only_copy_files, acknowledged FROM backup_deletion WHERE backup_id = ?1",
            [backup_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((only_copy, acknowledged), (2, 1));
}

/// Review round 2, L5: a delete interrupted after it removed the list leaves
/// emptied folders; the retry removes them (and the folder, when empty).
#[test]
fn a_retry_after_the_list_went_removes_the_empty_folders_left() {
    let fixture = Fixture::new(&[("sub/deep/a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["sub/deep/a.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at)
             VALUES (?1, 'deleting', '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    let folder = fixture.folder();
    // Interrupted after its files and its list went, before the folders.
    fs::remove_file(folder.join("sub").join("deep").join("a.txt")).unwrap();
    fs::remove_file(folder.join(MANIFEST_NAME)).unwrap();
    assert!(folder.join("sub").join("deep").is_dir());

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.unfinished && facts.already_gone && !facts.folder_missing);
    let summary = fixture.delete(backup_id, 0);
    assert!(summary.complete);
    assert!(summary.folder_removed, "{summary:?}");
    assert!(!folder.exists());
    assert!(fixture.dir.path().is_dir(), "never above the backup folder");
}

#[test]
fn a_retry_with_a_missing_list_refuses_to_forget_remaining_copies() {
    let fixture = Fixture::new(&[("sub/a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["sub/a.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at)
             VALUES (?1, 'deleting', '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    let folder = fixture.folder();
    fs::remove_file(folder.join(MANIFEST_NAME)).unwrap();
    fs::create_dir_all(folder.join("empty/inner")).unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable)
    );
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleting")
    );
    assert_eq!(fixture.verified(backup_id), 1, "retry made no new change");
    assert_eq!(fs::read(folder.join("sub/a.txt")).unwrap(), b"alpha");
    assert!(folder.join("empty/inner").is_dir());
}

/// Review round 2, L6: a retry records its own only-copy count and tick,
/// never erasing an earlier tick.
#[test]
fn a_retry_updates_the_recorded_only_copy_count_and_tick() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let backup_id = fixture.backup(&["a.txt", "b.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at, only_copy_files, acknowledged)
             VALUES (?1, 'partial', '2026-09-25T00:00:00Z', 0, 0)",
            [backup_id],
        )
        .unwrap();
    fixture.deleted_after_backup(backup_id, &["a.txt", "b.txt"]);
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(facts.only_copy_files, 2);
    delete(&fixture.conn, backup_id, &facts.digest, 2).unwrap();
    let recorded = |sql: &str| -> i64 {
        fixture
            .conn
            .query_row(sql, [backup_id], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(
        recorded("SELECT only_copy_files FROM backup_deletion WHERE backup_id = ?1"),
        2
    );
    assert_eq!(
        recorded("SELECT acknowledged FROM backup_deletion WHERE backup_id = ?1"),
        1
    );
}

#[test]
fn refused_while_files_in_a_recovery_folder_need_it() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO quarantine_entry(original_path, quarantine_path, backup_id, status,
                                          manifest_json)
             VALUES (?1, 'C:\\held\\a.txt', ?2, 'quarantined', '{}')",
            params![fixture.path("a.txt").to_string_lossy(), backup_id],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    let blocker = facts.blocker.clone().expect("a blocker");
    assert_eq!(blocker.code, BackupDeleteBlockerCode::HeldFiles);
    assert!(
        blocker.message.starts_with("1 file you moved"),
        "{}",
        blocker.message
    );
    assert!(blocker
        .message
        .contains("Restore or delete those files first"));
    let error = delete(&fixture.conn, backup_id, &facts.digest, 1).unwrap_err();
    assert!(matches!(error, BackupDeleteError::Refused(_)));
    assert!(fixture.folder().join("a.txt").exists());
    assert_eq!(fixture.verified(backup_id), 1);

    // Restored: nothing needs it any more.
    fixture
        .conn
        .execute("UPDATE quarantine_entry SET status = 'restored'", [])
        .unwrap();
    assert!(fixture.delete(backup_id, 0).complete);
}

#[test]
fn refused_for_previous_versions_and_unfinished_actions() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO edit_snapshot(node_id, project_id, path, backup_id, bytes, blake3_before,
                                       origin, status, created_at)
             VALUES (1, 1, 'a.txt', ?1, 5, 'x', 'manual', 'saved', '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::PreviousVersions)
    );
    fixture
        .conn
        .execute("DELETE FROM edit_snapshot", [])
        .unwrap();

    fixture
        .conn
        .execute(
            "INSERT INTO operation(kind, status, plan_json, backup_id, created_at)
             VALUES ('quarantine', 'executing', '{}', ?1, '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::UnfinishedAction)
    );
    assert!(fixture.folder().join("a.txt").exists());
}

#[test]
fn facts_that_changed_since_they_were_shown_refuse() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let shown = inspect(&fixture.conn, backup_id).unwrap();
    // A delete that used it happened since.
    fixture.deleted_after_backup(backup_id, &["a.txt"]);
    assert!(matches!(
        delete(&fixture.conn, backup_id, &shown.digest, 1),
        Err(BackupDeleteError::Changed)
    ));
    assert!(fixture.folder().join("a.txt").exists());
    assert_eq!(fixture.verified(backup_id), 1);
}

#[test]
fn a_new_blocker_after_the_check_requires_fresh_facts() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let shown = inspect(&fixture.conn, backup_id).unwrap();
    assert!(shown.blocker.is_none());

    fixture
        .conn
        .execute(
            "INSERT INTO quarantine_entry(original_path, quarantine_path, backup_id, status,
                                          manifest_json)
             VALUES (?1, 'C:\\held\\a.txt', ?2, 'quarantined', '{}')",
            params![fixture.path("a.txt").to_string_lossy(), backup_id],
        )
        .unwrap();
    assert!(matches!(
        delete(&fixture.conn, backup_id, &shown.digest, 0),
        Err(BackupDeleteError::Changed)
    ));
    let updated = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        updated.blocker.map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::HeldFiles)
    );
    assert!(fixture.folder().join("a.txt").exists());
    assert_eq!(fixture.verified(backup_id), 1);
}

#[test]
fn same_only_copy_count_in_a_different_folder_requires_new_confirmation() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fixture.deleted_after_backup(backup_id, &["a.txt"]);
    let shown = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(shown.only_copy_files, 1);
    assert_eq!(shown.only_copy[0].folder, fixture.root.to_string_lossy());

    let other_folder = fixture.dir.path().join("another-project");
    let plan_json = serde_json::json!({"targetRoot": other_folder.to_string_lossy()}).to_string();
    fixture
        .conn
        .execute(
            "UPDATE operation SET plan_json = ?1 WHERE kind = 'delete_after_backup' AND backup_id = ?2",
            params![plan_json, backup_id],
        )
        .unwrap();
    let updated = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(updated.only_copy_files, 1);
    assert_eq!(updated.only_copy[0].folder, other_folder.to_string_lossy());
    assert_ne!(shown.digest, updated.digest);
    assert!(matches!(
        delete(&fixture.conn, backup_id, &shown.digest, 1),
        Err(BackupDeleteError::Changed)
    ));
    assert!(fixture.folder().join("a.txt").exists());
    assert_eq!(fixture.verified(backup_id), 1);
    assert_eq!(fixture.deletion_status(backup_id), None);
}

#[test]
fn a_changed_copy_stays_the_list_stays_and_a_retry_finishes() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let backup_id = fixture.backup(&["a.txt", "b.txt"]);
    let changed = fixture.folder().join("b.txt");
    fs::write(&changed, b"BETA, edited by hand").unwrap();

    let summary = fixture.delete(backup_id, 0);
    assert_eq!(summary.deleted_files, 1);
    assert!(!summary.complete);
    assert_eq!(summary.kept.len(), 1);
    assert!(summary.kept[0].path.ends_with("b.txt"));
    assert!(
        summary.kept[0]
            .reason
            .contains("changed after the backup was made"),
        "{}",
        summary.kept[0].reason
    );
    assert_eq!(fs::read(&changed).unwrap(), b"BETA, edited by hand");
    assert!(
        fixture.folder().join(MANIFEST_NAME).exists(),
        "the list stays while a listed file stays"
    );
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("partial")
    );
    assert_eq!(fixture.verified(backup_id), 0);

    let again = inspect(&fixture.conn, backup_id).unwrap();
    assert!(again.unfinished);
    assert!(again.blocker.is_none());
    // The person removes the edited copy; the retry finishes.
    fs::remove_file(&changed).unwrap();
    let summary = fixture.delete(backup_id, 0);
    assert_eq!(summary.already_gone_files, 2);
    assert!(summary.complete);
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleted")
    );
}

#[test]
fn an_interrupted_delete_that_removed_the_list_is_finished() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    // Interrupted after the last step on disk, before the record.
    fixture
        .conn
        .execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at)
             VALUES (?1, 'deleting', '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    fs::remove_file(fixture.folder().join("a.txt")).unwrap();
    fs::remove_file(fixture.folder().join(MANIFEST_NAME)).unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.unfinished && facts.already_gone);
    assert!(facts.blocker.is_none());
    let summary = fixture.delete(backup_id, 0);
    assert!(summary.complete);
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleted")
    );
}

#[test]
fn a_missing_list_and_an_unlisted_file_cannot_be_called_complete() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at)
             VALUES (?1, 'deleting', '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    let folder = fixture.folder();
    fs::remove_file(folder.join("a.txt")).unwrap();
    fs::remove_file(folder.join(MANIFEST_NAME)).unwrap();
    fs::write(folder.join("left-by-person.txt"), b"mine").unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable)
    );
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleting")
    );
    assert_eq!(
        fs::read(folder.join("left-by-person.txt")).unwrap(),
        b"mine"
    );
}

#[cfg(windows)]
#[test]
fn a_manifestless_retry_fails_closed_when_the_folder_cannot_be_read() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fixture
        .conn
        .execute(
            "INSERT INTO backup_deletion(backup_id, status, started_at)
             VALUES (?1, 'deleting', '2026-09-25T00:00:00Z')",
            [backup_id],
        )
        .unwrap();
    let folder = fixture.folder();
    fs::remove_file(folder.join("a.txt")).unwrap();
    fs::remove_file(folder.join(MANIFEST_NAME)).unwrap();
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&folder)
        .unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable)
    );
    assert!(matches!(
        delete(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleting")
    );
}

/// CV-5: a backup whose list of files is gone for good can be forgotten: nothing is
/// deleted, the journal says it was forgotten, it is no longer held or listed, and the
/// files in its folder are free again. A backup with its list, or one that something
/// else still needs, is never offered.
#[test]
fn a_backup_whose_list_is_gone_can_be_forgotten_and_deletes_nothing() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let listed = inspect(&fixture.conn, backup_id).unwrap();
    assert!(!listed.can_forget);
    assert!(matches!(
        forget(&fixture.conn, backup_id, &listed.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));

    let folder = fixture.folder();
    fs::remove_file(folder.join(MANIFEST_NAME)).unwrap();
    let copy = folder.join("a.txt");
    let held = crate::held_copies::HeldCopyRoots::read(&fixture.conn).unwrap();
    assert!(
        held.holds(&copy),
        "while the backup counts, its folder is kept"
    );
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.can_forget, "{facts:?}");
    assert!(matches!(
        forget(&fixture.conn, backup_id, "bd2:not-the-shown-facts", 0),
        Err(BackupDeleteError::Changed)
    ));
    // EV-7: no file loses its only copy here, so a tick for some is never accepted
    // (and never recorded as acknowledged).
    assert_eq!(facts.only_copy_files, 0);
    for stale in [1, 5] {
        assert!(matches!(
            forget(&fixture.conn, backup_id, &facts.digest, stale),
            Err(BackupDeleteError::Changed)
        ));
        assert_eq!(fixture.deletion_status(backup_id), None);
    }

    let forgotten = forget(&fixture.conn, backup_id, &facts.digest, 0).unwrap();
    let acknowledged: i64 = fixture
        .conn
        .query_row(
            "SELECT acknowledged FROM backup_deletion WHERE backup_id = ?1",
            [backup_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(acknowledged, 0);
    assert_eq!(forgotten.backup_id, backup_id);
    assert_eq!(
        fixture.deletion_status(backup_id).as_deref(),
        Some("deleted")
    );
    let kind: String = fixture
        .conn
        .query_row(
            "SELECT kind FROM operation WHERE id = ?1",
            [forgotten.operation_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kind, OPERATION_KIND_BACKUP_FORGET);
    // Nothing was deleted, and nothing holds the folder any more.
    assert_eq!(fs::read(&copy).unwrap(), b"alpha");
    let held = crate::held_copies::HeldCopyRoots::read(&fixture.conn).unwrap();
    assert!(!held.holds(&copy));
    assert!(matches!(
        inspect(&fixture.conn, backup_id),
        Err(BackupDeleteError::NotFound)
    ));
}

/// DV-2: with the list gone, the journal still knows which files deleted earlier have this
/// backup as their only copy. Forget counts them and needs the tick for exactly that
/// count; it stays possible (it is the only exit for such a backup).
#[test]
fn forgetting_the_only_copy_of_deleted_files_counts_them_and_needs_the_tick() {
    let fixture = Fixture::new(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let backup_id = fixture.backup(&["a.txt", "b.txt"]);
    fixture.deleted_after_backup(backup_id, &["a.txt", "b.txt"]);
    fs::remove_file(fixture.folder().join(MANIFEST_NAME)).unwrap();

    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.can_forget, "{facts:?}");
    assert_eq!(facts.only_copy_files, 2, "{facts:?}");
    assert_eq!(facts.only_copy.len(), 1);
    for wrong in [0, 1, 3] {
        assert!(
            matches!(
                forget(&fixture.conn, backup_id, &facts.digest, wrong),
                Err(BackupDeleteError::Refused(_))
            ),
            "{wrong}"
        );
        assert_eq!(fixture.deletion_status(backup_id), None);
    }
    let forgotten = forget(&fixture.conn, backup_id, &facts.digest, 2).unwrap();
    let (plan, recorded): (String, i64) = fixture
        .conn
        .query_row(
            "SELECT o.plan_json, d.only_copy_files FROM operation o
             JOIN backup_deletion d ON d.backup_id = o.backup_id WHERE o.id = ?1",
            [forgotten.operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(plan.contains("\"onlyCopyFiles\":2"), "{plan}");
    assert_eq!(recorded, 2);
}

/// The facts of a list that can't be read right now: refused, never offered Forget, and
/// the blocker doesn't say the list is gone.
fn assert_unreadable_list_is_never_forgettable(fixture: &Fixture, backup_id: i64) {
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable),
        "{facts:?}"
    );
    assert!(!facts.can_forget, "{facts:?}");
    let message = &facts.blocker.as_ref().unwrap().message;
    assert!(message.contains("can't read"), "{message}");
    assert!(!message.contains("Forget"), "{message}");
    assert!(matches!(
        forget(&fixture.conn, backup_id, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert_eq!(fixture.deletion_status(backup_id), None);
}

/// DV-1: a damaged list (it can't be parsed) may be repaired or come back from a copy:
/// Forget is not offered, and the backup stays.
#[test]
fn a_damaged_list_is_never_offered_forget() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fs::write(fixture.folder().join(MANIFEST_NAME), b"{ not a list").unwrap();
    assert_unreadable_list_is_never_forgettable(&fixture, backup_id);
}

/// DV-1: a list that is locked by another program, or that Windows won't open (here: a
/// folder where the list should be), is not proved gone.
#[cfg(windows)]
#[test]
fn a_locked_or_unopenable_list_is_never_offered_forget() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let manifest = fixture.folder().join(MANIFEST_NAME);
    {
        let _locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&manifest)
            .unwrap();
        assert_unreadable_list_is_never_forgettable(&fixture, backup_id);
    }
    fs::remove_file(&manifest).unwrap();
    fs::create_dir(&manifest).unwrap();
    assert_unreadable_list_is_never_forgettable(&fixture, backup_id);
}

/// DV-1: a backup on a drive that isn't there (unplugged USB drive, offline volume) is
/// not proved gone, even though the list answers "not found": the volume root itself
/// is unavailable, so its folder's presence is unprovable.
#[cfg(windows)]
#[test]
fn a_backup_on_an_unplugged_drive_is_never_offered_forget() {
    let Some(letter) = ('D'..='Z')
        .rev()
        .find(|letter| !Path::new(&format!("{letter}:\\")).exists())
    else {
        return; // Every drive letter is in use on this PC.
    };
    let fixture = Fixture::new(&[]);
    let destination = format!("{letter}:\\CodeHangar backups\\one");
    let manifest = format!("{destination}\\{MANIFEST_NAME}");
    fixture
        .conn
        .execute(
            "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
             VALUES (41, 'standard', ?1, ?2, 5, 1, '2026-09-25T00:00:00Z')",
            params![destination, manifest],
        )
        .unwrap();
    let facts = inspect(&fixture.conn, 41).unwrap();
    assert!(!facts.can_forget, "{facts:?}");
    assert!(matches!(
        forget(&fixture.conn, 41, &facts.digest, 0),
        Err(BackupDeleteError::Refused(_))
    ));
    assert_eq!(fixture.deletion_status(41), None);
}

/// DV-1: only a list proved gone from a folder proved there says "is gone" and offers
/// Forget.
#[test]
fn only_a_list_proved_gone_says_so_and_offers_forget() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fs::remove_file(fixture.folder().join(MANIFEST_NAME)).unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.can_forget, "{facts:?}");
    let message = &facts.blocker.as_ref().unwrap().message;
    assert!(message.contains("list of files is gone"), "{message}");
    assert!(message.contains("Forget this backup"), "{message}");
}

#[test]
fn a_missing_list_with_the_folder_still_there_is_refused() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    fs::remove_file(fixture.folder().join(MANIFEST_NAME)).unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert_eq!(
        facts.blocker.as_ref().map(|blocker| blocker.code),
        Some(BackupDeleteBlockerCode::ListUnreadable)
    );
    assert!(delete(&fixture.conn, backup_id, &facts.digest, 1).is_err());
    assert!(fixture.folder().join("a.txt").exists());

    // Folder and list both gone: deleting only removes it from Recovery.
    fs::remove_dir_all(fixture.folder()).unwrap();
    let facts = inspect(&fixture.conn, backup_id).unwrap();
    assert!(facts.already_gone && facts.blocker.is_none());
    assert!(fixture.delete(backup_id, 0).complete);
}

#[test]
fn a_listed_path_outside_the_backup_folder_is_never_touched() {
    let fixture = Fixture::new(&[("a.txt", b"alpha")]);
    let backup_id = fixture.backup(&["a.txt"]);
    let manifest_path = fixture.folder().join(MANIFEST_NAME);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    // A list edited to name the original file instead of its copy.
    manifest["files"][0]["backup_path"] =
        serde_json::Value::String(fixture.path("a.txt").to_string_lossy().to_string());
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let summary = fixture.delete(backup_id, 0);
    assert!(!summary.complete);
    assert!(summary.kept[0]
        .reason
        .contains("isn't inside the backup folder"));
    assert_eq!(fs::read(fixture.path("a.txt")).unwrap(), b"alpha");
    assert!(manifest_path.exists());
}

#[cfg(windows)]
#[test]
fn a_folder_swapped_for_a_junction_is_never_followed() {
    let fixture = Fixture::new(&[("sub/b.txt", b"beta")]);
    let backup_id = fixture.backup(&["sub/b.txt"]);
    let outside = fixture.dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("b.txt"), b"beta").unwrap();
    let sub = fixture.folder().join("sub");
    fs::rename(&sub, fixture.dir.path().join("sub-real")).unwrap();
    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&sub)
        .arg(&outside)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());

    let summary = fixture.delete(backup_id, 0);
    assert_eq!(summary.deleted_files, 0);
    assert!(!summary.complete);
    assert_eq!(fs::read(outside.join("b.txt")).unwrap(), b"beta");
    assert!(fs::symlink_metadata(&sub).is_ok(), "the link stays");
    assert!(fixture.folder().join(MANIFEST_NAME).exists());
    fs::remove_dir(&sub).unwrap();
}

#[test]
fn digest_binds_every_shown_fact() {
    let facts = BackupDeleteFacts {
        backup_id: 1,
        folder: "D:\\Backups\\a".to_string(),
        bytes: 9,
        files: 2,
        only_copy_files: 1,
        unverified_deleted_versions: 0,
        recycled_files: 0,
        only_copy: vec![BackupOnlyCopy {
            folder: "C:\\Projects\\first".to_string(),
            name: "first".to_string(),
            files: 1,
            unverified_deleted_versions: 0,
            recycled_files: 0,
        }],
        unverifiable_other_copies: 0,
        unfinished: false,
        already_gone: false,
        folder_missing: false,
        blocker: None,
        can_forget: false,
        digest: String::new(),
    };
    let base = digest(&facts, Some("h"));
    assert!(base.starts_with("bd2:"));
    assert_ne!(base, digest(&facts, Some("g")));
    assert_ne!(base, digest(&facts, None));

    let mut changes = Vec::new();
    let mut changed = facts.clone();
    changed.backup_id = 2;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.folder = "D:\\Backups\\b".to_string();
    changes.push(changed);
    let mut changed = facts.clone();
    changed.files = 3;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.bytes = 8;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.only_copy_files = 2;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.only_copy[0].folder = "C:\\Projects\\other".to_string();
    changes.push(changed);
    let mut changed = facts.clone();
    changed.only_copy[0].name = "other".to_string();
    changes.push(changed);
    let mut changed = facts.clone();
    changed.only_copy[0].files = 2;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.unverified_deleted_versions = 1;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.only_copy[0].unverified_deleted_versions = 1;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.unverifiable_other_copies = 1;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.unfinished = true;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.already_gone = true;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.folder_missing = true;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.can_forget = true;
    changes.push(changed);
    let mut changed = facts.clone();
    changed.blocker = Some(BackupDeleteBlocker {
        code: BackupDeleteBlockerCode::HeldFiles,
        message: "Held files".to_string(),
    });
    changes.push(changed);
    for changed in changes {
        assert_ne!(base, digest(&changed, Some("h")));
    }
}

#[test]
fn no_connected_app_surface() {
    let production = include_str!("../backup_delete.rs")
        .split("#[cfg(test)]")
        .next()
        .unwrap();
    for forbidden in [
        concat!("hangar", "_agent"),
        concat!("hangar", "_mcp"),
        concat!("elevated", "_transport"),
        concat!("invoke", "_elevated"),
    ] {
        assert!(!production.contains(forbidden), "{forbidden}");
    }
}
