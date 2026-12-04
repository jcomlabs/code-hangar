use super::*;
use crate::bound_fs::FileStamp;
use crate::confirm::ConfirmTokenStore;
use crate::review_delete::{ReviewDeleteKept, ReviewDeletePreview};
#[cfg(windows)]
use std::fs;

struct NoFacts;

impl RecycleFactsSource for NoFacts {
    fn drive_facts(&self, _path: &Path) -> io::Result<RecycleDriveFacts> {
        Err(io::Error::other("no facts in this test"))
    }
}

struct PanickingShell;

impl ShellRecycler for PanickingShell {
    fn send_to_recycle_bin(
        &self,
        _item_root: &Path,
        _authority: &ShellHandoffAuthority,
    ) -> ShellRecycleOutcome {
        panic!("the skeleton must never call the shell");
    }
}

fn file(path: &str, volume: &str) -> ReviewDeleteFile {
    sized(path, volume, 1)
}

fn sized(path: &str, volume: &str, bytes: u64) -> ReviewDeleteFile {
    ReviewDeleteFile {
        path: PathBuf::from(path),
        relative: path.to_string(),
        stamp: FileStamp {
            volume_id: volume.to_string(),
            file_id: format!("{:x}", path.len()),
            bytes,
            modified_unix_seconds: Some(1),
        },
        blake3: "a".repeat(64),
        recycle_item: None,
    }
}

#[test]
fn mode_is_switched_on_and_names_match_the_contract() {
    // Product contract: the mode is offered.
    const { assert!(RECYCLE_MODE_READY) };
    assert_eq!(RECYCLE_MAX_DRIVE_PATH_CHARS, 259);
    assert_eq!(RECYCLE_SAFETY_FOLDER_PREFIX, ".codehangar-recycle-safety");
    assert_ne!(
        ITEM_ACTION_RECYCLE_FILE,
        crate::review_delete::ITEM_ACTION_DELETE_FILE
    );
    let states = [
        RecycleDriveState::Fits,
        RecycleDriveState::TooBig,
        RecycleDriveState::Off,
        RecycleDriveState::Removable,
        RecycleDriveState::NotNtfs,
        RecycleDriveState::PolicyOff,
        RecycleDriveState::UnknownLimit,
        RecycleDriveState::WouldEmptyOlder,
        RecycleDriveState::NoSafetyFolder,
        RecycleDriveState::Elevated,
        RecycleDriveState::NotOffered,
    ];
    let names: Vec<&str> = states.iter().map(|state| state.as_str()).collect();
    assert_eq!(
        names,
        [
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
            "notOffered"
        ]
    );
    for state in states {
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            serde_json::json!(state.as_str())
        );
    }
    for status in RecycleItemStatus::ALL {
        assert_eq!(RecycleItemStatus::parse(status.as_str()), Some(status));
    }
    for blocking in [
        RecycleItemStatus::Planned,
        RecycleItemStatus::Netting,
        RecycleItemStatus::Recycling,
        RecycleItemStatus::Unknown,
    ] {
        assert!(!blocking.is_terminal());
    }
    assert_eq!(
        serde_json::to_value(RecycleBinPresence::RestoredOutside).unwrap(),
        serde_json::json!("restoredOutside")
    );
}

#[test]
fn switched_off_preview_offers_nothing() {
    let files = [
        file(r"C:\p\a.txt", "c"),
        file(r"C:\p\b.txt", "c"),
        file(r"d:\q\c.txt", "d"),
    ];
    // Switched on, a drive whose facts can't be read is refused, never offered.
    let plan = preview(&files, Path::new(r"C:\p"), &NoFacts);
    assert!(plan.items.is_empty());
    assert!(plan
        .drives
        .iter()
        .all(|drive| drive.state == RecycleDriveState::UnknownLimit));
    assert!(!plan.is_offerable());
    let plan = preview_with_readiness(&files, Path::new(r"C:\p"), &NoFacts, false);
    assert!(plan.items.is_empty());
    assert!(plan.kept.is_empty());
    assert_eq!(plan.drives.len(), 2);
    assert_eq!(plan.drives[0].drive, "C:");
    assert_eq!(plan.drives[1].drive, "D:");
    assert!(plan
        .drives
        .iter()
        .all(|drive| drive.state == RecycleDriveState::NotOffered));
    assert!(plan.file_items.iter().all(Option::is_none));
    assert!(!plan.is_offerable());
}

#[test]
fn skeleton_execute_refuses_before_any_write_or_shell_call() {
    let conn = Connection::open_in_memory().unwrap();
    crate::ensure_journal_schema(&conn).unwrap();
    let mut confirmed = ReviewDeletePreview {
        preview_id: "preview-r".to_string(),
        mode: ReviewDeleteMode::RecycleBin,
        target_node_id: 1,
        target_fingerprint: "fp".to_string(),
        target_root: PathBuf::from(r"C:\p"),
        backup_id: None,
        ready: vec![file(r"C:\p\a.txt", "c")],
        kept: Vec::new(),
        recycle_items: Vec::new(),
        recycle_drives: Vec::new(),
        folder_would_empty: true,
        digest: String::new(),
        link_targets: String::new(),
    };
    confirmed.digest = confirmed.compute_digest();
    let store = ConfirmTokenStore::default();
    let binding = confirmed.binding().unwrap();
    let token = store
        .issue_review_delete(crate::ConfirmAction::SendToRecycleBin, binding.clone())
        .unwrap();
    let authority = store
        .consume_review_delete(&token, crate::ConfirmAction::SendToRecycleBin, &binding)
        .unwrap();
    let result = execute(
        &conn,
        authority,
        ReviewDeleteRequest {
            preview: &confirmed,
            acknowledged: false,
            link_hold_pass: None,
        },
        &PanickingShell,
        &crate::progress::SilentWatcher,
    );
    assert!(matches!(result, Err(ReviewDeleteError::RecycleNotOffered)));
    let rows: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM operation) + (SELECT COUNT(*) FROM recycle_safety_link)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
    assert!(matches!(
        status(&conn, 1),
        Err(ReviewDeleteError::NotAvailable)
    ));
}

// ---------------------------------------------------------------------------
// Preflight and grouping, over injected facts (portable, nothing on disk).
// ---------------------------------------------------------------------------

const MIB: u64 = 1024 * 1024;

fn good_facts(drive: &str, volume: &str) -> RecycleDriveFacts {
    RecycleDriveFacts {
        drive: drive.to_string(),
        kind: RecycleDriveKind::Fixed,
        file_system: "NTFS".to_string(),
        volume_guid: Some(r"\\?\Volume{00000000-0000-0000-0000-000000000001}\".to_string()),
        volume_id: Some(volume.to_string()),
        bitbucket_key_present: true,
        nuke_on_delete: Some(false),
        policy_no_recycle_files: false,
        max_capacity_bytes: Some(10 * MIB),
        used_bytes: Some(0),
        safety_folder: Some(PathBuf::from(format!(
            r"{drive}\Users\me\AppData\Local\CodeHangar\recycle-safety"
        ))),
        recycle_bin_folder: Some(PathBuf::from(format!(r"{drive}\$Recycle.Bin\S-1-5-21-1"))),
    }
}

/// Facts by drive letter, and directory listings by path.
#[derive(Default)]
struct TableFacts {
    drives: HashMap<String, io::Result<RecycleDriveFacts>>,
    listings: HashMap<String, Vec<RecycleDirEntry>>,
}

impl TableFacts {
    fn with_drive(mut self, facts: RecycleDriveFacts) -> Self {
        self.drives.insert(facts.drive.clone(), Ok(facts));
        self
    }

    fn dir(mut self, dir: &str, entries: &[(&str, RecycleEntryKind)]) -> Self {
        self.listings.insert(
            authority_path_key(Path::new(dir)),
            entries
                .iter()
                .map(|(name, kind)| RecycleDirEntry {
                    path: Path::new(dir).join(name),
                    kind: *kind,
                })
                .collect(),
        );
        self
    }
}

impl RecycleFactsSource for TableFacts {
    fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts> {
        match self.drives.get(&display_drive(path)) {
            Some(Ok(facts)) => Ok(facts.clone()),
            Some(Err(error)) => Err(io::Error::new(error.kind(), error.to_string())),
            None => Err(io::Error::other("no such drive in this table")),
        }
    }

    fn list_directory(&self, dir: &Path) -> io::Result<Vec<RecycleDirEntry>> {
        self.listings
            .get(&authority_path_key(dir))
            .cloned()
            .ok_or_else(|| io::Error::other("no listing in this table"))
    }
}

use RecycleEntryKind::{Directory as D, File as F, Other as O};

fn ready_preview(files: &[ReviewDeleteFile], root: &str, facts: &TableFacts) -> RecyclePlan {
    preview_with_readiness(files, Path::new(root), facts, true)
}

#[test]
fn preflight_refuses_each_unsafe_drive() {
    let files = [sized(r"C:\p\a.txt", "c", 10), sized(r"C:\p\b.txt", "c", 10)];
    type Change = Box<dyn Fn(&mut RecycleDriveFacts)>;
    let cases: Vec<(&str, Change, RecycleDriveState)> = vec![
        (
            "removable drive",
            Box::new(|f| f.kind = RecycleDriveKind::Removable),
            RecycleDriveState::Removable,
        ),
        (
            "RAM disk",
            Box::new(|f| f.kind = RecycleDriveKind::RamDisk),
            RecycleDriveState::Removable,
        ),
        (
            "network drive",
            Box::new(|f| f.kind = RecycleDriveKind::Remote),
            RecycleDriveState::Removable,
        ),
        (
            "FAT32",
            Box::new(|f| f.file_system = "FAT32".to_string()),
            RecycleDriveState::NotNtfs,
        ),
        (
            "exFAT",
            Box::new(|f| f.file_system = "exFAT".to_string()),
            RecycleDriveState::NotNtfs,
        ),
        (
            "SUBST drive (no volume GUID)",
            Box::new(|f| f.volume_guid = None),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "missing BitBucket key",
            Box::new(|f| f.bitbucket_key_present = false),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "NukeOnDelete=1",
            Box::new(|f| f.nuke_on_delete = Some(true)),
            RecycleDriveState::Off,
        ),
        (
            "NukeOnDelete unreadable",
            Box::new(|f| f.nuke_on_delete = None),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "NoRecycleFiles policy",
            Box::new(|f| f.policy_no_recycle_files = true),
            RecycleDriveState::PolicyOff,
        ),
        (
            "size limit unreadable",
            Box::new(|f| f.max_capacity_bytes = None),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "usage unreadable",
            Box::new(|f| f.used_bytes = None),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "own Recycle Bin folder unknown",
            Box::new(|f| f.recycle_bin_folder = None),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "facts for another volume",
            Box::new(|f| f.volume_id = Some("x".to_string())),
            RecycleDriveState::UnknownLimit,
        ),
        (
            "no safety folder location",
            Box::new(|f| f.safety_folder = None),
            RecycleDriveState::NoSafetyFolder,
        ),
        // RecycleBinSize policy: the native source turns the percentage into
        // this byte limit; 8 KiB can't hold two 4 KiB-rounded files and one more.
        (
            "RecycleBinSize policy limit",
            Box::new(|f| f.max_capacity_bytes = Some(4096)),
            RecycleDriveState::TooBig,
        ),
        (
            "batch bigger than the limit",
            Box::new(|f| f.max_capacity_bytes = Some(4096 + 10)),
            RecycleDriveState::TooBig,
        ),
        (
            "usage + batch over the limit",
            Box::new(|f| {
                f.max_capacity_bytes = Some(10 * MIB);
                f.used_bytes = Some(10 * MIB - 4096);
            }),
            RecycleDriveState::WouldEmptyOlder,
        ),
    ];
    for (name, change, expected) in cases {
        let mut facts = good_facts("C:", "c");
        change(&mut facts);
        let table = TableFacts::default()
            .with_drive(facts)
            .dir(r"C:\p", &[("a.txt", F), ("b.txt", F)]);
        let plan = ready_preview(&files, r"C:\p", &table);
        assert_eq!(plan.drives.len(), 1, "{name}");
        assert_eq!(plan.drives[0].state, expected, "{name}");
        assert!(
            plan.items.is_empty(),
            "{name}: nothing is planned on a refused drive"
        );
        assert!(plan.file_items.iter().all(Option::is_none), "{name}");
        assert!(!plan.is_offerable(), "{name}");
    }

    // Facts that can't be read at all.
    let mut table = TableFacts::default();
    table
        .drives
        .insert("C:".to_string(), Err(io::Error::other("unreadable")));
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.drives[0].state, RecycleDriveState::UnknownLimit);
    assert!(plan.items.is_empty());
}

#[test]
fn a_safety_folder_inside_the_target_is_refused() {
    let files = [sized(r"C:\Users\me\a.txt", "c", 10)];
    for inside in [
        r"C:\Users\me",
        r"C:\Users\me\AppData\Local\CodeHangar\recycle-safety",
    ] {
        let mut facts = good_facts("C:", "c");
        facts.safety_folder = Some(PathBuf::from(inside));
        let table = TableFacts::default()
            .with_drive(facts)
            .dir(r"C:\Users\me", &[("a.txt", F)]);
        let plan = ready_preview(&files, r"C:\Users\me", &table);
        assert_eq!(
            plan.drives[0].state,
            RecycleDriveState::NoSafetyFolder,
            "{inside}"
        );
        assert!(plan.items.is_empty());
    }
}

#[test]
fn would_empty_older_reports_how_much() {
    let files = [sized(r"C:\p\a.txt", "c", 3 * MIB)];
    let mut facts = good_facts("C:", "c");
    facts.max_capacity_bytes = Some(10 * MIB);
    facts.used_bytes = Some(8 * MIB);
    let table = TableFacts::default()
        .with_drive(facts)
        .dir(r"C:\p", &[("a.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.drives[0].state, RecycleDriveState::WouldEmptyOlder);
    assert_eq!(plan.drives[0].older_bytes, Some(MIB));
    assert_eq!(plan.drives[0].limit_bytes, Some(10 * MIB));
    assert_eq!(plan.drives[0].used_bytes, Some(8 * MIB));

    // The same batch fits an emptier Recycle Bin.
    let mut facts = good_facts("C:", "c");
    facts.used_bytes = Some(7 * MIB);
    let table = TableFacts::default()
        .with_drive(facts)
        .dir(r"C:\p", &[("a.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.drives[0].state, RecycleDriveState::Fits);
    assert!(plan.is_offerable());
}

#[test]
fn item_too_big_or_path_too_long_stays_and_the_rest_is_offered() {
    let long_leaf = "x".repeat(RECYCLE_MAX_DRIVE_PATH_CHARS - r"C:\p\".len() + 1);
    let fits_leaf = "y".repeat(RECYCLE_MAX_DRIVE_PATH_CHARS - r"C:\p\".len());
    let long = format!(r"C:\p\{long_leaf}");
    let fits = format!(r"C:\p\{fits_leaf}");
    assert_eq!(drive_form_len(Path::new(&long)), 260);
    assert_eq!(drive_form_len(Path::new(&fits)), 259);
    let files = [
        sized(r"C:\p\huge.bin", "c", 11 * MIB),
        sized(&long, "c", 1),
        sized(&fits, "c", 1),
        sized(r"C:\p\small.txt", "c", 1),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.drives[0].state, RecycleDriveState::Fits);
    assert_eq!(
        plan.kept,
        vec![
            (0, KeptReason::TooBigForRecycleBin),
            (1, KeptReason::PathTooLong)
        ]
    );
    assert_eq!(plan.file_items[0], None);
    assert_eq!(plan.file_items[1], None);
    assert!(plan.file_items[2].is_some());
    assert!(plan.file_items[3].is_some());
    assert_eq!(plan.items.len(), 2);
    assert!(plan.is_offerable());
}

#[test]
fn clean_folder_is_one_item_and_the_target_never_is() {
    let files = [
        sized(r"C:\p\src\a\b\one.txt", "c", 10),
        sized(r"C:\p\src\a\b\two.txt", "c", 20),
        sized(r"C:\p\src\c.txt", "c", 30),
        sized(r"C:\p\top.txt", "c", 40),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("src", D), ("top.txt", F)])
        .dir(r"C:\p\src", &[("a", D), ("c.txt", F)])
        .dir(r"C:\p\src\a", &[("b", D)])
        .dir(r"C:\p\src\a\b", &[("one.txt", F), ("two.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(
        plan.items,
        vec![
            RecycleItemPlan {
                seq: 0,
                root: PathBuf::from(r"C:\p\src"),
                kind: RecycleItemKind::Folder,
                file_count: 3,
                bytes: 60,
            },
            RecycleItemPlan {
                seq: 1,
                root: PathBuf::from(r"C:\p\top.txt"),
                kind: RecycleItemKind::File,
                file_count: 1,
                bytes: 40,
            },
        ]
    );
    assert_eq!(plan.file_items, vec![Some(0), Some(0), Some(0), Some(1)]);

    // The grouping doesn't depend on the order the files were found in.
    let reversed: Vec<ReviewDeleteFile> = files.iter().rev().cloned().collect();
    let again = ready_preview(&reversed, r"C:\p", &table);
    assert_eq!(again.items, plan.items);
}

/// VF-5: a held copy the journal still records but the disk no longer shows
/// (`C:\p\src\a\_bk`, gone) never makes a folder around it one item: the
/// engine would refuse that item on every check. Its neighbours go as files;
/// folders beside it are still grouped.
#[test]
fn a_folder_around_a_held_copy_is_never_one_item_even_when_the_copy_is_gone() {
    let files = [
        sized(r"C:\p\src\a\b\one.txt", "c", 10),
        sized(r"C:\p\src\a\b\two.txt", "c", 20),
        sized(r"C:\p\src\c.txt", "c", 30),
        sized(r"C:\p\top.txt", "c", 40),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("src", D), ("top.txt", F)])
        .dir(r"C:\p\src", &[("a", D), ("c.txt", F)])
        .dir(r"C:\p\src\a", &[("b", D)])
        .dir(r"C:\p\src\a\b", &[("one.txt", F), ("two.txt", F)]);
    let held = crate::HeldCopyRoots::from_roots([PathBuf::from(r"C:\p\src\a\_bk")]);
    let plan = preview_holding(&files, Path::new(r"C:\p"), &table, true, &held);
    let roots: Vec<(PathBuf, RecycleItemKind)> = plan
        .items
        .iter()
        .map(|item| (item.root.clone(), item.kind))
        .collect();
    assert_eq!(
        roots,
        vec![
            (PathBuf::from(r"C:\p\src\a\b"), RecycleItemKind::Folder),
            (PathBuf::from(r"C:\p\src\c.txt"), RecycleItemKind::File),
            (PathBuf::from(r"C:\p\top.txt"), RecycleItemKind::File),
        ]
    );
    assert!(plan.items.iter().all(|item| !held.overlaps(&item.root)));
    assert!(plan.file_items.iter().all(Option::is_some));
}

#[test]
fn case_distinct_sibling_folders_never_share_recycle_authority() {
    let files = [
        sized(r"C:\p\Foo\b.txt", "c", 10),
        sized(r"C:\p\foo\a.txt", "c", 20),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("Foo", D), ("foo", D)])
        // Foo/a.txt was not reviewed. Foo can therefore never be handed to
        // the shell as a whole item, even though foo/a.txt was reviewed.
        .dir(r"C:\p\Foo", &[("a.txt", F), ("b.txt", F)])
        .dir(r"C:\p\foo", &[("a.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);

    assert!(plan.items.iter().any(|item| {
        item.kind == RecycleItemKind::File
            && authority_path_key(&item.root) == authority_path_key(Path::new(r"C:\p\Foo\b.txt"))
    }));
    assert!(!plan.items.iter().any(|item| {
        item.kind == RecycleItemKind::Folder
            && authority_path_key(&item.root) == authority_path_key(Path::new(r"C:\p\Foo"))
    }));
    assert!(plan.items.iter().any(|item| {
        item.kind == RecycleItemKind::Folder
            && authority_path_key(&item.root) == authority_path_key(Path::new(r"C:\p\foo"))
    }));
}

#[cfg(windows)]
#[test]
fn real_case_sensitive_sibling_folders_do_not_group_an_unreviewed_file() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("case-sensitive-project");
    fs::create_dir(&project).unwrap();
    let enabled = std::process::Command::new("fsutil.exe")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&project)
        .arg("enable")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !enabled {
        eprintln!("skipped: this PC cannot make a case-sensitive test folder");
        return;
    }

    let upper = project.join("Foo");
    let lower = project.join("foo");
    fs::create_dir(&upper).unwrap();
    fs::create_dir(&lower).unwrap();
    let unreviewed = upper.join("a.txt");
    let reviewed_upper = upper.join("b.txt");
    let reviewed_lower = lower.join("a.txt");
    fs::write(&unreviewed, b"must stay").unwrap();
    fs::write(&reviewed_upper, b"reviewed upper").unwrap();
    fs::write(&reviewed_lower, b"reviewed lower").unwrap();

    let reviewed = [&reviewed_upper, &reviewed_lower]
        .into_iter()
        .map(|path| {
            let facts = crate::inspect_review_delete_file(path).unwrap();
            ReviewDeleteFile {
                path: path.clone(),
                relative: path
                    .strip_prefix(&project)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                stamp: facts.stamp,
                blake3: facts.blake3,
                recycle_item: None,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(reviewed[0].stamp.volume_id, reviewed[1].stamp.volume_id);
    let limits = HashMap::from([(
        reviewed[0].stamp.volume_id.clone(),
        VolumeLimits {
            limit: u64::MAX,
            unit: RECYCLE_ALLOCATION_UNIT,
            bin: project.join("synthetic-bin"),
        },
    )]);
    let mut plan = RecyclePlan {
        file_items: vec![None; reviewed.len()],
        ..RecyclePlan::default()
    };
    let native = NativeRecycleFacts::new(&project);
    group_items(
        &reviewed,
        &project,
        &native,
        &[0, 1],
        &limits,
        &crate::HeldCopyRoots::default(),
        &mut plan,
    );

    assert!(plan.items.iter().any(|item| {
        item.kind == RecycleItemKind::File
            && authority_path_key(&item.root) == authority_path_key(&reviewed_upper)
    }));
    assert!(!plan.items.iter().any(|item| {
        item.kind == RecycleItemKind::Folder
            && authority_path_key(&item.root) == authority_path_key(&upper)
    }));
    assert!(unreviewed.exists());
    assert_eq!(fs::read(&unreviewed).unwrap(), b"must stay");
}

#[test]
fn folder_with_anything_else_is_split_into_clean_parts() {
    let files = [
        sized(r"C:\p\src\a\one.txt", "c", 10),
        sized(r"C:\p\src\c.txt", "c", 30),
        sized(r"C:\p\lib\x.txt", "c", 5),
        sized(r"C:\p\emp\y.txt", "c", 5),
        sized(r"C:\p\err\z.txt", "c", 5),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("src", D), ("lib", D), ("emp", D), ("err", D)])
        // `.env` is kept (not in the list), so `src` can't go whole.
        .dir(r"C:\p\src", &[("a", D), ("c.txt", F), (".env", F)])
        .dir(r"C:\p\src\a", &[("one.txt", F)])
        // A link inside `lib`.
        .dir(r"C:\p\lib", &[("x.txt", F), ("linked", O)])
        // An empty folder inside `emp` would go to the Recycle Bin unreviewed.
        .dir(r"C:\p\emp", &[("y.txt", F), ("empty", D)])
        .dir(r"C:\p\emp\empty", &[]);
    // `err` has no listing: a folder that can't be read is never sent whole.
    let plan = ready_preview(&files, r"C:\p", &table);
    let roots: Vec<(&Path, RecycleItemKind)> = plan
        .items
        .iter()
        .map(|item| (item.root.as_path(), item.kind))
        .collect();
    assert_eq!(
        roots,
        vec![
            (Path::new(r"C:\p\emp\y.txt"), RecycleItemKind::File),
            (Path::new(r"C:\p\err\z.txt"), RecycleItemKind::File),
            (Path::new(r"C:\p\lib\x.txt"), RecycleItemKind::File),
            (Path::new(r"C:\p\src\a"), RecycleItemKind::Folder),
            (Path::new(r"C:\p\src\c.txt"), RecycleItemKind::File),
        ]
    );
}

#[test]
fn a_link_or_mount_point_is_never_an_item_root() {
    let files = [
        sized(r"C:\p\mnt\a.txt", "c", 10),
        sized(r"C:\p\mnt\sub\b.txt", "c", 10),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("mnt", O)])
        .dir(r"C:\p\mnt", &[("a.txt", F), ("sub", D)])
        .dir(r"C:\p\mnt\sub", &[("b.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    let roots: Vec<(&Path, RecycleItemKind)> = plan
        .items
        .iter()
        .map(|item| (item.root.as_path(), item.kind))
        .collect();
    assert_eq!(
        roots,
        vec![
            (Path::new(r"C:\p\mnt\a.txt"), RecycleItemKind::File),
            (Path::new(r"C:\p\mnt\sub"), RecycleItemKind::Folder),
        ]
    );
}

#[test]
fn folder_bigger_than_the_limit_is_sent_in_parts() {
    let files = [
        sized(r"C:\p\big\a\one.bin", "c", 3 * MIB),
        sized(r"C:\p\big\b\two.bin", "c", 3 * MIB),
    ];
    let mut facts = good_facts("C:", "c");
    facts.max_capacity_bytes = Some(5 * MIB);
    facts.used_bytes = Some(0);
    let table = TableFacts::default()
        .with_drive(facts)
        .dir(r"C:\p\big", &[("a", D), ("b", D)])
        .dir(r"C:\p\big\a", &[("one.bin", F)])
        .dir(r"C:\p\big\b", &[("two.bin", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    // Together they are too big for the limit, so the drive is refused.
    assert_eq!(plan.drives[0].state, RecycleDriveState::TooBig);

    let mut facts = good_facts("C:", "c");
    facts.max_capacity_bytes = Some(7 * MIB);
    let table = TableFacts::default()
        .with_drive(facts)
        .dir(r"C:\p", &[("big", D)])
        .dir(r"C:\p\big", &[("a", D), ("b", D)])
        .dir(r"C:\p\big\a", &[("one.bin", F)])
        .dir(r"C:\p\big\b", &[("two.bin", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.drives[0].state, RecycleDriveState::Fits);
    assert_eq!(plan.items.len(), 1, "6 MiB fits a 7 MiB bin as one folder");

    // A folder holding a file outside the list is split into its clean
    // subfolders. (A folder can never be bigger than a batch that fits.)
    let files = [
        sized(r"C:\p\big\a\one.bin", "c", 3 * MIB),
        sized(r"C:\p\big\b\two.bin", "c", 3 * MIB),
        sized(r"C:\q\far.bin", "c", 1),
    ];
    let mut facts = good_facts("C:", "c");
    facts.max_capacity_bytes = Some(6 * MIB + 8192);
    let table = TableFacts::default()
        .with_drive(facts)
        .dir(r"C:\p", &[("big", D)])
        .dir(r"C:\p\big", &[("a", D), ("b", D), ("c", D)])
        .dir(r"C:\p\big\a", &[("one.bin", F)])
        .dir(r"C:\p\big\b", &[("two.bin", F)])
        .dir(r"C:\p\big\c", &[("tiny.bin", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.drives[0].state, RecycleDriveState::Fits);
    let kinds: Vec<RecycleItemKind> = plan.items.iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds,
        vec![RecycleItemKind::Folder, RecycleItemKind::Folder]
    );
    // A file outside the reviewed target is never offered.
    assert_eq!(plan.file_items[2], None);
    assert!(!plan.is_offerable());
}

#[test]
fn allocation_is_never_smaller_than_one_unit() {
    assert_eq!(recycle_allocation(0), RECYCLE_ALLOCATION_UNIT);
    assert_eq!(recycle_allocation(1), RECYCLE_ALLOCATION_UNIT);
    assert_eq!(recycle_allocation(4096), 4096);
    assert_eq!(recycle_allocation(4097), 8192);
    // Saturates instead of overflowing.
    assert_eq!(recycle_allocation(u64::MAX), u64::MAX);
}

#[test]
fn names_are_classified_only_by_proof() {
    let original = Path::new(r"C:\p\src\a.txt");
    let net = Path::new(
        r"C:\Users\me\AppData\Local\CodeHangar\recycle-safety\.codehangar-recycle-safety-7\000000-1",
    );
    let bin = Path::new(r"C:\$Recycle.Bin\S-1-5-21-1");
    let in_bin = PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-1\$RAB12CD\a.txt");
    let other_bin = PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-2\$RAB12CD\a.txt");
    let cases: Vec<(Vec<PathBuf>, FileWhereabouts)> = vec![
        (
            vec![in_bin.clone(), net.to_path_buf()],
            FileWhereabouts::InBin(in_bin.clone()),
        ),
        (
            vec![PathBuf::from(
                r"\\?\c:\$RECYCLE.BIN\s-1-5-21-1\$RAB12CD\A.TXT",
            )],
            FileWhereabouts::InBin(PathBuf::from(r"c:\$RECYCLE.BIN\s-1-5-21-1\$RAB12CD\A.TXT")),
        ),
        (
            vec![original.to_path_buf(), net.to_path_buf()],
            FileWhereabouts::AtOriginal,
        ),
        (
            vec![PathBuf::from(r"c:\P\SRC\A.TXT")],
            FileWhereabouts::AtOriginal,
        ),
        (vec![net.to_path_buf()], FileWhereabouts::OnlyNet),
    ];
    for (names, expected) in cases {
        assert_eq!(
            classify_names(&names, original, Some(net), Some(bin)),
            expected,
            "{names:?}"
        );
    }
    for names in [
        // Another person's Recycle Bin is not the person's own.
        vec![other_bin, net.to_path_buf()],
        // Moved somewhere else in the project.
        vec![PathBuf::from(r"C:\p\elsewhere\a.txt"), net.to_path_buf()],
        vec![in_bin.clone(), original.to_path_buf()],
        vec![],
    ] {
        assert!(
            matches!(
                classify_names(&names, original, Some(net), Some(bin)),
                FileWhereabouts::Unclear(_)
            ),
            "{names:?}"
        );
    }
    // Without a recorded Recycle Bin folder nothing counts as sent.
    assert!(matches!(
        classify_names(&[in_bin], original, Some(net), None),
        FileWhereabouts::Unclear(_)
    ));
}

#[test]
fn paths_compare_as_windows_does() {
    assert!(is_strictly_inside(
        Path::new(r"C:\P\Src"),
        Path::new(r"c:\p")
    ));
    assert!(is_strictly_inside(
        Path::new(r"\\?\C:\p\src"),
        Path::new(r"C:\p\")
    ));
    assert!(!is_strictly_inside(Path::new(r"C:\p"), Path::new(r"C:\p")));
    assert!(!is_strictly_inside(
        Path::new(r"C:\px\a"),
        Path::new(r"C:\p")
    ));
    assert_eq!(
        relative_text(Path::new(r"C:\p"), Path::new(r"C:\p\src\a.txt")),
        r"src\a.txt"
    );
    assert_eq!(
        relative_text(Path::new(r"C:\p"), Path::new(r"D:\q\a.txt")),
        "a.txt"
    );
    assert_eq!(
        drive_form_path(Path::new(r"\\?\C:\p")),
        PathBuf::from(r"C:\p")
    );
}

/// D1: Code Hangar opens `\\?\` paths, the shell doesn't. A name the shell
/// would read as another file (`a.` is `a`, `nul.txt` is the NUL device) is
/// never offered, never an item root, and refused by the executor.
#[test]
fn names_the_shell_would_read_differently_are_never_offered() {
    for plain in [
        r"C:\p\a.txt",
        r"C:\p\.env",
        r"C:\p\src\a b\c.d.txt",
        r"\\?\C:\p\a.txt",
        r"C:\p\com10.txt",
        r"C:\p\console.txt",
    ] {
        assert!(shell_addresses_exactly(Path::new(plain)), "{plain}");
    }
    for odd in [
        r"C:\p\a.",
        r"C:\p\a ",
        r"C:\p\dir.\a.txt",
        r"C:\p\dir \a.txt",
        r"C:\p\nul",
        r"C:\p\NUL.txt",
        r"C:\p\con .txt",
        r"C:\p\aux",
        r"C:\p\com1.log",
        "C:\\p\\lpt\u{b9}",
        r"C:\p\CONOUT$",
        r"C:\p/a.txt",
        r"C:\p\a.txt:stream",
        r"C:\p\a*.txt",
        r"C:\p\..\a.txt",
        r"C:\p\.\a.txt",
        r"C:\p\",
        r"\\server\share\a.txt",
        r"\\?\UNC\server\share\a.txt",
        r"\\.\C:\p\a.txt",
        r"p\a.txt",
    ] {
        assert!(!shell_addresses_exactly(Path::new(odd)), "{odd}");
    }

    let files = [
        sized(r"C:\p\src\a.", "c", 1),
        sized(r"C:\p\src\b.txt", "c", 1),
        sized(r"C:\p\nul.txt", "c", 1),
        sized(r"C:\p\ok.txt", "c", 1),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("src", D), ("nul.txt", F), ("ok.txt", F)])
        .dir(r"C:\p\src", &[("a.", F), ("b.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(
        plan.kept,
        vec![
            (0, KeptReason::NameReadDifferently),
            (2, KeptReason::NameReadDifferently)
        ]
    );
    // `src` holds a file that isn't offered, so it is never sent whole.
    let roots: Vec<&Path> = plan.items.iter().map(|item| item.root.as_path()).collect();
    assert_eq!(
        roots,
        vec![Path::new(r"C:\p\ok.txt"), Path::new(r"C:\p\src\b.txt")]
    );
    assert!(plan.is_offerable());
}

/// D3: every name a file gets inside the Recycle Bin must fit the path
/// limit. A folder whose deepest file wouldn't is split into shorter items;
/// a file whose own name wouldn't fit (a very long extension) stays.
#[test]
fn names_too_long_inside_the_recycle_bin_are_split_or_kept() {
    let bin = r"C:\$Recycle.Bin\S-1-5-21-1";
    // Inside the bin an item is `<bin>\$R` + 6 characters + its extension.
    let base = bin.len() + 1 + 8;
    assert_eq!(base, 35);
    // `C:\p\src\` + a leaf: the whole path fits 259, but inside the bin the
    // folder item `src` would give `<bin>\$Rxxxxxx\<leaf>`, 35 + 1 + leaf.
    let leaf = format!("{}.txt", "d".repeat(230));
    let deep = format!(r"C:\p\src\{leaf}");
    assert!(deep.len() <= RECYCLE_MAX_DRIVE_PATH_CHARS);
    assert!(base + 1 + leaf.len() > RECYCLE_MAX_DRIVE_PATH_CHARS);
    let long_extension = format!(r"C:\p\x.{}", "e".repeat(225));
    assert!(long_extension.len() <= RECYCLE_MAX_DRIVE_PATH_CHARS);
    let files = [
        sized(&deep, "c", 1),
        sized(r"C:\p\src\short.txt", "c", 1),
        sized(&long_extension, "c", 1),
    ];
    let long_extension_leaf = format!("x.{}", "e".repeat(225));
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("src", D), (long_extension_leaf.as_str(), F)])
        .dir(r"C:\p\src", &[(leaf.as_str(), F), ("short.txt", F)]);
    let plan = ready_preview(&files, r"C:\p", &table);
    assert_eq!(plan.kept, vec![(2, KeptReason::PathTooLong)]);
    let items: Vec<(&Path, RecycleItemKind)> = plan
        .items
        .iter()
        .map(|item| (item.root.as_path(), item.kind))
        .collect();
    assert_eq!(
        items,
        vec![
            (Path::new(deep.as_str()), RecycleItemKind::File),
            (Path::new(r"C:\p\src\short.txt"), RecycleItemKind::File),
        ],
        "`src` would be too long inside the Recycle Bin, so its files go one by one"
    );
    assert!(fits_in_bin(Path::new(bin), Path::new(&deep), deep.len()));
    assert!(!fits_in_bin(
        Path::new(bin),
        Path::new(r"C:\p\src"),
        deep.len()
    ));
    // With a shorter leaf the whole folder is one item again.
    let short_files = [
        sized(r"C:\p\src\a.txt", "c", 1),
        sized(r"C:\p\src\b.txt", "c", 1),
    ];
    let table = TableFacts::default()
        .with_drive(good_facts("C:", "c"))
        .dir(r"C:\p", &[("src", D)])
        .dir(r"C:\p\src", &[("a.txt", F), ("b.txt", F)]);
    let plan = ready_preview(&short_files, r"C:\p", &table);
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].kind, RecycleItemKind::Folder);
}

/// D2: sizes are counted in the drive's cluster size when it is bigger than
/// 4 KiB, and a drive whose unit can't be read is refused.
#[test]
fn sizes_are_counted_in_the_drive_cluster_size() {
    assert_eq!(recycle_allocation_in(1, 65536), 65536);
    assert_eq!(recycle_allocation_in(65537, 65536), 131072);
    assert_eq!(recycle_allocation_in(1, 512), 4096, "never below 4 KiB");

    struct BigClusters(TableFacts, io::Result<u64>);
    impl RecycleFactsSource for BigClusters {
        fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts> {
            self.0.drive_facts(path)
        }
        fn list_directory(&self, dir: &Path) -> io::Result<Vec<RecycleDirEntry>> {
            self.0.list_directory(dir)
        }
        fn allocation_unit(&self, _path: &Path) -> io::Result<u64> {
            match &self.1 {
                Ok(unit) => Ok(*unit),
                Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
            }
        }
    }
    let files = [sized(r"C:\p\a.txt", "c", 1), sized(r"C:\p\b.txt", "c", 1)];
    let table = || {
        let mut facts = good_facts("C:", "c");
        facts.max_capacity_bytes = Some(100 * 1024);
        TableFacts::default()
            .with_drive(facts)
            .dir(r"C:\p", &[("a.txt", F), ("b.txt", F)])
    };
    // Two 1-byte files fit 100 KiB in 4 KiB units, not in 64 KiB units.
    let plan = ready_preview(&files, r"C:\p", &table());
    assert_eq!(plan.drives[0].state, RecycleDriveState::Fits);
    let plan = preview_with_readiness(
        &files,
        Path::new(r"C:\p"),
        &BigClusters(table(), Ok(65536)),
        true,
    );
    assert_eq!(plan.drives[0].state, RecycleDriveState::TooBig);
    let plan = preview_with_readiness(
        &files,
        Path::new(r"C:\p"),
        &BigClusters(table(), Err(io::Error::other("unreadable"))),
        true,
    );
    assert_eq!(plan.drives[0].state, RecycleDriveState::UnknownLimit);
}

/// Low: the shell's result is an HRESULT. A `SHFileOperation` `DE_*` code
/// such as 0x78 is not a Win32 error and must not be read as one.
#[cfg(windows)]
#[test]
fn shell_results_are_read_as_hresults() {
    use crate::review_delete::ReviewDeleteFailedReason;
    assert_eq!(
        send::shell_reason(ShellRecycleOutcome::failed(SHELL_E_ACCESS_DENIED)),
        ReviewDeleteFailedReason::AccessDenied
    );
    assert_eq!(
        send::shell_reason(ShellRecycleOutcome::failed(0x78)),
        ReviewDeleteFailedReason::Error
    );
    assert_eq!(
        send::shell_reason(ShellRecycleOutcome::failed(0x8027_0037_u32 as i32)),
        ReviewDeleteFailedReason::Error
    );
    // Measured: a file held open without delete sharing gives
    // COPYENGINE_E_SHARING_VIOLATION_SRC through `PostDeleteItem`.
    assert_eq!(
        send::shell_reason(ShellRecycleOutcome::failed(0x8027_0027_u32 as i32)),
        ReviewDeleteFailedReason::InUse
    );
    let refused = ShellRecycleOutcome {
        return_code: 0x8000_4004_u32 as i32,
        any_operations_aborted: true,
        outright_delete_refused: true,
    };
    assert!(send::shell_detail(refused).contains("would have deleted it"));
    assert!(send::shell_detail(refused).contains("0x80004004"));
}

/// A replacement installed after the caller's last proof but before the COM
/// worker starts must never reach `SHCreateItemFromParsingName`. This is the
/// exact former pathname-occupant window, made deterministic by the native
/// test hook.
#[cfg(windows)]
#[test]
fn native_shell_worker_refuses_a_swapped_path_occupant() {
    if native::process_is_elevated() {
        // Production refuses the Recycle Bin entirely while elevated.
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reviewed.txt");
    let displaced = dir.path().join("reviewed.displaced.txt");
    fs::write(&path, b"reviewed bytes").unwrap();
    let expected = native::shell_authority_for_test(&path)
        .expect("reviewed file has direct-local Shell authority");
    let path_for_hook = path.clone();
    let displaced_for_hook = displaced.clone();
    native::BEFORE_SHELL_WORKER.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move |checked| {
            assert_eq!(checked, path_for_hook);
            fs::rename(&path_for_hook, &displaced_for_hook).unwrap();
            fs::write(&path_for_hook, b"unreviewed replacement").unwrap();
        }));
    });

    let outcome = NativeShellRecycler.send_to_recycle_bin(&path, &expected);
    assert_eq!(outcome.return_code, SHELL_E_ACCESS_DENIED, "{outcome:?}");
    assert_eq!(fs::read(&path).unwrap(), b"unreviewed replacement");
    assert_eq!(fs::read(&displaced).unwrap(), b"reviewed bytes");
}

/// `FileStamp` stores whole seconds, so an in-place rewrite can preserve its
/// FileId, length and durable stamp. The worker must still reject it by the
/// ephemeral full-FILETIME plus reviewed BLAKE3 authority.
#[cfg(windows)]
#[test]
fn native_shell_worker_refuses_same_second_same_length_rewrite() {
    if native::process_is_elevated() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reviewed.txt");
    let reviewed = b"AAAAAAAAAAAAAAAA";
    let replacement = b"BBBBBBBBBBBBBBBB";
    fs::write(&path, reviewed).unwrap();
    let original_modified = fs::metadata(&path).unwrap().modified().unwrap();
    let authority = native::shell_authority_for_test(&path)
        .expect("reviewed file has direct-local Shell authority");
    let expected_stamp = authority.root_stamp.clone();
    let path_for_hook = path.clone();
    native::BEFORE_SHELL_WORKER.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move |_| {
            fs::write(&path_for_hook, replacement).unwrap();
            fs::File::options()
                .write(true)
                .open(&path_for_hook)
                .unwrap()
                .set_modified(original_modified)
                .unwrap();
        }));
    });

    let outcome = NativeShellRecycler.send_to_recycle_bin(&path, &authority);
    assert_eq!(outcome.return_code, SHELL_E_ACCESS_DENIED, "{outcome:?}");
    assert_eq!(fs::read(&path).unwrap(), replacement);
    assert!(matches!(
        direct_local_path_presence(&path),
        DirectLocalPathPresence::Present { stamp, is_directory: false }
            if stamp == expected_stamp
    ));
}

// ---------------------------------------------------------------------------
// The executor and the reconciler on a real NTFS temp folder, with fake shells.
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod on_disk {
    use super::*;
    use crate::progress::{MutationStep, SilentWatcher};
    use std::fs;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    const SID: &str = "S-1-5-21-1000-2000-3000-1001";

    pub(super) struct Lab {
        _dir: Option<tempfile::TempDir>,
        pub(super) root: PathBuf,
        pub(super) project: PathBuf,
        pub(super) bin: PathBuf,
        pub(super) safety: PathBuf,
        pub(super) volume: String,
        pub(super) conn: Connection,
    }

    impl Lab {
        pub(super) fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = drive_form_path(&fs::canonicalize(dir.path()).unwrap());
            Self::at(Some(dir), root)
        }

        pub(super) fn at(dir: Option<tempfile::TempDir>, root: PathBuf) -> Self {
            let project = root.join("project");
            let bin = root.join("$Recycle.Bin").join(SID);
            let safety = root.join("safety");
            fs::create_dir_all(&project).unwrap();
            fs::create_dir_all(&bin).unwrap();
            let volume = crate::nearest_directory_volume_id(&project).unwrap();
            let conn = Connection::open(root.join("journal.db")).unwrap();
            crate::ensure_journal_schema(&conn).unwrap();
            Self {
                _dir: dir,
                root,
                project,
                bin,
                safety,
                volume,
                conn,
            }
        }

        pub(super) fn facts(&self) -> LabFacts {
            LabFacts {
                volume: self.volume.clone(),
                bin: self.bin.clone(),
                safety: self.safety.clone(),
                limit: 64 * MIB,
                used: 0,
            }
        }

        pub(super) fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.project.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        }

        pub(super) fn reviewed(&self, paths: &[PathBuf]) -> Vec<ReviewDeleteFile> {
            paths
                .iter()
                .map(|path| {
                    let facts = crate::inspect_review_delete_file(path).unwrap();
                    ReviewDeleteFile {
                        path: path.clone(),
                        relative: relative_text(&self.project, path),
                        stamp: facts.stamp,
                        blake3: facts.blake3,
                        recycle_item: None,
                    }
                })
                .collect()
        }

        pub(super) fn preview(
            &self,
            files: Vec<ReviewDeleteFile>,
            facts: &LabFacts,
        ) -> ReviewDeletePreview {
            let plan = preview_with_readiness(&files, &self.project, facts, true);
            assert!(plan.is_offerable(), "{plan:?}");
            let mut ready = Vec::new();
            let mut kept = Vec::new();
            for (index, mut file) in files.into_iter().enumerate() {
                if let Some(seq) = plan.file_items[index] {
                    file.recycle_item = Some(seq);
                    ready.push(file);
                } else if let Some((_, reason)) = plan.kept.iter().find(|(kept, _)| *kept == index)
                {
                    kept.push(ReviewDeleteKept {
                        path: file.path.clone(),
                        relative: file.relative.clone(),
                        reason: *reason,
                    });
                }
            }
            let mut preview = ReviewDeletePreview {
                preview_id: crate::review_delete::new_preview_id().unwrap(),
                mode: ReviewDeleteMode::RecycleBin,
                target_node_id: 1,
                target_fingerprint: "fp".to_string(),
                target_root: self.project.clone(),
                backup_id: None,
                ready,
                kept,
                recycle_items: plan.items,
                recycle_drives: plan.drives,
                folder_would_empty: false,
                digest: String::new(),
                link_targets: String::new(),
            };
            preview.digest = preview.compute_digest();
            preview
        }

        pub(super) fn run(
            &self,
            preview: &ReviewDeletePreview,
            shell: &dyn ShellRecycler,
            facts: &dyn RecycleFactsSource,
            watcher: &dyn MutationWatcher,
        ) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
            let store = ConfirmTokenStore::default();
            let binding = preview.binding().unwrap();
            let token = store
                .issue_review_delete(crate::ConfirmAction::SendToRecycleBin, binding.clone())
                .unwrap();
            let authority = store
                .consume_review_delete(&token, crate::ConfirmAction::SendToRecycleBin, &binding)
                .unwrap();
            execute_with_readiness(
                &self.conn,
                authority,
                ReviewDeleteRequest {
                    preview,
                    acknowledged: false,
                    link_hold_pass: None,
                },
                shell,
                facts,
                watcher,
                true,
            )
        }

        pub(super) fn count(&self, sql: &str) -> i64 {
            self.conn.query_row(sql, [], |row| row.get(0)).unwrap()
        }

        pub(super) fn statuses(&self) -> Vec<String> {
            let mut statement = self
                .conn
                .prepare(
                    "SELECT status FROM operation_item WHERE action = 'recycle_file'
                     AND expected_file_id IS NOT NULL ORDER BY from_path",
                )
                .unwrap();
            statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        }

        pub(super) fn operation_status(&self) -> String {
            self.conn
                .query_row("SELECT status FROM operation ORDER BY id DESC", [], |row| {
                    row.get(0)
                })
                .unwrap()
        }

        pub(super) fn safety_leftovers(&self) -> usize {
            fs::read_dir(&self.safety)
                .map(|entries| entries.count())
                .unwrap_or(0)
        }
    }

    #[derive(Clone)]
    pub(super) struct LabFacts {
        volume: String,
        bin: PathBuf,
        safety: PathBuf,
        pub(super) limit: u64,
        pub(super) used: u64,
    }

    impl RecycleFactsSource for LabFacts {
        fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts> {
            let mut facts = good_facts(&display_drive(path), &self.volume);
            facts.max_capacity_bytes = Some(self.limit);
            facts.used_bytes = Some(self.used);
            facts.safety_folder = Some(self.safety.clone());
            facts.recycle_bin_folder = Some(self.bin.clone());
            Ok(facts)
        }
    }

    /// Moves the item into the fake per-user Recycle Bin, as the shell does.
    pub(super) struct BinShell {
        pub(super) bin: PathBuf,
        pub(super) calls: AtomicU32,
    }

    impl BinShell {
        pub(super) fn new(lab: &Lab) -> Self {
            Self {
                bin: lab.bin.clone(),
                calls: AtomicU32::new(0),
            }
        }
    }

    impl ShellRecycler for BinShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            _authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let extension = item_root
                .extension()
                .map(|extension| format!(".{}", extension.to_string_lossy()))
                .unwrap_or_default();
            let target = self.bin.join(format!("$R{call:06}{extension}"));
            fs::rename(item_root, target).unwrap();
            ShellRecycleOutcome {
                return_code: 0,
                any_operations_aborted: false,
                outright_delete_refused: false,
            }
        }
    }

    /// Deletes the item outright, as Windows does when it decides an item
    /// can't go to the Recycle Bin and no prompt is shown.
    pub(super) struct NukeShell;

    impl ShellRecycler for NukeShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            _authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            if item_root.is_dir() {
                fs::remove_dir_all(item_root).unwrap();
            } else {
                fs::remove_file(item_root).unwrap();
            }
            ShellRecycleOutcome {
                return_code: 0,
                any_operations_aborted: false,
                outright_delete_refused: false,
            }
        }
    }

    struct NoopShell;

    impl ShellRecycler for NoopShell {
        fn send_to_recycle_bin(
            &self,
            _item_root: &Path,
            _authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            ShellRecycleOutcome {
                return_code: SHELL_E_ACCESS_DENIED,
                any_operations_aborted: false,
                outright_delete_refused: false,
            }
        }
    }

    /// Takes only the first file (by name) of a folder into the bin.
    struct PartialShell {
        bin: PathBuf,
    }

    impl ShellRecycler for PartialShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            _authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            let mut files: Vec<PathBuf> = fs::read_dir(item_root)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.is_file())
                .collect();
            files.sort();
            fs::rename(&files[0], self.bin.join("$RPART01.txt")).unwrap();
            ShellRecycleOutcome {
                return_code: 0x78,
                any_operations_aborted: true,
                outright_delete_refused: false,
            }
        }
    }

    /// Moves the item somewhere that is neither the project nor the bin.
    struct ElsewhereShell {
        destination: PathBuf,
    }

    impl ShellRecycler for ElsewhereShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            _authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            fs::create_dir_all(&self.destination).unwrap();
            fs::rename(
                item_root,
                self.destination.join(item_root.file_name().unwrap()),
            )
            .unwrap();
            ShellRecycleOutcome {
                return_code: 0,
                any_operations_aborted: false,
                outright_delete_refused: false,
            }
        }
    }

    /// Before behaving like the real bin, checks from a second connection
    /// that everything needed to settle a crash was committed first.
    struct CheckingShell {
        database: PathBuf,
        inner: BinShell,
        checked: AtomicBool,
    }

    impl ShellRecycler for CheckingShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            let other = Connection::open(&self.database).unwrap();
            let (recycling, planned_or_netting): (i64, i64) = other
                .query_row(
                    "SELECT
                       (SELECT COUNT(*) FROM operation_item WHERE status = 'recycling'
                          AND to_path IS NOT NULL),
                       (SELECT COUNT(*) FROM operation_item
                          WHERE status IN ('planned', 'netting') AND item_seq = 0)",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(recycling, 2, "the hand-over is committed before the call");
            assert_eq!(planned_or_netting, 0);
            let mut statement = other
                .prepare("SELECT net_path FROM recycle_safety_link WHERE status = 'created'")
                .unwrap();
            let nets: Vec<String> = statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert_eq!(
                nets.len(),
                2,
                "every safety name is journaled before the call"
            );
            for net in nets {
                assert!(Path::new(&net).is_file(), "the safety name exists: {net}");
            }
            self.checked.store(true, Ordering::SeqCst);
            self.inner.send_to_recycle_bin(item_root, authority)
        }
    }

    struct StopAfterFirstItem {
        steps: AtomicU32,
    }

    impl MutationWatcher for StopAfterFirstItem {
        fn step(&self, _step: &MutationStep) {
            self.steps.fetch_add(1, Ordering::SeqCst);
        }

        fn cancelled(&self) -> bool {
            self.steps.load(Ordering::SeqCst) >= 1
        }
    }

    fn file_id(path: &Path) -> String {
        crate::inspect_review_delete_file(path)
            .unwrap()
            .stamp
            .file_id
    }

    fn sample(lab: &Lab) -> Vec<PathBuf> {
        vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\deep\b.txt", b"bravo"),
            lab.write("top.txt", b"top"),
        ]
    }

    /// DI-1: a Recycle Bin send whose list (or one of its folder items)
    /// holds a live Code Hangar backup copy is refused whole before the
    /// shell is ever called; nothing is journaled or moved.
    #[test]
    fn a_send_holding_a_live_backup_copy_is_refused_before_the_shell() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let backup_folder = lab.project.join("src").join("deep");
        lab.conn
            .execute(
                "INSERT INTO backup(id, level, destination, manifest_path, total_bytes, verified, created_at)
                 VALUES(5, 'standard', ?1, ?2, 5, 1, '2026-01-01T00:00:00Z')",
                rusqlite::params![
                    backup_folder.to_string_lossy(),
                    backup_folder
                        .join("codehangar-backup-manifest.json")
                        .to_string_lossy()
                ],
            )
            .unwrap();
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let error = lab
            .run(&preview, &PanickingShell, &facts, &SilentWatcher)
            .unwrap_err();
        assert!(matches!(error, ReviewDeleteError::HeldCopy), "{error}");
        for path in &paths {
            assert!(path.exists(), "{} stays", path.display());
        }
        assert_eq!(lab.count("SELECT COUNT(*) FROM operation"), 0);

        // The same send once that backup is recorded as deleted goes through.
        lab.conn
            .execute(
                "INSERT INTO backup_deletion(backup_id, status, started_at) VALUES(5, 'deleted', 't')",
                [],
            )
            .unwrap();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let summary = lab
            .run(&preview, &BinShell::new(&lab), &facts, &SilentWatcher)
            .unwrap();
        assert_eq!(summary.done_files, 3);
    }

    #[test]
    fn sent_items_are_proved_in_the_bin_and_their_safety_names_removed() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let ids: Vec<String> = paths.iter().map(|path| file_id(path)).collect();
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        assert_eq!(preview.recycle_items.len(), 2, "src goes as one item");
        let shell = BinShell::new(&lab);
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();

        assert_eq!(shell.calls.load(Ordering::SeqCst), 2);
        assert_eq!(summary.done_files, 3);
        assert_eq!(summary.done_bytes, 13);
        assert_eq!(summary.recycle_items, Some(2));
        assert!(summary.failed.is_empty() && summary.kept.is_empty());
        assert!(!summary.stopped && !summary.outcome_unknown);
        assert!(summary.freed_by_drive.is_empty(), "nothing is freed yet");
        assert!(summary.put_back.is_none());
        assert!(summary.folder_empty);
        for path in &paths {
            assert!(!path.exists());
        }
        // The bin holds the very same files.
        let bin_a = lab.bin.join("$R000000").join("a.txt");
        assert_eq!(fs::read(&bin_a).unwrap(), b"alpha");
        assert_eq!(file_id(&bin_a), ids[0]);
        assert_eq!(fs::read(lab.bin.join("$R000001.txt")).unwrap(), b"top");
        assert_eq!(file_id(&lab.bin.join("$R000001.txt")), ids[2]);

        assert_eq!(lab.statuses(), vec!["sent", "sent", "sent"]);
        assert_eq!(lab.operation_status(), "done");
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM operation_item WHERE status = 'sent' AND to_path LIKE '%$Recycle.Bin%'"),
            3
        );
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'removed'"),
            3
        );
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status <> 'removed'"),
            0
        );
        assert_eq!(lab.safety_leftovers(), 0, "the safety folder is removed");
        assert_eq!(
            lab.count(
                "SELECT COUNT(*) FROM mutation_space_effect
                 WHERE lifecycle_stage = 'sent_to_recycle_bin' AND logical_bytes = 0"
            ),
            3
        );
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM mutation_space_effect WHERE logical_bytes <> 0"),
            0
        );
        // Sent items never become recovery-folder entries.
        assert_eq!(lab.count("SELECT COUNT(*) FROM quarantine_entry"), 0);
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM operation WHERE kind = 'recycle' AND plan_json LIKE '%recycleBin%'"),
            1
        );
    }

    #[test]
    fn a_folder_holding_a_kept_file_stays_and_the_send_is_done() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let private = lab.write(".env", b"SECRET=1");
        let facts = lab.facts();
        let mut preview = lab.preview(lab.reviewed(&paths), &facts);
        preview.kept.push(ReviewDeleteKept {
            path: private.clone(),
            relative: ".env".to_string(),
            reason: KeptReason::Private,
        });
        let summary = lab
            .run(&preview, &BinShell::new(&lab), &facts, &SilentWatcher)
            .unwrap();
        assert_eq!(summary.done_files, 3);
        assert!(!summary.folder_empty);
        assert_eq!(summary.kept.len(), 1);
        assert_eq!(summary.kept[0].reason, KeptReason::Private);
        assert_eq!(fs::read(&private).unwrap(), b"SECRET=1");
        assert_eq!(lab.operation_status(), "done");
        // The emptied `src\deep` went with its item; the project folder
        // stays because it still holds the kept file, which is not a failure.
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM operation_item WHERE action = 'remove_dir' AND status <> 'done'"),
            0
        );
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM operation_item WHERE status = 'kept' AND reason_code = 'private'"),
            1
        );
    }

    /// The safety-net scenario: Windows deletes the first item outright. Its
    /// files come back from their safety names with the same FileId and bytes,
    /// the send stops, and nothing after it is touched.
    pub(super) fn put_back_scenario(lab: &Lab) {
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\deep\b.txt", b"bravo"),
            lab.write("z-last.txt", b"zulu"),
        ];
        let ids: Vec<String> = paths.iter().map(|path| file_id(path)).collect();
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let summary = lab
            .run(&preview, &NukeShell, &facts, &SilentWatcher)
            .unwrap();

        for (path, (id, bytes)) in
            paths
                .iter()
                .zip(ids.iter().zip([&b"alpha"[..], b"bravo", b"zulu"]))
        {
            assert_eq!(fs::read(path).unwrap(), bytes, "{}", path.display());
            assert_eq!(&file_id(path), id, "the same file object is back");
        }
        let put_back = summary.put_back.clone().expect("put back");
        assert_eq!(put_back.item, "src");
        assert_eq!(put_back.count, 2);
        assert_eq!(put_back.sent_before, 0);
        assert!(!summary.stopped, "a put-back isn't the person's Stop");
        assert_eq!(summary.done_files, 0);
        assert_eq!(summary.not_reached, 1);
        assert!(!summary.outcome_unknown);
        assert_eq!(lab.statuses(), vec!["put_back", "put_back", "not_reached"]);
        assert_eq!(lab.operation_status(), "failed");
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'restored'"),
            2
        );
        assert_eq!(lab.safety_leftovers(), 0);
    }

    #[test]
    fn shell_deleting_outright_puts_files_back_and_stops() {
        put_back_scenario(&Lab::new());
    }

    /// Native acceptance N2.6 on a chosen drive: `CODEHANGAR_RECYCLE_TEST_DIR`
    /// names a disposable folder on it (the test fails without it). Uses a
    /// fake shell that deletes outright; the real Recycle Bin is never
    /// touched.
    #[test]
    #[ignore = "native acceptance: set CODEHANGAR_RECYCLE_TEST_DIR to a disposable NTFS folder"]
    fn net_restores_when_shell_deletes_outright() {
        let run = super::real_shell::run_folder("net-check");
        let lab = Lab::at(None, run.clone());
        put_back_scenario(&lab);
        drop(lab);
        let _ = fs::remove_dir_all(&run);
    }

    /// Code Hangar stopped waiting for the shell: the call may still be
    /// running, so a file still at its original name isn't proved to have
    /// stayed. Its safety name is kept, nothing more is sent, and file
    /// actions stay paused until the person decides.
    #[test]
    fn a_shell_call_that_timed_out_keeps_every_safety_name() {
        struct TimedOutShell;
        impl ShellRecycler for TimedOutShell {
            fn send_to_recycle_bin(
                &self,
                _item_root: &Path,
                _authority: &ShellHandoffAuthority,
            ) -> ShellRecycleOutcome {
                ShellRecycleOutcome::failed(SHELL_E_TIMEOUT)
            }
        }
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let summary = lab
            .run(&preview, &TimedOutShell, &facts, &SilentWatcher)
            .unwrap();
        assert!(summary.outcome_unknown, "{summary:?}");
        assert_eq!(summary.done_files, 0);
        assert!(summary.failed.is_empty(), "never reported as stayed");
        assert_eq!(lab.operation_status(), "executing");
        assert!(lab.statuses().iter().any(|status| status == "unknown"));
        assert!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'") > 0,
            "the safety names stay"
        );
        for path in &paths {
            assert!(path.is_file());
        }
    }

    #[test]
    fn shell_doing_nothing_leaves_every_file_and_removes_the_net() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let summary = lab
            .run(&preview, &NoopShell, &facts, &SilentWatcher)
            .unwrap();
        assert_eq!(summary.done_files, 0);
        assert_eq!(summary.failed.len(), 3);
        assert!(summary
            .failed
            .iter()
            .all(|failed| failed.reason
                == crate::review_delete::ReviewDeleteFailedReason::AccessDenied));
        assert!(!summary.outcome_unknown);
        for path in &paths {
            assert!(path.is_file());
            assert_eq!(
                crate::inspect_review_delete_file(path).unwrap().link_count,
                1
            );
        }
        assert_eq!(lab.statuses(), vec!["stayed", "stayed", "stayed"]);
        assert_eq!(lab.operation_status(), "failed");
        assert_eq!(lab.safety_leftovers(), 0);
    }

    #[test]
    fn partial_send_is_classified_per_file_and_stops() {
        let lab = Lab::new();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
            lab.write("z-last.txt", b"zulu"),
        ];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = PartialShell {
            bin: lab.bin.clone(),
        };
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();
        assert_eq!(summary.done_files, 1);
        assert_eq!(summary.recycle_items, Some(0));
        assert_eq!(summary.failed.len(), 1);
        assert_eq!(summary.not_reached, 1);
        assert_eq!(lab.statuses(), vec!["sent", "stayed", "not_reached"]);
        assert!(paths[1].is_file() && paths[2].is_file());
        assert_eq!(fs::read(lab.bin.join("$RPART01.txt")).unwrap(), b"alpha");
        assert_eq!(lab.safety_leftovers(), 0);
    }

    #[test]
    fn remove_net_name_never_runs_without_bin_name() {
        let lab = Lab::new();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
        ];
        let ids: Vec<String> = paths.iter().map(|path| file_id(path)).collect();
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = ElsewhereShell {
            destination: lab.root.join("elsewhere"),
        };
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();
        assert!(summary.outcome_unknown);
        assert_eq!(summary.done_files, 0);
        assert_eq!(lab.statuses(), vec!["unknown", "unknown"]);
        assert_eq!(
            lab.operation_status(),
            "executing",
            "file actions stay paused"
        );
        // Every safety name is still there and still names the file.
        let nets: Vec<String> = {
            let mut statement = lab
                .conn
                .prepare(
                    "SELECT net_path FROM recycle_safety_link WHERE status = 'created' ORDER BY id",
                )
                .unwrap();
            statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(nets.len(), 2);
        for (net, id) in nets.iter().zip(&ids) {
            assert_eq!(&file_id(Path::new(net)), id);
        }
        // The reconciler can't prove anything more, so it removes nothing.
        let mut report = RecoveryReport::default();
        recover_interrupted(&lab.conn, &mut report).unwrap();
        assert_eq!(report.recycle_operations_unresolved, 1);
        assert_eq!(report.recycle_items_unknown, 2);
        for net in &nets {
            assert!(Path::new(net).is_file());
        }
        assert_eq!(lab.operation_status(), "executing");
    }

    #[test]
    fn journal_is_committed_before_the_shell_call() {
        let lab = Lab::new();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
        ];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = CheckingShell {
            database: lab.root.join("journal.db"),
            inner: BinShell::new(&lab),
            checked: AtomicBool::new(false),
        };
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();
        assert!(shell.checked.load(Ordering::SeqCst));
        assert_eq!(summary.done_files, 2);
    }

    #[test]
    fn no_quarantine_entry_rows_created() {
        // Sent, put back, stayed and settled-after-a-crash sends alike.
        let bin_lab = Lab::new();
        let bin_shell = BinShell::new(&bin_lab);
        let shells: [(&dyn ShellRecycler, Option<&Lab>); 4] = [
            (&bin_shell, Some(&bin_lab)),
            (&NukeShell, None),
            (&NoopShell, None),
            (&PanickingShell, None),
        ];
        for (index, (shell, lab)) in shells.into_iter().enumerate() {
            let fresh;
            let lab = match lab {
                Some(lab) => lab,
                None => {
                    fresh = Lab::new();
                    &fresh
                }
            };
            let paths = sample(lab);
            let facts = lab.facts();
            let preview = lab.preview(lab.reviewed(&paths), &facts);
            if index == 3 {
                super::super::send::CRASH_AFTER
                    .with(|crash| crash.set(Some("recycling_committed")));
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    lab.run(&preview, shell, &facts, &SilentWatcher)
                }));
                super::super::send::CRASH_AFTER.with(|crash| crash.set(None));
                recover(lab);
            } else {
                lab.run(&preview, shell, &facts, &SilentWatcher).unwrap();
            }
            assert_eq!(
                lab.count("SELECT COUNT(*) FROM quarantine_entry"),
                0,
                "shell {index}"
            );
            assert_eq!(
                lab.count("SELECT COUNT(*) FROM object_archive"),
                0,
                "shell {index}"
            );
        }
    }

    fn crash_at(lab: &Lab, point: &'static str, shell: &dyn ShellRecycler) -> ReviewDeletePreview {
        let facts = lab.facts();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
            lab.write("z-last.txt", b"zulu"),
        ];
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        super::super::send::CRASH_AFTER.with(|crash| crash.set(Some(point)));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            lab.run(&preview, shell, &facts, &SilentWatcher)
        }));
        super::super::send::CRASH_AFTER.with(|crash| crash.set(None));
        assert!(outcome.is_err(), "the run stopped at {point}");
        assert_eq!(lab.operation_status(), "executing");
        preview
    }

    fn recover(lab: &Lab) -> RecoveryReport {
        let report = crate::recover_interrupted(&lab.conn).unwrap();
        assert_eq!(report.recovered_operations, 0, "a send is never undone");
        assert_eq!(report.rolled_back_items, 0);
        report
    }

    #[test]
    fn recovery_at_netting_leaves_everything_in_the_project() {
        let lab = Lab::new();
        let preview = crash_at(&lab, "first_link", &PanickingShell);
        assert_eq!(lab.statuses(), vec!["netting", "planned", "planned"]);
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'"),
            1
        );
        let report = recover(&lab);
        assert_eq!(report.recycle_operations_settled, 1);
        assert_eq!(report.recycle_items_not_reached, 3);
        assert_eq!(
            lab.statuses(),
            vec!["not_reached", "not_reached", "not_reached"]
        );
        assert_eq!(lab.operation_status(), "interrupted_settled");
        for file in &preview.ready {
            assert!(file.path.is_file());
            assert_eq!(
                crate::inspect_review_delete_file(&file.path)
                    .unwrap()
                    .link_count,
                1
            );
        }
        assert_eq!(lab.safety_leftovers(), 0);
        // Never resumed: a second pass finds nothing to do.
        let again = recover(&lab);
        assert_eq!(again, RecoveryReport::default());
    }

    #[test]
    fn recovery_before_the_shell_ran_reports_stayed() {
        let lab = Lab::new();
        let preview = crash_at(&lab, "recycling_committed", &PanickingShell);
        assert_eq!(lab.statuses(), vec!["recycling", "recycling", "planned"]);
        let report = recover(&lab);
        assert_eq!(report.recycle_items_stayed, 2);
        assert_eq!(report.recycle_items_not_reached, 1);
        assert_eq!(report.recycle_operations_settled, 1);
        assert_eq!(lab.statuses(), vec!["stayed", "stayed", "not_reached"]);
        for file in &preview.ready {
            assert!(file.path.is_file());
        }
        assert_eq!(lab.safety_leftovers(), 0);
    }

    #[test]
    fn recovery_after_the_shell_ran_proves_the_bin() {
        let lab = Lab::new();
        let shell = BinShell::new(&lab);
        let preview = crash_at(&lab, "shell_returned", &shell);
        let report = recover(&lab);
        assert_eq!(report.recycle_items_in_bin, 2);
        assert_eq!(report.recycle_items_not_reached, 1);
        assert_eq!(lab.statuses(), vec!["sent", "sent", "not_reached"]);
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM mutation_space_effect WHERE lifecycle_stage = 'sent_to_recycle_bin'"),
            2
        );
        assert!(!preview.ready[0].path.exists());
        assert!(preview.ready[2].path.is_file(), "never resumed");
        assert_eq!(
            shell.calls.load(Ordering::SeqCst),
            1,
            "the shell is never called again"
        );
        assert_eq!(lab.safety_leftovers(), 0);
        assert_eq!(lab.operation_status(), "interrupted_settled");
    }

    #[test]
    fn recovery_after_an_outright_delete_puts_files_back() {
        let lab = Lab::new();
        let preview = crash_at(&lab, "shell_returned", &NukeShell);
        assert!(!preview.ready[0].path.exists());
        let report = recover(&lab);
        assert_eq!(report.recycle_items_put_back, 2);
        assert_eq!(lab.statuses(), vec!["put_back", "put_back", "not_reached"]);
        assert_eq!(fs::read(&preview.ready[0].path).unwrap(), b"alpha");
        assert_eq!(fs::read(&preview.ready[1].path).unwrap(), b"bravo");
        assert_eq!(lab.operation_status(), "interrupted_settled");
        assert_eq!(lab.safety_leftovers(), 0);
    }

    #[test]
    fn stop_between_items_leaves_the_rest_untouched() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = BinShell::new(&lab);
        let watcher = StopAfterFirstItem {
            steps: AtomicU32::new(0),
        };
        let summary = lab.run(&preview, &shell, &facts, &watcher).unwrap();
        assert!(summary.stopped);
        assert_eq!(summary.done_files, 2);
        assert_eq!(summary.not_reached, 1);
        assert_eq!(shell.calls.load(Ordering::SeqCst), 1);
        assert!(paths[2].is_file());
        assert_eq!(lab.statuses(), vec!["sent", "sent", "not_reached"]);
        assert_eq!(lab.operation_status(), "stopped");
    }

    #[test]
    fn changed_file_keeps_its_item_and_the_shell_is_never_called() {
        let lab = Lab::new();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
        ];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        fs::write(&paths[1], b"BRAVO").unwrap();
        let summary = lab
            .run(&preview, &PanickingShell, &facts, &SilentWatcher)
            .unwrap();
        assert_eq!(summary.kept.len(), 2);
        assert!(summary
            .kept
            .iter()
            .all(|kept| kept.reason == KeptReason::ChangedSinceCheck));
        assert_eq!(lab.statuses(), vec!["kept", "kept"]);
        assert_eq!(lab.operation_status(), "failed");
        for path in &paths {
            assert_eq!(
                crate::inspect_review_delete_file(path).unwrap().link_count,
                1
            );
        }
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'"),
            0
        );
    }

    #[test]
    fn in_use_file_keeps_its_item() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let lab = Lab::new();
        let paths = vec![lab.write("a.txt", b"alpha")];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&paths[0])
            .unwrap();
        let summary = lab
            .run(&preview, &PanickingShell, &facts, &SilentWatcher)
            .unwrap();
        assert_eq!(summary.kept.len(), 1);
        assert_eq!(summary.kept[0].reason, KeptReason::InUse);
        assert_eq!(lab.statuses(), vec!["kept"]);
    }

    #[test]
    fn a_new_file_in_a_folder_keeps_the_folder() {
        let lab = Lab::new();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
        ];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        lab.write(r"src\new.txt", b"new");
        let summary = lab
            .run(&preview, &PanickingShell, &facts, &SilentWatcher)
            .unwrap();
        assert_eq!(summary.kept.len(), 2);
        assert!(lab.project.join(r"src\new.txt").is_file());
        assert_eq!(lab.statuses(), vec!["kept", "kept"]);
        assert_eq!(lab.count("SELECT COUNT(*) FROM recycle_safety_link"), 0);
    }

    #[test]
    fn a_drive_that_no_longer_fits_is_refused_before_any_write() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let mut fuller = facts.clone();
        fuller.used = fuller.limit - 4096;
        let error = lab
            .run(&preview, &PanickingShell, &fuller, &SilentWatcher)
            .unwrap_err();
        assert!(matches!(error, ReviewDeleteError::RecycleNotOffered));
        assert_eq!(lab.count("SELECT COUNT(*) FROM operation"), 0);
        for path in &paths {
            assert!(path.is_file());
        }
    }

    #[test]
    fn a_file_without_an_item_is_refused_before_any_write() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let mut preview = lab.preview(lab.reviewed(&paths), &facts);
        preview.ready[2].recycle_item = None;
        preview.digest = preview.compute_digest();
        let error = lab
            .run(&preview, &PanickingShell, &facts, &SilentWatcher)
            .unwrap_err();
        assert!(matches!(error, ReviewDeleteError::RecycleNotOffered));
        // A reviewed state other than "fits" is refused too.
        let mut preview = lab.preview(lab.reviewed(&paths), &facts);
        preview.recycle_drives[0].state = RecycleDriveState::WouldEmptyOlder;
        preview.digest = preview.compute_digest();
        let error = lab
            .run(&preview, &PanickingShell, &facts, &SilentWatcher)
            .unwrap_err();
        assert!(matches!(error, ReviewDeleteError::RecycleNotOffered));
        assert_eq!(lab.count("SELECT COUNT(*) FROM operation"), 0);
    }

    #[test]
    fn status_follows_each_file_after_the_send() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let summary = lab
            .run(&preview, &BinShell::new(&lab), &facts, &SilentWatcher)
            .unwrap();
        let counts = |lab: &Lab| -> Vec<(RecycleBinPresence, u32)> {
            status(&lab.conn, summary.operation_id)
                .unwrap()
                .into_iter()
                .map(|count| (count.status, count.count))
                .collect()
        };
        assert_eq!(counts(&lab), vec![(RecycleBinPresence::InRecycleBin, 3)]);

        // The person restores `src` from the Recycle Bin (same file objects).
        fs::create_dir_all(&lab.project).unwrap();
        fs::rename(lab.bin.join("$R000000"), lab.project.join("src")).unwrap();
        assert_eq!(
            counts(&lab),
            vec![
                (RecycleBinPresence::InRecycleBin, 1),
                (RecycleBinPresence::RestoredOutside, 2)
            ]
        );
        // Then empties the Recycle Bin.
        fs::remove_file(lab.bin.join("$R000001.txt")).unwrap();
        assert_eq!(
            counts(&lab),
            vec![
                (RecycleBinPresence::RestoredOutside, 2),
                (RecycleBinPresence::Gone, 1)
            ]
        );
    }

    #[test]
    fn native_facts_describe_a_local_drive() {
        let lab = Lab::new();
        // Facts for an existing file (not only a folder) of the project.
        let existing = lab.write("a.txt", b"alpha");
        let facts = NativeRecycleFacts::new(&lab.project)
            .drive_facts(&existing)
            .unwrap();
        assert_eq!(facts.volume_id.as_deref(), Some(lab.volume.as_str()));
        assert_eq!(facts.drive, display_drive(&lab.project));
        let bin = facts.recycle_bin_folder.expect("own Recycle Bin folder");
        let bin = bin.to_string_lossy().to_string();
        assert!(bin.contains(r"\$Recycle.Bin\S-1-"), "{bin}");
        if let Some(safety) = facts.safety_folder {
            assert!(safety.is_absolute());
        }
    }

    /// Facts whose Recycle Bin is full from the `normal`-th reading on.
    struct FillingFacts {
        inner: LabFacts,
        readings: std::cell::Cell<u32>,
        normal: u32,
    }

    impl RecycleFactsSource for FillingFacts {
        fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts> {
            let reading = self.readings.get();
            self.readings.set(reading + 1);
            let mut facts = self.inner.drive_facts(path)?;
            if reading >= self.normal {
                facts.used_bytes = Some(self.inner.limit);
            }
            Ok(facts)
        }
    }

    /// D2: the Recycle Bin is read again before every item; an item that
    /// would make Windows empty older items is kept and the send stops.
    #[test]
    fn the_recycle_bin_is_read_again_before_every_item() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        // Readings: the executor's check, item `src`, then item `top.txt`.
        let filling = FillingFacts {
            inner: facts.clone(),
            readings: std::cell::Cell::new(0),
            normal: 2,
        };
        let shell = BinShell::new(&lab);
        let summary = lab.run(&preview, &shell, &filling, &SilentWatcher).unwrap();
        assert_eq!(shell.calls.load(Ordering::SeqCst), 1);
        assert_eq!(filling.readings.get(), 3);
        assert_eq!(summary.done_files, 2);
        assert_eq!(summary.kept.len(), 1);
        assert_eq!(summary.kept[0].reason, KeptReason::WouldEmptyRecycleBin);
        assert!(paths[2].is_file(), "never handed to Windows");
        assert_eq!(lab.statuses(), vec!["sent", "sent", "kept"]);
        assert_eq!(lab.operation_status(), "failed");
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'"),
            0
        );
    }

    /// D2: every safety name stays until the batch is over; a file Windows
    /// emptied from the Recycle Bin while a later item arrived is put back
    /// from it, with the same FileId and bytes.
    #[test]
    fn a_file_emptied_from_the_bin_during_the_batch_is_put_back() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let ids: Vec<String> = paths.iter().map(|path| file_id(path)).collect();
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let bin = lab.bin.clone();
        let database = lab.root.join("journal.db");
        super::super::send::AFTER_SHELL.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |seq| {
                if seq == 1 {
                    let other = Connection::open(&database).unwrap();
                    let created: i64 = other
                        .query_row(
                            "SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(created, 3, "the first item's safety names are still there");
                    // Windows empties the first item to make room.
                    fs::remove_dir_all(bin.join("$R000000")).unwrap();
                }
            }));
        });
        let summary = lab.run(&preview, &BinShell::new(&lab), &facts, &SilentWatcher);
        super::super::send::AFTER_SHELL.with(|hook| *hook.borrow_mut() = None);
        let summary = summary.unwrap();
        assert_eq!(fs::read(&paths[0]).unwrap(), b"alpha");
        assert_eq!(fs::read(&paths[1]).unwrap(), b"bravo");
        assert_eq!(file_id(&paths[0]), ids[0]);
        assert_eq!(file_id(&paths[1]), ids[1]);
        assert!(!paths[2].exists());
        assert_eq!(lab.statuses(), vec!["put_back", "put_back", "sent"]);
        let put_back = summary.put_back.clone().expect("put back");
        assert_eq!((put_back.item.as_str(), put_back.count), ("src", 2));
        assert_eq!(summary.done_files, 1);
        assert!(!summary.outcome_unknown);
        assert_eq!(lab.operation_status(), "failed");
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'restored'"),
            2
        );
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'removed'"),
            1
        );
        assert_eq!(lab.safety_leftovers(), 0);
    }

    /// Lists the disk, and creates a new file in `root` the second time
    /// `root` is listed (as another program could while the safety names are
    /// being made).
    struct ChangingFolder {
        inner: LabFacts,
        root: PathBuf,
        listed: std::cell::Cell<u32>,
    }

    impl RecycleFactsSource for ChangingFolder {
        fn drive_facts(&self, path: &Path) -> io::Result<RecycleDriveFacts> {
            self.inner.drive_facts(path)
        }

        fn list_directory(&self, dir: &Path) -> io::Result<Vec<RecycleDirEntry>> {
            if path_key(dir) == path_key(&self.root) {
                let listed = self.listed.get();
                self.listed.set(listed + 1);
                if listed == 1 {
                    fs::write(self.root.join("new.txt"), b"new").unwrap();
                }
            }
            list_directory_no_follow(dir)
        }
    }

    /// D4: the folder is listed again right before the shell call.
    #[test]
    fn a_folder_that_changes_while_it_is_prepared_is_kept() {
        let lab = Lab::new();
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
        ];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let changing = ChangingFolder {
            inner: facts.clone(),
            root: lab.project.join("src"),
            listed: std::cell::Cell::new(0),
        };
        let summary = lab
            .run(&preview, &PanickingShell, &changing, &SilentWatcher)
            .unwrap();
        assert_eq!(changing.listed.get(), 2);
        assert_eq!(summary.kept.len(), 2);
        assert!(summary
            .kept
            .iter()
            .all(|kept| kept.reason == KeptReason::ChangedSinceCheck));
        assert_eq!(lab.statuses(), vec!["kept", "kept"]);
        assert!(lab.project.join(r"src\new.txt").is_file());
        for path in &paths {
            assert_eq!(
                crate::inspect_review_delete_file(path).unwrap().link_count,
                1
            );
        }
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status <> 'removed'"),
            0
        );
        assert_eq!(lab.safety_leftovers(), 0);
    }

    /// Adds a file to a folder item at the last moment, then sends it like
    /// the Recycle Bin does.
    struct LastMomentShell {
        inner: BinShell,
    }

    impl ShellRecycler for LastMomentShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            if item_root.is_dir() {
                fs::write(item_root.join("sneaky.txt"), b"not reviewed").unwrap();
            }
            self.inner.send_to_recycle_bin(item_root, authority)
        }
    }

    /// D4: after a folder was sent, its folder in the Recycle Bin is listed;
    /// anything that wasn't reviewed stops the send and is reported.
    #[test]
    fn unreviewed_entries_sent_with_a_folder_stop_the_send() {
        let lab = Lab::new();
        let paths = sample(&lab);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = LastMomentShell {
            inner: BinShell::new(&lab),
        };
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();
        assert_eq!(shell.inner.calls.load(Ordering::SeqCst), 1);
        assert_eq!(summary.done_files, 2);
        assert_eq!(summary.not_reached, 1);
        assert_eq!(lab.statuses(), vec!["sent", "sent", "not_reached"]);
        assert_eq!(lab.operation_status(), "failed");
        let error: String = lab
            .conn
            .query_row("SELECT error FROM operation", [], |row| row.get(0))
            .unwrap();
        assert!(error.contains("weren't in the reviewed list"), "{error}");
        assert!(error.contains("sneaky.txt"), "{error}");
        // The summary carries them too, not only the journal's error text.
        assert_eq!(summary.unreviewed_sent.len(), 1, "{summary:?}");
        assert!(summary.unreviewed_sent[0].ends_with("sneaky.txt"));
        assert!(lab.bin.join(r"$R000000\sneaky.txt").is_file());
        assert_eq!(lab.safety_leftovers(), 0);
    }

    /// Opens `path` with delete access and marks it delete-pending the legacy
    /// way: the name stays visible until the returned handle is closed.
    fn hold_delete_pending(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt as _;
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
        };
        const DELETE: u32 = 0x0001_0000;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        let file = fs::OpenOptions::new()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .share_mode(7)
            .open(path)
            .unwrap();
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as _,
                FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        file
    }

    /// Instead of sending it, another program marks the file delete-pending
    /// (its name is still listed until the handle closes).
    struct DeletePendingShell {
        held: std::sync::Mutex<Vec<fs::File>>,
    }

    impl ShellRecycler for DeletePendingShell {
        fn send_to_recycle_bin(
            &self,
            item_root: &Path,
            _authority: &ShellHandoffAuthority,
        ) -> ShellRecycleOutcome {
            self.held
                .lock()
                .unwrap()
                .push(hold_delete_pending(item_root));
            ShellRecycleOutcome::failed(SHELL_E_ACCESS_DENIED)
        }
    }

    /// D5: a delete-pending original name is never "still in the project":
    /// the safety name stays, the send stays unresolved, and once the name
    /// is gone the reconciler puts the file back from its safety name.
    #[test]
    fn a_delete_pending_original_never_counts_as_stayed() {
        let lab = Lab::new();
        let paths = vec![lab.write("a.txt", b"alpha")];
        let id = file_id(&paths[0]);
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = DeletePendingShell {
            held: std::sync::Mutex::new(Vec::new()),
        };
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();
        assert!(summary.outcome_unknown);
        assert_eq!(lab.statuses(), vec!["unknown"]);
        assert_eq!(lab.operation_status(), "executing");
        let net: String = lab
            .conn
            .query_row(
                "SELECT net_path FROM recycle_safety_link WHERE status = 'created'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        // The other program closes its handle: the original name goes.
        shell.held.lock().unwrap().clear();
        assert!(!paths[0].exists());
        assert_eq!(fs::read(&net).unwrap(), b"alpha", "the safety name kept it");
        let report = recover(&lab);
        assert_eq!(report.recycle_items_put_back, 1);
        assert_eq!(fs::read(&paths[0]).unwrap(), b"alpha");
        assert_eq!(file_id(&paths[0]), id);
        assert_eq!(lab.statuses(), vec!["put_back"]);
        assert_eq!(lab.operation_status(), "interrupted_settled");
    }

    /// D5: a safety name is removed only while the file's other name opens
    /// and isn't delete-pending.
    #[test]
    fn a_safety_name_is_never_removed_for_a_delete_pending_keeper() {
        use crate::bound_fs::{remove_net_name_keeping, BoundDirectory, ExclusiveBoundFile};
        let lab = Lab::new();
        let path = lab.write("keep.txt", b"keep me");
        let stamp = crate::inspect_review_delete_file(&path).unwrap().stamp;
        fs::create_dir_all(&lab.safety).unwrap();
        let net = BoundDirectory::create_owned_hidden(&lab.safety, ".codehangar-recycle-safety-9")
            .unwrap();
        let bound = ExclusiveBoundFile::open(&path).unwrap();
        let link = bound.create_net_link(&net, "000000-1").unwrap();
        drop(bound);
        // The name to keep can't be the safety name itself.
        assert!(remove_net_name_keeping(&link, &stamp, &link).is_err());
        let held = hold_delete_pending(&path);
        assert!(remove_net_name_keeping(&link, &stamp, &path).is_err());
        assert!(link.is_file());
        drop(held);
        assert!(!path.exists());
        assert_eq!(fs::read(&link).unwrap(), b"keep me", "the last name stays");
        // With a live other name it goes.
        fs::hard_link(&link, &path).unwrap();
        remove_net_name_keeping(&link, &stamp, &path).unwrap();
        assert!(!link.exists());
        assert_eq!(fs::read(&path).unwrap(), b"keep me");
        net.remove_if_empty().unwrap();
    }

    /// Low: a crash between the put-back rename and its journal step is
    /// reported as put back, not as "stayed".
    #[test]
    fn recovery_after_a_put_back_rename_reports_put_back() {
        let lab = Lab::new();
        let preview = crash_at(&lab, "put_back_renamed", &NukeShell);
        let report = recover(&lab);
        assert_eq!(report.recycle_items_put_back, 2);
        assert_eq!(report.recycle_items_stayed, 0);
        assert_eq!(lab.statuses(), vec!["put_back", "put_back", "not_reached"]);
        assert_eq!(fs::read(&preview.ready[0].path).unwrap(), b"alpha");
        assert_eq!(fs::read(&preview.ready[1].path).unwrap(), b"bravo");
        assert_eq!(
            lab.count("SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'restored'"),
            2
        );
        assert_eq!(lab.operation_status(), "interrupted_settled");
        assert_eq!(lab.safety_leftovers(), 0);
    }

    fn stuck_send(lab: &Lab) -> Vec<PathBuf> {
        let paths = vec![
            lab.write(r"src\a.txt", b"alpha"),
            lab.write(r"src\b.txt", b"bravo"),
        ];
        let facts = lab.facts();
        let preview = lab.preview(lab.reviewed(&paths), &facts);
        let shell = ElsewhereShell {
            destination: lab.root.join("elsewhere"),
        };
        let summary = lab.run(&preview, &shell, &facts, &SilentWatcher).unwrap();
        assert!(summary.outcome_unknown);
        assert_eq!(lab.operation_status(), "executing");
        recover(lab);
        assert_eq!(lab.operation_status(), "executing", "still stuck");
        let mut statement = lab
            .conn
            .prepare(
                "SELECT net_path FROM recycle_safety_link WHERE status = 'created' ORDER BY id",
            )
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|net| PathBuf::from(net.unwrap()))
            .collect()
    }

    /// D6: a send the reconciler can't settle closes only by the person's
    /// choice; removing safety names never removes a file's last name.
    #[test]
    fn a_stuck_send_closes_by_removing_safety_names_that_arent_the_last_name() {
        let lab = Lab::new();
        let nets = stuck_send(&lab);
        assert_eq!(nets.len(), 2);
        let operation_id: i64 = lab
            .conn
            .query_row("SELECT id FROM operation", [], |row| row.get(0))
            .unwrap();
        // Putting back needs the file to have only its safety name: nothing
        // moves, the send stays open.
        let outcome =
            resolve_unresolved_send(&lab.conn, operation_id, RecycleUnresolvedDecision::PutBack)
                .unwrap();
        assert!(!outcome.settled);
        assert_eq!(outcome.put_back, 0);
        assert_eq!(outcome.safety_names_left.len(), 2);
        assert_eq!(lab.operation_status(), "executing");

        let outcome = resolve_unresolved_send(
            &lab.conn,
            operation_id,
            RecycleUnresolvedDecision::RemoveSafetyNames,
        )
        .unwrap();
        assert!(outcome.settled);
        assert_eq!(outcome.removed, 2);
        assert!(outcome.safety_names_left.is_empty());
        for net in &nets {
            assert!(!net.exists());
        }
        let elsewhere = lab.root.join(r"elsewhere\src");
        assert_eq!(fs::read(elsewhere.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(elsewhere.join("b.txt")).unwrap(), b"bravo");
        assert_eq!(lab.operation_status(), "interrupted_settled");
        assert!(matches!(
            resolve_unresolved_send(
                &lab.conn,
                operation_id,
                RecycleUnresolvedDecision::KeepSafetyCopies
            ),
            Err(ReviewDeleteError::NotAvailable)
        ));
    }

    /// D6: keeping the safety copies closes the send and leaves every copy
    /// on disk, named in the outcome and the operation's message.
    #[test]
    fn a_stuck_send_closes_by_keeping_the_safety_copies() {
        let lab = Lab::new();
        let nets = stuck_send(&lab);
        let outcomes =
            resolve_unresolved_sends(&lab.conn, RecycleUnresolvedDecision::KeepSafetyCopies)
                .unwrap();
        assert_eq!(outcomes.len(), 1);
        let outcome = &outcomes[0].1;
        assert!(outcome.settled);
        assert_eq!(outcome.safety_names_left, nets);
        assert_eq!(fs::read(&nets[0]).unwrap(), b"alpha");
        assert_eq!(lab.operation_status(), "interrupted_settled");
        let error: String = lab
            .conn
            .query_row("SELECT error FROM operation", [], |row| row.get(0))
            .unwrap();
        assert!(error.contains("kept 2 safety copies"), "{error}");
        // Nothing is left for the reconciler.
        assert_eq!(recover(&lab), RecoveryReport::default());
    }

    /// D6: when only the safety name is left, the person's "put back" (or
    /// the check it runs first) brings the file back.
    #[test]
    fn a_stuck_send_puts_back_files_left_only_with_their_safety_name() {
        let lab = Lab::new();
        let nets = stuck_send(&lab);
        fs::remove_dir_all(lab.root.join("elsewhere")).unwrap();
        let outcomes =
            resolve_unresolved_sends(&lab.conn, RecycleUnresolvedDecision::PutBack).unwrap();
        assert!(outcomes[0].1.settled);
        assert_eq!(fs::read(lab.project.join(r"src\a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(lab.project.join(r"src\b.txt")).unwrap(), b"bravo");
        for net in &nets {
            assert!(!net.exists());
        }
        assert_eq!(lab.statuses(), vec!["put_back", "put_back"]);
        assert_eq!(lab.operation_status(), "interrupted_settled");
    }

    /// Secondary NTFS volumes spell the Recycle Bin directory `$RECYCLE.BIN`
    /// while `drive_facts` constructs `$Recycle.Bin`. `unreviewed_in_bin` must
    /// accept the uppercase system prefix while still catching case-differing
    /// unreviewed siblings inside the recycled folder.
    #[test]
    fn unreviewed_in_bin_matches_uppercase_recycle_bin_prefix_only() {
        struct MapFacts(HashMap<String, Vec<RecycleDirEntry>>);
        impl RecycleFactsSource for MapFacts {
            fn drive_facts(&self, _path: &Path) -> io::Result<RecycleDriveFacts> {
                unreachable!()
            }
            fn allocation_unit(&self, _path: &Path) -> io::Result<u64> {
                unreachable!()
            }
            fn list_directory(&self, dir: &Path) -> io::Result<Vec<RecycleDirEntry>> {
                self.0
                    .get(&authority_path_key(dir))
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing"))
            }
        }

        let drive = "D";
        let bin_folder = PathBuf::from(format!("{drive}:\\$Recycle.Bin\\S-1-5-21-1"));
        let item_upper = PathBuf::from(format!("{drive}:\\$RECYCLE.BIN\\S-1-5-21-1\\$R123ABC"));
        let reviewed = item_upper.join("f1.txt");
        let sibling_case = item_upper.join("F1.txt");

        let mut dirs = HashMap::new();
        dirs.insert(
            authority_path_key(&item_upper),
            vec![RecycleDirEntry {
                path: reviewed.clone(),
                kind: RecycleEntryKind::File,
            }],
        );
        let extra = send::unreviewed_in_bin(
            &MapFacts(dirs),
            &bin_folder,
            std::slice::from_ref(&reviewed),
        );
        assert!(
            extra.is_empty(),
            "expected no unreviewed files, got {extra:?}"
        );

        let mut dirs_with_sibling = HashMap::new();
        dirs_with_sibling.insert(
            authority_path_key(&item_upper),
            vec![
                RecycleDirEntry {
                    path: reviewed.clone(),
                    kind: RecycleEntryKind::File,
                },
                RecycleDirEntry {
                    path: sibling_case.clone(),
                    kind: RecycleEntryKind::File,
                },
            ],
        );
        let extra_sibling =
            send::unreviewed_in_bin(&MapFacts(dirs_with_sibling), &bin_folder, &[reviewed]);
        assert_eq!(extra_sibling, vec![sibling_case]);
    }
}

// ---------------------------------------------------------------------------
// Native acceptance against the real Windows shell and the person's own
// Recycle Bin. Ignored in CI; run once, one test at a time, with
// `CODEHANGAR_RECYCLE_TEST_DIR` naming a disposable folder on the drive to
// check (they fail without it, and fail when the Recycle Bin isn't offered
// there). Only small synthetic files are used; every item sent is restored
// from the Recycle Bin afterwards (its `$R` entry renamed back, its `$I`
// record removed once it is proved to name that very path).
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub(super) mod real_shell {
    use super::*;
    use crate::progress::SilentWatcher;
    use std::fs;

    pub(crate) const ENV: &str = "CODEHANGAR_RECYCLE_TEST_DIR";

    fn current_authority(path: &Path) -> ShellHandoffAuthority {
        native::shell_authority_for_test(path).unwrap_or_else(|| {
            panic!(
                "expected direct-local Shell authority at {}",
                path.display()
            )
        })
    }

    fn unique() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{:x}", nanos & 0xffff_ffff_ffff)
    }

    /// A fresh folder below `CODEHANGAR_RECYCLE_TEST_DIR` (drive form). Fails
    /// the test when the variable isn't set.
    pub(crate) fn run_folder(what: &str) -> PathBuf {
        let base = std::env::var_os(ENV).unwrap_or_else(|| {
            panic!("set {ENV} to a disposable folder on the NTFS drive to check")
        });
        let run = PathBuf::from(base).join(format!("{what}-{}", unique()));
        fs::create_dir_all(&run).unwrap();
        drive_form_path(&fs::canonicalize(&run).unwrap())
    }

    fn file_id(path: &Path) -> String {
        crate::inspect_review_delete_file(path)
            .unwrap()
            .stamp
            .file_id
    }

    struct Real {
        run: PathBuf,
        project: PathBuf,
        conn: Connection,
        facts: NativeRecycleFacts,
    }

    impl Real {
        fn new(what: &str) -> Self {
            let run = run_folder(what);
            let project = run.join("p");
            fs::create_dir_all(&project).unwrap();
            let conn = Connection::open_in_memory().unwrap();
            crate::ensure_journal_schema(&conn).unwrap();
            // The safety folder is named after the operation id: start the
            // ids somewhere no earlier run used.
            let seed = i64::from_str_radix(&unique()[4..], 16).unwrap() % 1_000_000_000 + 1000;
            conn.execute(
                "INSERT INTO operation(id, kind, status, plan_json, created_at)
                 VALUES (?1, 'test_seed', 'done', '{}', 't')",
                [seed],
            )
            .unwrap();
            let facts = NativeRecycleFacts::new(&project);
            Self {
                run,
                project,
                conn,
                facts,
            }
        }

        fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.project.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        }

        fn reviewed(&self, paths: &[PathBuf]) -> Vec<ReviewDeleteFile> {
            paths
                .iter()
                .map(|path| {
                    let facts = crate::inspect_review_delete_file(path).unwrap();
                    ReviewDeleteFile {
                        path: path.clone(),
                        relative: relative_text(&self.project, path),
                        stamp: facts.stamp,
                        blake3: facts.blake3,
                        recycle_item: None,
                    }
                })
                .collect()
        }

        fn bin_folder(&self) -> PathBuf {
            self.facts
                .drive_facts(&self.project.join("x"))
                .unwrap()
                .recycle_bin_folder
                .unwrap()
        }

        /// The preview the dialog would show. Fails when the Recycle Bin
        /// isn't offered for these files.
        fn offered(&self, files: Vec<ReviewDeleteFile>) -> ReviewDeletePreview {
            let plan = preview_with_readiness(&files, &self.project, &self.facts, true);
            assert!(
                plan.is_offerable(),
                "the Recycle Bin must be offered here: {:?} kept {:?}",
                plan.drives,
                plan.kept
            );
            self.preview_with(files, plan.items, plan.file_items, plan.drives)
        }

        fn preview_with(
            &self,
            files: Vec<ReviewDeleteFile>,
            items: Vec<RecycleItemPlan>,
            file_items: Vec<Option<u32>>,
            drives: Vec<RecycleDrivePreview>,
        ) -> ReviewDeletePreview {
            let ready = files
                .into_iter()
                .zip(file_items)
                .map(|(mut file, item)| {
                    file.recycle_item = item;
                    file
                })
                .collect();
            let mut preview = ReviewDeletePreview {
                preview_id: crate::review_delete::new_preview_id().unwrap(),
                mode: ReviewDeleteMode::RecycleBin,
                target_node_id: 1,
                target_fingerprint: "fp".to_string(),
                target_root: self.project.clone(),
                backup_id: None,
                ready,
                kept: Vec::new(),
                recycle_items: items,
                recycle_drives: drives,
                folder_would_empty: false,
                digest: String::new(),
                link_targets: String::new(),
            };
            preview.digest = preview.compute_digest();
            preview
        }

        fn run(
            &self,
            preview: &ReviewDeletePreview,
        ) -> Result<ReviewDeleteSummary, ReviewDeleteError> {
            let store = ConfirmTokenStore::default();
            let binding = preview.binding().unwrap();
            let token = store
                .issue_review_delete(crate::ConfirmAction::SendToRecycleBin, binding.clone())
                .unwrap();
            let authority = store
                .consume_review_delete(&token, crate::ConfirmAction::SendToRecycleBin, &binding)
                .unwrap();
            execute_with_readiness(
                &self.conn,
                authority,
                ReviewDeleteRequest {
                    preview,
                    acknowledged: false,
                    link_hold_pass: None,
                },
                &NativeShellRecycler,
                &self.facts,
                &SilentWatcher,
                true,
            )
        }

        /// (original, name in the Recycle Bin) of every sent file.
        fn sent(&self, operation_id: i64) -> Vec<(PathBuf, PathBuf)> {
            let mut statement = self
                .conn
                .prepare(
                    "SELECT from_path, to_path FROM operation_item
                     WHERE operation_id = ?1 AND status = 'sent' ORDER BY from_path",
                )
                .unwrap();
            statement
                .query_map([operation_id], |row| {
                    Ok((
                        PathBuf::from(row.get::<_, String>(0)?),
                        PathBuf::from(row.get::<_, String>(1)?),
                    ))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        }

        fn safety_links_left(&self) -> i64 {
            self.conn
                .query_row(
                    "SELECT COUNT(*) FROM recycle_safety_link WHERE status = 'created'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        }

        fn finish(self) {
            let _ = fs::remove_dir_all(&self.run);
        }
    }

    /// The `$I` record's original path (formats 1 and 2).
    fn recorded_path(record: &[u8]) -> String {
        let version = u64::from_le_bytes(record[0..8].try_into().unwrap());
        let units: Vec<u16> = if version >= 2 {
            let count = u32::from_le_bytes(record[24..28].try_into().unwrap()) as usize;
            record[28..28 + count * 2]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect()
        } else {
            record[24..]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect()
        };
        let end = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    /// Restore the item the real shell sent from `item_root`, given the name
    /// in the Recycle Bin of one of its files: rename its `$R` entry back and
    /// remove its `$I` record, once the record is proved to name `item_root`.
    /// Returns the `$R` entry.
    fn restore_item(bin_folder: &Path, bin_name: &Path, item_root: &Path) -> PathBuf {
        let bin_key = path_key(bin_folder);
        let entry = bin_name
            .ancestors()
            .find(|ancestor| {
                ancestor
                    .parent()
                    .is_some_and(|parent| path_key(parent) == bin_key)
            })
            .expect("the name is below the Recycle Bin folder")
            .to_path_buf();
        let leaf = entry.file_name().unwrap().to_string_lossy().to_string();
        assert!(leaf.starts_with("$R"), "{leaf}");
        let record_path = bin_folder.join(format!("$I{}", &leaf[2..]));
        let record = fs::read(&record_path).unwrap();
        let recorded = recorded_path(&record);
        assert!(
            recorded.eq_ignore_ascii_case(&drive_form_path(item_root).to_string_lossy()),
            "the $I record names {recorded}, not {}",
            item_root.display()
        );
        // The send removed the folders it emptied; recreate them first.
        fs::create_dir_all(item_root.parent().unwrap()).unwrap();
        fs::rename(&entry, item_root).unwrap();
        fs::remove_file(&record_path).unwrap();
        entry
    }

    /// N2 (a file): the real shell sends one file; it is proved in the
    /// person's own Recycle Bin by FileId, then restored from it.
    #[test]
    #[ignore = "native acceptance: sends a synthetic file to your real Recycle Bin and restores it; set CODEHANGAR_RECYCLE_TEST_DIR"]
    fn real_shell_sends_a_file_and_it_is_restored() {
        let real = Real::new("file");
        let path = real.write("one.txt", b"Code Hangar Recycle Bin check: one file");
        let id = file_id(&path);
        let preview = real.offered(real.reviewed(std::slice::from_ref(&path)));
        assert_eq!(preview.recycle_items.len(), 1);
        assert_eq!(preview.recycle_items[0].kind, RecycleItemKind::File);
        let summary = real.run(&preview).unwrap();
        assert_eq!(summary.done_files, 1, "{summary:?}");
        assert!(
            !summary.outcome_unknown && summary.put_back.is_none(),
            "{summary:?}"
        );
        assert!(!path.exists());
        assert_eq!(real.safety_links_left(), 0);
        let sent = real.sent(summary.operation_id);
        let bin = real.bin_folder();
        let (_, bin_name) = &sent[0];
        assert!(is_strictly_inside(bin_name, &bin), "{}", bin_name.display());
        assert_eq!(
            file_id(bin_name),
            id,
            "the very same file is in the Recycle Bin"
        );
        assert_eq!(
            status(&real.conn, summary.operation_id).unwrap(),
            vec![RecycleStatusCount {
                status: RecycleBinPresence::InRecycleBin,
                count: 1
            }]
        );
        eprintln!(
            "N2 file: {} -> {} (FileId {id})",
            path.display(),
            bin_name.display()
        );
        restore_item(&bin, bin_name, &path);
        assert_eq!(file_id(&path), id);
        assert_eq!(
            fs::read(&path).unwrap(),
            b"Code Hangar Recycle Bin check: one file"
        );
        assert_eq!(
            status(&real.conn, summary.operation_id).unwrap(),
            vec![RecycleStatusCount {
                status: RecycleBinPresence::RestoredOutside,
                count: 1
            }]
        );
        eprintln!("N2 file: restored {} (FileId {id})", path.display());
        real.finish();
    }

    /// N2 (a folder item): a clean folder goes as one item; every file is
    /// proved in the Recycle Bin by FileId below one `$R` folder, then the
    /// folder is restored.
    #[test]
    #[ignore = "native acceptance: sends a synthetic folder to your real Recycle Bin and restores it; set CODEHANGAR_RECYCLE_TEST_DIR"]
    fn real_shell_sends_a_folder_item_and_it_is_restored() {
        let real = Real::new("folder");
        let paths = vec![
            real.write(r"pack\a.txt", b"Code Hangar Recycle Bin check: a"),
            real.write(r"pack\sub\b.txt", b"Code Hangar Recycle Bin check: b"),
        ];
        let ids: Vec<String> = paths.iter().map(|path| file_id(path)).collect();
        let preview = real.offered(real.reviewed(&paths));
        assert_eq!(preview.recycle_items.len(), 1);
        assert_eq!(preview.recycle_items[0].kind, RecycleItemKind::Folder);
        let pack = real.project.join("pack");
        assert_eq!(path_key(&preview.recycle_items[0].root), path_key(&pack));
        let summary = real.run(&preview).unwrap();
        assert_eq!(summary.done_files, 2, "{summary:?}");
        assert_eq!(summary.recycle_items, Some(1));
        assert!(
            !summary.outcome_unknown && summary.put_back.is_none(),
            "{summary:?}"
        );
        assert!(!pack.exists());
        assert_eq!(real.safety_links_left(), 0);
        let bin = real.bin_folder();
        let sent = real.sent(summary.operation_id);
        assert_eq!(sent.len(), 2);
        for ((original, bin_name), id) in sent.iter().zip(&ids) {
            assert!(is_strictly_inside(bin_name, &bin));
            assert_eq!(&file_id(bin_name), id, "{}", original.display());
            eprintln!(
                "N2 folder: {} -> {} (FileId {id})",
                original.display(),
                bin_name.display()
            );
        }
        let entry = restore_item(&bin, &sent[0].1, &pack);
        for (path, id) in paths.iter().zip(&ids) {
            assert_eq!(&file_id(path), id);
        }
        eprintln!(
            "N2 folder: restored {} from {}",
            pack.display(),
            entry.display()
        );
        real.finish();
    }

    /// The deepest file of a folder whose path fits, but whose name inside
    /// the Recycle Bin wouldn't if the folder were sent whole.
    fn too_long_in_the_bin(real: &Real) -> (PathBuf, Vec<PathBuf>) {
        let bin = real.bin_folder();
        let deep = real.project.join("deep");
        let root_len = drive_form_len(&deep);
        let base = drive_form_len(&bin) + 1 + 8;
        assert!(
            root_len < base,
            "the test folder path is too long for this check"
        );
        let leaf_len = RECYCLE_MAX_DRIVE_PATH_CHARS - root_len - 1;
        let leaf = format!("{}.txt", "d".repeat(leaf_len - 4));
        let long = real.write(
            &format!(r"deep\{leaf}"),
            b"Code Hangar Recycle Bin check: long",
        );
        let short = real.write(r"deep\short.txt", b"Code Hangar Recycle Bin check: short");
        assert_eq!(drive_form_len(&long), RECYCLE_MAX_DRIVE_PATH_CHARS);
        assert!(!fits_in_bin(&bin, &deep, drive_form_len(&long)));
        (deep, vec![long, short])
    }

    /// D3: a folder whose deepest file would be too long inside the Recycle
    /// Bin is never an item (its files go one by one), and a preview that
    /// makes it one anyway is refused before any write or shell call.
    #[test]
    #[ignore = "native acceptance: needs CODEHANGAR_RECYCLE_TEST_DIR; nothing is sent"]
    fn real_shell_never_gets_a_name_too_long_inside_the_bin() {
        let real = Real::new("long");
        let (deep, paths) = too_long_in_the_bin(&real);
        let files = real.reviewed(&paths);
        let plan = preview_with_readiness(&files, &real.project, &real.facts, true);
        assert!(plan.is_offerable(), "{:?} {:?}", plan.drives, plan.kept);
        assert!(
            plan.items
                .iter()
                .all(|item| item.kind == RecycleItemKind::File),
            "{:?}",
            plan.items
        );
        let drives = plan.drives.clone();
        let whole = RecycleItemPlan {
            seq: 0,
            root: deep.clone(),
            kind: RecycleItemKind::Folder,
            file_count: 2,
            bytes: files.iter().map(|file| file.stamp.bytes).sum(),
        };
        let preview = real.preview_with(files, vec![whole], vec![Some(0), Some(0)], drives);
        let error = real.run(&preview).unwrap_err();
        assert!(
            matches!(error, ReviewDeleteError::RecycleNotOffered),
            "{error:?}"
        );
        let sends: i64 = real
            .conn
            .query_row(
                "SELECT COUNT(*) FROM operation WHERE kind = 'recycle'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sends, 0, "refused before any write");
        for path in &paths {
            assert!(path.is_file());
        }
        eprintln!("D3: {} refused before the shell", deep.display());
        real.finish();
    }

    /// D8: handed straight to the shell (no preflight), a folder whose name
    /// inside the Recycle Bin would be too long must never be deleted
    /// outright. The test gives every file a second name first, so its bytes
    /// survive whatever Windows does; it fails if only that name is left.
    #[test]
    #[ignore = "native acceptance: calls the real shell on a synthetic folder; set CODEHANGAR_RECYCLE_TEST_DIR"]
    fn real_shell_sink_never_lets_windows_delete_outright() {
        let real = Real::new("sink");
        let (deep, paths) = too_long_in_the_bin(&real);
        let ids: Vec<String> = paths.iter().map(|path| file_id(path)).collect();
        let keep = real.run.join("keep");
        fs::create_dir_all(&keep).unwrap();
        for (index, path) in paths.iter().enumerate() {
            fs::hard_link(path, keep.join(format!("{index}.bin"))).unwrap();
        }
        let outcome = NativeShellRecycler.send_to_recycle_bin(&deep, &current_authority(&deep));
        eprintln!("D8: shell outcome for {}: {outcome:?}", deep.display());
        let bin = real.bin_folder();
        let mut in_bin = Vec::new();
        for (index, (path, id)) in paths.iter().zip(&ids).enumerate() {
            if path.is_file() && &file_id(path) == id {
                continue;
            }
            let stamp = crate::inspect_review_delete_file(&keep.join(format!("{index}.bin")))
                .unwrap()
                .stamp;
            let names = match crate::bound_fs::open_by_file_id(&real.run, &stamp) {
                crate::bound_fs::FileIdLookup::Found { names } => names,
                other => panic!("can't look the file up: {other:?}"),
            };
            let bin_name = names
                .iter()
                .find(|name| is_strictly_inside(name, &bin))
                .unwrap_or_else(|| {
                    panic!(
                        "Windows deleted {} outright; only the test's own name is left: {names:?}",
                        path.display()
                    )
                });
            in_bin.push(bin_name.clone());
        }
        if in_bin.is_empty() {
            assert!(outcome.return_code != 0, "{outcome:?}");
            eprintln!(
                "D8: Windows kept {} in place (outright delete refused by the sink: {})",
                deep.display(),
                outcome.outright_delete_refused
            );
        } else {
            eprintln!(
                "D8: Windows recycled {} despite the long name: {in_bin:?}",
                deep.display()
            );
            restore_item(&bin, &in_bin[0], &deep);
            for (path, id) in paths.iter().zip(&ids) {
                assert_eq!(&file_id(path), id);
            }
            eprintln!("D8: restored {}", deep.display());
        }
        real.finish();
    }

    /// D8: a delete Windows can only do permanently is cancelled by the
    /// progress sink. A synthetic file placed directly in the person's own
    /// Recycle Bin folder can't be recycled again, so the shell announces a
    /// permanent delete (`PreDeleteItem` without
    /// `TSF_DELETE_RECYCLE_IF_POSSIBLE`); the file must still be there. A
    /// second name made first keeps its bytes whatever happens; the test
    /// removes both names of its own synthetic file at the end.
    #[test]
    #[ignore = "native acceptance: calls the real shell on a synthetic file in your own Recycle Bin folder; set CODEHANGAR_RECYCLE_TEST_DIR"]
    fn real_shell_sink_cancels_a_permanent_delete() {
        let real = Real::new("nuke");
        let bin = real.bin_folder();
        let inside = bin.join(format!("codehangar-sink-check-{}.txt", unique()));
        fs::write(&inside, b"Code Hangar Recycle Bin check: permanent delete").unwrap();
        let keep = real.run.join("keep.bin");
        fs::hard_link(&inside, &keep).unwrap();
        let id = file_id(&inside);
        let outcome = NativeShellRecycler.send_to_recycle_bin(&inside, &current_authority(&inside));
        eprintln!("D8 permanent delete: shell outcome {outcome:?}");
        let survived = inside.is_file() && file_id(&inside) == id;
        let facts = crate::inspect_review_delete_file(&keep).unwrap();
        eprintln!(
            "D8 permanent delete: original name {} after the call; names left {}",
            if survived { "still there" } else { "GONE" },
            facts.link_count
        );
        let _ = fs::remove_file(&inside);
        let _ = fs::remove_file(&keep);
        real.finish();
        assert!(
            survived,
            "Windows deleted the file outright: the sink didn't cancel it ({outcome:?})"
        );
        assert!(outcome.outright_delete_refused, "{outcome:?}");
        assert!(outcome.any_operations_aborted && outcome.return_code < 0);
    }

    /// A file another program holds open (without delete sharing) is kept
    /// by the executor before any safety name or shell call, and the shell
    /// handed it directly neither sends nor deletes it.
    #[test]
    #[ignore = "native acceptance: calls the real shell on a synthetic open file; set CODEHANGAR_RECYCLE_TEST_DIR"]
    fn real_shell_keeps_a_file_held_open() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let real = Real::new("held");
        let path = real.write("open.txt", b"Code Hangar Recycle Bin check: held open");
        let id = file_id(&path);
        let preview = real.offered(real.reviewed(std::slice::from_ref(&path)));
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE.
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&path)
            .unwrap();
        let summary = real.run(&preview).unwrap();
        assert_eq!(summary.done_files, 0);
        assert_eq!(summary.kept.len(), 1, "{summary:?}");
        assert_eq!(summary.kept[0].reason, KeptReason::InUse);
        assert_eq!(real.safety_links_left(), 0);
        assert_eq!(
            real.conn
                .query_row("SELECT COUNT(*) FROM recycle_safety_link", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0,
            "kept before any safety name"
        );
        let outcome = NativeShellRecycler.send_to_recycle_bin(&path, &current_authority(&path));
        eprintln!("held open: shell outcome {outcome:?}");
        assert!(path.is_file(), "the held file stays where it is");
        assert_eq!(file_id(&path), id);
        assert!(
            outcome.return_code < 0 && outcome.any_operations_aborted,
            "{outcome:?}"
        );
        drop(held);
        assert_eq!(
            fs::read(&path).unwrap(),
            b"Code Hangar Recycle Bin check: held open"
        );
        real.finish();
    }
}
